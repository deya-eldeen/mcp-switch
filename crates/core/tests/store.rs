use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use mcp_switch_core::{
    MemorySecrets,
    model::{GatewayClient, Server, Transport},
    store::{SCHEMA_VERSION, Store},
};

/// The schema shipped in v0.1.0, which had no `user_version` tracking.
const V0_1_0_SCHEMA: &str = "
    PRAGMA foreign_keys = ON;
    CREATE TABLE servers (id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE,
        enabled INTEGER NOT NULL, config TEXT NOT NULL, created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL, last_test_passed_at TEXT);
    CREATE INDEX servers_name ON servers(name);
    CREATE TABLE applied_configs (server_id TEXT NOT NULL, client_id TEXT NOT NULL,
        scope TEXT NOT NULL, path TEXT NOT NULL, fingerprint TEXT NOT NULL, entry TEXT NOT NULL,
        applied_at TEXT NOT NULL, PRIMARY KEY(server_id, client_id, scope, path));
    CREATE TABLE backups (id TEXT PRIMARY KEY, client_id TEXT NOT NULL, path TEXT NOT NULL,
        backup_path TEXT, created_at TEXT NOT NULL, existed INTEGER NOT NULL);
    CREATE TABLE custom_adapters (id TEXT PRIMARY KEY, config TEXT NOT NULL);
    CREATE TABLE gateway_clients (id TEXT PRIMARY KEY, config TEXT NOT NULL);
";

fn stdio(name: &str) -> Server {
    Server::new(
        name,
        Transport::Stdio {
            command: "/usr/bin/true".into(),
            args: vec![],
            cwd: None,
            env: BTreeMap::new(),
        },
    )
}

#[test]
fn upgrades_a_v0_1_0_database_and_keeps_its_data() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("switch.db");
    let server = stdio("legacy");
    {
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection.execute_batch(V0_1_0_SCHEMA).unwrap();
        connection
            .execute(
                "INSERT INTO servers(id,name,enabled,config,created_at,updated_at) VALUES(?1,?2,1,?3,?4,?4)",
                rusqlite::params![
                    server.id,
                    server.name,
                    serde_json::to_string(&server).unwrap(),
                    server.created_at.to_rfc3339()
                ],
            )
            .unwrap();
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(
        store.get_server(&server.id).unwrap().unwrap().name,
        "legacy"
    );
    let backups: Vec<_> = std::fs::read_dir(temporary.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".bak"))
        .collect();
    assert_eq!(backups.len(), 1, "expected a pre-migration database backup");
    drop(store);
    // Reopening an up-to-date database neither migrates nor backs up again.
    Store::open(&path).unwrap();
    let count = std::fs::read_dir(temporary.path())
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".bak")
        })
        .count();
    assert_eq!(count, 1);
}

#[test]
fn fresh_database_is_created_at_current_version_without_backup() {
    let temporary = tempfile::tempdir().unwrap();
    let store = Store::open(temporary.path().join("switch.db")).unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    assert!(!std::fs::read_dir(temporary.path()).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".bak")
    }));
}

#[test]
fn refuses_a_database_from_a_newer_version() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("switch.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    let error = Store::open(&path).err().expect("newer schema was accepted");
    assert!(error.to_string().contains("newer version"), "{error}");
}

#[test]
fn lists_gateway_clients_by_name() {
    let store = Store::in_memory().unwrap();
    for name in ["zed", "Alpha"] {
        store
            .save_gateway_client(&GatewayClient {
                id: uuid::Uuid::new_v4().to_string(),
                name: name.into(),
                token_reference: "secret://gateway/x/token".into(),
                allowed_tools: BTreeSet::new(),
            })
            .unwrap();
    }
    let names: Vec<_> = store
        .gateway_clients()
        .unwrap()
        .into_iter()
        .map(|client| client.name)
        .collect();
    assert_eq!(names, ["Alpha", "zed"]);
}

fn backup_files(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|entries| entries.count())
        .unwrap_or(0)
}

