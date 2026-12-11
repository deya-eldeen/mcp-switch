//! Each client's own approval settings: how much an agent may do without
//! asking, including the "YOLO" mode that skips approvals. These are written
//! with the same preview, fingerprint check, backup and atomic write as MCP
//! entries. Setting names and values are documented in
//! `docs/CONFIGURATION.md` with their vendor sources.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    config::{ConfigManager, json_patch, read_optional, toml_value, unified_diff},
    model::{ApplyResult, ClientTarget, ConfigFormat, ConfigPreview, Scope},
    store::fingerprint,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PermissionOption {
    pub value: String,
    pub label: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PermissionKind {
    /// One of a fixed set of strings.
    Choice { options: Vec<PermissionOption> },
    /// A boolean.
    Toggle,
    /// A list of rule strings.
    List,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PermissionField {
    pub id: String,
    pub label: String,
    pub description: String,
    /// The setting's name in the file, such as `permissions.defaultMode`.
    pub key: String,
    #[serde(flatten)]
    pub kind: PermissionKind,
    /// The value in the file now; `null` when it is not set and the client
    /// uses its default.
    pub value: Value,
    /// The value YOLO mode sets, for the fields YOLO mode changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yolo: Option<Value>,
}

/// One client's permission settings as they are in its file now.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientPermissions {
    pub target: ClientTarget,
    pub name: String,
    pub path: PathBuf,
    pub exists: bool,
    pub format: ConfigFormat,
    pub fields: Vec<PermissionField>,
    /// Whether every field YOLO mode changes currently has its YOLO value.
    pub yolo: bool,
    pub notes: Vec<String>,
    /// Why the file could not be read; the fields then show no values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_error: Option<String>,
}

impl ClientPermissions {
    /// The changes that turn YOLO mode on (each field to its YOLO value) or
    /// off (those fields back to the client's default).
    pub fn yolo_values(&self, on: bool) -> BTreeMap<String, Value> {
        self.fields
            .iter()
            .filter_map(|field| {
                let yolo = field.yolo.as_ref()?;
                Some((
                    field.id.clone(),
                    if on { yolo.clone() } else { Value::Null },
                ))
            })
            .collect()
    }
}

/// New values for some of a client's permission fields, by field id. `null`
/// removes the setting so the client uses its default.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionChange {
    pub target: ClientTarget,
    pub values: BTreeMap<String, Value>,
}

struct Spec {
    name: String,
    format: ConfigFormat,
    fields: Vec<FieldSpec>,
    notes: Vec<&'static str>,
    /// Settings the client requires in this file, added when missing.
    required: Vec<(&'static [&'static str], Value)>,
}

struct FieldSpec {
    id: &'static str,
    key: &'static [&'static str],
    label: &'static str,
    description: &'static str,
    kind: PermissionKind,
    yolo: Option<Value>,
}

fn option(value: &str, label: &str, description: &str) -> PermissionOption {
    PermissionOption {
        value: value.into(),
        label: label.into(),
        description: description.into(),
    }
}

fn choice(options: Vec<PermissionOption>) -> PermissionKind {
    PermissionKind::Choice { options }
}

fn list(
    id: &'static str,
    key: &'static [&'static str],
    label: &'static str,
    description: &'static str,
) -> FieldSpec {
    FieldSpec {
        id,
        key,
        label,
        description,
        kind: PermissionKind::List,
        yolo: None,
    }
}

/// Clients whose permission settings live in a file MCP Switch can edit.
pub const PERMISSION_CLIENTS: &[&str] = &["claude-code", "codex", "copilot", "cursor", "vscode"];

