use std::{collections::BTreeMap, path::Path};

use mcp_switch_core::{
    config::ConfigManager,
    model::{ClientTarget, Scope},
    paths::PathContext,
    permissions::{ClientPermissions, PermissionChange},
    store::Store,
};
use serde_json::{Value, json};

fn manager(home: &Path) -> ConfigManager {
    ConfigManager::new(
        Store::in_memory().unwrap(),
        PathContext::with_home(home.join("isolated-home")),
    )
}

fn user(client_id: &str) -> ClientTarget {
    ClientTarget {
        client_id: client_id.into(),
        scope: Scope::User,
        workspace: None,
        profile_id: None,
    }
}

fn change(target: &ClientTarget, values: &[(&str, Value)]) -> PermissionChange {
    PermissionChange {
        target: target.clone(),
        values: values
            .iter()
            .map(|(id, value)| ((*id).to_owned(), value.clone()))
            .collect(),
    }
}

fn apply(manager: &ConfigManager, change: &PermissionChange) {
    let preview = manager.preview_permissions(change).unwrap();
    let result = manager.apply_permissions(change, &preview).unwrap();
    assert!(result.success, "{:?}", result.error);
    assert!(result.backup_id.is_some());
}

fn field<'a>(permissions: &'a ClientPermissions, id: &str) -> &'a Value {
    &permissions
        .fields
        .iter()
        .find(|field| field.id == id)
        .unwrap()
        .value
}

#[test]
fn yolo_round_trips_for_every_client_and_keeps_unrelated_settings() {
    for client in ["claude-code", "codex", "copilot", "cursor", "vscode"] {
        let temporary = tempfile::tempdir().unwrap();
        let manager = manager(temporary.path());
        let target = user(client);
        let path = manager.paths.permissions_path(&target).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = if client == "codex" {
            "# retain this comment\nmodel = \"gpt-5\"\n\n[mcp_servers.existing]\ncommand = \"existing-bin\"\n"
        } else if matches!(client, "vscode" | "copilot") {
            "{\n  // retain this comment\n  \"unrelated\": true\n}\n"
        } else {
            "{\n  \"unrelated\": true\n}\n"
        };
        std::fs::write(&path, original).unwrap();

        let before = manager.client_permissions(&target).unwrap();
        assert!(!before.yolo, "{client}");
        assert!(before.read_error.is_none(), "{client}");
        apply(
            &manager,
            &PermissionChange {
                target: target.clone(),
                values: before.yolo_values(true),
            },
        );

        let written = std::fs::read_to_string(&path).unwrap();
        let on = manager.client_permissions(&target).unwrap();
        assert!(on.yolo, "{client}: {written}");
        if client == "codex" {
            assert!(written.contains("# retain this comment\nmodel = \"gpt-5\""));
            assert!(written.contains("approval_policy = \"never\""));
            assert!(written.contains("sandbox_mode = \"danger-full-access\""));
            assert!(written.contains("[mcp_servers.existing]"));
            let approval = written.find("approval_policy").unwrap();
            assert!(approval < written.find("[mcp_servers").unwrap());
        } else {
            assert!(
                written.contains("\"unrelated\": true"),
                "{client}: {written}"
            );
            if matches!(client, "vscode" | "copilot") {
                assert!(written.contains("// retain this comment"));
            }
        }

        apply(
            &manager,
            &PermissionChange {
                target: target.clone(),
                values: on.yolo_values(false),
            },
        );
        let off = manager.client_permissions(&target).unwrap();
        assert!(!off.yolo, "{client}");
        let restored = std::fs::read_to_string(&path).unwrap();
        if client == "cursor" {
            // The Cursor CLI requires these, so they stay once added.
            assert_eq!(
                serde_json::from_str::<Value>(&restored).unwrap(),
                json!({"unrelated": true, "version": 1, "permissions": {"allow": [], "deny": []}})
            );
        } else {
            assert_eq!(restored, original, "{client}");
        }

        let backups = manager.store.list_backups().unwrap();
        assert_eq!(backups.len(), 2, "{client}");
        manager.store.rollback(&backups[1].id).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            original,
            "{client}"
        );
    }
}

#[test]
fn claude_code_rules_and_mode_are_written_to_settings_json() {
    let temporary = tempfile::tempdir().unwrap();
    let manager = manager(temporary.path());
    let target = user("claude-code");
    let path = manager.paths.permissions_path(&target).unwrap();
    assert!(path.ends_with(".claude/settings.json"));
    let preview = manager
        .preview_permissions(&change(
            &target,
            &[
                ("defaultMode", json!("acceptEdits")),
                (
                    "allow",
                    json!([
                        "  Bash(npm run test *) ",
                        "",
                        "mcp__github__*",
                        "mcp__github__*"
                    ]),
                ),
                ("deny", json!(["Read(./.env)"])),
            ],
        ))
        .unwrap();
    assert!(!preview.existed);
    assert_eq!(
        serde_json::from_str::<Value>(&preview.after).unwrap(),
        json!({"permissions": {
            "defaultMode": "acceptEdits",
            "allow": ["Bash(npm run test *)", "mcp__github__*"],
            "deny": ["Read(./.env)"],
        }})
    );
    assert!(!path.exists(), "previewing never writes");
    let change = change(&target, &[("defaultMode", json!("acceptEdits"))]);
    apply(&manager, &change);
    let permissions = manager.client_permissions(&target).unwrap();
    assert_eq!(field(&permissions, "defaultMode"), &json!("acceptEdits"));
    assert_eq!(field(&permissions, "allow"), &Value::Null);
}

