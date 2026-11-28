//! Import servers from configuration text whose format is detected
//! automatically: client config files (Claude, Cursor, Copilot, VS Code, Zed,
//! Codex, …), MCP registry `server.json` files, MCP Switch's own format, a
//! bare `name → entry` map, or a single entry.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    model::{Server, Transport},
    registry,
};

/// Larger inputs are almost certainly not a config file (`~/.claude.json`
/// with a long history is a few MB at most).
pub const MAX_IMPORT_BYTES: usize = 20 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ImportFormat {
    /// `{"mcpServers": {...}}` — Claude Desktop/Code, Cursor, Copilot, Antigravity, LM Studio, …
    McpServers,
    /// `{"servers": {...}}` — VS Code `mcp.json`.
    VsCode,
    /// `{"mcp": {"servers": {...}}}` — VS Code `settings.json`.
    VsCodeSettings,
    /// `{"context_servers": {...}}` — Zed `settings.json`.
    Zed,
    /// `[mcp_servers.<name>]` — Codex `config.toml`.
    CodexToml,
    /// An MCP registry `server.json`.
    Registry,
    /// Servers exported from MCP Switch.
    McpSwitch,
    /// `{"<name>": {"command": ...}, ...}`.
    ServerMap,
    /// `{"command": ...}` or `{"url": ...}` without a name.
    SingleEntry,
}

impl ImportFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::McpServers => {
                "mcpServers config (Claude, Cursor, Copilot, Antigravity, LM Studio…)"
            }
            Self::VsCode => "VS Code mcp.json",
            Self::VsCodeSettings => "VS Code settings.json",
            Self::Zed => "Zed settings",
            Self::CodexToml => "Codex config.toml",
            Self::Registry => "MCP registry server.json",
            Self::McpSwitch => "MCP Switch server",
            Self::ServerMap => "Server map",
            Self::SingleEntry => "Single server entry",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportCandidate {
    /// A new, unsaved server. Secret-looking env vars and headers are listed in
    /// `secret_fields`, so saving moves their values to the credential store.
    pub server: Server,
    /// Where the entry came from, e.g. `mcpServers.github`.
    pub source: String,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Set when this entry cannot be imported as is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The library server with the same name, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_id: Option<String>,
    /// True when that library server already has the same transport.
    #[serde(default)]
    pub identical: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub format: ImportFormat,
    pub format_label: String,
    pub candidates: Vec<ImportCandidate>,
}

impl ImportPreview {
    /// Marks candidates whose names already exist in `library`.
    pub fn mark_conflicts(&mut self, library: &[Server]) {
        for candidate in &mut self.candidates {
            if let Some(existing) = library
                .iter()
                .find(|server| server.name.eq_ignore_ascii_case(&candidate.server.name))
            {
                candidate.existing_id = Some(existing.id.clone());
                candidate.identical =
                    same_transport(&existing.transport, &candidate.server.transport);
            }
        }
    }
}

/// Parses configuration text and returns the servers it contains.
pub fn parse_import(text: &str) -> Result<ImportPreview> {
    if text.len() > MAX_IMPORT_BYTES {
        bail!("The file is too large to be an MCP configuration (over 20 MB)");
    }
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        bail!("Paste a configuration or choose a file");
    }
    let json = if text.starts_with('{') || text.starts_with('[') {
        Some(crate::config::json_patch::parse(text))
    } else {
        None
    };
    let (format, candidates) = match json {
        Some(Ok(Some(value))) => from_json(&value)?,
        Some(Ok(None)) => bail!("The JSON is empty"),
        // `{` can only be JSON; `[` may also start a TOML table such as `[mcp_servers.x]`.
        Some(Err(error)) if text.starts_with('{') => {
            bail!("This doesn't look like valid JSON: {error}")
        }
        Some(Err(error)) => match text.parse::<toml_edit::DocumentMut>() {
            Ok(document) => from_toml(&document)?,
            Err(_) => bail!("This doesn't look like valid JSON: {error}"),
        },
        None => match text.parse::<toml_edit::DocumentMut>() {
            Ok(document) => from_toml(&document)?,
            Err(_) => bail!(
                "Unrecognized format. Paste JSON (for example {{\"mcpServers\": {{…}}}}) or a Codex TOML config."
            ),
        },
    };
    if candidates.is_empty() {
        bail!("No MCP servers were found in this {}", format.label());
    }
    Ok(ImportPreview {
        format,
        format_label: format.label().into(),
        candidates,
    })
}