fn spec(target: &ClientTarget) -> Result<Spec> {
    let user = target.scope == Scope::User;
    Ok(match (target.client_id.as_str(), target.scope) {
        ("claude-code", _) => {
            let mut modes = vec![
                option(
                    "default",
                    "Ask",
                    "Prompts before most edits, shell commands and network requests.",
                ),
                option(
                    "acceptEdits",
                    "Accept edits",
                    "Accepts file edits and common filesystem commands in the working directories without asking.",
                ),
                option(
                    "plan",
                    "Plan",
                    "Reads and explores; does not edit source files.",
                ),
                option(
                    "dontAsk",
                    "Don't ask",
                    "Denies anything that would prompt; pre-approved tools still run.",
                ),
            ];
            if user {
                modes.insert(
                    3,
                    option(
                        "auto",
                        "Auto",
                        "Runs without routine prompts; a background classifier reviews actions.",
                    ),
                );
                modes.push(option(
                    "bypassPermissions",
                    "Bypass permissions",
                    "Skips permission prompts.",
                ));
            }
            Spec {
                name: "Claude Code".into(),
                format: ConfigFormat::Json,
                fields: vec![
                    FieldSpec {
                        id: "defaultMode",
                        key: &["permissions", "defaultMode"],
                        label: "Default mode",
                        description: "The permission mode new sessions start in.",
                        kind: choice(modes),
                        yolo: user.then(|| "bypassPermissions".into()),
                    },
                    list(
                        "allow",
                        &["permissions", "allow"],
                        "Allow",
                        "Run without asking, e.g. Bash(npm run test *), Read(./src/**), mcp__github__*.",
                    ),
                    list(
                        "ask",
                        &["permissions", "ask"],
                        "Ask",
                        "Always ask first, even when another rule allows it.",
                    ),
                    list(
                        "deny",
                        &["permissions", "deny"],
                        "Deny",
                        "Never run. Deny rules win over allow rules; mcp__* denies every MCP tool.",
                    ),
                ],
                notes: if user {
                    vec![]
                } else {
                    vec![
                        "Personal settings for this project (.claude/settings.local.json, kept out of git). Claude Code ignores auto and bypassPermissions here, so YOLO mode is user-level only.",
                    ]
                },
                required: vec![],
            }
        }
        ("codex", Scope::User) => Spec {
            name: "Codex".into(),
            format: ConfigFormat::Toml,
            fields: vec![
                FieldSpec {
                    id: "approvalPolicy",
                    key: &["approval_policy"],
                    label: "Approval policy",
                    description: "When Codex stops to ask before running something.",
                    kind: choice(vec![
                        option(
                            "on-request",
                            "On request",
                            "Asks when it needs to go beyond the sandbox.",
                        ),
                        option("never", "Never", "Never asks for approval."),
                    ]),
                    yolo: Some("never".into()),
                },
                FieldSpec {
                    id: "sandboxMode",
                    key: &["sandbox_mode"],
                    label: "Sandbox",
                    description: "What commands Codex runs can read and write.",
                    kind: choice(vec![
                        option(
                            "read-only",
                            "Read only",
                            "Can read files but not change them.",
                        ),
                        option(
                            "workspace-write",
                            "Workspace write",
                            "Can change files in the workspace; no network unless enabled.",
                        ),
                        option(
                            "danger-full-access",
                            "Full access",
                            "No sandbox: full disk and network access.",
                        ),
                    ]),
                    yolo: Some("danger-full-access".into()),
                },
            ],
            notes: vec![
                "YOLO mode matches codex --yolo: approval_policy = \"never\" with sandbox_mode = \"danger-full-access\".",
            ],
            required: vec![],
        },
        ("copilot", Scope::User) => Spec {
            name: "GitHub Copilot CLI".into(),
            format: ConfigFormat::Jsonc,
            fields: vec![FieldSpec {
                id: "defaultPermissionMode",
                key: &["defaultPermissionMode"],
                label: "Permission mode",
                description: "The mode new interactive sessions start in.",
                kind: choice(vec![
                    option(
                        "manual",
                        "Manual",
                        "Prompts for requests that aren't already allowed.",
                    ),
                    option(
                        "assisted",
                        "Assisted",
                        "Model review decides eligible requests.",
                    ),
                    option(
                        "allow-all",
                        "Allow all",
                        "Broad permissions, the same as --allow-all.",
                    ),
                ]),
                yolo: Some("allow-all".into()),
            }],
            notes: vec![
                "Applies to new interactive Copilot CLI sessions, not to non-interactive runs. Deny rules and enterprise restrictions still apply.",
            ],
            required: vec![],
        },
        ("cursor", _) => {
            let mut fields = vec![];
            if user {
                fields.push(FieldSpec {
                    id: "approvalMode",
                    key: &["approvalMode"],
                    label: "Approval mode",
                    description: "How the Cursor CLI decides what may run.",
                    kind: choice(vec![
                        option(
                            "allowlist",
                            "Allowlist",
                            "Follows the allow and deny rules below.",
                        ),
                        option(
                            "auto-review",
                            "Auto review",
                            "Actions are reviewed automatically.",
                        ),
                        option("unrestricted", "Unrestricted", "Runs without approval."),
                    ]),
                    yolo: Some("unrestricted".into()),
                });
            }
            fields.push(list(
                "allow",
                &["permissions", "allow"],
                "Allow",
                "e.g. Shell(ls), Read(src/**), Write(docs/**), WebFetch(github.com), Mcp(server:tool).",
            ));
            fields.push(list(
                "deny",
                &["permissions", "deny"],
                "Deny",
                "Deny rules take precedence over allow rules.",
            ));
            let mut required: Vec<(&'static [&'static str], Value)> = vec![
                (&["permissions", "allow"], Value::Array(vec![])),
                (&["permissions", "deny"], Value::Array(vec![])),
            ];
            if user {
                required.insert(0, (&["version"], 1.into()));
            }
            Spec {
                name: "Cursor CLI".into(),
                format: ConfigFormat::Json,
                fields,
                notes: if user {
                    vec![
                        "For the Cursor CLI (cursor-agent). The Cursor editor keeps its own auto-run setting inside the app.",
                    ]
                } else {
                    vec!["Only permission rules can be set per project (.cursor/cli.json)."]
                },
                required,
            }
        }
        ("vscode", Scope::User) => Spec {
            name: target
                .profile_id
                .as_ref()
                .map_or_else(|| "VS Code".into(), |id| format!("VS Code profile {id}")),
            format: ConfigFormat::Jsonc,
            fields: vec![FieldSpec {
                id: "globalAutoApprove",
                key: &["chat.tools.global.autoApprove"],
                label: "Auto-approve all tools",
                description: "Agents run every tool without confirmation. VS Code warns that this disables critical security protections.",
                kind: PermissionKind::Toggle,
                yolo: Some(true.into()),
            }],
            notes: vec![],
            required: vec![],
        },
        (id, Scope::Workspace) if PERMISSION_CLIENTS.contains(&id) => {
            bail!("Permission settings for {id} cannot be set per workspace")
        }
        (id, _) => bail!("Permission settings are not available for {id}"),
    })
}

