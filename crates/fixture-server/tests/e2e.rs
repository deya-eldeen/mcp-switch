use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::Stdio,
    time::Duration,
};

use mcp_switch_core::{
    gateway::{RestartPolicy, RunningGateway, namespaced},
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

/// Waits for a fixture to report its pid. A cold-started fixture can take
/// longer than the connect timeout under load, so poll instead of assuming.
async fn read_pid(path: &Path) -> String {
    for _ in 0..100 {
        if let Ok(pid) = std::fs::read_to_string(path)
            && !pid.trim().is_empty()
        {
            return pid;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("fixture never wrote {}", path.display());
}

async fn assert_exits(pid: &str) {
    for _ in 0..50 {
        if !process_exists(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("fixture process {pid} survived timeout");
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
    // Generous: the first process spawned by a test binary can take seconds
    // on macOS, and the fixture must get far enough to write its pid.
    let error = match McpClient::connect(&server, Duration::from_secs(5)).await {
        Ok(_) => panic!("hanging fixture unexpectedly connected"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("timed out"));
    assert_exits(&read_pid(&pid_file).await).await;
}

#[cfg(unix)]
#[tokio::test]
async fn timeout_cleans_up_grandchild_processes() {
    let temporary = tempfile::tempdir().unwrap();
    let pid_file = temporary.path().join("parent.pid");
    let child_pid_file = temporary.path().join("grandchild.pid");
    let mut server = fixture(&["--mode", "spawn-child"]);
    let Transport::Stdio { env, .. } = &mut server.transport else {
        unreachable!()
    };
    env.insert(
        "FIXTURE_PID_FILE".into(),
        pid_file.to_string_lossy().into_owned(),
    );
    env.insert(
        "FIXTURE_CHILD_PID_FILE".into(),
        child_pid_file.to_string_lossy().into_owned(),
    );
    // Long enough for both processes to start and write their pid files.
    assert!(
        McpClient::connect(&server, Duration::from_secs(3))
            .await
            .is_err()
    );
    let parent = read_pid(&pid_file).await;
    let grandchild = read_pid(&child_pid_file).await;
    assert_exits(&parent).await;
    assert_exits(&grandchild).await;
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
    assert!(
        health.get("upstreams").is_none(),
        "health must not list upstreams"
    );
    // DNS rebinding: a foreign Host or Origin is refused before authentication.
    let mcp_url = format!("http://{}/mcp/test-client", gateway.address);
    for (header, value) in [
        ("host", "attacker.example".to_string()),
        ("origin", "https://attacker.example".to_string()),
    ] {
        let status = reqwest::Client::new()
            .post(&mcp_url)
            .header("authorization", "Bearer test-token")
            .header(header, value)
            .body("{}")
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, reqwest::StatusCode::FORBIDDEN, "{header}");
    }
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
    // Revoking a client cuts off its existing session and new connections.
    assert!(gateway.revoke("test-client"));
    assert!(client.list_tools(Duration::from_secs(5)).await.is_err());
    assert!(
        McpClient::connect(&gateway_server, Duration::from_secs(5))
            .await
            .is_err()
    );
    let _ = client.close().await;
    gateway.stop().await.unwrap();
    child.kill().await.unwrap();
}

#[tokio::test]
async fn gateway_refuses_colliding_tool_prefixes() {
    let mut first = fixture(&[]);
    first.name = "my server".into();
    let mut second = fixture(&[]);
    second.name = "my_server".into();
    let error = RunningGateway::start("127.0.0.1:0".parse().unwrap(), vec![first, second], vec![])
        .await
        .err()
        .expect("colliding prefixes were accepted");
    assert!(
        error.to_string().contains("same gateway tool prefix"),
        "{error}"
    );
}

#[cfg(unix)]
fn process_exists(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .stderr(Stdio::null())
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

fn fast_policy() -> RestartPolicy {
    RestartPolicy {
        connect_timeout: Duration::from_secs(10),
        watch_interval: Duration::from_millis(100),
        initial_backoff: Duration::from_millis(100),
        max_backoff: Duration::from_millis(500),
        ..RestartPolicy::default()
    }
}

async fn gateway_client(gateway: &RunningGateway) -> McpClient {
    let server = Server::new(
        "gateway",
        Transport::StreamableHttp {
            url: format!("http://{}/mcp/test-client", gateway.address),
            headers: BTreeMap::from([("Authorization".into(), "Bearer test-token".into())]),
        },
    );
    McpClient::connect(&server, Duration::from_secs(5))
        .await
        .unwrap()
}

fn args(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    value.as_object().unwrap().clone()
}

#[tokio::test]
async fn gateway_restarts_crashed_upstream() {
    let mut upstream = fixture(&[]);
    upstream.name = "crashy".into();
    let add = namespaced("crashy", "add");
    let exit = namespaced("crashy", "exit");
    let gateway = RunningGateway::start_with_policy(
        "127.0.0.1:0".parse().unwrap(),
        vec![upstream],
        vec![(
            "test-client".into(),
            "test-token".into(),
            BTreeSet::from([add.clone(), exit.clone()]),
        )],
        fast_policy(),
    )
    .await
    .unwrap();
    assert!(gateway.running_upstreams().await["crashy"]);
    let client = gateway_client(&gateway).await;
    // The upstream exits mid-call, so this call itself fails.
    let _ = client
        .call_tool(&exit, serde_json::Map::new(), Duration::from_secs(5))
        .await;
    let mut recovered = false;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if client
            .call_tool(
                &add,
                args(serde_json::json!({"a":1,"b":2})),
                Duration::from_secs(5),
            )
            .await
            .is_ok_and(|result| !result.is_error)
        {
            recovered = true;
            break;
        }
    }
    assert!(recovered, "gateway never restarted the crashed upstream");
    assert!(gateway.running_upstreams().await["crashy"]);
    client.close().await.unwrap();
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn slow_upstream_does_not_block_others() {
    let mut slow = fixture(&[]);
    slow.name = "slow".into();
    let mut fast = fixture(&[]);
    fast.name = "fast".into();
    let sleep = namespaced("slow", "sleep");
    let add = namespaced("fast", "add");
    let gateway = RunningGateway::start_with_policy(
        "127.0.0.1:0".parse().unwrap(),
        vec![slow, fast],
        vec![(
            "test-client".into(),
            "test-token".into(),
            BTreeSet::from([sleep.clone(), add.clone()]),
        )],
        fast_policy(),
    )
    .await
    .unwrap();
    let slow_client = gateway_client(&gateway).await;
    let fast_client = gateway_client(&gateway).await;
    let slow_call = tokio::spawn(async move {
        let result = slow_client
            .call_tool(
                &sleep,
                args(serde_json::json!({"milliseconds": 3000})),
                Duration::from_secs(10),
            )
            .await;
        slow_client.close().await.unwrap();
        result
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let started = std::time::Instant::now();
    let result = fast_client
        .call_tool(
            &add,
            args(serde_json::json!({"a":2,"b":2})),
            Duration::from_secs(10),
        )
        .await
        .unwrap();
    assert!(!result.is_error);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "fast call waited {:?} behind the slow upstream",
        started.elapsed()
    );
    assert!(slow_call.await.unwrap().is_ok());
    fast_client.close().await.unwrap();
    gateway.stop().await.unwrap();
}
