# Contributing to MCP Switch

Thanks for helping. This guide covers setup, the checks CI runs, and how changes get merged.

## Ground rules

- **Never touch real client configuration in tests.** Every test uses a temporary home directory, a temporary database and fixture files. Tests that read or write `~/.cursor`, `~/.claude.json` or similar will not be merged.
- **No telemetry, no accounts, no network calls the user didn't ask for.** The registry search, Ollama and update checks are all user-initiated or user-configurable.
- **Secrets stay in the OS credential store.** Never write secret values to the SQLite database, logs, error messages or test snapshots.
- Security problems go through [SECURITY.md](SECURITY.md), not public issues.

## Setup

Requirements: Rust 1.90+, Node.js 22+, and the [Tauri 2 prerequisites](https://tauri.app/start/prerequisites/) for your OS. On Linux you also need `libdbus-1-dev` and `pkg-config` for the Secret Service credential store.

```bash
npm ci
npm run tauri dev           # desktop app with hot reload
cargo run -p mcp-switch -- --help
```

The desktop app and the CLI share one database. While developing the CLI, pass
`--database /tmp/switch-dev.db` to keep your real library untouched. That flag
only isolates the library: `--home /tmp/mcp-switch-home` is what keeps
`apply`/`rollback` away from your real client configuration.

## Project layout

| Path | What lives there |
|---|---|
| `crates/core` | Everything that matters: config adapters, comment-preserving edits, backups, the SQLite store, secrets, the MCP tester and the gateway. No Tauri dependency. |
| `crates/cli` | The `mcp-switch` command-line tool. |
| `crates/fixture-server` | A deterministic MCP server used by the end-to-end tests (`--mode hang`, `--mode crash`, `--mode spawn-child`, `--http`). |
| `src-tauri` | Thin Tauri command layer over `crates/core`. |
| `src` | React UI. `src/api.ts` is the only place that talks to Tauri. |

Put logic in `crates/core` so the CLI and the desktop app behave the same.

## Checks

CI runs all of these on macOS, Windows and Linux. Run them before opening a pull request:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm run lint
npm test                    # type-check + Vitest
npm run build
```

The desktop crate embeds `dist/`, so run `npm run build` once before `cargo clippy`/`cargo test` on a fresh checkout.

CI also runs `cargo deny` (licenses, advisories, sources) and `npm audit`. New dependencies must use a permissive license listed in [deny.toml](deny.toml).

### npm note

npm 10 and 11 can crash with `Cannot read properties of null (reading 'edgesOut')` when **adding** packages that have exact-version optional peers (vitest does). `npm ci` from the lockfile is unaffected. If you hit it while adding a dependency, run that one command with a newer npm: `npx npm@latest install -D <package>`.

## Tests

- Rust unit tests live next to the code; integration tests are in each crate's `tests/` folder.
- Gateway and connection behavior is tested end to end against `crates/fixture-server`.
- Frontend tests use Vitest and Testing Library and mock `src/api.ts`. Prefer queries by role and accessible name.
- A bug fix should come with a test that fails without the fix.

## Adding a client adapter

1. Add the client's paths to `crates/core/src/paths.rs` and its entry mapping to `crates/core/src/config/mod.rs`.
2. Document the paths and the vendor source in [docs/CONFIGURATION.md](docs/CONFIGURATION.md).
3. Add the client to the apply/rollback test in `crates/core/tests/config.rs`.

If you only need a one-off mapping, a custom adapter in the app may be enough.

## Database changes

Schema changes are migrations appended to `MIGRATIONS` in `crates/core/src/store.rs`. Never edit a migration that has been released. Add a test that upgrades a database from the previous schema.

## Pull requests

- Keep each pull request focused on one change and describe the user-visible effect.
- Add an entry under **Unreleased** in [CHANGELOG.md](CHANGELOG.md) for anything users will notice.
- By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE).
