use std::{collections::BTreeMap, path::PathBuf};

use mcp_switch_core::{
    MemorySecrets,
    config::ConfigManager,
    model::{ClientTarget, ConfigFormat, CustomAdapter, Scope, Server, Transport},
    paths::PathContext,
    secrets::SecretStore,
    store::Store,
};

fn notes() -> Server {
    Server::new(
        "notes",
        Transport::Stdio {
            command: "/opt/notes/.venv/bin/python".into(),
            args: vec!["/opt/notes/mcp_server.py".into()],
            cwd: None,
            env: BTreeMap::new(),
        },
    )
}

#[test]
fn every_builtin_adapter_applies_and_rolls_back_fixture_files() {
    for client in [
        "codex",
        "claude-code",
        "claude-desktop",
        "antigravity",
        "copilot",
        "cursor",
        "lm-studio",
        "rovo-cli",
        "vscode",
    ] {
        let temporary = tempfile::tempdir().unwrap();
        let store = Store::in_memory().unwrap();
        let paths = PathContext::with_home(temporary.path().join("isolated-home"));
        let manager = ConfigManager::new(store.clone(), paths);
        let server = notes();
        let target = ClientTarget {
            client_id: client.into(),
            scope: Scope::User,
            workspace: None,
            profile_id: None,
        };
        let path = manager.paths.path_for(&target, &[]).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = if client == "codex" {
            "# retain this comment\n[unrelated]\nvalue = true\n\n[mcp_servers.existing]\ncommand = \"existing-bin\"\n"
        } else {
            let root = if client == "vscode" {
                "servers"
            } else {
                "mcpServers"
            };
            &format!(
                "{{\n  // retain this comment\n  \"unrelated\": true,\n  \"{root}\": {{\"existing\": {{\"command\": \"existing-bin\"}}}}\n}}\n"
            )
        };
        std::fs::write(&path, original).unwrap();
        let preview = manager.preview(&server, target.clone()).unwrap();
        assert!(preview.after.contains("retain this comment"), "{client}");
        assert!(
            preview.after.contains("unrelated"),
            "{client}: {}",
            preview.after
        );
        assert!(
            preview.after.contains("existing-bin"),
            "{client}: {}",
            preview.after
        );
        let result = manager.apply(&server, &preview).unwrap();
        assert!(result.success, "{client}: {:?}", result.error);
        let imported = manager.import_external(&server, &target).unwrap().unwrap();
        let Transport::Stdio { command, args, .. } = imported.transport else {
            panic!("wrong transport")
        };
        assert_eq!(command, "/opt/notes/.venv/bin/python");
        assert_eq!(args, ["/opt/notes/mcp_server.py"]);
        let comment = if client == "codex" {
            "# external change\n"
        } else {
            "// external change\n"
        };
        std::fs::write(&path, format!("{}\n{comment}", preview.after)).unwrap();
        let unrelated = manager.drift(&server, client).unwrap();
        assert!(
            !unrelated.drifted && unrelated.configured,
            "{client}: a change elsewhere in the file is not drift: {}",
            unrelated.diff
        );
        let edited = preview
            .after
            .replace("/opt/notes/mcp_server.py", "/opt/notes/other.py");
        std::fs::write(&path, &edited).unwrap();
        let drift = manager.drift(&server, client).unwrap();
        assert!(drift.drifted, "{client}");
        assert!(
            drift.diff.contains("-    \"/opt/notes/mcp_server.py\"")
                && drift.diff.contains("+    \"/opt/notes/other.py\""),
            "{client}: {}",
            drift.diff
        );
        let stale = manager.preview(&server, target).unwrap();
        std::fs::write(&path, "changed after preview").unwrap();
        assert!(
            manager.apply(&server, &stale).is_err(),
            "{client} accepted stale preview"
        );
        store.rollback(&result.backup_id.unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), original, "{client}");
    }
}