#[test]
fn keeps_only_the_newest_backups_per_file() {
    let temporary = tempfile::tempdir().unwrap();
    let store = Store::open(temporary.path().join("switch.db"))
        .unwrap()
        .with_backup_retention(3);
    let config = temporary.path().join("client.json");
    let other = temporary.path().join("other.json");
    let mut ids = vec![];
    for version in 0..5 {
        let content = format!("{{\"version\":{version}}}");
        ids.push(
            store
                .create_backup("cursor", &config, Some(content.as_bytes()))
                .unwrap()
                .id,
        );
    }
    store.create_backup("codex", &other, Some(b"x")).unwrap();
    let backups = store.list_backups().unwrap();
    let kept: Vec<_> = backups
        .iter()
        .filter(|backup| backup.path == config)
        .map(|backup| backup.id.clone())
        .collect();
    assert_eq!(kept, [ids[4].clone(), ids[3].clone(), ids[2].clone()]);
    assert_eq!(backups.len(), 4, "other files' backups are untouched");
    assert_eq!(backup_files(&temporary.path().join("backups")), 4);

    // The oldest kept backup still restores.
    store.rollback(&ids[2]).unwrap();
    assert_eq!(std::fs::read_to_string(&config).unwrap(), "{\"version\":2}");

    assert_eq!(store.prune_backups(1).unwrap(), 2);
    assert_eq!(store.list_backups().unwrap().len(), 2);
    assert_eq!(backup_files(&temporary.path().join("backups")), 2);
}

#[test]
fn delete_backup_removes_record_and_file() {
    let temporary = tempfile::tempdir().unwrap();
    let store = Store::open(temporary.path().join("switch.db")).unwrap();
    let backup = store
        .create_backup("cursor", &temporary.path().join("c.json"), Some(b"{}"))
        .unwrap();
    assert!(store.delete_backup(&backup.id).unwrap());
    assert!(!store.delete_backup(&backup.id).unwrap());
    assert!(store.list_backups().unwrap().is_empty());
    assert_eq!(backup_files(&temporary.path().join("backups")), 0);
}

#[test]
fn rollback_of_a_file_that_did_not_exist_removes_it() {
    let temporary = tempfile::tempdir().unwrap();
    let store = Store::open(temporary.path().join("switch.db")).unwrap();
    let config = temporary.path().join("new.json");
    let backup = store.create_backup("cursor", &config, None).unwrap();
    std::fs::write(&config, "{\"written\":true}").unwrap();
    store.rollback(&backup.id).unwrap();
    assert!(!config.exists());
    // Rolling back again when the file is already gone is not an error.
    store.rollback(&backup.id).unwrap();
}

#[test]
fn rollback_reports_a_missing_backup_file() {
    let temporary = tempfile::tempdir().unwrap();
    let store = Store::open(temporary.path().join("switch.db")).unwrap();
    let config = temporary.path().join("c.json");
    let backup = store.create_backup("cursor", &config, Some(b"{}")).unwrap();
    for entry in std::fs::read_dir(temporary.path().join("backups")).unwrap() {
        std::fs::remove_file(entry.unwrap().path()).unwrap();
    }
    let error = store.rollback(&backup.id).unwrap_err();
    assert!(format!("{error:#}").contains("missing"), "{error:#}");
    assert!(!config.exists(), "nothing was written");
    assert!(store.rollback("no-such-backup").is_err());
}

#[test]
fn env_secrets_round_trip_and_missing_secrets_are_reported() {
    let store = Store::in_memory().unwrap();
    let secrets = MemorySecrets::default();
    let mut server = Server::new(
        "with-env",
        Transport::Stdio {
            command: "/usr/bin/true".into(),
            args: vec![],
            cwd: None,
            env: BTreeMap::from([
                ("API_KEY".into(), "key-123".into()),
                ("REGION".into(), "eu".into()),
            ]),
        },
    );
    server.secret_fields.insert("env:API_KEY".into());
    store.save_server(&mut server, &secrets).unwrap();
    let stored = store.get_server(&server.id).unwrap().unwrap();
    let env = stored.env().unwrap();
    assert!(env["API_KEY"].starts_with("secret://"));
    assert_eq!(env["REGION"], "eu");
    let resolved = store.resolve_server(&stored, &secrets).unwrap();
    assert_eq!(resolved.env().unwrap()["API_KEY"], "key-123");

    let empty = MemorySecrets::default();
    let error = store.resolve_server(&stored, &empty).unwrap_err();
    assert!(error.to_string().contains("not available"), "{error}");
}

