use std::time::Duration;

use clap::Parser;
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::wrapper::Parameters,
    model::{ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::{
        StreamableHttpServerConfig,
        streamable_http_server::{
            session::local::LocalSessionManager, tower::StreamableHttpService,
        },
    },
};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Parser)]
struct Args {
    #[arg(long, default_value = "normal")]
    mode: String,
    #[arg(long)]
    http: Option<String>,
}

#[derive(Clone)]
struct Fixture {}

#[derive(Deserialize, JsonSchema)]
struct EchoInput {
    message: String,
}

#[derive(Deserialize, JsonSchema)]
struct AddInput {
    a: i64,
    b: i64,
}

#[derive(Deserialize, JsonSchema)]
struct SleepInput {
    milliseconds: u64,
}

#[tool_router]
impl Fixture {
    fn new() -> Self {
        Self {}
    }

    #[tool(description = "Return the supplied message unchanged")]
    async fn echo(&self, Parameters(input): Parameters<EchoInput>) -> String {
        input.message
    }

    #[tool(description = "Add two integers")]
    async fn add(&self, Parameters(input): Parameters<AddInput>) -> String {
        (input.a + input.b).to_string()
    }

    #[tool(description = "Exit the server process immediately (simulates a crash)")]
    async fn exit(&self) -> String {
        std::process::exit(0)
    }

    #[tool(description = "Sleep for the requested number of milliseconds")]
    async fn sleep(&self, Parameters(input): Parameters<SleepInput>) -> String {
        tokio::time::sleep(Duration::from_millis(input.milliseconds)).await;
        format!("slept {}ms", input.milliseconds)
    }
}

#[tool_handler]
impl ServerHandler for Fixture {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    if let Some(path) = std::env::var_os("FIXTURE_PID_FILE") {
        std::fs::write(path, std::process::id().to_string())?;
    }
    match args.mode.as_str() {
        "crash" => std::process::exit(23),
        "spawn-child" => {
            // Simulates wrappers like npx/uvx: a child that outlives a naive kill.
            let mut child = std::process::Command::new(std::env::current_exe()?);
            child.args(["--mode", "hang"]);
            match std::env::var_os("FIXTURE_CHILD_PID_FILE") {
                Some(path) => child.env("FIXTURE_PID_FILE", path),
                None => child.env_remove("FIXTURE_PID_FILE"),
            };
            child.spawn()?;
            eprintln!("fixture spawned a grandchild and is hanging");
            tokio::time::sleep(Duration::from_secs(3600)).await;
            return Ok(());
        }
        "hang" => {
            eprintln!("fixture intentionally hanging before MCP initialization");
            tokio::time::sleep(Duration::from_secs(3600)).await;
            return Ok(());
        }
        _ => {}
    }
    if let Some(address) = args.http {
        let cancellation = tokio_util::sync::CancellationToken::new();
        let service: StreamableHttpService<Fixture, LocalSessionManager> =
            StreamableHttpService::new(
                || Ok(Fixture::new()),
                Default::default(),
                StreamableHttpServerConfig::default()
                    .with_sse_keep_alive(None)
                    .with_cancellation_token(cancellation.clone()),
            );
        let listener = tokio::net::TcpListener::bind(&address).await?;
        eprintln!("fixture listening on http://{}/mcp", listener.local_addr()?);
        axum::serve(listener, axum::Router::new().nest_service("/mcp", service)).await?;
    } else {
        Fixture::new()
            .serve(rmcp::transport::io::stdio())
            .await?
            .waiting()
            .await?;
    }
    Ok(())
}