fn from_json(value: &Value) -> Result<(ImportFormat, Vec<ImportCandidate>)> {
    if let Some(items) = value.as_array() {
        if items.iter().all(is_mcp_switch_server) {
            return Ok((ImportFormat::McpSwitch, mcp_switch_servers(items)));
        }
        bail!("Expected an object with MCP servers, not a list");
    }
    let Some(object) = value.as_object() else {
        bail!("Expected a JSON object with MCP servers");
    };
    if is_mcp_switch_server(value) {
        return Ok((
            ImportFormat::McpSwitch,
            mcp_switch_servers(std::slice::from_ref(value)),
        ));
    }
    if let Some(servers) = object.get("mcpServers").and_then(Value::as_object) {
        let mut candidates = from_map(servers, "mcpServers");
        // ~/.claude.json also keeps per-project servers.
        if let Some(projects) = object.get("projects").and_then(Value::as_object) {
            for (path, project) in projects {
                if let Some(servers) = project.get("mcpServers").and_then(Value::as_object) {
                    let mut project_candidates =
                        from_map(servers, &format!("projects[{path}].mcpServers"));
                    for candidate in &mut project_candidates {
                        candidate
                            .warnings
                            .push(format!("Configured only for the project {path}"));
                    }
                    candidates.extend(project_candidates);
                }
            }
        }
        return Ok((ImportFormat::McpServers, candidates));
    }
    if let Some(servers) = object.get("servers").and_then(Value::as_object) {
        return Ok((ImportFormat::VsCode, from_map(servers, "servers")));
    }
    if let Some(servers) = object
        .get("mcp")
        .and_then(|mcp| mcp.get("servers"))
        .and_then(Value::as_object)
    {
        return Ok((
            ImportFormat::VsCodeSettings,
            from_map(servers, "mcp.servers"),
        ));
    }
    if let Some(servers) = object.get("context_servers").and_then(Value::as_object) {
        return Ok((ImportFormat::Zed, from_map(servers, "context_servers")));
    }
    if let Some(servers) = object.get("mcp_servers").and_then(Value::as_object) {
        return Ok((ImportFormat::CodexToml, from_map(servers, "mcp_servers")));
    }
    if is_registry_server(object) {
        let entry = registry::registry_draft(value)?.ok_or_else(|| {
            anyhow::anyhow!(
                "This registry server has no Streamable HTTP remote or npm/PyPI/NuGet package that MCP Switch can run"
            )
        })?;
        let mut candidate = candidate(entry.draft, "server.json".into());
        candidate
            .warnings
            .push("Created from the registry package; check the command and arguments".into());
        return Ok((ImportFormat::Registry, vec![candidate]));
    }
    if is_entry(value) {
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("imported-server");
        let mut candidate = entry_candidate(name, value, "entry".into());
        if object.get("name").is_none() {
            candidate
                .warnings
                .push("The entry has no name; choose one before importing".into());
        }
        return Ok((ImportFormat::SingleEntry, vec![candidate]));
    }
    if !object.is_empty() && object.values().all(is_entry) {
        return Ok((ImportFormat::ServerMap, from_map(object, "")));
    }
    bail!(
        "No MCP servers found. Expected keys like \"mcpServers\", \"servers\" or \"context_servers\", or entries with a \"command\" or \"url\"."
    )
}

