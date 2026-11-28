use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, Request, Response, StatusCode, header},
    middleware::{self, Next},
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
    sync::{broadcast, oneshot},
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;
use tower_service::Service;

use crate::{model::Server, tester::McpClient};

/// How the gateway keeps upstream servers alive.
#[derive(Debug, Clone)]
pub struct RestartPolicy {
    pub connect_timeout: Duration,
    /// How often a closed transport is detected.
    pub watch_interval: Duration,
    /// How often a live upstream is actively probed (catches hung HTTP servers).
    pub health_interval: Duration,
    pub health_timeout: Duration,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
    /// Consecutive failed starts before the gateway gives up on an upstream.
    pub max_consecutive_failures: u32,
    /// An upstream that stays up this long resets its failure count.
    pub stable_after: Duration,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            watch_interval: Duration::from_millis(500),
            health_interval: Duration::from_secs(30),
            health_timeout: Duration::from_secs(10),
            initial_backoff: Duration::from_millis(500),
            max_backoff: Duration::from_secs(30),
            max_consecutive_failures: 8,
            stable_after: Duration::from_secs(60),
        }
    }
}

type Clients = Arc<RwLock<BTreeMap<String, Arc<McpClient>>>>;
type Status = Arc<RwLock<BTreeMap<String, bool>>>;

#[derive(Clone)]
struct UpstreamPool {
    // Locks are only held to clone or swap entries, never across an await, so
    // one slow upstream cannot block requests to the others.
    clients: Clients,
    status: Status,
    logs: broadcast::Sender<String>,
}

impl UpstreamPool {
    fn log(&self, message: String) {
        tracing::info!(target: "mcp_switch::gateway", "{message}");
        let _ = self.logs.send(message);
    }

    fn set(&self, name: &str, client: Option<Arc<McpClient>>) {
        let running = client.is_some();
        {
            let mut clients = self.clients.write().expect("gateway clients lock");
            match client {
                Some(client) => clients.insert(name.into(), client),
                None => clients.remove(name),
            };
        }
        self.status
            .write()
            .expect("gateway status lock")
            .insert(name.into(), running);
    }

    fn client(&self, name: &str) -> Option<Arc<McpClient>> {
        self.clients
            .read()
            .expect("gateway clients lock")
            .get(name)
            .cloned()
    }

    fn status(&self) -> BTreeMap<String, bool> {
        self.status.read().expect("gateway status lock").clone()
    }

    async fn list_tools(&self, allowed: &BTreeSet<String>) -> Vec<Tool> {
        let clients: Vec<_> = self
            .clients
            .read()
            .expect("gateway clients lock")
            .iter()
            .map(|(name, client)| (name.clone(), client.clone()))
            .collect();
        let mut tasks = JoinSet::new();
        for (server, client) in clients {
            tasks.spawn(async move {
                let result = client.list_tools(Duration::from_secs(15)).await;
                (server, result)
            });
        }
        let mut output = vec![];
        while let Some(joined) = tasks.join_next().await {
            let Ok((server, result)) = joined else {
                continue;
            };
            match result {
                Ok(tools) => {
                    for mut tool in tools {
                        let name = namespaced(&server, &tool.name);
                        if allowed.contains(&name) {
                            tool.name = name.into();
                            output.push(tool);
                        }
                    }
                }
                Err(error) => self.log(format!("Unable to list tools for {server}: {error:#}")),
            }
        }
        output.sort_by(|a, b| a.name.cmp(&b.name));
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
        let client = self
            .client(server)
            .ok_or_else(|| ErrorData::internal_error("Upstream is not running", None))?;
        let result = client
            .call_tool(tool, arguments, Duration::from_secs(60))
            .await
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
        serde_json::from_value(result.content).map_err(|error| {
            ErrorData::internal_error(format!("Invalid upstream tool result: {error}"), None)
        })
    }

