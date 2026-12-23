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
Configure Codex, Claude Code, Claude Desktop, Antigravity, GitHub Copilot, VS Code (with profile support), Cursor, LM Studio, and Rovo CLI. Review per-client diffs that preserve comments and unrelated settings before applying changes.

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
- **Import from any config:** paste or choose a file and the format is detected automatically: `mcpServers` (Claude, Cursor, Copilot, Antigravity, LM Studio), VS Code `mcp.json`/`settings.json`, Zed, Codex TOML, MCP registry `server.json`, or a single entry. Secret-looking values go to the OS credential store
- Codex, Claude Code/Desktop, Antigravity, Copilot, VS Code profiles, Cursor, LM Studio, Rovo CLI, and custom adapters
- **Permissions & YOLO mode**: set each client's approval mode and allow/deny rules (Claude Code, Codex, Copilot CLI, Cursor CLI, VS Code), or switch YOLO mode on and off, with the same diff preview and backups
- Comment-preserving JSONC/TOML edits, per-client diffs, external-change checks, atomic writes, backups, drift, and rollback
- Official `rmcp` initialization, tool listing/calling, redacted stderr, timeout cleanup, and schema-driven inspector
- Axum + `rmcp` loopback gateway with per-client bearer tokens, namespaced tools, list/call allowlists, and automatic upstream restarts
- Secrets and tokens kept in the OS credential store (Keychain, Credential Manager, Secret Service), never in the database
- Bounded Ollama proposal → validation → explicit approval → result/follow-up workflow

## Supported clients

| Client | User config | Workspace config |
|---|---|---|
| Codex | `~/.codex/config.toml` | `.codex/config.toml` |
| Claude Code | `~/.claude.json` | `.mcp.json` |
| Claude Desktop | `claude_desktop_config.json` in the OS app-data folder | — |
| Antigravity | `~/.gemini/config/mcp_config.json` | `.agents/mcp_config.json` |
| GitHub Copilot | `~/.copilot/mcp-config.json` | `.mcp.json` |
| VS Code (incl. profiles) | `Code/User/mcp.json` in the OS app-data folder | `.vscode/mcp.json` |
| Cursor | `~/.cursor/mcp.json` | `.cursor/mcp.json` |
| LM Studio | `~/.lmstudio/mcp.json` | — |
| Rovo CLI | `~/.rovo/mcp.json` | — |

Environment overrides, per-OS paths and vendor sources are in [docs/CONFIGURATION.md](docs/CONFIGURATION.md). Any other JSON, JSONC or TOML file can be targeted with a custom adapter.

## Install

Download the desktop app or the standalone CLI for your platform from the project's **Releases** page. Each release lists SHA-256 checksums in `SHA256SUMS` and carries GitHub build provenance, which you can check with `gh attestation verify <file> --repo <owner>/<repo>`.

| Platform | Desktop app | CLI archive |
|---|---|---|
| macOS (Apple silicon, Intel) | `.dmg` | `mcp-switch-cli_<version>_<target>.tar.gz` |
| Linux (x64, arm64) | `.AppImage`, `.deb` | `mcp-switch-cli_<version>_<target>.tar.gz` |
| Windows (x64) | `-setup.exe`, `.msi` (not code-signed yet) | `mcp-switch-cli_<version>_x86_64-pc-windows-msvc.tar.gz` |

The macOS and Linux desktop apps update themselves when a signed update is published; see **About** in the app.

To build the CLI from source instead:

```bash
cargo install --locked --git <repository-url> mcp-switch
```

On Linux, secrets are stored through the Secret Service API, so a provider such as GNOME Keyring or KWallet must be running. The app shows a warning if none is available.

## CLI

The CLI shares its library and backups with the desktop app.

```bash
mcp-switch add notes --command /absolute/python -- /absolute/mcp_server.py
mcp-switch add docs --url https://example.com/mcp
mcp-switch import ~/.cursor/mcp.json                               # preview what would be imported
mcp-switch import ~/.cursor/mcp.json --yes                         # save (add --replace to overwrite same-named servers)
mcp-switch list
mcp-switch clients
mcp-switch test notes
mcp-switch apply notes --client cursor --client codex              # preview only
mcp-switch apply notes --client cursor --yes                       # write
mcp-switch backups                                                 # list, newest first
mcp-switch rollback [BACKUP_ID]                                    # newest backup if omitted
mcp-switch backups prune --keep 10
```

Add `--workspace /absolute/project` to target workspace scope, `--json` for machine-readable output, and `-v`/`-vv` for diagnostics. Without `--yes`, `apply` only previews.

## Where data lives

- **Library, apply history and backups:** the OS application-data folder (for example `~/Library/Application Support/dev.MCP-Switch.MCP-Switch` on macOS). The newest 20 backups of each config file are kept.
- **Secrets and gateway tokens:** the OS credential store.
- **Logs:** a `logs` folder next to the database, rotated daily and kept for 7 days. Open it from **About → Open logs folder**.

## Development

Requirements: Rust 1.90+, Node.js 22+, and the [Tauri 2 platform prerequisites](https://tauri.app/start/prerequisites/). On Linux also install `libdbus-1-dev` and `pkg-config`.

```bash
npm ci
npm run tauri dev           # desktop app
cargo run -p mcp-switch -- --help
```

Or use the scripts in the repository root: `./run.sh` (desktop app), `./run.sh web` (browser, mock data), `./run.sh cli ARGS`, and `./build.sh` (release app bundle and CLI; `./build.sh check` runs the CI checks first).

Checks (CI runs the same on macOS, Windows and Linux):

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm run lint
npm test
npm run build
```

The Tauri-independent core is in `crates/core`; both `src-tauri` and `crates/cli` use it. The deterministic fixture server in `crates/fixture-server` supports stdio and `--http 127.0.0.1:PORT`, plus `--mode hang`, `--mode crash` and `--mode spawn-child` for failure handling. Tests use temporary homes and fixture files only; they never read or write real client configuration.

See [CONTRIBUTING.md](CONTRIBUTING.md) for the project layout and how to add a client adapter, [docs/RELEASING.md](docs/RELEASING.md) for releases and signing, and [SECURITY.md](SECURITY.md) to report a vulnerability.

## License

[MIT](LICENSE)
