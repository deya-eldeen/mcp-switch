# Client configuration reference

Verified against vendor documentation on 2026-11-23. User scope is always the default. Workspace scope is only offered after an explicit selection.

| Client | User path | Workspace path | Mapping |
|---|---|---|---|
| Codex | `$CODEX_HOME/config.toml`, else `~/.codex/config.toml` | `.codex/config.toml` | `[mcp_servers.<name>]`, `url`, `http_headers` |
| Claude Code | `$CLAUDE_CONFIG_DIR/.claude.json`, else `~/.claude.json` | `.mcp.json` | `mcpServers`, explicit `stdio` / `http` type |
| Claude Desktop | macOS `~/Library/Application Support/Claude/claude_desktop_config.json`; Windows `%APPDATA%\Claude\...`; Linux `$XDG_CONFIG_HOME/Claude/...` | Not offered | `mcpServers` |
| Antigravity | `~/.gemini/config/mcp_config.json` | `.agents/mcp_config.json` | `mcpServers`, `serverUrl` |
| GitHub Copilot | `$COPILOT_HOME/mcp-config.json`, else `~/.copilot/mcp-config.json` | `.mcp.json` | Native Copilot `mcpServers` |
| VS Code | `Code/User/mcp.json` or `Code/User/profiles/<id>/mcp.json` under the OS application-data directory | `.vscode/mcp.json` | Editor-managed `servers`, JSONC preserved |
| Cursor | `~/.cursor/mcp.json` | `.cursor/mcp.json` | `mcpServers` |
| LM Studio | `~/.lmstudio/mcp.json` | Not offered | Independent `mcpServers` config |
| Rovo CLI | `~/.rovo/mcp.json` | Not offered | `mcpServers`, explicit `transport` (`stdio` or `http`) |

Copilot native configuration and VS Code editor-managed configuration are separate adapters. VS Code's `servers` files are not written to Copilot's global file.

Sources:

- [VS Code MCP configuration reference](https://code.visualstudio.com/docs/agents/reference/mcp-configuration)
- [GitHub Copilot CLI MCP servers](https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-mcp-servers)
- [Claude Code MCP](https://code.claude.com/docs/en/mcp)
- [Codex MCP](https://developers.openai.com/codex/mcp/)
- [Antigravity MCP](https://antigravity.google/docs/mcp/)
- [LM Studio MCP](https://lmstudio.ai/docs/app/mcp)
- [Rovo CLI – MCP servers](https://community.atlassian.com/forums/discussion/3315222/introducing-rovo-cli-beta)
- [Cursor MCP](https://cursor.com/docs/context/mcp)
- [Claude Desktop local servers](https://modelcontextprotocol.io/docs/2026-07-28/develop/connect-local-servers)

Custom adapters accept an absolute path, JSON/JSONC/TOML format, root server-map key, and HTTP URL key. They share the built-in preview, fingerprint, backup, atomic-write, and rollback implementation.

## Permission settings

**Permissions** in the app (or `mcp-switch permissions`) edits each client's own approval settings: how much an agent may do without asking. Verified against vendor documentation on 2026-11-28. Changes use the same preview, fingerprint check, backup, atomic write and rollback as MCP entries, and comments and unrelated settings are kept.

YOLO mode sets the values marked below. Turning it off removes those settings, so the client goes back to its default.

| Client | User file | Workspace file | Settings | YOLO mode |
|---|---|---|---|---|
| Claude Code | `$CLAUDE_CONFIG_DIR/settings.json`, else `~/.claude/settings.json` | `.claude/settings.local.json` | `permissions.defaultMode` (`default`, `acceptEdits`, `plan`, `auto`, `dontAsk`, `bypassPermissions`); `permissions.allow`, `ask`, `deny` rule lists | `defaultMode = "bypassPermissions"` (user only: Claude Code ignores `auto` and `bypassPermissions` in project files) |
| Codex | `$CODEX_HOME/config.toml`, else `~/.codex/config.toml` | Not offered | `approval_policy` (`on-request`, `never`); `sandbox_mode` (`read-only`, `workspace-write`, `danger-full-access`) | `approval_policy = "never"` and `sandbox_mode = "danger-full-access"`, as `codex --yolo` |
| GitHub Copilot CLI | `$COPILOT_HOME/settings.json`, else `~/.copilot/settings.json` | Not offered | `defaultPermissionMode` (`manual`, `assisted`, `allow-all`) | `"allow-all"`, as `--allow-all` |
| Cursor CLI | `~/.cursor/cli-config.json` | `.cursor/cli.json` (rules only) | `approvalMode` (`allowlist`, `auto-review`, `unrestricted`); `permissions.allow`, `deny` rule lists. `version` and both lists are added when missing because the CLI requires them | `approvalMode = "unrestricted"` |
| VS Code | `Code/User/settings.json` or `Code/User/profiles/<id>/settings.json` | Not offered | `chat.tools.global.autoApprove` | `true` |

Claude Desktop, Antigravity and LM Studio keep their approval settings inside the app, so they are not offered. Codex's deprecated `on-failure` and retired `untrusted` policies are shown when present but cannot be chosen.

Sources:

- [Claude Code permissions](https://code.claude.com/docs/en/permissions) and [permission modes](https://code.claude.com/docs/en/permission-modes)
- [Codex configuration reference](https://learn.chatgpt.com/docs/config-file/config-reference) and [approvals and security](https://learn.chatgpt.com/codex/agent-approvals-security)
- [GitHub Copilot CLI configuration directory](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-config-dir-reference)
- [Cursor CLI configuration](https://cursor.com/docs/cli/reference/configuration) and [permissions](https://cursor.com/docs/cli/reference/permissions)
- [VS Code Copilot settings](https://code.visualstudio.com/docs/copilot/reference/copilot-settings)
