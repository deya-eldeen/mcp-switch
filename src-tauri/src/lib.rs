use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    sync::Arc,
    time::Duration,
};

use mcp_switch_core::{
    KeyringSecrets, SecretStore, Store,
    config::ConfigManager,
    gateway::RunningGateway,
    model::*,
    ollama::{OllamaClient, ProposedCall},
    paths::PathContext,
    registry::{OFFICIAL_REGISTRY, RegistryClient, RegistryEntry},
    tester::{self, McpClient},
};
use rand::{Rng, distr::Alphanumeric};
use tauri::State;
use tokio::sync::Mutex;

struct AppState {
    store: Store,
    paths: PathContext,
    secrets: Arc<KeyringSecrets>,
    gateway: Mutex<Option<RunningGateway>>,
    gateway_logs: Arc<Mutex<Vec<String>>>,
}

type CommandResult<T> = Result<T, String>;

fn error<T>(result: anyhow::Result<T>) -> CommandResult<T> {
    result.map_err(|error| format!("{error:#}"))
}

#[tauri::command]
fn list_servers(state: State<'_, AppState>, query: Option<String>) -> CommandResult<Vec<Server>> {
    error(state.store.list_servers(query.as_deref()))
}

#[tauri::command]
fn save_server(state: State<'_, AppState>, mut server: Server) -> CommandResult<Server> {
    error(
        state
            .store
            .save_server(&mut server, state.secrets.as_ref())
            .map(|_| server),
    )
}

#[tauri::command]
fn delete_server(state: State<'_, AppState>, id: String) -> CommandResult<bool> {
    error(state.store.delete_server(&id))
}

#[tauri::command]
fn set_server_enabled(state: State<'_, AppState>, id: String, enabled: bool) -> CommandResult<()> {
    error(state.store.set_enabled(&id, enabled))
}

#[tauri::command]
fn list_clients(
    state: State<'_, AppState>,
    workspace: Option<String>,
) -> CommandResult<Vec<ClientInfo>> {
    let custom = state.store.custom_adapters().map_err(|e| e.to_string())?;
    let mut clients = error(
        state
            .paths
            .clients(workspace.as_deref().map(std::path::Path::new)),
    )?;
    for adapter in custom {
        clients.push(ClientInfo {
            detected: adapter.path.exists(),
            id: adapter.id,
            name: adapter.name,
            path: adapter.path,
            format: adapter.format,
            supports_workspace: false,
            supports_comments: adapter.format == ConfigFormat::Jsonc,
            scope: Scope::User,
            profile_id: None,
        });
    }
    Ok(clients)
}

fn manager(state: &AppState) -> ConfigManager {
    ConfigManager::new(state.store.clone(), state.paths.clone())
}

#[tauri::command]
fn preview_changes(
    state: State<'_, AppState>,
    server_id: String,
    targets: Vec<ClientTarget>,
) -> CommandResult<Vec<ConfigPreview>> {
    let result = (|| {
        let server = state
            .store
            .get_server(&server_id)?
            .ok_or_else(|| anyhow::anyhow!("Server not found"))?;
        targets
            .iter()
            .map(|target| manager(&state).preview(&server, target.clone()))
            .collect::<anyhow::Result<Vec<_>>>()
    })();
    error(result)
}

#[tauri::command]
fn apply_changes(
    state: State<'_, AppState>,
    server_id: String,
    previews: Vec<ConfigPreview>,
) -> CommandResult<Vec<ApplyResult>> {
    let result = (|| {
        let server = state
            .store
            .get_server(&server_id)?
            .ok_or_else(|| anyhow::anyhow!("Server not found"))?;
        Ok(manager(&state).apply_many(&server, &previews))
    })();
    error(result)
}

#[tauri::command]
fn list_backups(state: State<'_, AppState>) -> CommandResult<Vec<Backup>> {
    error(state.store.list_backups())
}

#[tauri::command]
fn rollback(state: State<'_, AppState>, backup_id: String) -> CommandResult<String> {
    error(
        state
            .store
            .rollback(&backup_id)
            .map(|path| path.to_string_lossy().into_owned()),
    )
}