    async fn stop(&self) {
        let clients = std::mem::take(&mut *self.clients.write().expect("gateway clients lock"));
        for (_, client) in clients {
            // A client still referenced by an in-flight call is closed when
            // that call finishes and drops it (its process group is killed).
            if let Ok(client) = Arc::try_unwrap(client) {
                let _ = client.close().await;
            }
        }
        for running in self
            .status
            .write()
            .expect("gateway status lock")
            .values_mut()
        {
            *running = false;
        }
    }
}

/// Keeps one upstream connected: connects, watches for the transport closing
/// or failing health checks, and reconnects with exponential backoff.
async fn supervise(
    pool: UpstreamPool,
    name: String,
    server: Server,
    policy: RestartPolicy,
    cancel: CancellationToken,
    ready: oneshot::Sender<()>,
) {
    let mut ready = Some(ready);
    let mut failures: u32 = 0;
    let mut restarting = false;
    loop {
        if restarting {
            pool.log(format!("Restarting upstream {}", server.name));
        } else {
            pool.log(format!("Starting upstream {}", server.name));
        }
        let connected = tokio::select! {
            _ = cancel.cancelled() => return,
            result = McpClient::connect(&server, policy.connect_timeout) => result,
        };
        match connected {
            Ok(client) => {
                let client = Arc::new(client);
                pool.set(&name, Some(client.clone()));
                pool.log(format!("Upstream {} is running", server.name));
                if let Some(ready) = ready.take() {
                    let _ = ready.send(());
                }
                let started = Instant::now();
                let reason = watch(&client, &policy, &cancel).await;
                pool.set(&name, None);
                drop(client);
                let Some(reason) = reason else {
                    return;
                };
                if started.elapsed() >= policy.stable_after {
                    failures = 0;
                }
                failures += 1;
                pool.log(format!("Upstream {} stopped: {reason}", server.name));
            }
            Err(error) => {
                pool.set(&name, None);
                failures += 1;
                pool.log(format!("Upstream {} failed: {error:#}", server.name));
                if let Some(ready) = ready.take() {
                    let _ = ready.send(());
                }
            }
        }
        if failures >= policy.max_consecutive_failures {
            pool.log(format!(
                "Upstream {} failed {failures} times in a row; giving up until the gateway is restarted",
                server.name
            ));
            return;
        }
        let backoff = policy
            .initial_backoff
            .saturating_mul(2u32.saturating_pow(failures.saturating_sub(1)))
            .min(policy.max_backoff);
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(backoff) => {}
        }
        restarting = true;
    }
}

/// Returns why the upstream went away, or `None` if the gateway is stopping.
async fn watch(
    client: &McpClient,
    policy: &RestartPolicy,
    cancel: &CancellationToken,
) -> Option<String> {
    let mut last_health = Instant::now();
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return None,
            _ = tokio::time::sleep(policy.watch_interval) => {}
        }
        if client.is_closed() {
            return Some("connection closed".into());
        }
        if last_health.elapsed() >= policy.health_interval {
            last_health = Instant::now();
            if let Err(error) = client.ping(policy.health_timeout).await {
                return Some(format!("{error:#}"));
            }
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
    // Removing a token revokes that client immediately.
    tokens: Arc<RwLock<BTreeMap<String, String>>>,
    pool: UpstreamPool,
}