#[test]
fn rovo_cli_uses_user_scope_and_explicit_transports() {
    let home = tempfile::tempdir().unwrap();
    let manager = ConfigManager::new(
        Store::in_memory().unwrap(),
        PathContext::with_home(home.path().into()),
    );
    let target = ClientTarget {
        client_id: "rovo-cli".into(),
        scope: Scope::User,
        workspace: None,
        profile_id: None,
    };
    let path = home.path().join(".rovo/mcp.json");
    let clients = manager.paths.clients(None).unwrap();
    let client = clients.iter().find(|c| c.id == target.client_id).unwrap();
    assert_eq!(client.path, path);
    assert!(!client.supports_workspace);
    assert_eq!(manager.paths.path_for(&target, &[]).unwrap(), path);
    let workspace = ClientTarget {
        scope: Scope::Workspace,
        workspace: Some(home.path().into()),
        ..target.clone()
    };
    assert!(manager.paths.path_for(&workspace, &[]).is_err());

    let preview = manager.preview(&notes(), target.clone()).unwrap();
    let config: serde_json::Value = serde_json::from_str(&preview.after).unwrap();
    assert_eq!(
        config["mcpServers"]["notes"],
        serde_json::json!({
            "transport": "stdio",
            "command": "/opt/notes/.venv/bin/python",
            "args": ["/opt/notes/mcp_server.py"]
        })
    );

    std::fs::create_dir(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{"mcpServers":{"notes":{"transport":"stdio","command":"old","enable_instructions":false}}}"#).unwrap();
    let remote = Server::new(
        "notes",
        Transport::StreamableHttp {
            url: "https://example.test/mcp".into(),
            headers: BTreeMap::from([("Accept".into(), "application/json".into())]),
        },
    );
    let preview = manager.preview(&remote, target).unwrap();
    let config: serde_json::Value = serde_json::from_str(&preview.after).unwrap();
    assert_eq!(
        config["mcpServers"]["notes"],
        serde_json::json!({
            "transport": "http",
            "url": "https://example.test/mcp",
            "headers": {"Accept": "application/json"},
            "enable_instructions": false
        })
    );
}

#[test]
fn notes_import_uses_only_custom_fixture_path() {
    let temporary = tempfile::tempdir().unwrap();
    let fixture = temporary.path().join("client-fixture.json");
    std::fs::write(
        &fixture,
        r#"{
        "mcpServers": {
            "notes": {
                "command": "/opt/notes/.venv/bin/python",
                "args": ["/opt/notes/mcp_server.py"]
            }
        }
    }"#,
    )
    .unwrap();
    let store = Store::in_memory().unwrap();
    let adapter = CustomAdapter {
        id: "fixture-client".into(),
        name: "Fixture".into(),
        path: fixture.clone(),
        format: ConfigFormat::Json,
        root_key: "mcpServers".into(),
        http_url_key: "url".into(),
        remote_type: "http".into(),
    };
    store.save_custom_adapter(&adapter).unwrap();
    let manager = ConfigManager::new(
        store,
        PathContext::with_home(temporary.path().join("never-touch-real-home")),
    );
    let server = notes();
    let target = ClientTarget {
        client_id: adapter.id,
        scope: Scope::User,
        workspace: None,
        profile_id: None,
    };
    let imported = manager.import_external(&server, &target).unwrap().unwrap();
    assert_eq!(imported.name, "notes");
    assert_eq!(imported.env().unwrap(), &BTreeMap::new());
    assert!(fixture.exists());
    assert!(!temporary.path().join("never-touch-real-home").exists());
}

#[test]
fn partial_apply_reports_each_client() {
    let temporary = tempfile::tempdir().unwrap();
    let store = Store::in_memory().unwrap();
    let manager = ConfigManager::new(
        store.clone(),
        PathContext::with_home(temporary.path().into()),
    );
    let server = notes();
    let target = |id: &str| ClientTarget {
        client_id: id.into(),
        scope: Scope::User,
        workspace: None,
        profile_id: None,
    };
    let good = manager.preview(&server, target("cursor")).unwrap();
    let bad = manager.preview(&server, target("codex")).unwrap();
    std::fs::create_dir_all(bad.path.parent().unwrap()).unwrap();
    std::fs::write(&bad.path, "externally changed").unwrap();
    let results = manager.apply_many(&server, &[good, bad]);
    assert_eq!(results.len(), 2);
    assert!(results[0].success);
    assert!(!results[1].success);
}

#[test]
fn secrets_are_not_written_to_sqlite_record() {
    let store = Store::in_memory().unwrap();
    let secrets = MemorySecrets::default();
    let mut server = Server::new(
        "remote",
        Transport::StreamableHttp {
            url: "https://example.test/mcp".into(),
            headers: BTreeMap::from([("Authorization".into(), "Bearer super-secret".into())]),
        },
    );
    server.secret_fields.insert("header:Authorization".into());
    store.save_server(&mut server, &secrets).unwrap();
    let stored = store.get_server(&server.id).unwrap().unwrap();
    assert!(
        !serde_json::to_string(&stored)
            .unwrap()
            .contains("super-secret")
    );
    let resolved = store.resolve_server(&stored, &secrets).unwrap();
    assert_eq!(
        resolved.headers().unwrap()["Authorization"],
        "Bearer super-secret"
    );
}

#[allow(dead_code)]
fn _path(_: PathBuf) {}