fn with_env(name: &str, env: &[(&str, &str)]) -> Server {
    Server::new(
        name,
        Transport::Stdio {
            command: "/usr/bin/true".into(),
            args: vec![],
            cwd: None,
            env: env
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect(),
        },
    )
}

#[test]
fn servers_cannot_reference_other_credentials() {
    use mcp_switch_core::SecretStore;
    let store = Store::in_memory().unwrap();
    let secrets = MemorySecrets::default();
    let mut owner = with_env("owner", &[("API_KEY", "owner-secret")]);
    owner.secret_fields.insert("env:API_KEY".into());
    store.save_server(&mut owner, &secrets).unwrap();
    secrets
        .put("secret://gateway/client-1/token", "gateway-token")
        .unwrap();

    for stolen in [
        format!("secret://{}/env/API_KEY", owner.id),
        "secret://gateway/client-1/token".into(),
    ] {
        let mut thief = with_env("thief", &[("LOOT", &stolen)]);
        let error = store.save_server(&mut thief, &secrets).unwrap_err();
        assert!(
            error.to_string().contains("belongs to something else"),
            "{error}"
        );
        // A record written by an older version is not resolved either.
        assert!(store.resolve_server(&thief, &secrets).is_err());
    }
    // The owner's own reference still works after an edit.
    let mut reloaded = store.get_server(&owner.id).unwrap().unwrap();
    reloaded.description = "edited".into();
    store.save_server(&mut reloaded, &secrets).unwrap();
    let resolved = store.resolve_server(&reloaded, &secrets).unwrap();
    assert_eq!(resolved.env().unwrap()["API_KEY"], "owner-secret");
}

#[test]
fn credentials_are_removed_with_the_server_or_field() {
    use mcp_switch_core::SecretStore;
    let store = Store::in_memory().unwrap();
    let secrets = MemorySecrets::default();
    let mut server = with_env("s", &[("API_KEY", "a"), ("OTHER_TOKEN", "b")]);
    server.secret_fields =
        BTreeSet::from(["env:API_KEY".to_string(), "env:OTHER_TOKEN".to_string()]);
    store.save_server(&mut server, &secrets).unwrap();
    let api_key = format!("secret://{}/env/API_KEY", server.id);
    let other = format!("secret://{}/env/OTHER_TOKEN", server.id);
    assert!(secrets.get(&other).unwrap().is_some());

    // Dropping a variable removes its credential.
    if let Transport::Stdio { env, .. } = &mut server.transport {
        env.remove("OTHER_TOKEN");
    }
    server.secret_fields.remove("env:OTHER_TOKEN");
    store.save_server(&mut server, &secrets).unwrap();
    assert!(secrets.get(&other).unwrap().is_none());
    assert!(secrets.get(&api_key).unwrap().is_some());

    assert!(store.delete_server(&server.id, &secrets).unwrap());
    assert!(secrets.get(&api_key).unwrap().is_none());
    assert!(!store.delete_server(&server.id, &secrets).unwrap());
}

#[test]
fn deleting_a_gateway_client_deletes_its_token() {
    use mcp_switch_core::SecretStore;
    let store = Store::in_memory().unwrap();
    let secrets = MemorySecrets::default();
    let client = GatewayClient {
        id: "client-1".into(),
        name: "Cursor".into(),
        token_reference: "secret://gateway/client-1/token".into(),
        allowed_tools: BTreeSet::new(),
    };
    secrets.put(&client.token_reference, "token").unwrap();
    store.save_gateway_client(&client).unwrap();
    assert!(store.delete_gateway_client(&client.id, &secrets).unwrap());
    assert!(store.gateway_clients().unwrap().is_empty());
    assert!(secrets.get(&client.token_reference).unwrap().is_none());
    assert!(!store.delete_gateway_client(&client.id, &secrets).unwrap());
}

#[cfg(unix)]
#[test]
fn data_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("switch.db");
    let store = Store::open(&path).unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&temporary.path().join("backups")), 0o700);
    let backup = store
        .create_backup(
            "cursor",
            &temporary.path().join("c.json"),
            Some(b"{\"k\":\"secret\"}"),
        )
        .unwrap();
    let file = std::fs::read_dir(temporary.path().join("backups"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(file.to_string_lossy().contains(&backup.id));
    assert_eq!(mode(&file), 0o600);
}
