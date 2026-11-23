mod json_patch;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use similar::{ChangeTag, TextDiff};
use uuid::Uuid;

use crate::{
    model::{
        ApplyResult, ClientTarget, ConfigFormat, ConfigPreview, CustomAdapter, DriftStatus, Scope,
        Server, Transport,
    },
    paths::PathContext,
    store::{Store, fingerprint},
};

#[derive(Clone)]
pub struct ConfigManager {
    pub store: Store,
    pub paths: PathContext,
}

impl ConfigManager {
    pub fn new(store: Store, paths: PathContext) -> Self {
        Self { store, paths }
    }

    pub fn preview(&self, server: &Server, target: ClientTarget) -> Result<ConfigPreview> {
        let custom = self.store.custom_adapters()?;
        let path = self.paths.path_for(&target, &custom)?;
        let original = read_optional(&path)?;
        let before = String::from_utf8(original.clone().unwrap_or_default())
            .context("Configuration is not UTF-8")?;
        let after = self.render(server, &target, &before, &custom)?;
        let diff = unified_diff(&before, &after, &path);
        Ok(ConfigPreview {
            id: Uuid::new_v4().to_string(),
            target,
            path,
            before: before.clone(),
            after,
            diff,
            fingerprint: fingerprint(original.as_deref().unwrap_or(b"")),
            existed: original.is_some(),
        })
    }

    pub fn apply(&self, server: &Server, preview: &ConfigPreview) -> Result<ApplyResult> {
        let current = read_optional(&preview.path)?;
        let actual = fingerprint(current.as_deref().unwrap_or(b""));
        if actual != preview.fingerprint {
            bail!(
                "Configuration changed after preview. Review the drift and generate a new preview; no file was written."
            );
        }
        let backup = self.store.create_backup(
            &preview.target.client_id,
            &preview.path,
            current.as_deref(),
        )?;
        let current_again = read_optional(&preview.path)?;
        if fingerprint(current_again.as_deref().unwrap_or(b"")) != preview.fingerprint {
            bail!("Configuration changed while preparing the backup. No file was written.");
        }
        if let Err(error) = atomic_write(&preview.path, preview.after.as_bytes()) {
            return Ok(ApplyResult {
                client_id: preview.target.client_id.clone(),
                path: preview.path.clone(),
                success: false,
                backup_id: Some(backup.id),
                error: Some(error.to_string()),
            });
        }
        let entry = managed_entry(
            server,
            &preview.target.client_id,
            &self.store.custom_adapters()?,
        )?;
        self.store.record_applied(
            &server.id,
            &preview.target.client_id,
            preview.target.scope,
            &preview.path,
            &fingerprint(preview.after.as_bytes()),
            &entry,
        )?;
        Ok(ApplyResult {
            client_id: preview.target.client_id.clone(),
            path: preview.path.clone(),
            success: true,
            backup_id: Some(backup.id),
            error: None,
        })
    }

    pub fn apply_many(&self, server: &Server, previews: &[ConfigPreview]) -> Vec<ApplyResult> {
        previews
            .iter()
            .map(|preview| {
                self.apply(server, preview)
                    .unwrap_or_else(|error| ApplyResult {
                        client_id: preview.target.client_id.clone(),
                        path: preview.path.clone(),
                        success: false,
                        backup_id: None,
                        error: Some(error.to_string()),
                    })
            })
            .collect()
    }

    pub fn drift(&self, server: &Server, client_id: &str) -> Result<DriftStatus> {
        let Some((path, expected, _)) = self.store.applied(&server.id, client_id)? else {
            let target = ClientTarget {
                client_id: client_id.into(),
                scope: Scope::User,
                workspace: None,
                profile_id: None,
            };
            let path = self
                .paths
                .path_for(&target, &self.store.custom_adapters()?)?;
            let entry = self
                .read_external(server, &target)
                .ok()
                .flatten()
                .map(|(_, entry)| entry);
            return Ok(DriftStatus {
                client_id: client_id.into(),
                configured: entry.is_some(),
                path,
                drifted: false,
                external_entry: entry,
            });
        };
        let bytes = read_optional(&path)?;
        let target = ClientTarget {
            client_id: client_id.into(),
            scope: Scope::User,
            workspace: None,
            profile_id: None,
        };
        let entry = self
            .read_external(server, &target)
            .ok()
            .flatten()
            .map(|(_, entry)| entry);
        Ok(DriftStatus {
            client_id: client_id.into(),
            drifted: fingerprint(bytes.as_deref().unwrap_or(b"")) != expected,
            configured: entry.is_some(),
            path,
            external_entry: entry,
        })
    }