#[test]
fn invalid_values_and_unknown_settings_are_refused() {
    let temporary = tempfile::tempdir().unwrap();
    let manager = manager(temporary.path());
    for (client, id, value) in [
        ("claude-code", "defaultMode", json!("yolo")),
        ("claude-code", "allow", json!("Bash")),
        ("claude-code", "allow", json!(["Bash(ls)\nmore"])),
        ("codex", "approvalPolicy", json!("untrusted")),
        ("vscode", "globalAutoApprove", json!("yes")),
        ("copilot", "notASetting", json!(true)),
    ] {
        let error = manager
            .preview_permissions(&change(&user(client), &[(id, value)]))
            .unwrap_err();
        assert!(!error.to_string().is_empty());
    }
    assert!(manager.client_permissions(&user("claude-desktop")).is_err());
}

#[test]
fn workspace_scope_never_offers_yolo() {
    let temporary = tempfile::tempdir().unwrap();
    let manager = manager(temporary.path());
    let workspace = temporary.path().join("project");
    let all = manager.permissions(Some(&workspace)).unwrap();
    let ids: Vec<_> = all
        .iter()
        .map(|item| item.target.client_id.as_str())
        .collect();
    assert_eq!(ids, ["claude-code", "cursor"]);
    for permissions in &all {
        assert!(permissions.fields.iter().all(|field| field.yolo.is_none()));
        assert!(permissions.path.starts_with(&workspace));
    }
    let claude = &all[0];
    assert!(claude.path.ends_with(".claude/settings.local.json"));
    let error = manager
        .preview_permissions(&change(
            &claude.target,
            &[("defaultMode", json!("bypassPermissions"))],
        ))
        .unwrap_err();
    assert!(error.to_string().contains("not a valid"));
    let mut codex = user("codex");
    codex.scope = Scope::Workspace;
    codex.workspace = Some(workspace.clone());
    assert!(manager.preview_permissions(&change(&codex, &[])).is_err());

    let cursor = &all[1];
    let preview = manager
        .preview_permissions(&change(&cursor.target, &[("allow", json!(["Shell(ls)"]))]))
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&preview.after).unwrap(),
        json!({"permissions": {"allow": ["Shell(ls)"], "deny": []}})
    );
}

#[test]
fn a_file_changed_after_preview_is_not_overwritten() {
    let temporary = tempfile::tempdir().unwrap();
    let manager = manager(temporary.path());
    let target = user("copilot");
    let change = change(&target, &[("defaultPermissionMode", json!("allow-all"))]);
    let preview = manager.preview_permissions(&change).unwrap();
    let path = manager.paths.permissions_path(&target).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "{\"theme\": \"dark\"}\n").unwrap();
    assert!(manager.apply_permissions(&change, &preview).is_err());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{\"theme\": \"dark\"}\n"
    );

    let preview = manager.preview_permissions(&change).unwrap();
    let mut tampered = preview.clone();
    tampered.after = "{\"defaultPermissionMode\": \"manual\"}".into();
    assert!(manager.apply_permissions(&change, &tampered).is_err());
    apply(&manager, &change);
    assert!(manager.client_permissions(&target).unwrap().yolo);
}

#[test]
fn unreadable_files_are_reported_not_fatal() {
    let temporary = tempfile::tempdir().unwrap();
    let manager = manager(temporary.path());
    let target = user("cursor");
    let path = manager.paths.permissions_path(&target).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "{ not json").unwrap();
    let permissions = manager.client_permissions(&target).unwrap();
    assert!(permissions.read_error.is_some());
    assert!(permissions.fields.iter().all(|field| field.value.is_null()));
    assert!(
        manager
            .preview_permissions(&change(&target, &[("approvalMode", json!("unrestricted"))]))
            .is_err()
    );
}

#[test]
fn vscode_profiles_have_their_own_settings_file() {
    let temporary = tempfile::tempdir().unwrap();
    let manager = manager(temporary.path());
    let user_settings = manager.paths.permissions_path(&user("vscode")).unwrap();
    let profile_dir = user_settings.parent().unwrap().join("profiles/abc123");
    std::fs::create_dir_all(&profile_dir).unwrap();
    let all = manager.permissions(None).unwrap();
    let profile = all
        .iter()
        .find(|item| item.target.profile_id.as_deref() == Some("abc123"))
        .unwrap();
    assert_eq!(profile.path, profile_dir.join("settings.json"));
    assert_eq!(profile.name, "VS Code profile abc123");
    let values: BTreeMap<_, _> = profile.yolo_values(true);
    assert_eq!(values.get("globalAutoApprove"), Some(&json!(true)));
}