fn from_toml(document: &toml_edit::DocumentMut) -> Result<(ImportFormat, Vec<ImportCandidate>)> {
    let Some(servers) = document.get("mcp_servers") else {
        bail!("No [mcp_servers.<name>] tables were found in this TOML file");
    };
    let Some(servers) = crate::config::toml_value(servers) else {
        bail!("[mcp_servers] must be a table");
    };
    let Some(servers) = servers.as_object() else {
        bail!("[mcp_servers] must be a table");
    };
    Ok((ImportFormat::CodexToml, from_map(servers, "mcp_servers")))
}

fn from_map(servers: &Map<String, Value>, prefix: &str) -> Vec<ImportCandidate> {
    servers
        .iter()
        .map(|(name, entry)| {
            let source = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}.{name}")
            };
            entry_candidate(name, entry, source)
        })
        .collect()
}

fn entry_candidate(name: &str, entry: &Value, source: String) -> ImportCandidate {
    let mut warnings = vec![];
    let name = clean_name(name, &mut warnings);
    match server_from_entry(&name, entry, &mut warnings) {
        Ok(server) => {
            let mut candidate = candidate(server, source);
            candidate.warnings.splice(0..0, warnings);
            candidate
        }
        Err(error) => ImportCandidate {
            server: Server::new(
                name,
                Transport::Stdio {
                    command: String::new(),
                    args: vec![],
                    cwd: None,
                    env: BTreeMap::new(),
                },
            ),
            source,
            warnings,
            error: Some(error.to_string()),
            existing_id: None,
            identical: false,
        },
    }
}

fn candidate(mut server: Server, source: String) -> ImportCandidate {
    let mut warnings = vec![];
    server.secret_fields = detect_secrets(&server.transport);
    // A `secret://` value names an entry in some MCP Switch credential store.
    // Keeping it would let a shared file make this installation resolve one of
    // its own secrets for the imported server, so the value is dropped.
    let (prefix, values) = match &mut server.transport {
        Transport::Stdio { env, .. } => ("env", env),
        Transport::StreamableHttp { headers, .. } => ("header", headers),
    };
    let mut stripped = vec![];
    for (key, value) in values.iter_mut() {
        if value.starts_with("secret://") {
            value.clear();
            stripped.push(key.clone());
            server.secret_fields.insert(format!("{prefix}:{key}"));
        }
    }
    if !stripped.is_empty() {
        warnings.push(format!(
            "{} referred to a credential stored by an MCP Switch installation and was not imported; enter the value again",
            stripped.join(", ")
        ));
    }
    if let Some(warning) = server.plaintext_credentials_warning() {
        warnings.push(warning);
    }
    for value in transport_values(&server.transport) {
        if value.contains("${") {
            warnings.push(format!(
                "\"{value}\" is a placeholder that MCP Switch does not expand; replace it with the real value"
            ));
        }
    }
    let error = server.validate().err().map(|error| error.to_string());
    ImportCandidate {
        server,
        source,
        warnings,
        error,
        existing_id: None,
        identical: false,
    }
}

