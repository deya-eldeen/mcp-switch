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

Copilot native configuration and VS Code editor-managed configuration are separate adapters. VS Code's `servers` files are not written to Copilot's global file.

Sources:

- [VS Code MCP configuration reference](https://code.visualstudio.com/docs/agents/reference/mcp-configuration)
- [GitHub Copilot CLI MCP servers](https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-mcp-servers)
- [Claude Code MCP](https://code.claude.com/docs/en/mcp)
- [Codex MCP](https://developers.openai.com/codex/mcp/)
- [Antigravity MCP](https://antigravity.google/docs/mcp/)
- [LM Studio MCP](https://lmstudio.ai/docs/app/mcp)
- [Cursor MCP](https://cursor.com/docs/context/mcp)
- [Claude Desktop local servers](https://modelcontextprotocol.io/docs/2026-07-28/develop/connect-local-servers)

Custom adapters accept an absolute path, JSON/JSONC/TOML format, root server-map key, and HTTP URL key. They share the built-in preview, fingerprint, backup, atomic-write, and rollback implementation.
