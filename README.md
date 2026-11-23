# MCP Switch

MCP Switch is an original, local-first desktop app and CLI for managing MCP servers across macOS, Windows, and Linux. It provides an interactive matrix grid to toggle MCP servers on and off across all your AI providers, previews each client write, tests real MCP connections, and optionally exposes approved tools through a loopback gateway.

MIT-licensed. No account and no telemetry.

![MCP Switch Matrix Grid](docs/screenshots/switch-matrix.png)

## Screenshots & Workflow

### 1. Live Configuration Matrix (Switch Grid)
The primary screen displays an interactive grid with servers as rows and AI providers as columns. Instantly toggle servers on or off for individual clients, or use row controls (`All ON` / `All OFF`) with automatic comment preservation, atomic writes, and backups.

![MCP Switch Matrix Grid](docs/screenshots/switch-matrix.png)

### 2. Server Library & Connection Testing
Add local stdio executables or remote Streamable HTTP servers. Test connections via the official `rmcp` SDK to inspect initialization, redact secret logs, and enumerate available tools.

| Server Detail & Test Report | Interactive Tool Inspector |
|---|---|
| ![Servers View](docs/screenshots/servers.png) | ![Tool Inspector](docs/screenshots/tool-inspector.png) |

### 3. Multi-Client Preview, Diffs & Drift Detection
Configure Codex, Claude Code, Claude Desktop, Antigravity, GitHub Copilot, VS Code (with profile support), Cursor, and LM Studio. Review per-client diffs that preserve comments and unrelated settings before applying changes.

| Per-Client Preview & Diff | Client Destinations & Backups |
|---|---|
| ![Preview Diffs](docs/screenshots/preview-diff.png) | ![Clients Dashboard](docs/screenshots/clients.png) |

### 4. Loopback Gateway & Bounded Ollama Integration
Provide clients with a single stable loopback URL (`http://127.0.0.1:8787/mcp/{client}`). Enforce per-client bearer token auth, tool allowlists, and namespacing without touching client configs. Test tool calls with local Ollama models with mandatory user approval.

![Gateway and Ollama Evaluation](docs/screenshots/gateway.png)

---

## Highlights

- **Interactive Switch Matrix**: Matrix grid with servers as rows and AI providers as columns for single-click toggling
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
cargo run -p mcp-switch -- --help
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
cargo run -p mcp-switch -- add jellyfish --command /absolute/python -- /absolute/mcp_server.py
cargo run -p mcp-switch -- list
cargo run -p mcp-switch -- clients
cargo run -p mcp-switch -- test jellyfish
cargo run -p mcp-switch -- apply jellyfish --client cursor --client codex --dry-run
cargo run -p mcp-switch -- apply jellyfish --client cursor --yes
cargo run -p mcp-switch -- rollback BACKUP_ID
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