    pub fn import_external(
        &self,
        server: &Server,
        target: &ClientTarget,
    ) -> Result<Option<Server>> {
        let Some((_, entry)) = self.read_external(server, target)? else {
            return Ok(None);
        };
        let mut imported = server_from_entry(
            &server.name,
            &entry,
            &target.client_id,
            &self.store.custom_adapters()?,
        )?;
        imported.id = server.id.clone();
        imported.created_at = server.created_at;
        imported.last_test_passed_at = server.last_test_passed_at;
        Ok(Some(imported))
    }

    pub fn read_external(
        &self,
        server: &Server,
        target: &ClientTarget,
    ) -> Result<Option<(PathBuf, serde_json::Value)>> {
        let custom = self.store.custom_adapters()?;
        let path = self.paths.path_for(target, &custom)?;
        let format = self.paths.format_for(&target.client_id, &custom)?;
        let Some(bytes) = read_optional(&path)? else {
            return Ok(None);
        };
        let text = String::from_utf8(bytes)?;
        let entry = match format {
            ConfigFormat::Toml => {
                let document = text.parse::<toml_edit::DocumentMut>()?;
                document
                    .get("mcp_servers")
                    .and_then(|v| v.get(&server.name))
                    .and_then(toml_value)
            }
            _ => {
                json_patch::read_server(&text, root_key(&target.client_id, &custom), &server.name)?
            }
        };
        Ok(entry.map(|entry| (path, entry)))
    }

    fn render(
        &self,
        server: &Server,
        target: &ClientTarget,
        before: &str,
        custom: &[CustomAdapter],
    ) -> Result<String> {
        let format = self.paths.format_for(&target.client_id, custom)?;
        let value = server
            .enabled
            .then(|| managed_entry(server, &target.client_id, custom))
            .transpose()?;
        match format {
            ConfigFormat::Toml => render_toml(server, before, value),
            ConfigFormat::Json | ConfigFormat::Jsonc => json_patch::patch_server(
                before,
                root_key(&target.client_id, custom),
                &server.name,
                value,
            ),
        }
    }
}

fn managed_entry(
    server: &Server,
    client_id: &str,
    custom: &[CustomAdapter],
) -> Result<serde_json::Value> {
    let explicit_type = matches!(client_id, "claude-code" | "copilot" | "vscode");
    let antigravity = client_id == "antigravity";
    let custom_adapter = custom.iter().find(|adapter| adapter.id == client_id);
    let entry = match &server.transport {
        Transport::Stdio {
            command,
            args,
            cwd,
            env,
        } => {
            let mut entry = serde_json::json!({
                "command": command,
                "args": args,
            });
            if explicit_type {
                entry["type"] = "stdio".into();
            }
            if let Some(cwd) = cwd {
                entry["cwd"] = serde_json::to_value(cwd)?;
            }
            if !env.is_empty() {
                entry["env"] = serde_json::to_value(external_values(env))?;
            }
            entry
        }
        Transport::StreamableHttp { url, headers } => {
            let url_key = if antigravity {
                "serverUrl"
            } else if let Some(adapter) = custom_adapter {
                &adapter.http_url_key
            } else {
                "url"
            };
            let mut entry = serde_json::json!({ url_key: url });
            if explicit_type {
                entry["type"] = "http".into();
            }
            if !headers.is_empty() {
                entry["headers"] = serde_json::to_value(external_values(headers))?;
            }
            entry
        }
    };
    Ok(entry)
}

fn external_values(values: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    values
        .iter()
        .map(|(key, value)| {
            let value = if value.starts_with("secret://") {
                format!("${{{key}}}")
            } else {
                value.clone()
            };
            (key.clone(), value)
        })
        .collect()
}

fn server_from_entry(
    name: &str,
    entry: &serde_json::Value,
    client_id: &str,
    custom: &[CustomAdapter],
) -> Result<Server> {
    let transport = if let Some(command) = entry.get("command").and_then(|v| v.as_str()) {
        Transport::Stdio {
            command: command.into(),
            args: entry
                .get("args")
                .and_then(|v| v.as_array())
                .map(|args| {
                    args.iter()
                        .filter_map(|v| v.as_str().map(Into::into))
                        .collect()
                })
                .unwrap_or_default(),
            cwd: entry.get("cwd").and_then(|v| v.as_str()).map(Into::into),
            env: string_map(entry.get("env")),
        }
    } else {
        let url_key = if client_id == "antigravity" {
            "serverUrl"
        } else {
            "url"
        };
        let url = entry
            .get(url_key)
            .or_else(|| entry.get("url"))
            .and_then(|v| v.as_str())
            .context("External entry has neither a command nor a URL")?;
        let headers = if client_id == "codex" {
            entry.get("http_headers")
        } else {
            entry.get("headers")
        };
        Transport::StreamableHttp {
            url: url.into(),
            headers: string_map(headers),
        }
    };
    let mut server = Server::new(name, transport);
    server.enabled = !entry
        .get("disabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
        && entry
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
    let _ = custom;
    Ok(server)
}

fn string_map(value: Option<&serde_json::Value>) -> BTreeMap<String, String> {
    value
        .and_then(|v| v.as_object())
        .map(|map| {
            map.iter()
                .filter_map(|(key, value)| value.as_str().map(|value| (key.clone(), value.into())))
                .collect()
        })
        .unwrap_or_default()
}

fn root_key<'a>(client_id: &str, custom: &'a [CustomAdapter]) -> &'a str {
    if client_id == "vscode" {
        return "servers";
    }
    if let Some(adapter) = custom.iter().find(|adapter| adapter.id == client_id) {
        return &adapter.root_key;
    }
    "mcpServers"
}

