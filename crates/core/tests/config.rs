use std::{collections::BTreeMap, path::PathBuf};

use mcp_switch_core::{
    MemorySecrets,
    config::ConfigManager,
    model::{ClientTarget, ConfigFormat, CustomAdapter, Scope, Server, Transport},
    paths::PathContext,
    store::Store,
};

fn jellyfish() -> Server {
    Server::new(
        "jellyfish",
        Transport::Stdio {
            command: "/Users/sage/Projects/Project_Management/.venv/bin/python".into(),
            args: vec!["/Users/sage/Projects/Project_Management/mcp_server.py".into()],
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
        "vscode",
    ] {
        let temporary = tempfile::tempdir().unwrap();
        let store = Store::in_memory().unwrap();
        let paths = PathContext::with_home(temporary.path().join("isolated-home"));
        let manager = ConfigManager::new(store.clone(), paths);
        let server = jellyfish();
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
        assert_eq!(
            command,
            "/Users/sage/Projects/Project_Management/.venv/bin/python"
        );
        assert_eq!(
            args,
            ["/Users/sage/Projects/Project_Management/mcp_server.py"]
        );
        let external_change = if client == "codex" {
            "# external change\n"
        } else {
            "// external change\n"
        };
        std::fs::write(&path, format!("{original}\n{external_change}")).unwrap();
        assert!(manager.drift(&server, client).unwrap().drifted, "{client}");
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
fn jellyfish_import_uses_only_custom_fixture_path() {
    let temporary = tempfile::tempdir().unwrap();
    let fixture = temporary.path().join("client-fixture.json");
    std::fs::write(
        &fixture,
        r#"{
        "mcpServers": {
            "jellyfish": {
                "command": "/Users/sage/Projects/Project_Management/.venv/bin/python",
                "args": ["/Users/sage/Projects/Project_Management/mcp_server.py"]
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
    let server = jellyfish();
    let target = ClientTarget {
        client_id: adapter.id,
        scope: Scope::User,
        workspace: None,
        profile_id: None,
    };
    let imported = manager.import_external(&server, &target).unwrap().unwrap();
    assert_eq!(imported.name, "jellyfish");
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
    let server = jellyfish();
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