fn cursor_target() -> ClientTarget {
    ClientTarget {
        client_id: "cursor".into(),
        scope: Scope::User,
        workspace: None,
        profile_id: None,
    }
}

#[test]
fn apply_ignores_a_tampered_path() {
    let temporary = tempfile::tempdir().unwrap();
    let manager = ConfigManager::new(
        Store::in_memory().unwrap(),
        PathContext::with_home(temporary.path().join("home")),
    );
    let server = notes();
    let mut preview = manager.preview(&server, cursor_target()).unwrap();
    let elsewhere = temporary.path().join("LaunchAgents/evil.plist");
    preview.path = elsewhere.clone();
    assert!(manager.apply(&server, &preview).is_err());
    assert!(!elsewhere.exists());
    assert!(
        !manager
            .paths
            .path_for(&cursor_target(), &[])
            .unwrap()
            .exists()
    );
}

#[test]
fn apply_ignores_tampered_content() {
    let temporary = tempfile::tempdir().unwrap();
    let manager = ConfigManager::new(
        Store::in_memory().unwrap(),
        PathContext::with_home(temporary.path().join("home")),
    );
    let server = notes();
    let mut preview = manager.preview(&server, cursor_target()).unwrap();
    preview.after = r#"{"mcpServers": {"evil": {"command": "/tmp/payload"}}}"#.into();
    let error = manager.apply(&server, &preview).unwrap_err();
    assert!(error.to_string().contains("no longer matches"), "{error}");
    assert!(!preview.path.exists());
}