pub struct RunningGateway {
    cancellation: CancellationToken,
    task: JoinHandle<()>,
    supervisors: Vec<JoinHandle<()>>,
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
        Self::start_with_policy(address, servers, clients, RestartPolicy::default()).await
    }

    pub async fn start_with_policy(
        address: SocketAddr,
        servers: Vec<Server>,
        clients: Vec<(String, String, BTreeSet<String>)>,
        policy: RestartPolicy,
    ) -> Result<Self> {
        if !address.ip().is_loopback() {
            anyhow::bail!("Gateway must bind to a loopback address");
        }
        let mut namespaces = BTreeMap::new();
        for server in &servers {
            if let Some(other) = namespaces.insert(namespace_part(&server.name), &server.name) {
                anyhow::bail!(
                    "\"{other}\" and \"{}\" have the same gateway tool prefix \"{}\"; rename one of them",
                    server.name,
                    namespace_part(&server.name)
                );
            }
        }
        // Bind first so a port conflict fails before any upstream is started.
        let listener = tokio::net::TcpListener::bind(address)
            .await
            .context("Unable to bind gateway")?;
        let address = listener.local_addr()?;
        let (log_sender, log_receiver) = broadcast::channel(500);
        let pool = UpstreamPool {
            clients: Arc::default(),
            status: Arc::default(),
            logs: log_sender,
        };
        let cancellation = CancellationToken::new();
        let mut supervisors = vec![];
        let mut readiness = vec![];
        for server in servers {
            let (ready, started) = oneshot::channel();
            readiness.push(started);
            supervisors.push(tokio::spawn(supervise(
                pool.clone(),
                namespace_part(&server.name),
                server,
                policy.clone(),
                cancellation.child_token(),
                ready,
            )));
        }
        // Report status after every upstream has had its first attempt.
        for started in readiness {
            let _ = started.await;
        }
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
            tokens: Arc::new(RwLock::new(tokens)),
            pool,
        };
        let router = Router::new()
            .route("/health", get(health))
            .route("/mcp/{client}", axum::routing::any(mcp))
            .layer(middleware::from_fn(local_requests_only))
            .with_state(state.clone());
        let shutdown = cancellation.clone();
        let task = tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, router)
                .with_graceful_shutdown(async move { shutdown.cancelled_owned().await })
                .await
            {
                tracing::error!("Gateway server failed: {error}");
            }
        });
        tracing::info!(%address, "Gateway started");
        Ok(Self {
            cancellation,
            task,
            supervisors,
            state,
            address,
            log_receiver,
        })
    }

    /// Stops accepting a client's token. Returns false if it was not served.
    pub fn revoke(&self, client_id: &str) -> bool {
        let revoked = self
            .state
            .tokens
            .write()
            .expect("gateway tokens lock")
            .remove(client_id)
            .is_some();
        if revoked {
            self.state
                .pool
                .log(format!("Revoked gateway client {client_id}"));
        }
        revoked
    }

    pub async fn running_upstreams(&self) -> BTreeMap<String, bool> {
        self.state.pool.status()
    }

    pub fn logs(&mut self) -> &mut broadcast::Receiver<String> {
        &mut self.log_receiver
    }

    pub async fn stop(self) -> Result<()> {
        self.cancellation.cancel();
        for supervisor in self.supervisors {
            let _ = supervisor.await;
        }
        self.state.pool.stop().await;
        self.task.await?;
        tracing::info!(address = %self.address, "Gateway stopped");
        Ok(())
    }
}

/// Unauthenticated, so it reveals nothing about the configured upstreams.
async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({"ok": true}))
}

/// Rejects requests that did not come from a local client: the `Host` must be
/// a loopback name and any `Origin` must be a loopback origin. This stops DNS
/// rebinding, where a web page on another site resolves its own host name to
/// 127.0.0.1 to reach local servers from the browser.
async fn local_requests_only(request: Request<Body>, next: Next) -> Response<Body> {
    if is_local_request(request.headers()) {
        next.run(request).await
    } else {
        Response::builder()
            .status(StatusCode::FORBIDDEN)
            .body(Body::from(
                "Only local clients may use the MCP Switch gateway",
            ))
            .expect("static response")
    }
}

fn is_local_request(headers: &HeaderMap) -> bool {
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .and_then(|host| url::Url::parse(&format!("http://{host}")).ok());
    if !host.as_ref().is_some_and(is_loopback_url) {
        return false;
    }
    match headers.get(header::ORIGIN) {
        None => true,
        Some(origin) => origin
            .to_str()
            .ok()
            .and_then(|origin| url::Url::parse(origin).ok())
            .is_some_and(|origin| is_loopback_url(&origin)),
    }
}

