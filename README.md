# MCP Loom

MCP Loom is an original, local-first desktop app and CLI for managing MCP servers across macOS, Windows, and Linux. It keeps one server library, previews each client write, tests real MCP connections, and optionally exposes approved tools through a loopback gateway.

MIT-licensed. No account and no telemetry.

## Highlights

- Stdio and Streamable HTTP servers, structured/raw editors, official or compatible registry drafts
- Codex, Claude Code/Desktop, Antigravity, Copilot, VS Code profiles, Cursor, LM Studio, and custom adapters
- Comment-preserving JSONC/TOML edits, per-client diffs, external-change checks, atomic writes, backups, drift, and rollback
- Official `rmcp` initialization, tool listing/calling, redacted stderr, timeout cleanup, and schema-driven inspector
- Axum + `rmcp` loopback gateway, distinct OS-stored bearer tokens, namespaced tools, and list/call allowlists
- Bounded Ollama proposal → validation → explicit approval → result/follow-up workflow

The Tauri-independent core is in `crates/core`; both `src-tauri` and `crates/cli` consume it. Configuration paths and documentation sources are in [docs/CONFIGURATION.md](docs/CONFIGURATION.md).

## Local development

Requirements: Rust 1.90+, Node.js 22+, and the [Tauri 2 platform prerequisites](https://tauri.app/start/prerequisites/).

```bash
npm ci
cargo build --workspace
npm run dev                 # web UI type-check and Vite development server
npm run tauri dev           # desktop app
cargo run -p mcp-loom -- --help
```

Checks:

```bash
npm test
npm run build
cargo test --workspace
cargo clippy --workspace -- -D warnings
```

The deterministic fixture binary supports stdio and `--http 127.0.0.1:PORT`; `--mode hang` and `--mode crash` exercise failure handling. Tests use temporary homes and fixture files only, including the JellyFish example. They do not read or write real client configuration.

## CLI examples

```bash
cargo run -p mcp-loom -- add jellyfish --command /absolute/python -- /absolute/mcp_server.py
cargo run -p mcp-loom -- list
cargo run -p mcp-loom -- test jellyfish
cargo run -p mcp-loom -- apply jellyfish --client cursor --client codex --dry-run
cargo run -p mcp-loom -- apply jellyfish --client cursor --yes
cargo run -p mcp-loom -- rollback BACKUP_ID
```

Add `--workspace /absolute/project` to explicitly select workspace scope. `--json` is available for automation. Without `--yes`, `apply` is preview-only.

## Packages

```bash
npm run tauri build
# explicit targets
npm run tauri -- build --target aarch64-apple-darwin
npm run tauri -- build --target x86_64-apple-darwin
```

Packages are written below:

- macOS: `target/<target>/release/bundle/dmg/*.dmg` and `bundle/macos/*.app`
- Windows: `target/<target>/release/bundle/nsis/*.exe` and `bundle/msi/*.msi`
- Linux: `target/<target>/release/bundle/appimage/*.AppImage` and `bundle/deb/*.deb`

CI builds all requested platforms; see [release and optional Apple signing](docs/RELEASING.md). Local packages are unsigned and not notarized unless a local signing identity and the separate notarization steps are explicitly used.

## Verification status

See the final verification report supplied with this source snapshot. The test matrix covers config apply/rollback for every built-in adapter, stale writes, partial apply, isolated JellyFish import, stdio startup/list/call, timeout process cleanup, Streamable HTTP forwarding, gateway health, and tool access enforcement. Windows and Linux verification is delegated to their native CI runners; a macOS-only local build is not evidence that those packages were produced or signed.
