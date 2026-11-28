# Changelog

All notable changes to this project are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Fixed

- Secrets and gateway tokens are now stored in the OS credential store (macOS Keychain, Windows Credential Manager, Secret Service on Linux). Previously they were held in memory only and lost when the app or CLI exited.
- "All OFF" in the switch matrix now removes the server from every client instead of writing it in again, and the per-cell diff now previews the change the toggle would make.
- The gateway client list failed to load because of an invalid database query.
- Stopping or timing out a stdio server now stops its child processes too (for example servers started through `npx`, `uvx` or `docker`). Unix only for now.

### Added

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
