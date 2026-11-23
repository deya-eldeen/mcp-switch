use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::Duration,
};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use mcp_switch_core::{
    KeyringSecrets,
    config::ConfigManager,
    model::{ClientTarget, Scope, Server, Transport},
    paths::PathContext,
    store::Store,
    tester,
};

#[derive(Parser)]
#[command(
    name = "mcp-switch",
    version,
    about = "Manage MCP servers without locking them to one client"
)]
struct Cli {
    #[arg(long, global = true)]
    database: Option<PathBuf>,
    #[arg(long, global = true, hide = true)]
    home: Option<PathBuf>,
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Add {
        name: String,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        command: Option<String>,
        #[arg(trailing_var_arg = true)]
        args: Vec<String>,
    },
    List,
    Clients,
    Test {
        name: String,
        #[arg(long, default_value_t = 15)]
        timeout: u64,
    },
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
    Rollback {
        backup_id: Option<String>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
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
    Ok(directories.data_local_dir().join("switch.db"))
}

#[allow(dead_code)]
fn allowlist(values: &[String]) -> BTreeSet<String> {
    values.iter().cloned().collect()
}
