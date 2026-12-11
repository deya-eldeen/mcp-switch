//! End-to-end CLI tests. Every run uses a temporary database and home
//! directory, so real client configuration is never read or written.

use std::{path::Path, process::Output};

struct Sandbox {
    root: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        Self {
            root: tempfile::tempdir().unwrap(),
        }
    }

    fn home(&self) -> std::path::PathBuf {
        self.root.path().join("home")
    }

    fn run(&self, args: &[&str]) -> Output {
        std::process::Command::new(env!("CARGO_BIN_EXE_mcp-switch"))
            .arg("--database")
            .arg(self.root.path().join("switch.db"))
            .arg("--home")
            .arg(self.home())
            .args(args)
            .env_remove("RUST_LOG")
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "mcp-switch {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> serde_json::Value {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        serde_json::from_str(&self.ok(&all)).unwrap()
    }
}

fn cursor_config(home: &Path) -> std::path::PathBuf {
    home.join(".cursor").join("mcp.json")
}

#[test]
fn add_list_apply_and_roll_back() {
    let sandbox = Sandbox::new();
    let added = sandbox.json(&[
        "add",
        "fixture",
        "--command",
        "/opt/tools/fixture",
        "--",
        "--stdio",
    ]);
    assert_eq!(added["name"], "fixture");
    assert_eq!(added["transport"]["args"], serde_json::json!(["--stdio"]));

    let listed = sandbox.json(&["list"]);
    assert_eq!(listed.as_array().unwrap().len(), 1);

    // Without --yes, apply only previews.
    let preview = sandbox.ok(&["apply", "fixture", "--client", "cursor"]);
    assert!(preview.contains("Preview only"), "{preview}");
    assert!(preview.contains("/opt/tools/fixture"), "{preview}");
    assert!(!cursor_config(&sandbox.home()).exists());

    let dry = sandbox.json(&["apply", "fixture", "--client", "cursor", "--dry-run"]);
    assert!(dry[0]["after"].as_str().unwrap().contains("fixture"));
    assert!(!cursor_config(&sandbox.home()).exists());

    let applied = sandbox.json(&["apply", "fixture", "--client", "cursor", "--yes"]);
    assert_eq!(applied[0]["success"], true);
    let written = std::fs::read_to_string(cursor_config(&sandbox.home())).unwrap();
    assert!(written.contains("/opt/tools/fixture"), "{written}");

    let backups = sandbox.json(&["backups"]);
    assert_eq!(backups.as_array().unwrap().len(), 1);
    assert_eq!(backups[0]["id"], applied[0]["backupId"]);

    // The file did not exist before the apply, so rollback removes it.
    let rolled_back = sandbox.json(&["rollback"]);
    assert_eq!(rolled_back["backupId"], applied[0]["backupId"]);
    assert!(!cursor_config(&sandbox.home()).exists());
}

#[test]
fn backups_can_be_deleted_and_pruned() {
    let sandbox = Sandbox::new();
    sandbox.ok(&["add", "fixture", "--command", "/opt/tools/fixture"]);
    for _ in 0..3 {
        // Each apply rewrites the file after an external edit, creating a backup.
        sandbox.ok(&["apply", "fixture", "--client", "cursor", "--yes"]);
        let path = cursor_config(&sandbox.home());
        let content = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, content.replace("fixture\"", "fixture-edited\"")).unwrap();
    }
    assert_eq!(
        sandbox.json(&["backups", "list"]).as_array().unwrap().len(),
        3
    );
    assert_eq!(
        sandbox.json(&["backups", "prune", "--keep", "2"])["pruned"],
        1
    );
    let backups = sandbox.json(&["backups"]);
    assert_eq!(backups.as_array().unwrap().len(), 2);
    let id = backups[0]["id"].as_str().unwrap();
    sandbox.ok(&["backups", "delete", id]);
    assert_eq!(sandbox.json(&["backups"]).as_array().unwrap().len(), 1);
    let missing = sandbox.run(&["backups", "delete", id]);
    assert!(!missing.status.success());
}

#[test]
fn rejects_invalid_input() {
    let sandbox = Sandbox::new();
    let both = sandbox.run(&["add", "x", "--command", "a", "--url", "http://h/mcp"]);
    assert!(!both.status.success());
    assert!(String::from_utf8_lossy(&both.stderr).contains("exactly one"));

    let unknown = sandbox.run(&["apply", "missing", "--client", "cursor"]);
    assert!(!unknown.status.success());
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("was not found"));

    let bad_url = sandbox.run(&["add", "x", "--url", "ftp://h/mcp"]);
    assert!(!bad_url.status.success());

    let no_backups = sandbox.run(&["rollback"]);
    assert!(!no_backups.status.success());
}

