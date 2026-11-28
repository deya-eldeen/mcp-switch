use std::{
    collections::BTreeMap,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use rmcp::{
    RoleClient, ServiceExt,
    model::{CallToolRequestParams, Tool},
    service::RunningService,
    transport::{
        StreamableHttpClientTransport, TokioChildProcess,
        streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    task::JoinHandle,
};

use crate::model::{ConnectionReport, Server, ToolResult, Transport};

pub struct McpClient {
    service: RunningService<RoleClient, ()>,
    stderr: Arc<Mutex<Vec<String>>>,
    stderr_task: Option<JoinHandle<()>>,
    // Declared last so the group is killed after the service has shut down.
    _process_group: Option<ProcessGroupGuard>,
}

/// Kills a stdio server's whole process group when dropped. Servers started
/// through `npx`, `uvx`, `docker run` or shell wrappers spawn children that
/// outlive the direct child, so killing only the direct child leaves orphans.
/// The guard is created as soon as the process is spawned, so it also fires
/// when a connection attempt times out and its future is dropped.
struct ProcessGroupGuard {
    #[cfg(unix)]
    pgid: i32,
}

impl ProcessGroupGuard {
    #[cfg(unix)]
    fn new(pid: Option<u32>) -> Option<Self> {
        let pgid = i32::try_from(pid?).ok().filter(|pid| *pid > 0)?;
        Some(Self { pgid })
    }

    #[cfg(not(unix))]
    fn new(_pid: Option<u32>) -> Option<Self> {
        None
    }
}

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        // SAFETY: killpg only sends a signal; the group was created for this
        // server with the server as leader, so it never includes this process.
        unsafe {
            libc::killpg(self.pgid, libc::SIGKILL);
        }
    }
}

fn spawnable(command: tokio::process::Command) -> process_wrap::tokio::CommandWrap {
    let mut wrapped = process_wrap::tokio::CommandWrap::from(command);
    #[cfg(unix)]
    wrapped.wrap(process_wrap::tokio::ProcessGroup::leader());
    wrapped.wrap(process_wrap::tokio::KillOnDrop);
    wrapped
}

impl McpClient {
    pub async fn connect(server: &Server, timeout: Duration) -> Result<Self> {
        let secrets = secret_values(server);
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let connect = async {
            match &server.transport {
                Transport::Stdio {
                    command,
                    args,
                    cwd,
                    env,
                } => {
                    if let Some(cwd) = cwd
                        && !cwd.is_dir()
                    {
                        bail!(
                            "Working directory '{}' does not exist or is not a directory. Choose an existing directory.",
                            cwd.display()
                        );
                    }
                    if command.contains(std::path::MAIN_SEPARATOR) && !Path::new(command).is_file()
                    {
                        bail!(
                            "Executable '{}' was not found. Check the command path and executable permissions.",
                            command
                        );
                    }
                    let mut process = tokio::process::Command::new(command);
                    process.args(args).envs(env);
                    if let Some(cwd) = cwd {
                        process.current_dir(cwd);
                    }
                    let (transport, child_stderr) = TokioChildProcess::builder(spawnable(process))
                        .stderr(Stdio::piped())
                        .spawn()
                        .map_err(|error| if error.kind() == std::io::ErrorKind::NotFound {
                            anyhow::anyhow!("Executable '{command}' was not found on PATH. Install it or provide an absolute path.")
                        } else { anyhow::Error::from(error) }).context("Unable to launch MCP server")?;
                    let process_group = ProcessGroupGuard::new(transport.id());
                    tracing::debug!(server = %server.name, pid = ?transport.id(), "Started stdio MCP server");
                    let stderr_task = child_stderr
                        .map(|output| spawn_stderr(output, stderr.clone(), secrets.clone()));
                    let service = ().serve(transport).await.map_err(|error| anyhow::anyhow!("MCP initialization failed: {error}. Check that the process speaks MCP over stdio and did not exit during startup."))?;
                    Ok(Self {
                        service,
                        stderr,
                        stderr_task,
                        _process_group: process_group,
                    })
                }
                Transport::StreamableHttp { url, headers } => {
                    let mut header_map = reqwest::header::HeaderMap::new();
                    for (name, value) in headers {
                        header_map.insert(
                            reqwest::header::HeaderName::from_bytes(name.as_bytes())
                                .with_context(|| format!("Invalid HTTP header name '{name}'"))?,
                            reqwest::header::HeaderValue::from_str(value)
                                .context("Invalid HTTP header value")?,
                        );
                    }
                    let client = reqwest::Client::builder()
                        .default_headers(header_map)
                        .connect_timeout(Duration::from_secs(10))
                        .redirect(same_origin_redirects())
                        .build()?;
                    let transport = StreamableHttpClientTransport::with_client(
                        client,
                        StreamableHttpClientTransportConfig::with_uri(url.clone()),
                    );
                    let service = ().serve(transport).await.map_err(|error| anyhow::anyhow!("MCP HTTP initialization failed: {error}. For HTTP 401/403, check credentials; otherwise verify the Streamable HTTP endpoint and protocol compatibility."))?;
                    Ok(Self {
                        service,
                        stderr,
                        stderr_task: None,
                        _process_group: None,
                    })
                }
            }
        };
        match tokio::time::timeout(timeout, connect).await {
            Ok(result) => result,
            Err(_) => bail!(
                "Connection timed out after {:.1}s. The temporary server was stopped; check startup work and network reachability.",
                timeout.as_secs_f64()
            ),
        }
    }

