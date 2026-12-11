use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use mcp_switch_core::{
    KeyringSecrets,
    config::ConfigManager,
    import::parse_import,
    model::{ClientTarget, Scope, Server, Transport},
    paths::PathContext,
    permissions::{PermissionChange, PermissionKind},
    store::{DEFAULT_BACKUPS_PER_FILE, Store},
    tester,
};

#[derive(Parser)]
#[command(
    name = "mcp-switch",
    version,
    about = "Manage MCP servers without locking them to one client"
)]
struct Cli {
    /// Use this database instead of the default one shared with the desktop app
    #[arg(long, global = true)]
    database: Option<PathBuf>,
    #[arg(long, global = true, hide = true)]
    home: Option<PathBuf>,
    /// Print machine-readable JSON
    #[arg(long, global = true)]
    json: bool,
    /// Log diagnostics to stderr (-v info, -vv debug). RUST_LOG overrides this.
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    verbose: u8,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Add a stdio (--command) or Streamable HTTP (--url) server to the library
    Add {
        name: String,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        command: Option<String>,
        #[arg(trailing_var_arg = true)]
        args: Vec<String>,
    },
    /// Import servers from a config file (format detected automatically; `-` reads stdin)
    Import {
        file: PathBuf,
        /// Save the servers (without this, only show what would be imported)
        #[arg(long)]
        yes: bool,
        /// Overwrite library servers that have the same name
        #[arg(long)]
        replace: bool,
    },
    /// List servers in the library
    List,
    /// List supported clients and their config file paths
    Clients,
    /// Connect to a server, initialize MCP and list its tools
    Test {
        name: String,
        #[arg(long, default_value_t = 15)]
        timeout: u64,
    },
    /// Preview, or with --yes write, a server into client configs
    Apply {
        name: String,
        #[arg(long = "client", required = true)]
        clients: Vec<String>,
        #[arg(long)]
        workspace: Option<PathBuf>,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        yes: bool,
    },
    /// Show or change each client's permission (approval) settings, including YOLO mode
    Permissions {
        #[command(subcommand)]
        action: Option<PermissionAction>,
    },
    /// Restore a config file from a backup (the newest one if no ID is given)
    Rollback { backup_id: Option<String> },
    /// List, delete or prune config backups
    Backups {
        #[command(subcommand)]
        action: Option<BackupAction>,
    },
}