impl ConfigManager {
    /// Permission settings of every supported client: user-level ones, or with
    /// `workspace`, the clients that also have per-project settings.
    pub fn permissions(&self, workspace: Option<&Path>) -> Result<Vec<ClientPermissions>> {
        let targets: Vec<ClientTarget> = match workspace {
            Some(workspace) => ["claude-code", "cursor"]
                .into_iter()
                .map(|id| ClientTarget {
                    client_id: id.into(),
                    scope: Scope::Workspace,
                    workspace: Some(workspace.into()),
                    profile_id: None,
                })
                .collect(),
            None => {
                let mut targets: Vec<_> = PERMISSION_CLIENTS
                    .iter()
                    .map(|id| user_target(id, None))
                    .collect();
                for profile in self.paths.vscode_profiles()? {
                    targets.push(user_target("vscode", Some(profile)));
                }
                targets
            }
        };
        targets
            .iter()
            .map(|target| self.client_permissions(target))
            .collect()
    }

    pub fn client_permissions(&self, target: &ClientTarget) -> Result<ClientPermissions> {
        let spec = spec(target)?;
        let path = self.paths.permissions_path(target)?;
        let bytes = read_optional(&path)?;
        let read = bytes
            .as_deref()
            .map(|bytes| {
                let text = std::str::from_utf8(bytes).context("Configuration is not UTF-8")?;
                spec.fields
                    .iter()
                    .map(|field| read_value(text, spec.format, field.key))
                    .collect::<Result<Vec<_>>>()
            })
            .transpose();
        let (values, read_error) = match read {
            Ok(values) => (
                values.unwrap_or_else(|| vec![None; spec.fields.len()]),
                None,
            ),
            Err(error) => (vec![None; spec.fields.len()], Some(format!("{error:#}"))),
        };
        let fields: Vec<PermissionField> = spec
            .fields
            .into_iter()
            .zip(values)
            .map(|(field, value)| PermissionField {
                id: field.id.into(),
                label: field.label.into(),
                description: field.description.into(),
                key: field.key.join("."),
                kind: field.kind,
                value: value.unwrap_or(Value::Null),
                yolo: field.yolo,
            })
            .collect();
        let yolo_fields: Vec<_> = fields.iter().filter(|field| field.yolo.is_some()).collect();
        let yolo = !yolo_fields.is_empty()
            && yolo_fields
                .iter()
                .all(|field| field.yolo.as_ref() == Some(&field.value));
        Ok(ClientPermissions {
            target: target.clone(),
            name: spec.name,
            exists: bytes.is_some(),
            path,
            format: spec.format,
            fields,
            yolo,
            notes: spec.notes.into_iter().map(Into::into).collect(),
            read_error,
        })
    }