#[tauri::command]
async fn test_connection(
    state: State<'_, AppState>,
    server_id: String,
    timeout_seconds: Option<u64>,
) -> CommandResult<ConnectionReport> {
    let result = async {
        let server = state
            .store
            .get_server(&server_id)?
            .ok_or_else(|| anyhow::anyhow!("Server not found"))?;
        let server = state
            .store
            .resolve_server(&server, state.secrets.as_ref())?;
        let report =
            tester::test_connection(&server, Duration::from_secs(timeout_seconds.unwrap_or(15)))
                .await;
        if report.success {
            state.store.mark_test_passed(&server.id)?;
        }
        Ok(report)
    }
    .await;
    error(result)
}

#[tauri::command]
async fn call_tool(
    state: State<'_, AppState>,
    server_id: String,
    tool_name: String,
    arguments: serde_json::Value,
) -> CommandResult<ToolResult> {
    let result = async {
        let server = state
            .store
            .get_server(&server_id)?
            .ok_or_else(|| anyhow::anyhow!("Server not found"))?;
        let server = state
            .store
            .resolve_server(&server, state.secrets.as_ref())?;
        let client = McpClient::connect(&server, Duration::from_secs(15)).await?;
        let arguments = tester::object_arguments(arguments)?;
        let result = client
            .call_tool(&tool_name, arguments, Duration::from_secs(60))
            .await;
        let _ = client.close().await;
        result
    }
    .await;
    error(result)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatrixStatus {
    pub cells: BTreeMap<String, BTreeMap<String, bool>>,
    pub drift: BTreeMap<String, BTreeMap<String, bool>>,
}

#[tauri::command]
fn get_matrix(state: State<'_, AppState>) -> CommandResult<MatrixStatus> {
    let result = (|| {
        let servers = state.store.list_servers(None)?;
        let custom = state.store.custom_adapters()?;
        let clients = state.paths.clients(None)?;
        let cfg_manager = manager(&state);
        let mut cells: BTreeMap<String, BTreeMap<String, bool>> = BTreeMap::new();
        let mut drift: BTreeMap<String, BTreeMap<String, bool>> = BTreeMap::new();
        for server in &servers {
            let mut server_cells = BTreeMap::new();
            let mut server_drift = BTreeMap::new();
            for client in &clients {
                let status = cfg_manager.drift(server, &client.id).unwrap_or(DriftStatus {
                    client_id: client.id.clone(),
                    configured: false,
                    drifted: false,
                    path: client.path.clone(),
                    external_entry: None,
                });
                server_cells.insert(client.id.clone(), status.configured);
                server_drift.insert(client.id.clone(), status.drifted);
            }
            for adapter in &custom {
                let status = cfg_manager.drift(server, &adapter.id).unwrap_or(DriftStatus {
                    client_id: adapter.id.clone(),
                    configured: false,
                    drifted: false,
                    path: adapter.path.clone(),
                    external_entry: None,
                });
                server_cells.insert(adapter.id.clone(), status.configured);
                server_drift.insert(adapter.id.clone(), status.drifted);
            }
            cells.insert(server.id.clone(), server_cells);
            drift.insert(server.id.clone(), server_drift);
        }
        Ok(MatrixStatus { cells, drift })
    })();
    error(result)
}

#[tauri::command]
fn toggle_client_server(
    state: State<'_, AppState>,
    server_id: String,
    client_id: String,
    enabled: bool,
) -> CommandResult<ApplyResult> {
    let result = (|| {
        let mut server = state
            .store
            .get_server(&server_id)?
            .ok_or_else(|| anyhow::anyhow!("Server not found"))?;
        server.enabled = enabled;
        let target = ClientTarget {
            client_id: client_id.clone(),
            scope: Scope::User,
            workspace: None,
            profile_id: None,
        };
        let cfg_manager = manager(&state);
        let preview = cfg_manager.preview(&server, target)?;
        cfg_manager.apply(&server, &preview)
    })();
    error(result)
}

#[tauri::command]
fn drift_status(
    state: State<'_, AppState>,
    server_id: String,
    client_id: String,
) -> CommandResult<DriftStatus> {
    let result = (|| {
        let server = state
            .store
            .get_server(&server_id)?
            .ok_or_else(|| anyhow::anyhow!("Server not found"))?;
        manager(&state).drift(&server, &client_id)
    })();
    error(result)
}

#[tauri::command]
fn import_external(
    state: State<'_, AppState>,
    server_id: String,
    target: ClientTarget,
) -> CommandResult<Server> {
    let result = (|| {
        let server = state
            .store
            .get_server(&server_id)?
            .ok_or_else(|| anyhow::anyhow!("Server not found"))?;
        let mut imported = manager(&state)
            .import_external(&server, &target)?
            .ok_or_else(|| anyhow::anyhow!("No external entry was found"))?;
        state
            .store
            .save_server(&mut imported, state.secrets.as_ref())?;
        Ok(imported)
    })();
    error(result)
}

#[tauri::command]
fn save_custom_adapter(state: State<'_, AppState>, adapter: CustomAdapter) -> CommandResult<()> {
    error(state.store.save_custom_adapter(&adapter))
}

#[tauri::command]
async fn registry_search(
    base_url: Option<String>,
    query: String,
) -> CommandResult<Vec<RegistryEntry>> {
    error(
        RegistryClient::default()
            .search(base_url.as_deref().unwrap_or(OFFICIAL_REGISTRY), &query, 30)
            .await,
    )
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewGatewayClient {
    name: String,
    allowed_tools: BTreeSet<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CreatedGatewayClient {
    client: GatewayClient,
    token: String,
}

#[tauri::command]
fn create_gateway_client(
    state: State<'_, AppState>,
    input: NewGatewayClient,
) -> CommandResult<CreatedGatewayClient> {
    let result = (|| {
        let id = uuid::Uuid::new_v4().to_string();
        let token: String = rand::rng()
            .sample_iter(&Alphanumeric)
            .take(40)
            .map(char::from)
            .collect();
        let reference = format!("secret://gateway/{id}/token");
        state.secrets.put(&reference, &token)?;
        let client = GatewayClient {
            id,
            name: input.name,
            token_reference: reference,
            allowed_tools: input.allowed_tools,
        };
        state.store.save_gateway_client(&client)?;
        Ok(CreatedGatewayClient { client, token })
    })();
    error(result)
}

#[tauri::command]
fn list_gateway_clients(state: State<'_, AppState>) -> CommandResult<Vec<GatewayClient>> {
    error(state.store.gateway_clients())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct GatewayStatus {
    running: bool,
    address: Option<SocketAddr>,
    upstreams: BTreeMap<String, bool>,
    logs: Vec<String>,
}

#[tauri::command]
async fn start_gateway(
    state: State<'_, AppState>,
    port: u16,
    server_ids: Vec<String>,
    client_ids: Vec<String>,
) -> CommandResult<GatewayStatus> {
    stop_gateway_inner(&state).await?;
    let result = async {
        let mut servers = vec![];
        for id in server_ids {
            let server = state
                .store
                .get_server(&id)?
                .ok_or_else(|| anyhow::anyhow!("Server not found"))?;
            servers.push(
                state
                    .store
                    .resolve_server(&server, state.secrets.as_ref())?,
            );
        }
        let all_clients = state.store.gateway_clients()?;
        let mut clients = vec![];
        for client in all_clients
            .into_iter()
            .filter(|client| client_ids.contains(&client.id))
        {
            let token = state
                .secrets
                .get(&client.token_reference)?
                .ok_or_else(|| anyhow::anyhow!("Gateway token is unavailable"))?;
            clients.push((client.id, token, client.allowed_tools));
        }
        if clients.is_empty() {
            anyhow::bail!("Create and select at least one gateway client");
        }
        let gateway =
            RunningGateway::start(SocketAddr::from(([127, 0, 0, 1], port)), servers, clients)
                .await?;
        let status = GatewayStatus {
            running: true,
            address: Some(gateway.address),
            upstreams: gateway.running_upstreams().await,
            logs: vec![],
        };
        *state.gateway.lock().await = Some(gateway);
        Ok(status)
    }
    .await;
    error(result)
}

async fn stop_gateway_inner(state: &AppState) -> CommandResult<()> {
    if let Some(gateway) = state.gateway.lock().await.take() {
        gateway.stop().await.map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn stop_gateway(state: State<'_, AppState>) -> CommandResult<()> {
    stop_gateway_inner(&state).await
}

#[tauri::command]
async fn gateway_status(state: State<'_, AppState>) -> CommandResult<GatewayStatus> {
    let mut guard = state.gateway.lock().await;
    let mut logs = state.gateway_logs.lock().await;
    if let Some(gateway) = guard.as_mut() {
        while let Ok(line) = gateway.logs().try_recv() {
            if logs.len() >= 500 {
                logs.remove(0);
            }
            logs.push(line);
        }
        Ok(GatewayStatus {
            running: true,
            address: Some(gateway.address),
            upstreams: gateway.running_upstreams().await,
            logs: logs.clone(),
        })
    } else {
        Ok(GatewayStatus {
            running: false,
            address: None,
            upstreams: BTreeMap::new(),
            logs: logs.clone(),
        })
    }
}

#[tauri::command]
async fn ollama_models(endpoint: String) -> CommandResult<Vec<String>> {
    let result = async { OllamaClient::new(&endpoint)?.models().await }.await;
    error(result)
}

#[tauri::command]
async fn ollama_propose(
    endpoint: String,
    model: String,
    prompt: String,
    server_id: String,
    tool_names: Vec<String>,
    state: State<'_, AppState>,
) -> CommandResult<ProposedCall> {
    let result = async {
        let server = state
            .store
            .get_server(&server_id)?
            .ok_or_else(|| anyhow::anyhow!("Server not found"))?;
        let server = state
            .store
            .resolve_server(&server, state.secrets.as_ref())?;
        let client = McpClient::connect(&server, Duration::from_secs(15)).await?;
        let tools = client.list_tools(Duration::from_secs(15)).await?;
        let _ = client.close().await;
        let selected: Vec<_> = tools
            .into_iter()
            .filter(|tool| tool_names.contains(&tool.name.to_string()))
            .collect();
        OllamaClient::new(&endpoint)?
            .propose(&model, &prompt, &selected)
            .await
    }
    .await;
    error(result)
}

#[tauri::command]
async fn ollama_follow_up(
    endpoint: String,
    proposal: ProposedCall,
    prompt: String,
    result: serde_json::Value,
) -> CommandResult<String> {
    let output = async {
        OllamaClient::new(&endpoint)?
            .follow_up(&proposal, &prompt, &result)
            .await
    }
    .await;
    error(output)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let directories = directories::ProjectDirs::from("dev", "MCP Switch", "MCP Switch")
        .expect("application data directory");
    std::fs::create_dir_all(directories.data_local_dir())
        .expect("create application data directory");
    let store = Store::open(directories.data_local_dir().join("switch.db")).expect("open database");
    let paths = PathContext::from_env().expect("home directory");
    tauri::Builder::default()
        .manage(AppState {
            store,
            paths,
            secrets: Arc::new(KeyringSecrets::default()),
            gateway: Mutex::new(None),
            gateway_logs: Arc::new(Mutex::new(vec![])),
        })
        .invoke_handler(tauri::generate_handler![
            list_servers,
            save_server,
            delete_server,
            set_server_enabled,
            list_clients,
            preview_changes,
            apply_changes,
            list_backups,
            rollback,
            test_connection,
            call_tool,
            get_matrix,
            toggle_client_server,
            drift_status,
            import_external,
            save_custom_adapter,
            registry_search,
            create_gateway_client,
            list_gateway_clients,
            start_gateway,
            stop_gateway,
            gateway_status,
            ollama_models,
            ollama_propose,
            ollama_follow_up,
        ])
        .run(tauri::generate_context!())
        .expect("error while running MCP Switch");
}