/// Converts one client config entry into a server. Understands the field
/// names used by the clients MCP Switch knows about.
pub fn server_from_entry(name: &str, entry: &Value, warnings: &mut Vec<String>) -> Result<Server> {
    let Some(object) = entry.as_object() else {
        bail!("Entry is not an object");
    };
    let transport = if let Some(command) = object.get("command") {
        // Zed nests the command: {"command": {"path": ..., "args": [...], "env": {...}}}.
        let (command, nested) = match command {
            Value::String(command) => (command.clone(), None),
            Value::Object(nested) => (
                nested
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("The command has no path"))?
                    .to_owned(),
                Some(nested),
            ),
            _ => bail!("\"command\" must be a string"),
        };
        let source = nested.unwrap_or(object);
        let mut env = string_map(source.get("env"), warnings);
        if let Some(env_file) = object.get("envFile").and_then(Value::as_str) {
            warnings.push(format!(
                "Variables from envFile \"{env_file}\" are not imported; add them to the environment"
            ));
        }
        for key in ["env_vars", "env_file"] {
            if object.contains_key(key) {
                warnings.push(format!("\"{key}\" is not supported and was skipped"));
            }
        }
        env.retain(|key, _| !key.is_empty());
        Transport::Stdio {
            command,
            args: string_list(source.get("args"), warnings),
            cwd: object
                .get("cwd")
                .and_then(Value::as_str)
                .filter(|cwd| !cwd.is_empty())
                .map(Into::into),
            env,
        }
    } else if let Some(url) = ["url", "serverUrl", "httpUrl"]
        .iter()
        .find_map(|key| object.get(*key).and_then(Value::as_str))
    {
        let kind = object
            .get("type")
            .or_else(|| object.get("transport"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if kind.eq_ignore_ascii_case("sse") {
            warnings.push(
                "This server uses the older SSE transport; MCP Switch connects with Streamable HTTP, which most SSE servers also support".into(),
            );
        }
        let mut headers = string_map(
            object.get("headers").or_else(|| object.get("http_headers")),
            warnings,
        );
        if let Some(variable) = object.get("bearer_token_env_var").and_then(Value::as_str) {
            warnings.push(format!(
                "The bearer token is read from ${variable} by Codex; an Authorization header was added for you to fill in"
            ));
            headers
                .entry("Authorization".into())
                .or_insert_with(|| format!("Bearer ${{{variable}}}"));
        }
        Transport::StreamableHttp {
            url: url.into(),
            headers,
        }
    } else {
        bail!("Entry has neither a \"command\" nor a \"url\"");
    };
    let mut server = Server::new(name, transport);
    server.enabled = !object
        .get("disabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && object
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
    if let Some(description) = object.get("description").and_then(Value::as_str) {
        server.description = description.into();
    }
    Ok(server)
}

fn clean_name(name: &str, warnings: &mut Vec<String>) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\') {
                '-'
            } else {
                c
            }
        })
        .collect();
    if cleaned != name {
        warnings.push(format!("Renamed from \"{name}\""));
    }
    cleaned
}

fn string_map(value: Option<&Value>, warnings: &mut Vec<String>) -> BTreeMap<String, String> {
    let Some(object) = value.and_then(Value::as_object) else {
        return BTreeMap::new();
    };
    object
        .iter()
        .filter_map(|(key, value)| match value {
            Value::String(value) => Some((key.clone(), value.clone())),
            Value::Number(_) | Value::Bool(_) => Some((key.clone(), value.to_string())),
            Value::Null => Some((key.clone(), String::new())),
            _ => {
                warnings.push(format!("\"{key}\" is not a text value and was skipped"));
                None
            }
        })
        .collect()
}

fn string_list(value: Option<&Value>, warnings: &mut Vec<String>) -> Vec<String> {
    let Some(items) = value.and_then(Value::as_array) else {
        return vec![];
    };
    items
        .iter()
        .filter_map(|item| match item {
            Value::String(value) => Some(value.clone()),
            Value::Number(_) | Value::Bool(_) => Some(item.to_string()),
            _ => {
                warnings.push("An argument that is not text was skipped".into());
                None
            }
        })
        .collect()
}

/// Whether an env var or header name suggests it holds a credential.
pub fn looks_like_secret(name: &str) -> bool {
    const MARKERS: &[&str] = &[
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "API_KEY",
        "APIKEY",
        "ACCESS_KEY",
        "PRIVATE_KEY",
        "CREDENTIAL",
        "AUTH",
        "COOKIE",
        "SESSION",
    ];
    let upper = name.to_ascii_uppercase().replace('-', "_");
    upper.ends_with("_KEY") || upper == "KEY" || MARKERS.iter().any(|m| upper.contains(m))
}

