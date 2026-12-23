# Changelog

All notable changes to this project are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Security

- Applying a change re-renders it on the Rust side and refuses a preview whose path or content was altered, so the webview can no longer write arbitrary files.
- A server can only use the keychain entries it owns. `secret://` values that point at another server's credentials or at a gateway token are rejected on save and never resolved, and imported configs never carry `secret://` values.
- The gateway rejects requests whose `Host` or `Origin` is not local (DNS rebinding), and `/health` no longer lists upstream servers.
- Gateway tool prefixes can no longer collide; the gateway refuses to start when two servers would share one. Server names containing `__` or ending in `_` get a shorter prefix.
- Gateway clients can be revoked (**Gateway → Revoke**). The token is deleted from the keychain and a running gateway rejects it immediately.
- Deleting a server, or removing one of its secret values, removes the credential from the keychain.
- Streamable HTTP servers can only redirect within their own origin, so configured headers are never forwarded to another host. Imports and connection tests warn when headers go to a remote `http://` URL.
- Registry requests time out and responses are limited to 10 MB. Registry variables and headers marked `isSecret`, or named like credentials, are stored in the keychain.
- The data folder, database and backups are only readable by the current user (Unix).
- Custom adapters must use an absolute path with a matching `.json`, `.jsonc` or `.toml` extension and cannot reuse a built-in client id. Workspace paths must be absolute.
- A stricter Content Security Policy, and release workflows with actions pinned to commit SHAs, no persisted checkout credentials and no build cache in signing jobs.

### Fixed

- Secrets and gateway tokens are now stored in the OS credential store (macOS Keychain, Windows Credential Manager, Secret Service on Linux). Previously they were held in memory only and lost when the app or CLI exited.
- "All OFF" in the switch matrix now removes the server from every client instead of writing it in again, and the per-cell diff now previews the change the toggle would make.
- The gateway client list failed to load because of an invalid database query.
- Stopping or timing out a stdio server now stops its child processes too (for example servers started through `npx`, `uvx` or `docker`). Unix only for now.
- Confirmations now appear inside the app. On macOS the system dialog was never shown, so Reapply, backup Rollback and Delete, server Delete and gateway Revoke did nothing.
- Drift now means that a server's own entry was changed outside MCP Switch (edited, removed, or added back after being turned off). Other edits to the same file, such as another server or a client rewriting its settings, no longer count. Click **DRIFT** in the matrix or **External drift** on the Clients page to see what changed, then keep the file's version or restore MCP Switch's. Keeping the file's version clears the drift, keeps stored secrets and moves new plaintext secrets to the keychain.
- The window is dark from the first frame instead of flashing white in light mode.

### Added

- Configure stdio and Streamable HTTP servers in Rovo CLI’s user-level `~/.rovo/mcp.json`.

- A **Permissions** page (and `mcp-switch permissions`) for each client's own approval settings: Claude Code's permission mode and allow/ask/deny rules, Codex's approval policy and sandbox, the Copilot CLI permission mode, the Cursor CLI approval mode and rules, and VS Code's tool auto-approval. A **YOLO** switch turns a client's approval prompts off (for example Claude Code `bypassPermissions`, or Codex `never` with full access) and back to the default. Every change is previewed as a diff and backed up first, and turning YOLO on asks for an explicit confirmation.
- Import servers from pasted text or a file (**Servers → Import config**, or `mcp-switch import <file>`). The format is detected automatically: `mcpServers` configs (Claude Desktop/Code including per-project servers, Cursor, Copilot, Antigravity, LM Studio), VS Code `mcp.json` and `settings.json`, Zed, Codex `config.toml`, MCP registry `server.json`, MCP Switch servers, name→entry maps and single entries. A review step lets you rename, skip or replace same-named servers and choose which values go to the OS credential store.
- The gateway restarts upstream servers that crash or stop responding, with exponential backoff, and reports restarts in its logs.
- Database schema versioning with automatic migrations. The database is backed up before each upgrade, and newer databases are refused instead of being damaged.
- Backups are pruned automatically (newest 20 per config file). Backups can be deleted from the Clients page, and the CLI has `mcp-switch backups list|delete|prune`.
- An About page with the version, update checks, a link to the log folder and the credential store status. The app warns when no persistent credential store is available.
- Diagnostic logs in the app data folder, rotated daily and kept for 7 days. The CLI logs to stderr with `-v`/`-vv` or `RUST_LOG`.
- Signed automatic updates for macOS and Linux builds when the release is configured with an updater key.
- Release builds for Linux arm64, standalone CLI archives, `SHA256SUMS` and build provenance attestations.

### Changed

- Gateway tool calls to different upstream servers run concurrently; one slow server no longer blocks the others.
- Gateway bearer tokens are compared in constant time.
- Tagged releases fail unless the macOS build is signed and notarized.
- The switch matrix toggles have accessible names for screen readers.

## [0.1.0] - 2026-11-23

Initial release: switch matrix, server library and registry import, eight client adapters with comment-preserving edits, previews, backups and rollback, the rmcp connection tester and tool inspector, the loopback gateway, the Ollama tool-call panel and the `mcp-switch` CLI.

[Unreleased]: ../../compare/v0.1.0...HEAD
[0.1.0]: ../../releases/tag/v0.1.0
