use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use crate::model::{ClientInfo, ClientTarget, ConfigFormat, CustomAdapter, Scope};

/// Ids of the clients MCP Switch supports out of the box. Custom adapters
/// cannot reuse them.
pub const BUILTIN_CLIENTS: &[&str] = &[
    "codex",
    "claude-code",
    "claude-desktop",
    "antigravity",
    "copilot",
    "cursor",
    "lm-studio",
    "rovo-cli",
    "vscode",
];

#[derive(Debug, Clone)]
pub struct PathContext {
    pub home: PathBuf,
    pub config_home: PathBuf,
    pub app_data: PathBuf,
    overrides: BTreeMap<String, PathBuf>,
}

impl PathContext {
    /// The real home directory, honoring `CODEX_HOME`, `CLAUDE_CONFIG_DIR`,
    /// `COPILOT_HOME`, `XDG_CONFIG_HOME` and `APPDATA`.
    pub fn from_env() -> Result<Self> {
        let home = directories::UserDirs::new()
            .context("Unable to determine home directory")?
            .home_dir()
            .to_path_buf();
        let mut overrides = BTreeMap::new();
        for key in [
            "CODEX_HOME",
            "CLAUDE_CONFIG_DIR",
            "COPILOT_HOME",
            "XDG_CONFIG_HOME",
            "APPDATA",
        ] {
            if let Some(value) = std::env::var_os(key) {
                overrides.insert(key.into(), PathBuf::from(value));
            }
        }
        Ok(Self::with_overrides(home, overrides))
    }

    /// An isolated home: every client path is inside `home`, whatever the
    /// environment says. Used by tests and the CLI's hidden `--home` option.
    pub fn with_home(home: PathBuf) -> Self {
        Self::with_overrides(home, BTreeMap::new())
    }

    pub fn with_overrides(home: PathBuf, overrides: BTreeMap<String, PathBuf>) -> Self {
        let config_home = overrides
            .get("XDG_CONFIG_HOME")
            .cloned()
            .unwrap_or_else(|| home.join(".config"));
        let app_data = overrides.get("APPDATA").cloned().unwrap_or_else(|| {
            #[cfg(target_os = "macos")]
            {
                home.join("Library/Application Support")
            }
            #[cfg(not(target_os = "macos"))]
            {
                config_home.clone()
            }
        });
        Self {
            home,
            config_home,
            app_data,
            overrides,
        }
    }

