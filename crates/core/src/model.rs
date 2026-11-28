use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Transport {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<PathBuf>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    #[serde(rename = "streamableHttp")]
    StreamableHttp {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub id: String,
    pub name: String,
    pub transport: Transport,
    pub enabled: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub secret_fields: BTreeSet<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_test_passed_at: Option<DateTime<Utc>>,
}

impl Server {
    pub fn new(name: impl Into<String>, transport: Transport) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            transport,
            enabled: true,
            description: String::new(),
            secret_fields: BTreeSet::new(),
            created_at: now,
            updated_at: now,
            last_test_passed_at: None,
        }
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.name.trim().is_empty() || self.name.len() > 100 {
            return Err(ValidationError(
                "Server name must contain 1–100 characters".into(),
            ));
        }
        if self
            .name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
        {
            return Err(ValidationError(
                "Server name cannot contain slashes or control characters".into(),
            ));
        }
        match &self.transport {
            Transport::Stdio { command, cwd, .. } => {
                if command.trim().is_empty() {
                    return Err(ValidationError("A stdio command is required".into()));
                }
                if let Some(cwd) = cwd
                    && cwd.as_os_str().is_empty()
                {
                    return Err(ValidationError("Working directory cannot be empty".into()));
                }
            }
            Transport::StreamableHttp { url, .. } => {
                let parsed = url::Url::parse(url)
                    .map_err(|_| ValidationError("Enter a valid HTTP URL".into()))?;
                if !matches!(parsed.scheme(), "http" | "https") {
                    return Err(ValidationError(
                        "Only HTTP and HTTPS servers are supported".into(),
                    ));
                }
            }
        }
        Ok(())
    }

    /// The keychain reference that stores the value of `field` (for example
    /// `env:API_KEY` or `header:Authorization`) for this server.
    pub fn secret_reference(&self, field: &str) -> Option<String> {
        let (kind, key) = field.split_once(':')?;
        matches!(kind, "env" | "header").then(|| format!("secret://{}/{kind}/{key}", self.id))
    }

    /// `(field, value)` pairs of the env vars or headers, with fields named as
    /// in `secret_fields`.
    pub fn credential_fields(&self) -> Vec<(String, &String)> {
        match &self.transport {
            Transport::Stdio { env, .. } => env
                .iter()
                .map(|(key, value)| (format!("env:{key}"), value))
                .collect(),
            Transport::StreamableHttp { headers, .. } => headers
                .iter()
                .map(|(key, value)| (format!("header:{key}"), value))
                .collect(),
        }
    }

    /// Keychain references this server's values point at. Only references the
    /// server owns (see [`Server::secret_reference`]) are ever resolved.
    pub fn owned_secret_references(&self) -> BTreeSet<String> {
        self.credential_fields()
            .into_iter()
            .filter(|(field, value)| self.secret_reference(field).as_deref() == Some(value))
            .map(|(_, value)| value.clone())
            .collect()
    }

    /// A warning when headers (usually credentials) would be sent unencrypted
    /// to a server on another machine.
    pub fn plaintext_credentials_warning(&self) -> Option<String> {
        let Transport::StreamableHttp { url, headers } = &self.transport else {
            return None;
        };
        let url = url::Url::parse(url).ok()?;
        let loopback = match url.host()? {
            url::Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
            url::Host::Ipv4(address) => address.is_loopback(),
            url::Host::Ipv6(address) => address.is_loopback(),
        };
        (url.scheme() == "http" && !loopback && !headers.is_empty()).then(|| {
            "Headers are sent unencrypted over http://; use https:// for servers on other machines"
                .into()
        })
    }

    pub fn env(&self) -> Option<&BTreeMap<String, String>> {
        match &self.transport {
            Transport::Stdio { env, .. } => Some(env),
            _ => None,
        }
    }

    pub fn headers(&self) -> Option<&BTreeMap<String, String>> {
        match &self.transport {
            Transport::StreamableHttp { headers, .. } => Some(headers),
            _ => None,
        }
    }
}

#[derive(Debug, Error)]
#[error("{0}")]
pub struct ValidationError(pub String);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    User,
    Workspace,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ConfigFormat {
    Json,
    Jsonc,
    Toml,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientTarget {
    pub client_id: String,
    pub scope: Scope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInfo {
    pub id: String,
    pub name: String,
    pub detected: bool,
    pub path: PathBuf,
    pub format: ConfigFormat,
    pub supports_workspace: bool,
    pub supports_comments: bool,
    pub scope: Scope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigPreview {
    pub id: String,
    pub target: ClientTarget,
    pub path: PathBuf,
    pub before: String,
    pub after: String,
    pub diff: String,
    pub fingerprint: String,
    pub existed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    pub client_id: String,
    pub path: PathBuf,
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub id: String,
    pub client_id: String,
    pub path: PathBuf,
    pub created_at: DateTime<Utc>,
    pub existed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriftStatus {
    pub client_id: String,
    pub path: PathBuf,
    /// This server's entry in the file differs from what MCP Switch last
    /// wrote there: edited, removed, or added back after being turned off.
    pub drifted: bool,
    pub configured: bool,
    /// The entry now in the file.
    pub external_entry: Option<serde_json::Value>,
    /// The entry MCP Switch last wrote (`None` after turning the server off).
    #[serde(default)]
    pub managed_entry: Option<serde_json::Value>,
    /// Line diff from `managed_entry` to `external_entry`; empty unless drifted.
    #[serde(default)]
    pub diff: String,
    /// Why the file could not be read, when it changed into something that
    /// does not parse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_error: Option<String>,
}

impl DriftStatus {
    /// Status for a client MCP Switch has not written to.
    pub fn unmanaged(
        client_id: &str,
        path: PathBuf,
        external_entry: Option<serde_json::Value>,
    ) -> Self {
        Self {
            client_id: client_id.into(),
            path,
            drifted: false,
            configured: external_entry.is_some(),
            external_entry,
            managed_entry: None,
            diff: String::new(),
            read_error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResult {
    pub content: serde_json::Value,
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionReport {
    pub success: bool,
    pub tools: Vec<rmcp::model::Tool>,
    pub logs: Vec<String>,
    pub stderr: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomAdapter {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub format: ConfigFormat,
    pub root_key: String,
    pub http_url_key: String,
    pub remote_type: String,
}

impl CustomAdapter {
    pub fn validate(&self) -> Result<(), ValidationError> {
        let fail = |message: &str| Err(ValidationError(message.into()));
        if self.id.trim().is_empty() || crate::paths::BUILTIN_CLIENTS.contains(&self.id.as_str()) {
            return fail("Choose a different adapter id; built-in client ids are reserved");
        }
        if self.name.trim().is_empty() {
            return fail("Give the adapter a name");
        }
        if !self.path.is_absolute() {
            return fail("The configuration path must be absolute");
        }
        let extension = self
            .path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        let expected: &[&str] = match self.format {
            ConfigFormat::Json | ConfigFormat::Jsonc => &["json", "jsonc"],
            ConfigFormat::Toml => &["toml"],
        };
        if !extension.is_some_and(|extension| expected.contains(&extension.as_str())) {
            return fail(match self.format {
                ConfigFormat::Toml => "A TOML adapter must point at a .toml file",
                _ => "A JSON adapter must point at a .json or .jsonc file",
            });
        }
        if self.format != ConfigFormat::Toml
            && (self.root_key.trim().is_empty() || self.http_url_key.trim().is_empty())
        {
            return fail("The server map key and remote URL key are required");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayClient {
    pub id: String,
    pub name: String,
    pub token_reference: String,
    pub allowed_tools: BTreeSet<String>,
}