    pub fn preview_permissions(&self, change: &PermissionChange) -> Result<ConfigPreview> {
        let spec = spec(&change.target)?;
        let path = self.paths.permissions_path(&change.target)?;
        let original = read_optional(&path)?;
        let before = String::from_utf8(original.clone().unwrap_or_default())
            .context("Configuration is not UTF-8")?;
        let after = render(&spec, &before, &change.values)?;
        let diff = unified_diff(&before, &after, &path);
        Ok(ConfigPreview {
            id: Uuid::new_v4().to_string(),
            target: change.target.clone(),
            path,
            before,
            after,
            diff,
            fingerprint: fingerprint(original.as_deref().unwrap_or(b"")),
            existed: original.is_some(),
        })
    }

    /// Writes a previewed permission change. As with [`ConfigManager::apply`],
    /// the preview comes from the webview, so the change is rendered again
    /// here and the write is refused unless it matches what was previewed.
    pub fn apply_permissions(
        &self,
        change: &PermissionChange,
        preview: &ConfigPreview,
    ) -> Result<ApplyResult> {
        let rendered = self.preview_permissions(change)?;
        if rendered.path != preview.path {
            bail!(
                "The preview targets {} but this client's settings are in {}; no file was written.",
                preview.path.display(),
                rendered.path.display()
            );
        }
        if rendered.fingerprint != preview.fingerprint {
            bail!(
                "The settings file changed after preview. Generate a new preview; no file was written."
            );
        }
        if rendered.after != preview.after {
            bail!(
                "The previewed change no longer matches these settings. Generate a new preview; no file was written."
            );
        }
        let result = self.write_with_backup(&rendered)?;
        if result.success {
            tracing::info!(client = %change.target.client_id, path = %rendered.path.display(), backup = ?result.backup_id, fields = ?change.values.keys().collect::<Vec<_>>(), "Applied permission settings");
        }
        Ok(result)
    }
}

fn user_target(client_id: &str, profile_id: Option<String>) -> ClientTarget {
    ClientTarget {
        client_id: client_id.into(),
        scope: Scope::User,
        workspace: None,
        profile_id,
    }
}

fn read_value(text: &str, format: ConfigFormat, key: &[&str]) -> Result<Option<Value>> {
    match format {
        ConfigFormat::Toml => {
            if text.trim().is_empty() {
                return Ok(None);
            }
            let document = text.parse::<toml_edit::DocumentMut>()?;
            let mut item = document.as_item();
            for part in key {
                match item.get(part) {
                    Some(next) => item = next,
                    None => return Ok(None),
                }
            }
            Ok(toml_value(item))
        }
        ConfigFormat::Json | ConfigFormat::Jsonc => json_patch::read_path(text, key),
    }
}