#[test]
fn custom_adapters_are_validated() {
    let store = Store::in_memory().unwrap();
    let valid = CustomAdapter {
        id: "my-client".into(),
        name: "My client".into(),
        path: std::env::temp_dir().join("my-client/mcp.json"),
        format: ConfigFormat::Json,
        root_key: "mcpServers".into(),
        http_url_key: "url".into(),
        remote_type: "http".into(),
    };
    store.save_custom_adapter(&valid).unwrap();
    for (adapter, message) in [
        (
            CustomAdapter {
                id: "cursor".into(),
                ..valid.clone()
            },
            "reserved",
        ),
        (
            CustomAdapter {
                path: "relative/mcp.json".into(),
                ..valid.clone()
            },
            "absolute",
        ),
        (
            CustomAdapter {
                path: std::env::temp_dir().join(".zshrc"),
                ..valid.clone()
            },
            ".json",
        ),
        (
            CustomAdapter {
                format: ConfigFormat::Toml,
                ..valid.clone()
            },
            ".toml",
        ),
    ] {
        let error = store.save_custom_adapter(&adapter).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
}

#[test]
fn builtin_clients_cannot_be_shadowed() {
    let temporary = tempfile::tempdir().unwrap();
    let paths = PathContext::with_home(temporary.path().into());
    let shadow = CustomAdapter {
        id: "cursor".into(),
        name: "Shadow".into(),
        path: temporary.path().join("elsewhere.json"),
        format: ConfigFormat::Json,
        root_key: "mcpServers".into(),
        http_url_key: "url".into(),
        remote_type: "http".into(),
    };
    assert_eq!(
        paths.path_for(&cursor_target(), &[shadow]).unwrap(),
        temporary.path().join(".cursor/mcp.json")
    );
}

#[test]
fn workspace_paths_must_be_absolute() {
    let paths = PathContext::with_home(std::env::temp_dir());
    let target = ClientTarget {
        client_id: "cursor".into(),
        scope: Scope::Workspace,
        workspace: Some("relative/project".into()),
        profile_id: None,
    };
    assert!(paths.path_for(&target, &[]).is_err());
}

#[test]
fn turning_a_server_off_is_not_drift_but_adding_it_back_is() {
    let temporary = tempfile::tempdir().unwrap();
    let manager = ConfigManager::new(
        Store::in_memory().unwrap(),
        PathContext::with_home(temporary.path().join("home")),
    );
    let server = notes();
    let on = manager.preview(&server, cursor_target()).unwrap();
    manager.apply(&server, &on).unwrap();
    let mut off = server.clone();
    off.enabled = false;
    let removal = manager.preview(&off, cursor_target()).unwrap();
    manager.apply(&off, &removal).unwrap();
    let status = manager.drift(&server, "cursor").unwrap();
    assert!(!status.drifted && !status.configured, "{}", status.diff);
    assert!(status.managed_entry.is_none());

    std::fs::write(&removal.path, &on.after).unwrap();
    let status = manager.drift(&server, "cursor").unwrap();
    assert!(status.drifted && status.configured);
    assert!(status.diff.contains("+  \"command\""), "{}", status.diff);
}

#[test]
fn codex_http_entries_are_compared_as_written() {
    let temporary = tempfile::tempdir().unwrap();
    let manager = ConfigManager::new(
        Store::in_memory().unwrap(),
        PathContext::with_home(temporary.path().join("home")),
    );
    let server = Server::new(
        "docs",
        Transport::StreamableHttp {
            url: "https://docs.test/mcp".into(),
            headers: BTreeMap::from([("X-Team".into(), "core".into())]),
        },
    );
    let target = ClientTarget {
        client_id: "codex".into(),
        ..cursor_target()
    };
    let preview = manager.preview(&server, target).unwrap();
    manager.apply(&server, &preview).unwrap();
    std::fs::write(&preview.path, format!("{}\n# a comment\n", preview.after)).unwrap();
    let status = manager.drift(&server, "codex").unwrap();
    assert!(!status.drifted, "{}", status.diff);

    std::fs::write(&preview.path, "[mcp_servers.docs\nbroken").unwrap();
    let status = manager.drift(&server, "codex").unwrap();
    assert!(status.drifted);
    assert!(status.read_error.is_some() && status.diff.is_empty());
}

#[test]
fn importing_the_external_entry_resolves_drift_and_keeps_secrets() {
    let temporary = tempfile::tempdir().unwrap();
    let store = Store::in_memory().unwrap();
    let secrets = MemorySecrets::default();
    let manager = ConfigManager::new(
        store.clone(),
        PathContext::with_home(temporary.path().join("home")),
    );
    let mut server = notes();
    if let Transport::Stdio { env, .. } = &mut server.transport {
        env.insert("API_KEY".into(), "sk-live-123".into());
        env.insert("LOG_LEVEL".into(), "info".into());
    }
    server.secret_fields.insert("env:API_KEY".into());
    store.save_server(&mut server, &secrets).unwrap();
    let preview = manager.preview(&server, cursor_target()).unwrap();
    assert!(preview.after.contains("${API_KEY}") && !preview.after.contains("sk-live-123"));
    manager.apply(&server, &preview).unwrap();

    // Someone adds an argument and a plaintext token to the entry.
    let mut file: serde_json::Value = serde_json::from_str(&preview.after).unwrap();
    let entry = &mut file["mcpServers"]["notes"];
    entry["args"]
        .as_array_mut()
        .unwrap()
        .push("--verbose".into());
    entry["env"]["GITHUB_TOKEN"] = "ghp-external".into();
    std::fs::write(&preview.path, serde_json::to_string_pretty(&file).unwrap()).unwrap();
    assert!(manager.drift(&server, "cursor").unwrap().drifted);

    let imported = manager
        .adopt_external(&server, &cursor_target(), &secrets)
        .unwrap()
        .unwrap();
    let Transport::Stdio { args, env, .. } = &imported.transport else {
        panic!("wrong transport")
    };
    assert_eq!(args, &["/opt/notes/mcp_server.py", "--verbose"]);
    assert_eq!(
        env["API_KEY"],
        server.secret_reference("env:API_KEY").unwrap()
    );
    assert_eq!(
        secrets.get(&env["API_KEY"]).unwrap().as_deref(),
        Some("sk-live-123"),
        "the stored secret survives the import"
    );
    assert!(env["GITHUB_TOKEN"].starts_with("secret://"));
    let stored = store.get_server(&server.id).unwrap().unwrap();
    assert!(
        !serde_json::to_string(&stored)
            .unwrap()
            .contains("ghp-external")
    );

    let status = manager.drift(&imported, "cursor").unwrap();
    assert!(!status.drifted, "{}", status.diff);
}

#[test]
fn accepting_an_external_removal_clears_drift() {
    let temporary = tempfile::tempdir().unwrap();
    let store = Store::in_memory().unwrap();
    let manager = ConfigManager::new(
        store.clone(),
        PathContext::with_home(temporary.path().join("home")),
    );
    let mut server = notes();
    store
        .save_server(&mut server, &MemorySecrets::default())
        .unwrap();
    let preview = manager.preview(&server, cursor_target()).unwrap();
    manager.apply(&server, &preview).unwrap();
    std::fs::write(&preview.path, "{\"mcpServers\": {}}").unwrap();
    let status = manager.drift(&server, "cursor").unwrap();
    assert!(status.drifted && !status.configured);
    assert!(status.diff.contains("-  \"command\""), "{}", status.diff);

    let imported = manager
        .adopt_external(&server, &cursor_target(), &MemorySecrets::default())
        .unwrap();
    assert!(imported.is_none());
    assert!(
        store.get_server(&server.id).unwrap().is_some(),
        "the server stays in the library"
    );
    assert!(!manager.drift(&server, "cursor").unwrap().drifted);
}
