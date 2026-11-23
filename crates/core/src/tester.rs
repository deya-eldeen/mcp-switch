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
        ConfigureCommandExt, StreamableHttpClientTransport, TokioChildProcess,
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
                    process.args(args).envs(env).kill_on_drop(true);
                    if let Some(cwd) = cwd {
                        process.current_dir(cwd);
                    }
                    let (transport, child_stderr) = TokioChildProcess::builder(process.configure(|_| {})).stderr(Stdio::piped()).spawn()
                        .map_err(|error| if error.kind() == std::io::ErrorKind::NotFound {
                            anyhow::anyhow!("Executable '{command}' was not found on PATH. Install it or provide an absolute path.")
                        } else { anyhow::Error::from(error) }).context("Unable to launch MCP server")?;
                    let stderr_task = child_stderr
                        .map(|output| spawn_stderr(output, stderr.clone(), secrets.clone()));
                    let service = ().serve(transport).await.map_err(|error| anyhow::anyhow!("MCP initialization failed: {error}. Check that the process speaks MCP over stdio and did not exit during startup."))?;
                    Ok(Self {
                        service,
                        stderr,
                        stderr_task,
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

pub async fn test_connection(server: &Server, timeout: Duration) -> ConnectionReport {
    let mut logs = vec![format!(
        "Opening {} transport",
        match server.transport {
            Transport::Stdio { .. } => "stdio",
            Transport::StreamableHttp { .. } => "Streamable HTTP",
        }
    )];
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
