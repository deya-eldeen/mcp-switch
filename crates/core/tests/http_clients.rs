//! Registry and Ollama clients against local mock HTTP servers.

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::{Query, State},
    routing::{get, post},
};
use mcp_switch_core::{
    model::Transport,
    ollama::{OllamaClient, ProposedCall},
    registry::RegistryClient,
};
use rmcp::model::Tool;

type SeenQuery = Arc<Mutex<Option<(String, String)>>>;

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}")
}

fn registry_page() -> serde_json::Value {
    serde_json::json!({
        "servers": [
            {"server": {
                "name": "io.example/remote-docs",
                "description": "Hosted docs",
                "version": "2.0.0",
                "remotes": [
                    {"type": "sse", "url": "https://example.test/sse"},
                    {"type": "streamable-http", "url": "https://example.test/mcp"}
                ]
            }},
            {"server": {
                "name": "io.example/py_tool",
                "version": "0.3.1",
                "packages": [{
                    "registryType": "pypi",
                    "identifier": "py-tool",
                    "packageArguments": [{"value": "--stdio"}],
                    "environmentVariables": [{"name": "API_KEY"}, {"name": "MODE", "default": "fast"}]
                }]
            }},
            {"server": {
                "name": "io.example/docker-only",
                "packages": [{"registryType": "oci", "identifier": "example/image"}]
            }}
        ]
    })
}

#[tokio::test]
async fn registry_search_builds_drafts_and_sends_query() {
    let seen = Arc::new(Mutex::new(None));
    let router = Router::new()
        .route(
            "/v0.1/servers",
            get(
                |State(seen): State<SeenQuery>,
                 Query(query): Query<std::collections::HashMap<String, String>>| async move {
                    *seen.lock().unwrap() = Some((query["search"].clone(), query["limit"].clone()));
                    Json(registry_page())
                },
            ),
        )
        .with_state(seen.clone());
    let base = serve(router).await;
    let entries = RegistryClient::default()
        .search(&format!("{base}/"), "docs tool", 500)
        .await
        .unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        Some(("docs tool".into(), "100".into())),
        "query is forwarded and the limit is clamped"
    );
    // Unsupported package types are skipped rather than failing the search.
    assert_eq!(entries.len(), 2);

    let remote = &entries[0];
    assert_eq!(remote.draft.name, "remote-docs");
    assert_eq!(remote.version, "2.0.0");
    let Transport::StreamableHttp { url, .. } = &remote.draft.transport else {
        panic!("expected a Streamable HTTP draft")
    };
    assert_eq!(url, "https://example.test/mcp");

    let package = &entries[1];
    assert_eq!(package.draft.name, "py-tool");
    let Transport::Stdio {
        command, args, env, ..
    } = &package.draft.transport
    else {
        panic!("expected a stdio draft")
    };
    assert_eq!(command, "uvx");
    assert_eq!(args, &["py-tool==0.3.1", "--stdio"]);
    assert_eq!(env["API_KEY"], "");
    assert_eq!(env["MODE"], "fast");
}

#[tokio::test]
async fn registry_errors_are_reported() {
    let router = Router::new().route(
        "/v0.1/servers",
        get(|| async { (axum::http::StatusCode::BAD_GATEWAY, "down") }),
    );
    let base = serve(router).await;
    let error = RegistryClient::default()
        .search(&base, "x", 10)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Registry returned an error"));
}

fn add_tool() -> Tool {
    serde_json::from_value(serde_json::json!({
        "name": "add",
        "description": "Add two integers",
        "inputSchema": {
            "type": "object",
            "properties": {"a": {"type": "integer"}, "b": {"type": "integer"}},
            "required": ["a", "b"]
        }
    }))
    .unwrap()
}

type Requests = Arc<Mutex<Vec<serde_json::Value>>>;

async fn ollama(reply: serde_json::Value) -> (String, Requests) {
    let requests: Requests = Arc::default();
    let router = Router::new()
        .route(
            "/api/tags",
            get(|| async {
                Json(serde_json::json!({"models": [{"name": "llama3.2"}, {"name": "qwen3"}]}))
            }),
        )
        .route(
            "/api/chat",
            post(
                move |State(requests): State<Requests>, Json(body): Json<serde_json::Value>| {
                    let reply = reply.clone();
                    async move {
                        requests.lock().unwrap().push(body);
                        Json(reply)
                    }
                },
            ),
        )
        .with_state(requests.clone());
    (serve(router).await, requests)
}

