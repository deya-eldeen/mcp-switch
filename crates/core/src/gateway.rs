use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result};
use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::{Request, Response, StatusCode},
    response::Json,
    routing::get,
};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ListToolsResult,
        PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    },
    service::RequestContext,
    transport::{
        StreamableHttpServerConfig,
        streamable_http_server::{
            session::local::LocalSessionManager, tower::StreamableHttpService,
        },
    },
};
use tokio::{
    sync::{Mutex, broadcast},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;
use tower_service::Service;

use crate::{model::Server, tester::McpClient};

#[derive(Clone)]
struct UpstreamPool {
    clients: Arc<Mutex<BTreeMap<String, McpClient>>>,
    status: Arc<Mutex<BTreeMap<String, bool>>>,
    logs: broadcast::Sender<String>,
}

impl UpstreamPool {
    async fn start(servers: Vec<Server>, logs: broadcast::Sender<String>) -> Self {
        let mut clients = BTreeMap::new();
        let mut status = BTreeMap::new();
        for server in servers {
            let name = namespace_part(&server.name);
            let _ = logs.send(format!("Starting upstream {}", server.name));
            match McpClient::connect(&server, Duration::from_secs(15)).await {
                Ok(client) => {
                    clients.insert(name.clone(), client);
                    status.insert(name, true);
                    let _ = logs.send(format!("Upstream {} is running", server.name));
                }
                Err(error) => {
                    status.insert(name, false);
                    let _ = logs.send(format!("Upstream {} failed: {error:#}", server.name));
                }
            }
        }
        Self {
            clients: Arc::new(Mutex::new(clients)),
            status: Arc::new(Mutex::new(status)),
            logs,
        }
    }

    async fn list_tools(&self, allowed: &BTreeSet<String>) -> Vec<Tool> {
        let clients = self.clients.lock().await;
        let mut output = vec![];
        for (server, client) in clients.iter() {
            match client.list_tools(Duration::from_secs(15)).await {
                Ok(tools) => {
                    for mut tool in tools {
                        let name = namespaced(server, &tool.name);
                        if allowed.contains(&name) {
                            tool.name = name.into();
                            output.push(tool);
                        }
                    }
                }
                Err(error) => {
                    let _ = self
                        .logs
                        .send(format!("Unable to list tools for {server}: {error:#}"));
                }
            }
        }
        output
    }

    async fn call(
        &self,
        name: &str,
        arguments: serde_json::Map<String, serde_json::Value>,
        allowed: &BTreeSet<String>,
    ) -> Result<CallToolResult, ErrorData> {
        if !allowed.contains(name) {
            return Err(ErrorData::invalid_params(
                "Tool is not present in this client's allowlist",
                None,
            ));
        }
        let (server, tool) = split_namespaced(name)
            .ok_or_else(|| ErrorData::invalid_params("Invalid namespaced tool name", None))?;
        let clients = self.clients.lock().await;
        let client = clients
            .get(server)
            .ok_or_else(|| ErrorData::internal_error("Upstream is not running", None))?;
        let result = client
            .call_tool(tool, arguments, Duration::from_secs(60))
            .await
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
        serde_json::from_value(result.content).map_err(|error| {
            ErrorData::internal_error(format!("Invalid upstream tool result: {error}"), None)
        })
    }

    async fn stop(self) {
        let clients = std::mem::take(&mut *self.clients.lock().await);
        for (_, client) in clients {
            let _ = client.close().await;
        }
    }
}

#[derive(Clone)]
struct GatewayHandler {
    pool: UpstreamPool,
    allowed: BTreeSet<String>,
}

impl ServerHandler for GatewayHandler {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult {
            tools: self.pool.list_tools(&self.allowed).await,
            ..Default::default()
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        self.pool
            .call(
                &request.name,
                request.arguments.unwrap_or_default(),
                &self.allowed,
            )
            .await
            .map(CallToolResponse::Complete)
    }
}

type ClientService = StreamableHttpService<GatewayHandler, LocalSessionManager>;

#[derive(Clone)]
struct GatewayState {
    services: Arc<BTreeMap<String, ClientService>>,
    tokens: Arc<BTreeMap<String, String>>,
    pool: UpstreamPool,
}

pub struct RunningGateway {
    cancellation: CancellationToken,
    task: JoinHandle<()>,
    state: GatewayState,
    pub address: SocketAddr,
    log_receiver: broadcast::Receiver<String>,
}

impl RunningGateway {
    pub async fn start(
        address: SocketAddr,
        servers: Vec<Server>,
        clients: Vec<(String, String, BTreeSet<String>)>,
    ) -> Result<Self> {
        if !address.ip().is_loopback() {
            anyhow::bail!("Gateway must bind to a loopback address");
        }
        let (log_sender, log_receiver) = broadcast::channel(500);
        let pool = UpstreamPool::start(servers, log_sender).await;
        let cancellation = CancellationToken::new();
        let mut services = BTreeMap::new();
        let mut tokens = BTreeMap::new();
        for (id, token, allowed) in clients {
            let handler = GatewayHandler {
                pool: pool.clone(),
                allowed,
            };
            let service = StreamableHttpService::new(
                move || Ok(handler.clone()),
                Default::default(),
                StreamableHttpServerConfig::default()
                    .with_sse_keep_alive(None)
                    .with_cancellation_token(cancellation.child_token()),
            );
            services.insert(id.clone(), service);
            tokens.insert(id, token);
        }
        let state = GatewayState {
            services: Arc::new(services),
            tokens: Arc::new(tokens),
            pool,
        };
        let router = Router::new()
            .route("/health", get(health))
            .route("/mcp/{client}", axum::routing::any(mcp))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind(address)
            .await
            .context("Unable to bind gateway")?;
        let address = listener.local_addr()?;
        let shutdown = cancellation.clone();
        let task = tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, router)
                .with_graceful_shutdown(async move { shutdown.cancelled_owned().await })
                .await
            {
                tracing::error!("Gateway server failed: {error}");
            }
        });
        Ok(Self {
            cancellation,
            task,
            state,
            address,
            log_receiver,
        })
    }

    pub async fn running_upstreams(&self) -> BTreeMap<String, bool> {
        self.state.pool.status.lock().await.clone()
    }

    pub fn logs(&mut self) -> &mut broadcast::Receiver<String> {
        &mut self.log_receiver
    }

    pub async fn stop(self) -> Result<()> {
        self.cancellation.cancel();
        self.state.pool.stop().await;
        self.task.await?;
        Ok(())
    }
}

async fn health(State(state): State<GatewayState>) -> Json<serde_json::Value> {
    Json(serde_json::json!({"ok":true,"upstreams":*state.pool.status.lock().await}))
}

async fn mcp(
    State(state): State<GatewayState>,
    Path(client): Path<String>,
    request: Request<Body>,
) -> Result<Response<Body>, StatusCode> {
    let expected = state.tokens.get(&client).ok_or(StatusCode::NOT_FOUND)?;
    let provided = request
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    if provided != Some(expected.as_str()) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let mut service = state
        .services
        .get(&client)
        .ok_or(StatusCode::NOT_FOUND)?
        .clone();
    service
        .call(request)
        .await
        .map(|response| response.map(Body::new))
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

pub fn namespace_part(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' {
                character
            } else {
                '_'
            }
        })
        .collect()
}

pub fn namespaced(server: &str, tool: &str) -> String {
    format!("{}__{}", namespace_part(server), tool)
}

fn split_namespaced(name: &str) -> Option<(&str, &str)> {
    name.split_once("__")
        .filter(|(server, tool)| !server.is_empty() && !tool.is_empty())
}
