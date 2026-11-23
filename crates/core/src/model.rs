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
    pub drifted: bool,
    pub configured: bool,
    pub external_entry: Option<serde_json::Value>,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayClient {
    pub id: String,
    pub name: String,
    pub token_reference: String,
    pub allowed_tools: BTreeSet<String>,
}