#[test]
fn clients_lists_paths_inside_the_given_home() {
    let sandbox = Sandbox::new();
    let clients = sandbox.json(&["clients"]);
    let clients = clients.as_array().unwrap();
    assert!(clients.iter().any(|client| client["id"] == "cursor"));
    let home = sandbox.home();
    for client in clients {
        let path = client["path"].as_str().unwrap();
        assert!(
            Path::new(path).starts_with(&home),
            "{path} is outside the sandbox home"
        );
    }
}

#[test]
fn imports_servers_from_a_config_file() {
    let sandbox = Sandbox::new();
    let file = sandbox.root.path().join("claude_desktop_config.json");
    std::fs::write(
        &file,
        r#"{
          // copied from another machine
          "mcpServers": {
            "notes": {"command": "/opt/notes/python", "args": ["/opt/notes/mcp_server.py"]},
            "docs": {"type": "http", "url": "https://docs.test/mcp"},
            "broken": {"args": []}
          }
        }"#,
    )
    .unwrap();
    let path = file.to_str().unwrap();

    let preview = sandbox.json(&["import", path]);
    assert_eq!(preview["format"], "mcpServers");
    let actions: Vec<_> = preview["servers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            format!(
                "{}={}",
                s["name"].as_str().unwrap(),
                s["action"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        actions,
        [
            "broken=skip: Entry has neither a \"command\" nor a \"url\"",
            "docs=would add",
            "notes=would add"
        ]
    );
    assert!(sandbox.json(&["list"]).as_array().unwrap().is_empty());

    sandbox.ok(&["import", path, "--yes"]);
    let library = sandbox.json(&["list"]);
    let names: Vec<_> = library
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["docs", "notes"]);

    // Importing again skips identical servers; --replace overwrites changed ones.
    let again = sandbox.json(&["import", path, "--yes"]);
    assert_eq!(
        again["servers"][1]["action"],
        "skip: already in the library"
    );
    std::fs::write(
        &file,
        r#"{"mcpServers": {"notes": {"command": "/usr/bin/python3", "args": ["/srv/mcp_server.py"]}}}"#,
    )
    .unwrap();
    let in_use = sandbox.json(&["import", path, "--yes"]);
    assert!(
        in_use["servers"][0]["action"]
            .as_str()
            .unwrap()
            .contains("--replace")
    );
    let replaced = sandbox.json(&["import", path, "--yes", "--replace"]);
    assert_eq!(replaced["servers"][0]["action"], "replaced");
    let library = sandbox.json(&["list"]);
    assert_eq!(library.as_array().unwrap().len(), 2);
    let notes = library
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "notes")
        .unwrap();
    assert_eq!(notes["transport"]["command"], "/usr/bin/python3");
}

#[test]
fn imports_from_stdin_and_reports_bad_input() {
    use std::io::Write;
    let sandbox = Sandbox::new();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_mcp-switch"))
        .arg("--database")
        .arg(sandbox.root.path().join("switch.db"))
        .args(["--json", "import", "-", "--yes"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"[mcp_servers.time]\ncommand = \"uvx\"\nargs = [\"mcp-server-time\"]\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["format"], "codexToml");
    assert_eq!(report["servers"][0]["action"], "added");

    let bad = sandbox.root.path().join("notes.txt");
    std::fs::write(&bad, "just some notes").unwrap();
    let failed = sandbox.run(&["import", bad.to_str().unwrap()]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("Unrecognized format"));
}

#[test]
fn permissions_preview_then_yolo_on_and_off() {
    let sandbox = Sandbox::new();
    let settings = sandbox.home().join(".claude").join("settings.json");
    let listed = sandbox.json(&["permissions"]);
    let claude = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|client| client["target"]["clientId"] == "claude-code")
        .unwrap();
    assert_eq!(claude["yolo"], false);

    let preview = sandbox.ok(&["permissions", "set", "claude-code", "--yolo"]);
    assert!(preview.contains("bypassPermissions"));
    assert!(!settings.exists(), "a preview never writes");

    sandbox.ok(&["permissions", "set", "claude-code", "--yolo", "--yes"]);
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(written["permissions"]["defaultMode"], "bypassPermissions");

    sandbox.ok(&[
        "permissions",
        "set",
        "claude-code",
        "--no-yolo",
        "--set",
        r#"deny=["Read(./.env)"]"#,
        "--yes",
    ]);
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(
        written,
        serde_json::json!({"permissions": {"deny": ["Read(./.env)"]}})
    );

    let bad = sandbox.run(&[
        "permissions",
        "set",
        "codex",
        "--set",
        "approvalPolicy=sometimes",
    ]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("not a valid"));
    let none = sandbox.run(&["permissions", "set", "lm-studio", "--yolo"]);
    assert!(!none.status.success());
}
