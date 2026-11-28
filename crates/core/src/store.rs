use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{
    config::atomic_write,
    model::{Backup, CustomAdapter, GatewayClient, Scope, Server, Transport},
    secrets::SecretStore,
};

/// Ordered schema migrations. `MIGRATIONS[i]` upgrades a database from
/// `user_version` i to i + 1. Never edit a released migration; append a new one.
const MIGRATIONS: &[&str] = &[
    // 1: the v0.1.0 schema. `IF NOT EXISTS` lets databases created by v0.1.0,
    // which predate version tracking, adopt version 1 without changes.
    "
    CREATE TABLE IF NOT EXISTS servers (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE COLLATE NOCASE,
        enabled INTEGER NOT NULL,
        config TEXT NOT NULL,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        last_test_passed_at TEXT
    );
    CREATE INDEX IF NOT EXISTS servers_name ON servers(name);
    CREATE TABLE IF NOT EXISTS applied_configs (
        server_id TEXT NOT NULL,
        client_id TEXT NOT NULL,
        scope TEXT NOT NULL,
        path TEXT NOT NULL,
        fingerprint TEXT NOT NULL,
        entry TEXT NOT NULL,
        applied_at TEXT NOT NULL,
        PRIMARY KEY(server_id, client_id, scope, path)
    );
    CREATE TABLE IF NOT EXISTS backups (
        id TEXT PRIMARY KEY,
        client_id TEXT NOT NULL,
        path TEXT NOT NULL,
        backup_path TEXT,
        created_at TEXT NOT NULL,
        existed INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS custom_adapters (
        id TEXT PRIMARY KEY,
        config TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS gateway_clients (
        id TEXT PRIMARY KEY,
        config TEXT NOT NULL
    );
    ",
    // 2: backup retention looks up backups per config file, newest first.
    "CREATE INDEX IF NOT EXISTS backups_path_created ON backups(path, created_at);",
];

pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

/// Backups kept per client config file when a new one is created.
pub const DEFAULT_BACKUPS_PER_FILE: usize = 20;

#[derive(Clone)]
pub struct Store {
    connection: Arc<Mutex<Connection>>,
    backup_dir: PathBuf,
    backups_per_file: usize,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let connection = Connection::open(path)?;
        let backup_dir = path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("backups");
        Self::initialize(connection, backup_dir, Some(path))
    }

    pub fn in_memory() -> Result<Self> {
        let dir = tempfile::tempdir()?.keep();
        Self::initialize(Connection::open_in_memory()?, dir, None)
    }

    /// Keep at most `count` backups per config file (minimum 1).
    pub fn with_backup_retention(mut self, count: usize) -> Self {
        self.backups_per_file = count.max(1);
        self
    }

    pub fn schema_version(&self) -> Result<u32> {
        Ok(self
            .connection
            .lock()
            .expect("database lock")
            .pragma_query_value(None, "user_version", |row| row.get(0))?)
    }

    fn initialize(
        mut connection: Connection,
        backup_dir: PathBuf,
        database_path: Option<&Path>,
    ) -> Result<Self> {
        std::fs::create_dir_all(&backup_dir)?;
        connection.execute_batch("PRAGMA foreign_keys = ON;")?;
        migrate(&mut connection, database_path)?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
            backup_dir,
            backups_per_file: DEFAULT_BACKUPS_PER_FILE,
        })
    }

    pub fn save_server(&self, server: &mut Server, secrets: &dyn SecretStore) -> Result<()> {
        server.validate()?;
        self.protect_secrets(server, secrets)?;
        server.updated_at = Utc::now();
        let config = serde_json::to_string(server)?;
        self.connection.lock().expect("database lock").execute(
            "INSERT INTO servers(id,name,enabled,config,created_at,updated_at,last_test_passed_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name,enabled=excluded.enabled,
             config=excluded.config,updated_at=excluded.updated_at",
            params![server.id, server.name, server.enabled, config, server.created_at.to_rfc3339(), server.updated_at.to_rfc3339(), server.last_test_passed_at.map(|v| v.to_rfc3339())],
        ).with_context(|| format!("A server named '{}' already exists", server.name))?;
        Ok(())
    }

    fn protect_secrets(&self, server: &mut Server, secrets: &dyn SecretStore) -> Result<()> {
        let fields = server.secret_fields.clone();
        match &mut server.transport {
            Transport::Stdio { env, .. } => {
                for (key, value) in env.iter_mut() {
                    if fields.contains(&format!("env:{key}")) && !value.starts_with("secret://") {
                        let reference = format!("secret://{}/env/{}", server.id, key);
                        secrets.put(&reference, value)?;
                        *value = reference;
                    }
                }
            }
            Transport::StreamableHttp { headers, .. } => {
                for (key, value) in headers.iter_mut() {
                    if fields.contains(&format!("header:{key}")) && !value.starts_with("secret://")
                    {
                        let reference = format!("secret://{}/header/{}", server.id, key);
                        secrets.put(&reference, value)?;
                        *value = reference;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn resolve_server(&self, server: &Server, secrets: &dyn SecretStore) -> Result<Server> {
        let mut resolved = server.clone();
        match &mut resolved.transport {
            Transport::Stdio { env, .. } => resolve_values(env, secrets)?,
            Transport::StreamableHttp { headers, .. } => resolve_values(headers, secrets)?,
        }
        Ok(resolved)
    }

    pub fn get_server(&self, id: &str) -> Result<Option<Server>> {
        let config = self
            .connection
            .lock()
            .expect("database lock")
            .query_row("SELECT config FROM servers WHERE id=?1", [id], |row| {
                row.get::<_, String>(0)
            })
            .optional()?;
        config
            .map(|value| serde_json::from_str(&value).context("Invalid server record"))
            .transpose()
    }

    pub fn get_server_by_name(&self, name: &str) -> Result<Option<Server>> {
        let config = self
            .connection
            .lock()
            .expect("database lock")
            .query_row(
                "SELECT config FROM servers WHERE name=?1 COLLATE NOCASE",
                [name],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        config
            .map(|value| serde_json::from_str(&value).context("Invalid server record"))
            .transpose()
    }

    pub fn list_servers(&self, query: Option<&str>) -> Result<Vec<Server>> {
        let connection = self.connection.lock().expect("database lock");
        let mut statement = connection.prepare("SELECT config FROM servers WHERE (?1 = '' OR name LIKE '%' || ?1 || '%' OR config LIKE '%' || ?1 || '%') ORDER BY name COLLATE NOCASE")?;
        let query = query.unwrap_or("");
        let rows = statement.query_map([query], |row| row.get::<_, String>(0))?;
        rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
    }

    pub fn delete_server(&self, id: &str) -> Result<bool> {
        Ok(self
            .connection
            .lock()
            .expect("database lock")
            .execute("DELETE FROM servers WHERE id=?1", [id])?
            > 0)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        let mut server = self.get_server(id)?.context("Server not found")?;
        server.enabled = enabled;
        let memory = crate::secrets::MemorySecrets::default();
        self.save_server(&mut server, &memory)
    }

    pub fn mark_test_passed(&self, id: &str) -> Result<()> {
        let now = Utc::now();
        self.connection.lock().expect("database lock").execute(
            "UPDATE servers SET last_test_passed_at=?2, config=json_set(config,'$.lastTestPassedAt',?2) WHERE id=?1",
            params![id, now.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn record_applied(
        &self,
        server_id: &str,
        client_id: &str,
        scope: Scope,
        path: &Path,
        fingerprint: &str,
        entry: &serde_json::Value,
    ) -> Result<()> {
        self.connection.lock().expect("database lock").execute(
            "INSERT OR REPLACE INTO applied_configs(server_id,client_id,scope,path,fingerprint,entry,applied_at) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![server_id, client_id, scope_name(scope), path.to_string_lossy(), fingerprint, serde_json::to_string(entry)?, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn applied(
        &self,
        server_id: &str,
        client_id: &str,
    ) -> Result<Option<(PathBuf, String, serde_json::Value)>> {
        self.connection.lock().expect("database lock").query_row(
            "SELECT path,fingerprint,entry FROM applied_configs WHERE server_id=?1 AND client_id=?2",
            params![server_id, client_id],
            |row| Ok((PathBuf::from(row.get::<_, String>(0)?), row.get::<_, String>(1)?, serde_json::from_str(&row.get::<_, String>(2)?).unwrap_or(serde_json::Value::Null))),
        ).optional().map_err(Into::into)
    }

    pub fn create_backup(
        &self,
        client_id: &str,
        path: &Path,
        original: Option<&[u8]>,
    ) -> Result<Backup> {
        let backup = Backup {
            id: uuid::Uuid::new_v4().to_string(),
            client_id: client_id.into(),
            path: path.into(),
            created_at: Utc::now(),
            existed: original.is_some(),
        };
        let backup_path = original
            .map(|bytes| {
                let target = self.backup_dir.join(format!("{}.backup", backup.id));
                atomic_write(&target, bytes)?;
                Ok::<_, anyhow::Error>(target)
            })
            .transpose()?;
        self.connection.lock().expect("database lock").execute(
            "INSERT INTO backups(id,client_id,path,backup_path,created_at,existed) VALUES(?1,?2,?3,?4,?5,?6)",
            params![backup.id, backup.client_id, backup.path.to_string_lossy(), backup_path.map(|p| p.to_string_lossy().into_owned()), backup.created_at.to_rfc3339(), backup.existed],
        )?;
        let pruned = self.prune_backups_for(path, self.backups_per_file)?;
        if pruned > 0 {
            tracing::info!(path = %path.display(), pruned, "Pruned old backups");
        }
        Ok(backup)
    }

    /// Deletes all but the newest `keep` backups of one config file.
    pub fn prune_backups_for(&self, path: &Path, keep: usize) -> Result<usize> {
        let stale: Vec<String> = {
            let connection = self.connection.lock().expect("database lock");
            let mut statement = connection.prepare(
                "SELECT id FROM backups WHERE path=?1 ORDER BY created_at DESC, rowid DESC LIMIT -1 OFFSET ?2",
            )?;
            statement
                .query_map(params![path.to_string_lossy(), keep as i64], |row| {
                    row.get(0)
                })?
                .collect::<rusqlite::Result<_>>()?
        };
        for id in &stale {
            self.delete_backup(id)?;
        }
        Ok(stale.len())
    }

    /// Applies the retention limit to every config file with backups.
    pub fn prune_backups(&self, keep: usize) -> Result<usize> {
        let paths: Vec<String> = {
            let connection = self.connection.lock().expect("database lock");
            let mut statement = connection.prepare("SELECT DISTINCT path FROM backups")?;
            statement
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut pruned = 0;
        for path in paths {
            pruned += self.prune_backups_for(Path::new(&path), keep)?;
        }
        Ok(pruned)
    }

    /// Removes a backup record and its file. Returns false if it did not exist.
    pub fn delete_backup(&self, id: &str) -> Result<bool> {
        let connection = self.connection.lock().expect("database lock");
        let file: Option<Option<String>> = connection
            .query_row("SELECT backup_path FROM backups WHERE id=?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        let Some(file) = file else {
            return Ok(false);
        };
        if let Some(file) = file {
            match std::fs::remove_file(&file) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).with_context(|| format!("Unable to delete backup {file}"));
                }
            }
        }
        connection.execute("DELETE FROM backups WHERE id=?1", [id])?;
        Ok(true)
    }

    pub fn list_backups(&self) -> Result<Vec<Backup>> {
        let connection = self.connection.lock().expect("database lock");
        let mut statement = connection.prepare(
            "SELECT id,client_id,path,created_at,existed FROM backups ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(Backup {
                id: row.get(0)?,
                client_id: row.get(1)?,
                path: PathBuf::from(row.get::<_, String>(2)?),
                created_at: DateTime::parse_from_rfc3339(&row.get::<_, String>(3)?)
                    .unwrap_or_default()
                    .with_timezone(&Utc),
                existed: row.get(4)?,
            })
        })?;
        rows.map(|row| Ok(row?)).collect()
    }

    pub fn rollback(&self, id: &str) -> Result<PathBuf> {
        let row = self
            .connection
            .lock()
            .expect("database lock")
            .query_row(
                "SELECT path,backup_path,existed FROM backups WHERE id=?1",
                [id],
                |row| {
                    Ok((
                        PathBuf::from(row.get::<_, String>(0)?),
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, bool>(2)?,
                    ))
                },
            )
            .optional()?
            .context("Backup not found")?;
        if row.2 {
            let file = row.1.context("Backup file is missing")?;
            let bytes = std::fs::read(&file)
                .with_context(|| format!("Backup file {file} is missing or unreadable"))?;
            atomic_write(&row.0, &bytes)?;
        } else if row.0.exists() {
            std::fs::remove_file(&row.0)?;
        }
        tracing::info!(backup = id, path = %row.0.display(), "Rolled back configuration");
        Ok(row.0)
    }

    pub fn save_custom_adapter(&self, adapter: &CustomAdapter) -> Result<()> {
        self.connection.lock().expect("database lock").execute(
            "INSERT OR REPLACE INTO custom_adapters(id,config) VALUES(?1,?2)",
            params![adapter.id, serde_json::to_string(adapter)?],
        )?;
        Ok(())
    }

    pub fn custom_adapters(&self) -> Result<Vec<CustomAdapter>> {
        let connection = self.connection.lock().expect("database lock");
        let mut statement =
            connection.prepare("SELECT config FROM custom_adapters ORDER BY id COLLATE NOCASE")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
    }

    pub fn save_gateway_client(&self, client: &GatewayClient) -> Result<()> {
        self.connection.lock().expect("database lock").execute(
            "INSERT OR REPLACE INTO gateway_clients(id,config) VALUES(?1,?2)",
            params![client.id, serde_json::to_string(client)?],
        )?;
        Ok(())
    }

    pub fn gateway_clients(&self) -> Result<Vec<GatewayClient>> {
        let connection = self.connection.lock().expect("database lock");
        let mut statement = connection
            .prepare("SELECT config FROM gateway_clients ORDER BY json_extract(config, '$.name') COLLATE NOCASE")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
    }
}

fn migrate(connection: &mut Connection, database_path: Option<&Path>) -> Result<()> {
    let current: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current > SCHEMA_VERSION {
        bail!(
            "This database was created by a newer version of MCP Switch (schema {current}, supported {SCHEMA_VERSION}). Update MCP Switch to open it."
        );
    }
    if current == SCHEMA_VERSION {
        return Ok(());
    }
    let has_tables: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table')",
        [],
        |row| row.get(0),
    )?;
    if has_tables && let Some(path) = database_path {
        let backup = path.with_extension(format!(
            "schema{current}-{}.bak",
            Utc::now().format("%Y%m%dT%H%M%SZ")
        ));
        connection
            .execute("VACUUM INTO ?1", [backup.to_string_lossy()])
            .with_context(|| format!("Unable to back up the database to {}", backup.display()))?;
        tracing::info!(backup = %backup.display(), "Backed up database before migration");
    }
    let transaction = connection.transaction()?;
    for (index, migration) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        transaction
            .execute_batch(migration)
            .with_context(|| format!("Database migration {} failed", index + 1))?;
    }
    transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    transaction.commit()?;
    tracing::info!(
        from = current,
        to = SCHEMA_VERSION,
        "Migrated database schema"
    );
    Ok(())
}

fn resolve_values(values: &mut BTreeMap<String, String>, secrets: &dyn SecretStore) -> Result<()> {
    for value in values.values_mut() {
        if value.starts_with("secret://") {
            *value = secrets
                .get(value)?
                .with_context(|| format!("Credential {value} is not available"))?;
        }
    }
    Ok(())
}

fn scope_name(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "user",
        Scope::Workspace => "workspace",
    }
}

pub fn fingerprint(bytes: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(bytes))
}

pub fn ensure_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        if parent.as_os_str().is_empty() {
            bail!("Invalid config path");
        }
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}