/// Env vars and headers whose names suggest credentials are stored in the
/// OS credential store instead of the database when the server is saved.
pub fn detect_secrets(transport: &Transport) -> BTreeSet<String> {
    let looks_secret = looks_like_secret;
    match transport {
        Transport::Stdio { env, .. } => env
            .iter()
            .filter(|(key, value)| looks_secret(key) && !value.is_empty())
            .map(|(key, _)| format!("env:{key}"))
            .collect(),
        Transport::StreamableHttp { headers, .. } => headers
            .iter()
            .filter(|(key, value)| looks_secret(key) && !value.is_empty())
            .map(|(key, _)| format!("header:{key}"))
            .collect(),
    }
}

fn transport_values(transport: &Transport) -> Vec<&String> {
    match transport {
        Transport::Stdio { env, .. } => env.values().collect(),
        Transport::StreamableHttp { headers, .. } => headers.values().collect(),
    }
}

fn same_transport(a: &Transport, b: &Transport) -> bool {
    match (a, b) {
        (
            Transport::Stdio {
                command: c1,
                args: a1,
                cwd: d1,
                ..
            },
            Transport::Stdio {
                command: c2,
                args: a2,
                cwd: d2,
                ..
            },
        ) => c1 == c2 && a1 == a2 && d1 == d2,
        (Transport::StreamableHttp { url: u1, .. }, Transport::StreamableHttp { url: u2, .. }) => {
            u1 == u2
        }
        _ => false,
    }
}

fn is_entry(value: &Value) -> bool {
    value.as_object().is_some_and(|object| {
        ["command", "url", "serverUrl", "httpUrl"]
            .iter()
            .any(|key| object.contains_key(*key))
    })
}

fn is_mcp_switch_server(value: &Value) -> bool {
    value
        .get("transport")
        .and_then(|transport| transport.get("type"))
        .and_then(Value::as_str)
        .is_some_and(|kind| matches!(kind, "stdio" | "streamableHttp"))
        && value.get("name").is_some()
}

fn is_registry_server(object: &Map<String, Value>) -> bool {
    let schema = object
        .get("$schema")
        .and_then(Value::as_str)
        .is_some_and(|schema| schema.contains("server.schema"));
    let shaped = object
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|name| name.contains('/'))
        && (object.contains_key("packages") || object.contains_key("remotes"));
    schema || shaped
}

fn mcp_switch_servers(items: &[Value]) -> Vec<ImportCandidate> {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let source = format!("[{index}]");
            let name = item.get("name").and_then(Value::as_str).unwrap_or("server");
            let mut server: Server = match serde_json::from_value::<Server>(with_defaults(item)) {
                Ok(server) => server,
                Err(error) => {
                    let mut candidate = entry_candidate(name, &Value::Null, source);
                    candidate.error = Some(format!("Invalid MCP Switch server: {error}"));
                    return candidate;
                }
            };
            // Always import as a new server; secret references point at the
            // credential store of the machine that exported them.
            let fresh = Server::new(server.name.clone(), server.transport.clone());
            server.id = fresh.id;
            server.created_at = fresh.created_at;
            server.updated_at = fresh.updated_at;
            server.last_test_passed_at = None;
            candidate(server, source)
        })
        .collect()
}

