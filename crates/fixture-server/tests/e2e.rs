use std::{
    collections::{BTreeMap, BTreeSet},
    process::Stdio,
    time::Duration,
};

use mcp_switch_core::{
    gateway::{RunningGateway, namespaced},
    model::{Server, Transport},
    tester::McpClient,
};

fn fixture(args: &[&str]) -> Server {
    Server::new(
        "fixture",
        Transport::Stdio {
            command: env!("CARGO_BIN_EXE_mcp-switch-fixture-server").into(),
            args: args.iter().map(|value| (*value).into()).collect(),
            cwd: None,
            env: BTreeMap::new(),
        },
    )
}

#[tokio::test]
async fn stdio_lists_and_calls_tools() {
    let client = McpClient::connect(&fixture(&[]), Duration::from_secs(10))
        .await
        .unwrap();
    let tools = client.list_tools(Duration::from_secs(5)).await.unwrap();
    assert!(tools.iter().any(|tool| tool.name == "echo"));
    let result = client
        .call_tool(
            "add",
            serde_json::json!({"a":20,"b":22})
                .as_object()
                .unwrap()
                .clone(),
            Duration::from_secs(5),
        )
        .await
        .unwrap();
    assert!(!result.is_error);
    assert!(result.content.to_string().contains("42"));
    client.close().await.unwrap();
}

#[tokio::test]
async fn timeout_cleans_up_hanging_process() {
    let temporary = tempfile::tempdir().unwrap();
    let pid_file = temporary.path().join("fixture.pid");
    let mut server = fixture(&["--mode", "hang"]);
    let Transport::Stdio { env, .. } = &mut server.transport else {
        unreachable!()
    };
    env.insert(
        "FIXTURE_PID_FILE".into(),
        pid_file.to_string_lossy().into_owned(),
    );
    let error = match McpClient::connect(&server, Duration::from_millis(500)).await {
        Ok(_) => panic!("hanging fixture unexpectedly connected"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("timed out"));
    let pid = std::fs::read_to_string(pid_file).unwrap();
    for _ in 0..30 {
        if !process_exists(&pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("hanging fixture process {pid} survived timeout");
}

#[tokio::test]
async fn http_forwarding_and_gateway_enforce_access() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_mcp-switch-fixture-server"))
        .args(["--http", &address.to_string()])
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    for _ in 0..50 {
        if tokio::net::TcpStream::connect(address).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let upstream = Server::new(
        "remote fixture",
        Transport::StreamableHttp {
            url: format!("http://{address}/mcp"),
            headers: BTreeMap::new(),
        },
    );
    let direct = McpClient::connect(&upstream, Duration::from_secs(5))
        .await
        .unwrap();
    assert!(
        direct
            .list_tools(Duration::from_secs(5))
            .await
            .unwrap()
            .len()
            >= 3
    );
    direct.close().await.unwrap();

    let allowed_name = namespaced("remote fixture", "add");
    let gateway = RunningGateway::start(
        "127.0.0.1:0".parse().unwrap(),
        vec![upstream],
        vec![(
            "test-client".into(),
            "test-token".into(),
            BTreeSet::from([allowed_name.clone()]),
        )],
    )
    .await
    .unwrap();
    let health: serde_json::Value = reqwest::Client::new()
        .get(format!("http://{}/health", gateway.address))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ok"], true);
    let gateway_server = Server::new(
        "gateway",
        Transport::StreamableHttp {
            url: format!("http://{}/mcp/test-client", gateway.address),
            headers: BTreeMap::from([("Authorization".into(), "Bearer test-token".into())]),
        },
    );
    let client = McpClient::connect(&gateway_server, Duration::from_secs(5))
        .await
        .unwrap();
    let tools = client.list_tools(Duration::from_secs(5)).await.unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, allowed_name);
    assert!(
        client
            .call_tool(
                &allowed_name,
                serde_json::json!({"a":2,"b":3})
                    .as_object()
                    .unwrap()
                    .clone(),
                Duration::from_secs(5)
            )
            .await
            .is_ok()
    );
    let denied = namespaced("remote fixture", "echo");
    assert!(
        client
            .call_tool(&denied, serde_json::Map::new(), Duration::from_secs(5))
            .await
            .is_err()
    );
    client.close().await.unwrap();
    gateway.stop().await.unwrap();
    child.kill().await.unwrap();
}

#[cfg(unix)]
fn process_exists(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(windows)]
fn process_exists(pid: &str) -> bool {
    let output = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {}", pid.trim())])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).contains(pid.trim())
}
