pub(crate) mod json_patch;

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
    secrets::SecretStore,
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

    /// Writes the change described by `preview`. The preview may come from an
    /// untrusted caller (the webview), so only its target and fingerprint are
    /// used: the path and content are re-derived here, and the write is refused
    /// unless they match what was previewed.
    pub fn apply(&self, server: &Server, preview: &ConfigPreview) -> Result<ApplyResult> {
        let rendered = self.preview(server, preview.target.clone())?;
        if rendered.path != preview.path {
            bail!(
                "The preview targets {} but this client's configuration is {}; no file was written.",
                preview.path.display(),
                rendered.path.display()
            );
        }
        if rendered.fingerprint != preview.fingerprint {
            bail!(
                "Configuration changed after preview. Review the drift and generate a new preview; no file was written."
            );
        }
        if rendered.after != preview.after {
            bail!(
                "The previewed change no longer matches this server's configuration. Generate a new preview; no file was written."
            );
        }
        let preview = &rendered;
        let written = self.write_with_backup(preview)?;
        if !written.success {
            return Ok(written);
        }
        // Record the entry as it reads back from the written file, so drift
        // compares like with like (Codex's TOML uses its own key names).
        // `null` means the server was turned off and should be absent.
        let entry = self
            .entry_in(
                &preview.after,
                server,
                &preview.target.client_id,
                &self.store.custom_adapters()?,
            )?
            .unwrap_or(serde_json::Value::Null);
        self.store.record_applied(
            &server.id,
            &preview.target.client_id,
            preview.target.scope,
            &preview.path,
            &fingerprint(preview.after.as_bytes()),
            &entry,
        )?;
        tracing::info!(server = %server.name, client = %preview.target.client_id, path = %preview.path.display(), backup = ?written.backup_id, "Applied configuration");
        Ok(written)
    }

    /// Backs up the file and atomically writes `preview.after`, refusing if
    /// the file no longer matches the previewed fingerprint. A failed write is
    /// reported in the result (with the backup id), not as an error.
    pub(crate) fn write_with_backup(&self, preview: &ConfigPreview) -> Result<ApplyResult> {
        let current = read_optional(&preview.path)?;
        if fingerprint(current.as_deref().unwrap_or(b"")) != preview.fingerprint {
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
        let error = atomic_write(&preview.path, preview.after.as_bytes()).err();
        if let Some(error) = &error {
            tracing::warn!(client = %preview.target.client_id, path = %preview.path.display(), "Config write failed: {error:#}");
        }
        Ok(ApplyResult {
            client_id: preview.target.client_id.clone(),
            path: preview.path.clone(),
            success: error.is_none(),
            backup_id: Some(backup.id),
            error: error.map(|error| error.to_string()),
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

    /// Whether this server's entry in the client's file still matches what
    /// MCP Switch last wrote there. Other changes to the file (other servers,
    /// comments, settings the client rewrites) are not drift.
    pub fn drift(&self, server: &Server, client_id: &str) -> Result<DriftStatus> {
        let custom = self.store.custom_adapters()?;
        let Some((path, applied_fingerprint, recorded)) =
            self.store.applied(&server.id, client_id)?
        else {
            let target = ClientTarget {
                client_id: client_id.into(),
                scope: Scope::User,
                workspace: None,
                profile_id: None,
            };
            let path = self.paths.path_for(&target, &custom)?;
            let entry = self
                .read_external(server, &target)
                .ok()
                .flatten()
                .map(|(_, entry)| entry);
            return Ok(DriftStatus::unmanaged(client_id, path, entry));
        };
        let bytes = read_optional(&path)?.unwrap_or_default();
        let current = std::str::from_utf8(&bytes)
            .map_err(anyhow::Error::from)
            .and_then(|text| self.entry_in(text, server, client_id, &custom));
        let managed = (!recorded.is_null()).then_some(recorded);
        let file_unchanged = fingerprint(&bytes) == applied_fingerprint;
        let (external, unreadable) = match current {
            Ok(entry) => (entry, None),
            Err(error) => (None, Some(error)),
        };
        let drifted = !file_unchanged && (unreadable.is_some() || external != managed);
        let diff = if drifted && unreadable.is_none() {
            entry_diff(managed.as_ref(), external.as_ref(), &path)
        } else {
            String::new()
        };
        Ok(DriftStatus {
            client_id: client_id.into(),
            path,
            drifted,
            configured: external.is_some(),
            external_entry: external,
            managed_entry: managed,
            diff,
            read_error: unreadable
                .filter(|_| drifted)
                .map(|error| format!("{error:#}")),
        })
    }

    /// The library server rebuilt from this server's entry in the client's
    /// file, keeping its id, history and stored secrets. Nothing is saved.
    pub fn import_external(
        &self,
        server: &Server,
        target: &ClientTarget,
    ) -> Result<Option<Server>> {
        let Some((_, entry)) = self.read_external(server, target)? else {
            return Ok(None);
        };
        imported_server(server, &entry).map(Some)
    }

    /// Accepts the client's file as it is now and makes it the new baseline,
    /// so the drift is resolved. If the file has an entry for the server, the
    /// library server is replaced with it and returned; if the entry was
    /// removed, the server stays in the library and `None` is returned.
    pub fn adopt_external(
        &self,
        server: &Server,
        target: &ClientTarget,
        secrets: &dyn SecretStore,
    ) -> Result<Option<Server>> {
        let custom = self.store.custom_adapters()?;
        let path = self.paths.path_for(target, &custom)?;
        let bytes = read_optional(&path)?.unwrap_or_default();
        let text = std::str::from_utf8(&bytes).context("Configuration is not UTF-8")?;
        let entry = self.entry_in(text, server, &target.client_id, &custom)?;
        let imported = entry
            .as_ref()
            .map(|entry| {
                let mut imported = imported_server(server, entry)?;
                self.store.save_server(&mut imported, secrets)?;
                Ok::<_, anyhow::Error>(imported)
            })
            .transpose()?;
        self.store.record_applied(
            &server.id,
            &target.client_id,
            target.scope,
            &path,
            &fingerprint(&bytes),
            &entry.unwrap_or(serde_json::Value::Null),
        )?;
        tracing::info!(server = %server.name, client = %target.client_id, path = %path.display(), "Accepted external configuration");
        Ok(imported)
    }

    pub fn read_external(
        &self,
        server: &Server,
        target: &ClientTarget,
    ) -> Result<Option<(PathBuf, serde_json::Value)>> {
        let custom = self.store.custom_adapters()?;
        let path = self.paths.path_for(target, &custom)?;
        let Some(bytes) = read_optional(&path)? else {
            return Ok(None);
        };
        let text = String::from_utf8(bytes)?;
        let entry = self.entry_in(&text, server, &target.client_id, &custom)?;
        Ok(entry.map(|entry| (path, entry)))
    }

    /// This server's entry in the text of a client's configuration file.
    fn entry_in(
        &self,
        text: &str,
        server: &Server,
        client_id: &str,
        custom: &[CustomAdapter],
    ) -> Result<Option<serde_json::Value>> {
        Ok(match self.paths.format_for(client_id, custom)? {
            ConfigFormat::Toml => text
                .parse::<toml_edit::DocumentMut>()?
                .get("mcp_servers")
                .and_then(|servers| servers.get(&server.name))
                .and_then(toml_value),
            _ => json_patch::read_server(text, root_key(client_id, custom), &server.name)?,
        })
    }

    fn render(
        &self,
        server: &Server,
        target: &ClientTarget,
        before: &str,
        custom: &[CustomAdapter],
    ) -> Result<String> {
        let format = self.paths.format_for(&target.client_id, custom)?;
        let mut value = server
            .enabled
            .then(|| managed_entry(server, &target.client_id, custom))
            .transpose()?;
        // Rovo enables server instructions by default. Keep an existing opt-out on updates.
        if target.client_id == "rovo-cli"
            && let Some(entry) = value.as_mut()
            && let Some(existing) = self.entry_in(before, server, &target.client_id, custom)?
            && let Some(setting) = existing["enable_instructions"].as_bool()
        {
            entry["enable_instructions"] = setting.into();
        }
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
    let transport_key = match client_id {
        "claude-code" | "copilot" | "vscode" => Some("type"),
        "rovo-cli" => Some("transport"),
        _ => None,
    };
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
            if let Some(key) = transport_key {
                entry[key] = "stdio".into();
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
            if let Some(key) = transport_key {
                entry[key] = "http".into();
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

/// `server` rebuilt from a client entry: id, name, history and enabled state
/// stay; secret-looking values are marked for the credential store; and a
/// `${KEY}` placeholder (what MCP Switch writes for a stored secret) keeps
/// pointing at that stored secret instead of replacing it.
fn imported_server(server: &Server, entry: &serde_json::Value) -> Result<Server> {
    let mut imported = crate::import::server_from_entry(&server.name, entry, &mut vec![])?;
    imported.id = server.id.clone();
    imported.created_at = server.created_at;
    imported.last_test_passed_at = server.last_test_passed_at;
    imported.enabled = server.enabled;
    if imported.description.is_empty() {
        imported.description = server.description.clone();
    }
    imported.secret_fields = crate::import::detect_secrets(&imported.transport);
    let owned = server.owned_secret_references();
    let (kind, values) = match &mut imported.transport {
        Transport::Stdio { env, .. } => ("env", env),
        Transport::StreamableHttp { headers, .. } => ("header", headers),
    };
    for (key, value) in values.iter_mut() {
        let field = format!("{kind}:{key}");
        let Some(reference) = server.secret_reference(&field) else {
            continue;
        };
        if *value == format!("${{{key}}}") && owned.contains(&reference) {
            *value = reference;
            imported.secret_fields.insert(field);
        }
    }
    Ok(imported)
}

/// Line diff between two versions of a server entry, as pretty JSON.
fn entry_diff(
    managed: Option<&serde_json::Value>,
    external: Option<&serde_json::Value>,
    path: &Path,
) -> String {
    let pretty = |entry: Option<&serde_json::Value>| {
        entry
            .and_then(|entry| serde_json::to_string_pretty(entry).ok())
            .map(|text| text + "\n")
            .unwrap_or_default()
    };
    let (before, after) = (pretty(managed), pretty(external));
    let mut output = format!("--- written by MCP Switch\n+++ now in {}\n", path.display());
    for hunk in TextDiff::from_lines(&before, &after)
        .unified_diff()
        .context_radius(50)
        .iter_hunks()
    {
        output.push_str(&hunk.to_string());
    }
    output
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

pub(crate) fn toml_value(item: &toml_edit::Item) -> Option<serde_json::Value> {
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

pub(crate) fn unified_diff(before: &str, after: &str, path: &Path) -> String {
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