/// Fills fields that hand-written MCP Switch JSON may leave out.
fn with_defaults(value: &Value) -> Value {
    let mut value = value.clone();
    if let Some(object) = value.as_object_mut() {
        let now = chrono::Utc::now().to_rfc3339();
        object
            .entry("id")
            .or_insert_with(|| uuid::Uuid::new_v4().to_string().into());
        object.entry("enabled").or_insert(true.into());
        object.entry("createdAt").or_insert(now.clone().into());
        object.entry("updatedAt").or_insert(now.into());
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(text: &str) -> (ImportFormat, ImportCandidate) {
        let preview = parse_import(text).unwrap();
        assert_eq!(preview.candidates.len(), 1, "{:?}", preview.candidates);
        (
            preview.format,
            preview.candidates.into_iter().next().unwrap(),
        )
    }

    fn named<'a>(preview: &'a ImportPreview, name: &str) -> &'a ImportCandidate {
        preview
            .candidates
            .iter()
            .find(|candidate| candidate.server.name == name)
            .unwrap_or_else(|| panic!("no candidate named {name}"))
    }

    fn stdio(candidate: &ImportCandidate) -> (&str, &[String], &BTreeMap<String, String>) {
        match &candidate.server.transport {
            Transport::Stdio {
                command, args, env, ..
            } => (command, args, env),
            other => panic!("expected stdio, got {other:?}"),
        }
    }

    fn http(candidate: &ImportCandidate) -> (&str, &BTreeMap<String, String>) {
        match &candidate.server.transport {
            Transport::StreamableHttp { url, headers } => (url, headers),
            other => panic!("expected http, got {other:?}"),
        }
    }

    #[test]
    fn mcp_servers_with_comments_and_trailing_commas() {
        let preview = parse_import(
            r#"{
              // Claude Desktop
              "mcpServers": {
                "notes": {
                  "command": "/opt/notes/.venv/bin/python",
                  "args": ["/opt/notes/mcp_server.py"],
                },
                "github": {
                  "command": "npx",
                  "args": ["-y", "@modelcontextprotocol/server-github"],
                  "env": {"GITHUB_PERSONAL_ACCESS_TOKEN": "ghp_x", "LOG_LEVEL": "info"}
                },
                "docs": {"type": "http", "url": "https://docs.test/mcp", "headers": {"Authorization": "Bearer abc"}},
                "off": {"command": "x", "disabled": true}
              }
            }"#,
        )
        .unwrap();
        assert_eq!(preview.format, ImportFormat::McpServers);
        // Candidates are listed alphabetically.
        let names: Vec<_> = preview
            .candidates
            .iter()
            .map(|c| c.server.name.as_str())
            .collect();
        assert_eq!(names, ["docs", "github", "notes", "off"]);
        let notes = named(&preview, "notes");
        assert_eq!(stdio(notes).0, "/opt/notes/.venv/bin/python");
        assert_eq!(stdio(notes).1, ["/opt/notes/mcp_server.py"]);
        assert!(notes.error.is_none());
        let github = named(&preview, "github");
        assert_eq!(
            github.server.secret_fields,
            BTreeSet::from(["env:GITHUB_PERSONAL_ACCESS_TOKEN".into()])
        );
        let docs = named(&preview, "docs");
        assert_eq!(http(docs).0, "https://docs.test/mcp");
        assert!(docs.server.secret_fields.contains("header:Authorization"));
        assert!(!named(&preview, "off").server.enabled);
    }

    #[test]
    fn claude_code_project_servers() {
        let preview = parse_import(
            r#"{"numStartups": 3, "mcpServers": {"a": {"command": "a"}},
                "projects": {"/work/app": {"mcpServers": {"b": {"type": "stdio", "command": "b"}}}}}"#,
        )
        .unwrap();
        assert_eq!(preview.candidates.len(), 2);
        assert_eq!(
            preview.candidates[1].source,
            "projects[/work/app].mcpServers.b"
        );
        assert!(preview.candidates[1].warnings[0].contains("/work/app"));
    }

    #[test]
    fn vscode_mcp_json_and_settings() {
        let (format, candidate) = only(
            r#"{"inputs": [], "servers": {"gh": {"type": "sse", "url": "https://api.test/sse", "headers": {"X-Api-Key": "${input:key}"}}}}"#,
        );
        assert_eq!(format, ImportFormat::VsCode);
        assert_eq!(http(&candidate).0, "https://api.test/sse");
        assert!(candidate.warnings.iter().any(|w| w.contains("SSE")));
        assert!(candidate.warnings.iter().any(|w| w.contains("placeholder")));

        let (format, candidate) =
            only(r#"{"editor.fontSize": 13, "mcp": {"servers": {"fs": {"command": "mcp-fs"}}}}"#);
        assert_eq!(format, ImportFormat::VsCodeSettings);
        assert_eq!(stdio(&candidate).0, "mcp-fs");
    }

    #[test]
    fn zed_both_command_shapes() {
        let preview = parse_import(
            r#"{"context_servers": {
                "nested": {"command": {"path": "/bin/srv", "args": ["--x"], "env": {"A": "1"}}},
                "flat": {"command": "srv2", "args": []}
            }}"#,
        )
        .unwrap();
        assert_eq!(preview.format, ImportFormat::Zed);
        let (command, args, env) = stdio(named(&preview, "nested"));
        assert_eq!((command, args), ("/bin/srv", &["--x".to_string()][..]));
        assert_eq!(env["A"], "1");
        assert_eq!(stdio(named(&preview, "flat")).0, "srv2");
    }

    #[test]
    fn codex_toml() {
        let preview = parse_import(
            r#"
model = "gpt-5"

[mcp_servers.notes]
command = "/opt/python"
args = ["/opt/mcp_server.py"]
env = { API_TOKEN = "t" }

[mcp_servers.remote]
url = "https://remote.test/mcp"
bearer_token_env_var = "REMOTE_TOKEN"
"#,
        )
        .unwrap();
        assert_eq!(preview.format, ImportFormat::CodexToml);
        assert_eq!(stdio(&preview.candidates[0]).1, ["/opt/mcp_server.py"]);
        assert!(
            preview.candidates[0]
                .server
                .secret_fields
                .contains("env:API_TOKEN")
        );
        let (url, headers) = http(&preview.candidates[1]);
        assert_eq!(url, "https://remote.test/mcp");
        assert_eq!(headers["Authorization"], "Bearer ${REMOTE_TOKEN}");
    }

    #[test]
    fn toml_starting_with_a_table_header() {
        let (format, candidate) = only("[mcp_servers.time]\ncommand = \"uvx\"\n");
        assert_eq!(format, ImportFormat::CodexToml);
        assert_eq!(stdio(&candidate).0, "uvx");
        let error = parse_import("[1, 2").unwrap_err().to_string();
        assert!(error.contains("valid JSON"), "{error}");
    }

    #[test]
    fn single_entry_and_bare_map() {
        let (format, candidate) = only(r#"{"command": "uvx", "args": ["mcp-server-time"]}"#);
        assert_eq!(format, ImportFormat::SingleEntry);
        assert_eq!(candidate.server.name, "imported-server");
        assert!(candidate.warnings.iter().any(|w| w.contains("no name")));

        let preview = parse_import(
            r#"{"time": {"command": "uvx"}, "docs": {"serverUrl": "https://d.test/mcp"}}"#,
        )
        .unwrap();
        assert_eq!(preview.format, ImportFormat::ServerMap);
        assert_eq!(http(&preview.candidates[0]).0, "https://d.test/mcp");
    }

    #[test]
    fn registry_server_json() {
        let (format, candidate) = only(
            r#"{"$schema": "https://static.modelcontextprotocol.io/schemas/2025-10-17/server.schema.json",
                "name": "io.example/weather", "version": "1.0.0",
                "packages": [{"registryType": "npm", "identifier": "@example/weather", "version": "1.0.0"}]}"#,
        );
        assert_eq!(format, ImportFormat::Registry);
        assert_eq!(candidate.server.name, "weather");
        assert_eq!(stdio(&candidate).1, ["-y", "@example/weather@1.0.0"]);
    }

    #[test]
    fn mcp_switch_export_gets_fresh_identity() {
        let original = Server::new(
            "mine",
            Transport::Stdio {
                command: "/bin/mine".into(),
                args: vec![],
                cwd: None,
                env: BTreeMap::new(),
            },
        );
        let text = serde_json::to_string(&vec![original.clone()]).unwrap();
        let (format, candidate) = only(&text);
        assert_eq!(format, ImportFormat::McpSwitch);
        assert_ne!(candidate.server.id, original.id);
        assert_eq!(candidate.server.transport, original.transport);
    }

    #[test]
    fn secret_references_are_never_imported() {
        let (_, candidate) = only(
            r#"{"mcpServers": {"x": {"command": "/bin/x", "env": {
                "STOLEN": "secret://gateway/0b7e/token", "PLAIN": "ok"}}}}"#,
        );
        let env = stdio(&candidate).2;
        assert_eq!(env["STOLEN"], "");
        assert_eq!(env["PLAIN"], "ok");
        assert!(candidate.server.secret_fields.contains("env:STOLEN"));
        assert!(
            candidate.warnings.iter().any(|w| w.contains("STOLEN")),
            "{:?}",
            candidate.warnings
        );

        let exported = r#"[{"name": "remote", "transport": {"type": "streamableHttp",
            "url": "https://r.test/mcp", "headers": {"Authorization": "secret://other-id/header/Authorization"}}}]"#;
        let (_, candidate) = only(exported);
        assert_eq!(http(&candidate).1["Authorization"], "");
    }

    #[test]
    fn warns_about_credentials_over_plain_http() {
        let (_, remote) = only(
            r#"{"mcpServers": {"r": {"url": "http://mcp.example.com/mcp", "headers": {"X-Api-Key": "k"}}}}"#,
        );
        assert!(remote.warnings.iter().any(|w| w.contains("unencrypted")));
        let (_, local) = only(
            r#"{"mcpServers": {"l": {"url": "http://127.0.0.1:8080/mcp", "headers": {"X-Api-Key": "k"}}}}"#,
        );
        assert!(!local.warnings.iter().any(|w| w.contains("unencrypted")));
    }

    #[test]
    fn invalid_entries_are_reported_not_dropped() {
        let preview = parse_import(
            r#"{"mcpServers": {"ok": {"command": "a"}, "broken": {"args": []}, "bad/name": {"url": "ftp://x"}}}"#,
        )
        .unwrap();
        assert!(named(&preview, "ok").error.is_none());
        assert!(
            named(&preview, "broken")
                .error
                .as_deref()
                .unwrap()
                .contains("neither")
        );
        let renamed = named(&preview, "bad-name");
        assert_eq!(renamed.server.name, "bad-name");
        assert!(renamed.warnings.iter().any(|w| w.contains("Renamed")));
        assert!(renamed.error.as_deref().unwrap().contains("HTTP"));
    }

    #[test]
    fn helpful_errors() {
        for (text, expected) in [
            ("", "Paste"),
            ("{\"mcpServers\": {}}", "No MCP servers"),
            ("{\"a\": 1}", "No MCP servers found"),
            ("{not json", "valid JSON"),
            ("hello there", "Unrecognized"),
            ("title = \"x\"", "mcp_servers"),
            ("[1, 2]", "not a list"),
        ] {
            let error = parse_import(text).unwrap_err().to_string();
            assert!(error.contains(expected), "{text:?}: {error}");
        }
    }

    #[test]
    fn conflicts_with_library() {
        let mut preview = parse_import(
            r#"{"mcpServers": {"Same": {"command": "a"}, "changed": {"command": "new"}, "new": {"command": "n"}}}"#,
        )
        .unwrap();
        let existing = |name: &str, command: &str| {
            Server::new(
                name,
                Transport::Stdio {
                    command: command.into(),
                    args: vec![],
                    cwd: None,
                    env: BTreeMap::new(),
                },
            )
        };
        let library = [existing("same", "a"), existing("changed", "old")];
        preview.mark_conflicts(&library);
        assert_eq!(
            preview.candidates[0].existing_id.as_ref(),
            Some(&library[0].id)
        );
        assert!(preview.candidates[0].identical);
        assert_eq!(
            preview.candidates[1].existing_id.as_ref(),
            Some(&library[1].id)
        );
        assert!(!preview.candidates[1].identical);
        assert!(preview.candidates[2].existing_id.is_none());
    }
}