    pub fn clients(&self, workspace: Option<&Path>) -> Result<Vec<ClientInfo>> {
        let mut clients = vec![
            self.info(
                "codex",
                "Codex",
                self.codex_path(),
                ConfigFormat::Toml,
                true,
                true,
                Scope::User,
            ),
            self.info(
                "claude-code",
                "Claude Code",
                self.claude_code_path(),
                ConfigFormat::Json,
                true,
                false,
                Scope::User,
            ),
            self.info(
                "claude-desktop",
                "Claude Desktop",
                self.claude_desktop_path(),
                ConfigFormat::Json,
                false,
                false,
                Scope::User,
            ),
            self.info(
                "antigravity",
                "Antigravity",
                self.home.join(".gemini/config/mcp_config.json"),
                ConfigFormat::Json,
                true,
                false,
                Scope::User,
            ),
            self.info(
                "copilot",
                "GitHub Copilot",
                self.copilot_path(),
                ConfigFormat::Json,
                true,
                false,
                Scope::User,
            ),
            self.info(
                "cursor",
                "Cursor",
                self.home.join(".cursor/mcp.json"),
                ConfigFormat::Json,
                true,
                false,
                Scope::User,
            ),
            self.info(
                "lm-studio",
                "LM Studio",
                self.home.join(".lmstudio/mcp.json"),
                ConfigFormat::Json,
                false,
                false,
                Scope::User,
            ),
            self.info(
                "rovo-cli",
                "Rovo CLI",
                self.home.join(".rovo/mcp.json"),
                ConfigFormat::Json,
                false,
                false,
                Scope::User,
            ),
            self.info(
                "vscode",
                "VS Code",
                self.vscode_user_path(None),
                ConfigFormat::Jsonc,
                true,
                true,
                Scope::User,
            ),
        ];
        let profiles = self
            .vscode_user_path(None)
            .parent()
            .unwrap_or(Path::new("."))
            .join("profiles");
        if profiles.is_dir() {
            for entry in std::fs::read_dir(profiles)? {
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    continue;
                }
                let id = entry.file_name().to_string_lossy().into_owned();
                let mut profile = self.info(
                    "vscode",
                    "VS Code",
                    self.vscode_user_path(Some(&id)),
                    ConfigFormat::Jsonc,
                    true,
                    true,
                    Scope::User,
                );
                profile.name = format!("VS Code profile {id}");
                profile.profile_id = Some(id);
                clients.push(profile);
            }
        }
        if let Some(workspace) = workspace {
            for client in &mut clients {
                if client.supports_workspace {
                    client.path = self.path_for(
                        &ClientTarget {
                            client_id: client.id.clone(),
                            scope: Scope::Workspace,
                            workspace: Some(workspace.into()),
                            profile_id: client.profile_id.clone(),
                        },
                        &[],
                    )?;
                    client.scope = Scope::Workspace;
                }
            }
        }
        Ok(clients)
    }

    #[allow(clippy::too_many_arguments)]
    fn info(
        &self,
        id: &str,
        name: &str,
        path: PathBuf,
        format: ConfigFormat,
        supports_workspace: bool,
        supports_comments: bool,
        scope: Scope,
    ) -> ClientInfo {
        let detected = path.exists() || path.parent().is_some_and(Path::exists);
        ClientInfo {
            id: id.into(),
            name: name.into(),
            detected,
            path,
            format,
            supports_workspace,
            supports_comments,
            scope,
            profile_id: None,
        }
    }

    pub fn path_for(&self, target: &ClientTarget, custom: &[CustomAdapter]) -> Result<PathBuf> {
        if target.scope == Scope::User
            && !BUILTIN_CLIENTS.contains(&target.client_id.as_str())
            && let Some(adapter) = custom.iter().find(|item| item.id == target.client_id)
        {
            return Ok(adapter.path.clone());
        }
        match (target.client_id.as_str(), target.scope) {
            ("codex", Scope::User) => Ok(self.codex_path()),
            ("codex", Scope::Workspace) => Ok(workspace(target)?.join(".codex/config.toml")),
            ("claude-code", Scope::User) => Ok(self.claude_code_path()),
            ("claude-code", Scope::Workspace) => Ok(workspace(target)?.join(".mcp.json")),
            ("claude-desktop", Scope::User) => Ok(self.claude_desktop_path()),
            ("antigravity", Scope::User) => Ok(self.home.join(".gemini/config/mcp_config.json")),
            ("antigravity", Scope::Workspace) => {
                Ok(workspace(target)?.join(".agents/mcp_config.json"))
            }
            ("copilot", Scope::User) => Ok(self.copilot_path()),
            ("copilot", Scope::Workspace) => Ok(workspace(target)?.join(".mcp.json")),
            ("cursor", Scope::User) => Ok(self.home.join(".cursor/mcp.json")),
            ("cursor", Scope::Workspace) => Ok(workspace(target)?.join(".cursor/mcp.json")),
            ("lm-studio", Scope::User) => Ok(self.home.join(".lmstudio/mcp.json")),
            ("rovo-cli", Scope::User) => Ok(self.home.join(".rovo/mcp.json")),
            ("vscode", Scope::User) => Ok(self.vscode_user_path(target.profile_id.as_deref())),
            ("vscode", Scope::Workspace) => Ok(workspace(target)?.join(".vscode/mcp.json")),
            (id, Scope::User) => custom
                .iter()
                .find(|item| item.id == id)
                .map(|item| item.path.clone())
                .with_context(|| format!("Unknown client adapter: {id}")),
            _ => anyhow::bail!("This client does not support workspace scope"),
        }
    }

    /// The file holding a client's permission (approval) settings. For some
    /// clients this is not the file their MCP servers live in.
    pub fn permissions_path(&self, target: &ClientTarget) -> Result<PathBuf> {
        match (target.client_id.as_str(), target.scope) {
            ("codex", Scope::User) => Ok(self.codex_path()),
            ("claude-code", Scope::User) => Ok(self
                .overrides
                .get("CLAUDE_CONFIG_DIR")
                .cloned()
                .unwrap_or_else(|| self.home.join(".claude"))
                .join("settings.json")),
            ("claude-code", Scope::Workspace) => {
                Ok(workspace(target)?.join(".claude/settings.local.json"))
            }
            ("copilot", Scope::User) => Ok(self
                .overrides
                .get("COPILOT_HOME")
                .cloned()
                .unwrap_or_else(|| self.home.join(".copilot"))
                .join("settings.json")),
            ("cursor", Scope::User) => Ok(self.home.join(".cursor/cli-config.json")),
            ("cursor", Scope::Workspace) => Ok(workspace(target)?.join(".cursor/cli.json")),
            ("vscode", Scope::User) => Ok(self
                .vscode_user_path(target.profile_id.as_deref())
                .with_file_name("settings.json")),
            (id, Scope::User) => anyhow::bail!("Permission settings are not available for {id}"),
            (id, Scope::Workspace) => {
                anyhow::bail!("Permission settings for {id} cannot be set per workspace")
            }
        }
    }

    /// VS Code profile ids found on disk.
    pub fn vscode_profiles(&self) -> Result<Vec<String>> {
        let profiles = self
            .vscode_user_path(None)
            .parent()
            .unwrap_or(Path::new("."))
            .join("profiles");
        let mut ids = vec![];
        if profiles.is_dir() {
            for entry in std::fs::read_dir(profiles)? {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    ids.push(entry.file_name().to_string_lossy().into_owned());
                }
            }
        }
        ids.sort();
        Ok(ids)
    }

    pub fn format_for(&self, client_id: &str, custom: &[CustomAdapter]) -> Result<ConfigFormat> {
        Ok(match client_id {
            "codex" => ConfigFormat::Toml,
            "vscode" => ConfigFormat::Jsonc,
            "claude-code" | "claude-desktop" | "antigravity" | "copilot" | "cursor"
            | "lm-studio" | "rovo-cli" => ConfigFormat::Json,
            id => {
                custom
                    .iter()
                    .find(|item| item.id == id)
                    .context("Unknown client adapter")?
                    .format
            }
        })
    }

    fn codex_path(&self) -> PathBuf {
        self.overrides
            .get("CODEX_HOME")
            .cloned()
            .unwrap_or_else(|| self.home.join(".codex"))
            .join("config.toml")
    }

    fn claude_code_path(&self) -> PathBuf {
        self.overrides
            .get("CLAUDE_CONFIG_DIR")
            .cloned()
            .unwrap_or_else(|| self.home.clone())
            .join(".claude.json")
    }

    fn claude_desktop_path(&self) -> PathBuf {
        #[cfg(target_os = "windows")]
        {
            self.app_data.join("Claude/claude_desktop_config.json")
        }
        #[cfg(not(target_os = "windows"))]
        {
            self.app_data.join("Claude/claude_desktop_config.json")
        }
    }

    fn copilot_path(&self) -> PathBuf {
        self.overrides
            .get("COPILOT_HOME")
            .cloned()
            .unwrap_or_else(|| self.home.join(".copilot"))
            .join("mcp-config.json")
    }

    fn vscode_user_path(&self, profile: Option<&str>) -> PathBuf {
        let user = self.app_data.join("Code/User");
        profile.map_or_else(
            || user.join("mcp.json"),
            |id| user.join("profiles").join(id).join("mcp.json"),
        )
    }
}

fn workspace(target: &ClientTarget) -> Result<&Path> {
    let workspace = target
        .workspace
        .as_deref()
        .context("Workspace scope requires an explicit workspace path")?;
    if !workspace.is_absolute() {
        anyhow::bail!("The workspace path must be absolute");
    }
    Ok(workspace)
}