#[derive(Subcommand)]
enum PermissionAction {
    /// Show the current settings (user-level, or per project with --workspace)
    List {
        #[arg(long)]
        workspace: Option<PathBuf>,
    },
    /// Preview, or with --yes write, new settings for one client
    Set {
        /// claude-code, codex, copilot, cursor or vscode
        client: String,
        /// Turn YOLO mode on: skip the client's approval prompts
        #[arg(long, conflicts_with = "no_yolo")]
        yolo: bool,
        /// Turn YOLO mode off: return those settings to the client's default
        #[arg(long)]
        no_yolo: bool,
        /// FIELD=VALUE, e.g. defaultMode=acceptEdits or 'allow=["Bash(ls *)"]'. An empty VALUE resets the setting
        #[arg(long = "set", value_name = "FIELD=VALUE")]
        values: Vec<String>,
        /// Per-project settings for this workspace
        #[arg(long)]
        workspace: Option<PathBuf>,
        /// VS Code profile id
        #[arg(long)]
        profile: Option<String>,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum BackupAction {
    /// List backups, newest first
    List,
    /// Delete one backup
    Delete { backup_id: String },
    /// Keep only the newest backups of each config file
    Prune {
        #[arg(long, default_value_t = DEFAULT_BACKUPS_PER_FILE)]
        keep: usize,
    },
}

fn init_logging(verbose: u8) {
    let default = match verbose {
        0 => "warn",
        1 => "info",
        _ => "debug",
    };
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(default));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    init_logging(cli.verbose);
    let store = Store::open(database_path(cli.database)?)?;
    let paths = cli.home.map_or_else(PathContext::from_env, |home| {
        Ok(PathContext::with_home(home))
    })?;
    let manager = ConfigManager::new(store.clone(), paths.clone());
    let secrets = KeyringSecrets::default();
    match cli.command {
        Command::Add {
            name,
            url,
            command,
            args,
        } => {
            let transport = match (url, command) {
                (Some(url), None) => Transport::StreamableHttp {
                    url,
                    headers: BTreeMap::new(),
                },
                (None, Some(command)) => Transport::Stdio {
                    command,
                    args,
                    cwd: None,
                    env: BTreeMap::new(),
                },
                _ => anyhow::bail!("Specify exactly one of --url or --command"),
            };
            let mut server = Server::new(name, transport);
            store.save_server(&mut server, &secrets)?;
            output(cli.json, &server, || {
                println!("Saved {} ({})", server.name, server.id)
            });
        }
        Command::Import { file, yes, replace } => {
            let text = if file.as_os_str() == "-" {
                std::io::read_to_string(std::io::stdin()).context("Unable to read stdin")?
            } else {
                std::fs::read_to_string(&file)
                    .with_context(|| format!("Unable to read {}", file.display()))?
            };
            let mut preview = parse_import(&text)?;
            let library = store.list_servers(None)?;
            preview.mark_conflicts(&library);
            let mut report = vec![];
            for candidate in &mut preview.candidates {
                let action = if let Some(error) = &candidate.error {
                    format!("skip: {error}")
                } else if candidate.existing_id.is_some() && candidate.identical && !replace {
                    "skip: already in the library".into()
                } else if candidate.existing_id.is_some() && !replace {
                    "skip: name in use (use --replace to overwrite)".into()
                } else if !yes {
                    if candidate.existing_id.is_some() {
                        "would replace"
                    } else {
                        "would add"
                    }
                    .into()
                } else {
                    let mut server = candidate.server.clone();
                    let replacing = candidate.existing_id.clone();
                    if let Some(id) = &replacing
                        && let Some(existing) = library.iter().find(|s| &s.id == id)
                    {
                        server.id = existing.id.clone();
                        server.created_at = existing.created_at;
                    }
                    store.save_server(&mut server, &secrets)?;
                    candidate.server = server;
                    if replacing.is_some() {
                        "replaced"
                    } else {
                        "added"
                    }
                    .into()
                };
                report.push(serde_json::json!({
                    "name": candidate.server.name,
                    "source": candidate.source,
                    "action": action,
                    "warnings": candidate.warnings,
                }));
            }
            output(
                cli.json,
                &serde_json::json!({"format": preview.format, "servers": report}),
                || {
                    println!("Detected: {}", preview.format_label);
                    for line in &report {
                        println!(
                            "  {:<24} {}",
                            line["name"].as_str().unwrap_or(""),
                            line["action"].as_str().unwrap_or("")
                        );
                        for warning in line["warnings"].as_array().into_iter().flatten() {
                            println!("      ! {}", warning.as_str().unwrap_or(""));
                        }
                    }
                    if !yes {
                        println!("\nPreview only. Re-run with --yes to save to the library.");
                    }
                },
            );
        }
        Command::List => {
            let servers = store.list_servers(None)?;
            output(cli.json, &servers, || {
                for server in &servers {
                    println!(
                        "{:<24} {:<16} {}",
                        server.name,
                        if server.enabled {
                            "enabled"
                        } else {
                            "disabled"
                        },
                        server.id
                    )
                }
            });
        }
        Command::Clients => {
            let clients = paths.clients(None)?;
            output(cli.json, &clients, || {
                for client in &clients {
                    println!(
                        "{:<20} {:<9} {}",
                        client.id,
                        if client.detected { "detected" } else { "new" },
                        client.path.display()
                    )
                }
            });
        }
        Command::Test { name, timeout } => {
            let server = get(&store, &name)?;
            let resolved = store.resolve_server(&server, &secrets)?;
            let report = tester::test_connection(&resolved, Duration::from_secs(timeout)).await;
            if report.success {
                store.mark_test_passed(&server.id)?;
            }
            output(cli.json, &report, || {
                for line in &report.logs {
                    println!("{line}");
                }
                for line in &report.stderr {
                    eprintln!("stderr: {line}");
                }
                if let Some(error) = &report.error {
                    eprintln!("{error}");
                }
                for tool in &report.tools {
                    println!(
                        "{:<28} {}",
                        tool.name,
                        tool.description.as_deref().unwrap_or("")
                    );
                }
            });
            if !report.success {
                std::process::exit(2);
            }
        }
        Command::Apply {
            name,
            clients,
            workspace,
            dry_run,
            yes,
        } => {
            let server = get(&store, &name)?;
            let mut previews = vec![];
            for client in clients {
                let scope = if workspace.is_some() {
                    Scope::Workspace
                } else {
                    Scope::User
                };
                let target = ClientTarget {
                    client_id: client,
                    scope,
                    workspace: workspace.clone(),
                    profile_id: None,
                };
                previews.push(manager.preview(&server, target)?);
            }
            if dry_run || !yes {
                output(cli.json, &previews, || {
                    for preview in &previews {
                        println!("\n{}\n{}", preview.path.display(), preview.diff);
                    }
                });
                if !dry_run && !yes {
                    println!(
                        "\nPreview only. Re-run with --yes to apply, or --dry-run for an explicit dry run."
                    );
                }
            } else {
                let results = manager.apply_many(&server, &previews);
                let failed = results.iter().any(|result| !result.success);
                output(cli.json, &results, || {
                    for result in &results {
                        println!(
                            "{}: {}{}",
                            result.client_id,
                            if result.success { "applied" } else { "FAILED" },
                            result
                                .error
                                .as_deref()
                                .map(|e| format!(" — {e}"))
                                .unwrap_or_default()
                        );
                    }
                });
                if failed {
                    eprintln!(
                        "Partial apply: successful clients remain applied. Use the listed backup IDs to roll back individually."
                    );
                    std::process::exit(2);
                }
            }
        }
        Command::Permissions { action } => match action
            .unwrap_or(PermissionAction::List { workspace: None })
        {
            PermissionAction::List { workspace } => {
                let all = manager.permissions(workspace.as_deref())?;
                output(cli.json, &all, || {
                    for client in &all {
                        let id = client.target.profile_id.as_ref().map_or_else(
                            || client.target.client_id.clone(),
                            |profile| format!("{} --profile {profile}", client.target.client_id),
                        );
                        println!(
                            "\n{} ({id}){}\n  {}",
                            client.name,
                            if client.yolo { "  YOLO" } else { "" },
                            client.path.display()
                        );
                        if let Some(error) = &client.read_error {
                            println!("  unreadable: {error}");
                        }
                        for field in &client.fields {
                            let value = if field.value.is_null() {
                                "(client default)".to_owned()
                            } else {
                                field.value.to_string()
                            };
                            println!("  {:<24} {value}", field.id);
                        }
                    }
                });
            }
            PermissionAction::Set {
                client,
                yolo,
                no_yolo,
                values,
                workspace,
                profile,
                yes,
            } => {
                let target = ClientTarget {
                    client_id: client,
                    scope: if workspace.is_some() {
                        Scope::Workspace
                    } else {
                        Scope::User
                    },
                    workspace,
                    profile_id: profile,
                };
                let current = manager.client_permissions(&target)?;
                let mut change = PermissionChange {
                    target,
                    values: BTreeMap::new(),
                };
                if yolo || no_yolo {
                    let yolo_values = current.yolo_values(yolo);
                    if yolo_values.is_empty() {
                        anyhow::bail!("{} has no YOLO mode here", current.name);
                    }
                    change.values.extend(yolo_values);
                }
                for assignment in values {
                    let (id, raw) = assignment
                        .split_once('=')
                        .with_context(|| format!("Expected FIELD=VALUE, got '{assignment}'"))?;
                    let field = current
                        .fields
                        .iter()
                        .find(|field| field.id == id)
                        .with_context(|| {
                            let ids: Vec<_> = current
                                .fields
                                .iter()
                                .map(|field| field.id.as_str())
                                .collect();
                            format!(
                                "{} has no setting '{id}'; use one of: {}",
                                current.name,
                                ids.join(", ")
                            )
                        })?;
                    let value = if raw.is_empty() {
                        serde_json::Value::Null
                    } else if matches!(field.kind, PermissionKind::Choice { .. }) {
                        raw.into()
                    } else {
                        serde_json::from_str(raw).with_context(|| {
                            format!("'{id}' takes JSON, e.g. true or [\"rule\"]")
                        })?
                    };
                    change.values.insert(id.to_owned(), value);
                }
                if change.values.is_empty() {
                    anyhow::bail!("Nothing to change: pass --yolo, --no-yolo or --set FIELD=VALUE");
                }
                let preview = manager.preview_permissions(&change)?;
                if !yes {
                    output(cli.json, &preview, || {
                        println!("{}\n{}", preview.path.display(), preview.diff);
                        println!("\nPreview only. Re-run with --yes to write it.");
                    });
                } else {
                    let result = manager.apply_permissions(&change, &preview)?;
                    output(cli.json, &result, || match &result.error {
                        None => println!(
                            "Updated {} (backup {})",
                            result.path.display(),
                            result.backup_id.as_deref().unwrap_or("-")
                        ),
                        Some(error) => eprintln!("FAILED: {error}"),
                    });
                    if !result.success {
                        std::process::exit(2);
                    }
                }
            }
        },
        Command::Rollback { backup_id } => {
            let id = match backup_id {
                Some(id) => id,
                None => store
                    .list_backups()?
                    .first()
                    .context("No backups are available")?
                    .id
                    .clone(),
            };
            let path = store.rollback(&id)?;
            output(
                cli.json,
                &serde_json::json!({"backupId":id,"path":path}),
                || println!("Rolled back {} from backup {id}", path.display()),
            );
        }
        Command::Backups { action } => match action.unwrap_or(BackupAction::List) {
            BackupAction::List => {
                let backups = store.list_backups()?;
                output(cli.json, &backups, || {
                    if backups.is_empty() {
                        println!(
                            "No backups yet. They are created whenever a config file is written."
                        );
                    }
                    for backup in &backups {
                        println!(
                            "{}  {}  {:<16} {}",
                            backup.id,
                            backup.created_at.format("%Y-%m-%d %H:%M:%S"),
                            backup.client_id,
                            backup.path.display()
                        );
                    }
                });
            }
            BackupAction::Delete { backup_id } => {
                if !store.delete_backup(&backup_id)? {
                    anyhow::bail!("Backup {backup_id} was not found");
                }
                output(cli.json, &serde_json::json!({"deleted": backup_id}), || {
                    println!("Deleted backup {backup_id}")
                });
            }
            BackupAction::Prune { keep } => {
                let pruned = store.prune_backups(keep.max(1))?;
                output(cli.json, &serde_json::json!({"pruned": pruned}), || {
                    println!("Deleted {pruned} old backups")
                });
            }
        },
    }
    Ok(())
}

fn get(store: &Store, name: &str) -> Result<Server> {
    store
        .get_server_by_name(name)?
        .with_context(|| format!("Server '{name}' was not found"))
}

fn output<T: serde::Serialize>(json: bool, value: &T, text: impl FnOnce()) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(value).expect("JSON output")
        );
    } else {
        text();
    }
}

fn database_path(path: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(path) = path {
        return Ok(path);
    }
    let directories = directories::ProjectDirs::from("dev", "MCP Switch", "MCP Switch")
        .context("Unable to locate application data")?;
    let data_dir = directories.data_local_dir();
    std::fs::create_dir_all(data_dir)?;
    mcp_switch_core::store::make_private(data_dir)?;
    Ok(data_dir.join("switch.db"))
}