fn render_toml(server: &Server, before: &str, value: Option<serde_json::Value>) -> Result<String> {
    let mut document = if before.trim().is_empty() {
        toml_edit::DocumentMut::new()
    } else {
        before.parse::<toml_edit::DocumentMut>()?
    };
    if !document.contains_key("mcp_servers") {
        document["mcp_servers"] = toml_edit::table();
    }
    let Some(value) = value else {
        if let Some(servers) = document
            .get_mut("mcp_servers")
            .and_then(toml_edit::Item::as_table_like_mut)
        {
            servers.remove(&server.name);
        }
        return Ok(document.to_string());
    };
    let mut item = toml_edit::Item::Table(toml_edit::Table::new());
    if let Some(table) = item.as_table_mut() {
        table.set_implicit(true);
    }
    document["mcp_servers"][&server.name] = item;
    let target = document["mcp_servers"][&server.name]
        .as_table_like_mut()
        .context("Unable to create server table")?;
    match &server.transport {
        Transport::Stdio {
            command,
            args,
            cwd,
            env,
        } => {
            target.insert("command", toml_edit::value(command));
            target.insert(
                "args",
                toml_edit::value(toml_edit::Array::from_iter(args.iter())),
            );
            if let Some(cwd) = cwd {
                target.insert("cwd", toml_edit::value(cwd.to_string_lossy().as_ref()));
            }
            if !env.is_empty() {
                target.insert(
                    "env",
                    toml_edit::value(toml_edit::InlineTable::from_iter(
                        external_values(env)
                            .iter()
                            .map(|(k, v)| (k.as_str(), v.as_str())),
                    )),
                );
            }
        }
        Transport::StreamableHttp { url, headers } => {
            target.insert("url", toml_edit::value(url));
            if !headers.is_empty() {
                target.insert(
                    "http_headers",
                    toml_edit::value(toml_edit::InlineTable::from_iter(
                        external_values(headers)
                            .iter()
                            .map(|(k, v)| (k.as_str(), v.as_str())),
                    )),
                );
            }
        }
    }
    let _ = value;
    Ok(document.to_string())
}

fn toml_value(item: &toml_edit::Item) -> Option<serde_json::Value> {
    fn convert(value: &toml_edit::Value) -> serde_json::Value {
        match value {
            toml_edit::Value::String(value) => value.value().clone().into(),
            toml_edit::Value::Integer(value) => (*value.value()).into(),
            toml_edit::Value::Float(value) => (*value.value()).into(),
            toml_edit::Value::Boolean(value) => (*value.value()).into(),
            toml_edit::Value::Datetime(value) => value.value().to_string().into(),
            toml_edit::Value::Array(values) => values.iter().map(convert).collect(),
            toml_edit::Value::InlineTable(values) => values
                .iter()
                .map(|(key, value)| (key.to_owned(), convert(value)))
                .collect::<serde_json::Map<_, _>>()
                .into(),
        }
    }
    let value: toml_edit::Value = item.clone().into_value().ok()?;
    Some(convert(&value))
}

pub fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Unable to read {}", path.display())),
    }
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("Configuration path has no parent")?;
    std::fs::create_dir_all(parent)?;
    let permissions = std::fs::metadata(path)
        .ok()
        .map(|metadata| metadata.permissions());
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    use std::io::Write;
    temporary.write_all(bytes)?;
    temporary.as_file_mut().sync_all()?;
    if let Some(permissions) = permissions {
        temporary.as_file().set_permissions(permissions)?;
    }
    temporary
        .persist(path)
        .with_context(|| format!("Unable to atomically replace {}", path.display()))?;
    Ok(())
}

fn unified_diff(before: &str, after: &str, path: &Path) -> String {
    let diff = TextDiff::from_lines(before, after);
    let mut output = format!("--- a/{}\n+++ b/{}\n", path.display(), path.display());
    for hunk in diff.unified_diff().context_radius(3).iter_hunks() {
        output.push_str(&hunk.to_string());
    }
    if output.ends_with(&format!("+++ b/{}\n", path.display())) && before == after {
        output.push_str("No changes\n");
    }
    output
}

pub fn format_diff_tag(tag: ChangeTag) -> char {
    match tag {
        ChangeTag::Delete => '-',
        ChangeTag::Insert => '+',
        ChangeTag::Equal => ' ',
    }
}