    pub async fn list_tools(&self, timeout: Duration) -> Result<Vec<Tool>> {
        tokio::time::timeout(timeout, self.service.list_all_tools())
            .await
            .map_err(|_| {
                anyhow::anyhow!(
                    "Listing tools timed out after {:.1}s",
                    timeout.as_secs_f64()
                )
            })?
            .context("The server initialized but returned a protocol error while listing tools")
    }

    pub async fn call_tool(
        &self,
        name: &str,
        arguments: serde_json::Map<String, serde_json::Value>,
        timeout: Duration,
    ) -> Result<ToolResult> {
        let result = tokio::time::timeout(
            timeout,
            self.service
                .call_tool(CallToolRequestParams::new(name.to_owned()).with_arguments(arguments)),
        )
        .await
        .map_err(|_| {
            anyhow::anyhow!(
                "Tool call timed out after {:.1}s; the connection will be closed",
                timeout.as_secs_f64()
            )
        })?
        .context("Tool call failed")?;
        Ok(ToolResult {
            is_error: result.is_error.unwrap_or(false),
            content: serde_json::to_value(result)?,
        })
    }

    /// True once the connection to the server is gone (process exited,
    /// transport closed, or the service was cancelled).
    pub fn is_closed(&self) -> bool {
        self.service.is_closed() || self.service.peer().is_transport_closed()
    }

    /// Liveness probe using a cheap `tools/list` round trip, which every
    /// server the gateway proxies must support.
    pub async fn ping(&self, timeout: Duration) -> Result<()> {
        tokio::time::timeout(timeout, self.service.list_tools(None))
            .await
            .map_err(|_| anyhow::anyhow!("Health check timed out"))?
            .context("Health check failed")?;
        Ok(())
    }

    pub fn stderr(&self) -> Vec<String> {
        self.stderr.lock().expect("stderr lock").clone()
    }

    pub async fn close(mut self) -> Result<()> {
        self.service.cancel().await?;
        if let Some(task) = self.stderr_task.take() {
            let _ = tokio::time::timeout(Duration::from_millis(250), task).await;
        }
        Ok(())
    }
}

/// Follows redirects only within the server's origin. Headers configured for
/// a server (API keys, tokens) are sent with every request, and reqwest only
/// strips `Authorization`-style headers on cross-host redirects, so a redirect
/// to another origin could hand custom credential headers to a third party.
pub fn same_origin_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let same_origin = attempt
            .previous()
            .first()
            .is_some_and(|first| first.origin() == attempt.url().origin());
        if !same_origin {
            attempt.error("Refusing to follow a redirect to a different origin")
        } else if attempt.previous().len() > 5 {
            attempt.error("Too many redirects")
        } else {
            attempt.follow()
        }
    })
}

pub async fn test_connection(server: &Server, timeout: Duration) -> ConnectionReport {
    let mut logs = vec![format!(
        "Opening {} transport",
        match server.transport {
            Transport::Stdio { .. } => "stdio",
            Transport::StreamableHttp { .. } => "Streamable HTTP",
        }
    )];
    if let Some(warning) = server.plaintext_credentials_warning() {
        logs.push(format!("Warning: {warning}"));
    }
    match McpClient::connect(server, timeout).await {
        Ok(client) => {
            logs.push("MCP initialization completed".into());
            match client.list_tools(timeout).await {
                Ok(tools) => {
                    logs.push(format!("Received {} tool definitions", tools.len()));
                    let stderr = client.stderr();
                    let _ = client.close().await;
                    ConnectionReport {
                        success: true,
                        tools,
                        logs,
                        stderr,
                        error: None,
                    }
                }
                Err(error) => {
                    let stderr = client.stderr();
                    let _ = client.close().await;
                    ConnectionReport {
                        success: false,
                        tools: vec![],
                        logs,
                        stderr,
                        error: Some(redact(&error.to_string(), &secret_values(server))),
                    }
                }
            }
        }
        Err(error) => ConnectionReport {
            success: false,
            tools: vec![],
            logs,
            stderr: vec![],
            error: Some(redact(&format!("{error:#}"), &secret_values(server))),
        },
    }
}

fn spawn_stderr(
    reader: impl tokio::io::AsyncRead + Unpin + Send + 'static,
    output: Arc<Mutex<Vec<String>>>,
    secrets: Vec<String>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let mut output = output.lock().expect("stderr lock");
            if output.len() < 200 {
                output.push(redact(&line, &secrets));
            }
        }
    })
}

fn secret_values(server: &Server) -> Vec<String> {
    match &server.transport {
        Transport::Stdio { env, .. } => env.values(),
        Transport::StreamableHttp { headers, .. } => headers.values(),
    }
    .filter(|value| value.len() > 2 && !value.starts_with("secret://"))
    .cloned()
    .collect()
}

fn redact(input: &str, secrets: &[String]) -> String {
    secrets
        .iter()
        .fold(input.into(), |text, secret| text.replace(secret, "••••••"))
}

pub fn validate_arguments(tool: &Tool, arguments: &serde_json::Value) -> Result<()> {
    let schema = serde_json::Value::Object(tool.input_schema.as_ref().clone());
    let validator =
        jsonschema::validator_for(&schema).context("Tool has an invalid input schema")?;
    validator
        .validate(arguments)
        .map_err(|error| anyhow::anyhow!("Arguments do not match the tool schema: {error}"))
}

pub fn object_arguments(
    value: serde_json::Value,
) -> Result<serde_json::Map<String, serde_json::Value>> {
    match value {
        serde_json::Value::Object(map) => Ok(map),
        _ => bail!("Tool arguments must be a JSON object"),
    }
}

pub fn merge_env(
    base: &BTreeMap<String, String>,
    extra: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut output = base.clone();
    output.extend(extra.clone());
    output
}