fn render(spec: &Spec, before: &str, values: &BTreeMap<String, Value>) -> Result<String> {
    for id in values.keys() {
        if !spec.fields.iter().any(|field| field.id == id) {
            bail!("{} has no setting named '{id}'", spec.name);
        }
    }
    let mut text = before.to_owned();
    // Field order, not map order, so the same change always renders the same.
    for field in &spec.fields {
        let Some(value) = values.get(field.id) else {
            continue;
        };
        let value = checked(field, value)?;
        if read_value(&text, spec.format, field.key)? == value {
            continue;
        }
        text = write_value(&text, spec.format, field.key, value.as_ref())?;
    }
    if text != before {
        for (key, default) in &spec.required {
            if read_value(&text, spec.format, key)?.is_none() {
                text = write_value(&text, spec.format, key, Some(default))?;
            }
        }
    }
    Ok(text)
}

/// The value to write for `field` (`None` removes it), or an error when it is
/// not one the client accepts.
fn checked(field: &FieldSpec, value: &Value) -> Result<Option<Value>> {
    if value.is_null() {
        return Ok(None);
    }
    let label = field.label;
    match &field.kind {
        PermissionKind::Choice { options } => {
            let text = value
                .as_str()
                .with_context(|| format!("{label} must be text"))?;
            if !options.iter().any(|option| option.value == text) {
                let valid: Vec<_> = options.iter().map(|option| option.value.as_str()).collect();
                bail!(
                    "'{text}' is not a valid {label} value; use one of: {}",
                    valid.join(", ")
                );
            }
            Ok(Some(value.clone()))
        }
        PermissionKind::Toggle => {
            value
                .as_bool()
                .with_context(|| format!("{label} must be true or false"))?;
            Ok(Some(value.clone()))
        }
        PermissionKind::List => {
            let items = value
                .as_array()
                .with_context(|| format!("{label} must be a list of rules"))?;
            let mut rules: Vec<Value> = vec![];
            for item in items {
                let rule = item
                    .as_str()
                    .with_context(|| format!("{label} rules must be text"))?
                    .trim();
                if rule.chars().any(char::is_control) {
                    bail!("{label} rules cannot contain line breaks or control characters");
                }
                if !rule.is_empty() && !rules.iter().any(|existing| existing == rule) {
                    rules.push(rule.into());
                }
            }
            Ok(Some(Value::Array(rules)))
        }
    }
}

fn write_value(
    text: &str,
    format: ConfigFormat,
    key: &[&str],
    value: Option<&Value>,
) -> Result<String> {
    match format {
        ConfigFormat::Json | ConfigFormat::Jsonc => json_patch::set_path(text, key, value),
        ConfigFormat::Toml => {
            let [key] = key else {
                bail!("Nested TOML settings are not supported");
            };
            let mut document = if text.trim().is_empty() {
                toml_edit::DocumentMut::new()
            } else {
                text.parse::<toml_edit::DocumentMut>()?
            };
            match value {
                None => {
                    document.remove(key);
                }
                Some(value) => {
                    let decor = document
                        .get(key)
                        .and_then(toml_edit::Item::as_value)
                        .map(|existing| existing.decor().clone());
                    let mut item = toml_edit::value(toml_from_json(value)?);
                    if let (Some(decor), Some(new)) = (decor, item.as_value_mut()) {
                        *new.decor_mut() = decor;
                    }
                    document[*key] = item;
                }
            }
            Ok(document.to_string())
        }
    }
}

fn toml_from_json(value: &Value) -> Result<toml_edit::Value> {
    Ok(match value {
        Value::String(text) => text.as_str().into(),
        Value::Bool(flag) => (*flag).into(),
        Value::Number(number) => number
            .as_i64()
            .context("Only whole numbers are supported")?
            .into(),
        Value::Array(items) => {
            let mut array = toml_edit::Array::new();
            for item in items {
                array.push(toml_from_json(item)?);
            }
            array.into()
        }
        _ => bail!("Unsupported TOML value"),
    })
}