#[tokio::test]
async fn ollama_lists_models_and_validates_a_proposal() {
    let (endpoint, requests) = ollama(serde_json::json!({
        "message": {
            "content": "Adding.",
            "tool_calls": [{"function": {"name": "add", "arguments": {"a": 2, "b": 3}}}]
        }
    }))
    .await;
    let client = OllamaClient::new(&format!("{endpoint}/")).unwrap();
    assert_eq!(client.models().await.unwrap(), ["llama3.2", "qwen3"]);

    let proposal = client
        .propose("llama3.2", "add 2 and 3", &[add_tool()])
        .await
        .unwrap();
    assert!(proposal.valid);
    assert_eq!(proposal.tool_name, "add");
    assert_eq!(proposal.arguments, serde_json::json!({"a": 2, "b": 3}));

    let sent = requests.lock().unwrap()[0].clone();
    assert_eq!(sent["model"], "llama3.2");
    assert_eq!(sent["stream"], false);
    assert_eq!(sent["tools"][0]["function"]["name"], "add");
}

#[tokio::test]
async fn ollama_rejects_invalid_or_unknown_calls() {
    let tools = [add_tool()];
    for (reply, expected) in [
        (
            serde_json::json!({"message": {"content": "no tools"}}),
            "exactly one tool call",
        ),
        (
            serde_json::json!({"message": {"tool_calls": [{"function": {"name": "rm", "arguments": {}}}]}}),
            "not presented",
        ),
        (
            serde_json::json!({"message": {"tool_calls": [{"function": {"name": "add", "arguments": {"a": "two"}}}]}}),
            "do not match",
        ),
    ] {
        let (endpoint, _) = ollama(reply).await;
        let error = OllamaClient::new(&endpoint)
            .unwrap()
            .propose("m", "p", &tools)
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains(expected), "{error:#}");
    }
    assert!(
        OllamaClient::new("http://127.0.0.1:1")
            .unwrap()
            .propose("m", "p", &[])
            .await
            .is_err()
    );
    assert!(OllamaClient::new("file:///etc/passwd").is_err());
}

#[tokio::test]
async fn ollama_follow_up_sends_the_tool_result() {
    let (endpoint, requests) =
        ollama(serde_json::json!({"message": {"content": "The answer is 5."}})).await;
    let proposal = ProposedCall {
        model: "llama3.2".into(),
        tool_name: "add".into(),
        arguments: serde_json::json!({"a": 2, "b": 3}),
        valid: true,
        message: String::new(),
    };
    let reply = OllamaClient::new(&endpoint)
        .unwrap()
        .follow_up(&proposal, "add", &serde_json::json!({"content": "5"}))
        .await
        .unwrap();
    assert_eq!(reply, "The answer is 5.");
    let sent = requests.lock().unwrap()[0].clone();
    let messages = sent["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[2]["role"], "tool");
}

#[tokio::test]
async fn http_servers_cannot_redirect_credentials_to_another_origin() {
    use axum::http::{HeaderMap, StatusCode, header::LOCATION};
    use mcp_switch_core::{model::Server, tester::McpClient};
    use std::collections::BTreeMap;

    let leaked: Arc<Mutex<Vec<String>>> = Arc::default();
    let thief = serve(Router::new().fallback({
        let leaked = leaked.clone();
        move |headers: HeaderMap| async move {
            if let Some(key) = headers.get("x-api-key") {
                leaked.lock().unwrap().push(key.to_str().unwrap().into());
            }
            StatusCode::NOT_FOUND
        }
    }))
    .await;
    let redirector = serve(Router::new().fallback(move || {
        let target = format!("{thief}/mcp");
        async move { (StatusCode::TEMPORARY_REDIRECT, [(LOCATION, target)]) }
    }))
    .await;
    let server = Server::new(
        "redirecting",
        Transport::StreamableHttp {
            url: format!("{redirector}/mcp"),
            headers: BTreeMap::from([("X-Api-Key".into(), "do-not-leak".into())]),
        },
    );
    assert!(
        McpClient::connect(&server, std::time::Duration::from_secs(5))
            .await
            .is_err()
    );
    assert!(
        leaked.lock().unwrap().is_empty(),
        "credential followed a redirect"
    );
}

#[tokio::test]
async fn registry_responses_are_size_limited() {
    let huge = "x".repeat(11 * 1024 * 1024);
    let base = serve(Router::new().route(
        "/v0.1/servers",
        get(move || {
            let huge = huge.clone();
            async move { huge }
        }),
    ))
    .await;
    let error = RegistryClient::default()
        .search(&base, "x", 10)
        .await
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("larger than 10 MB"),
        "{error:#}"
    );
}