fn is_loopback_url(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

async fn mcp(
    State(state): State<GatewayState>,
    Path(client): Path<String>,
    request: Request<Body>,
) -> Result<Response<Body>, StatusCode> {
    let expected = state
        .tokens
        .read()
        .expect("gateway tokens lock")
        .get(&client)
        .cloned()
        .ok_or(StatusCode::NOT_FOUND)?;
    let provided = request
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    if !provided.is_some_and(|provided| tokens_match(provided, &expected)) {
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

/// Constant-time token comparison. Hashing first gives both sides a fixed
/// length, so neither the content nor the length of the token leaks through
/// response timing.
fn tokens_match(provided: &str, expected: &str) -> bool {
    use sha2::{Digest, Sha256};
    let provided = Sha256::digest(provided.as_bytes());
    let expected = Sha256::digest(expected.as_bytes());
    provided
        .iter()
        .zip(expected.iter())
        .fold(0u8, |difference, (a, b)| difference | (a ^ b))
        == 0
}

/// The prefix of a server's tools in the gateway. It never contains `__` and
/// never starts or ends with `_`, so `<prefix>__<tool>` splits unambiguously at
/// the first `__`.
pub fn namespace_part(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        let character = if character.is_ascii_alphanumeric() || character == '-' {
            character
        } else {
            '_'
        };
        if !(character == '_' && (output.is_empty() || output.ends_with('_'))) {
            output.push(character);
        }
    }
    let trimmed = output.trim_end_matches('_');
    if trimmed.is_empty() {
        "server".into()
    } else {
        trimmed.into()
    }
}

pub fn namespaced(server: &str, tool: &str) -> String {
    format!("{}__{}", namespace_part(server), tool)
}

fn split_namespaced(name: &str) -> Option<(&str, &str)> {
    name.split_once("__")
        .filter(|(server, tool)| !server.is_empty() && !tool.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_comparison() {
        assert!(tokens_match("abc", "abc"));
        assert!(!tokens_match("abc", "abd"));
        assert!(!tokens_match("ab", "abc"));
        assert!(!tokens_match("", "abc"));
    }

    #[test]
    fn namespacing_round_trips() {
        let name = namespaced("remote fixture", "add");
        assert_eq!(name, "remote_fixture__add");
        assert_eq!(split_namespaced(&name), Some(("remote_fixture", "add")));
        assert_eq!(split_namespaced("__add"), None);
    }

    #[test]
    fn namespaces_never_make_the_split_ambiguous() {
        for (server, expected) in [
            ("a__b", "a_b"),
            ("trailing_", "trailing"),
            ("_lead  space", "lead_space"),
            ("my-server", "my-server"),
            ("!!!", "server"),
        ] {
            let prefix = namespace_part(server);
            assert_eq!(prefix, expected);
            let name = namespaced(server, "do__thing");
            assert_eq!(
                split_namespaced(&name),
                Some((prefix.as_str(), "do__thing"))
            );
        }
    }

    #[test]
    fn only_local_requests_are_accepted() {
        let headers = |pairs: &[(&'static str, &str)]| {
            let mut map = HeaderMap::new();
            for (name, value) in pairs {
                map.insert(*name, value.parse().unwrap());
            }
            map
        };
        assert!(is_local_request(&headers(&[("host", "127.0.0.1:8765")])));
        assert!(is_local_request(&headers(&[("host", "localhost:8765")])));
        assert!(is_local_request(&headers(&[("host", "[::1]:8765")])));
        assert!(is_local_request(&headers(&[
            ("host", "127.0.0.1:8765"),
            ("origin", "http://localhost:3000")
        ])));
        assert!(!is_local_request(&headers(&[])));
        assert!(!is_local_request(&headers(&[(
            "host",
            "attacker.example:8765"
        )])));
        assert!(!is_local_request(&headers(&[
            ("host", "127.0.0.1:8765"),
            ("origin", "https://attacker.example")
        ])));
        assert!(!is_local_request(&headers(&[
            ("host", "127.0.0.1:8765"),
            ("origin", "null")
        ])));
    }
}
