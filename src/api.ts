import { invoke } from "@tauri-apps/api/core";
import type {
  AppInfo,
  ApplyResult,
  AvailableUpdate,
  Backup,
  ClientInfo,
  ClientPermissions,
  ClientTarget,
  ConfigPreview,
  ConnectionReport,
  CustomAdapter,
  DriftStatus,
  ImportPreview,
  GatewayClient,
  GatewayStatus,
  MatrixStatus,
  PermissionChange,
  ProposedCall,
  RegistryEntry,
  Server,
} from "./types";

const isTauri =
  typeof window !== "undefined" &&
  Boolean(
    (window as unknown as { __TAURI_INTERNALS__?: unknown; __TAURI__?: unknown })
      .__TAURI_INTERNALS__ ||
      (window as unknown as { __TAURI__?: unknown }).__TAURI__,
  );

const mockServers: Server[] = [
  {
    id: "notes-id",
    name: "notes",
    enabled: true,
    description: "Search and capture personal notes (local MCP server)",
    secretFields: [],
    transport: {
      type: "stdio",
      command: "/opt/notes/.venv/bin/python",
      args: ["/opt/notes/mcp_server.py"],
      env: {},
    },
    createdAt: "2026-11-20T10:00:00Z",
    updatedAt: "2026-11-23T11:45:00Z",
    lastTestPassedAt: "2026-11-23T12:00:00Z",
  },
  {
    id: "context-hub-id",
    name: "context-hub",
    enabled: true,
    description: "Central workspace documentation & symbol indexing service",
    secretFields: ["header:Authorization"],
    transport: {
      type: "streamableHttp",
      url: "http://127.0.0.1:8787/mcp/default",
      headers: { Authorization: "Bearer [STORED_IN_KEYCHAIN]" },
    },
    createdAt: "2026-11-21T14:30:00Z",
    updatedAt: "2026-11-23T09:15:00Z",
    lastTestPassedAt: "2026-11-23T11:50:00Z",
  },
  {
    id: "sqlite-explorer-id",
    name: "sqlite-explorer",
    enabled: false,
    description: "Read-only query analyzer for application telemetry",
    secretFields: [],
    transport: {
      type: "stdio",
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-sqlite", "--db", "/var/data/app.db"],
      env: {},
    },
    createdAt: "2026-11-22T08:20:00Z",
    updatedAt: "2026-11-22T08:20:00Z",
  },
];

const mockClients: ClientInfo[] = [
  {
    id: "codex",
    name: "Codex",
    detected: true,
    path: "~/.codex/config.toml",
    format: "toml",
    supportsWorkspace: true,
    supportsComments: true,
    scope: "user",
  },
  {
    id: "claude-code",
    name: "Claude Code",
    detected: true,
    path: "~/.claude.json",
    format: "json",
    supportsWorkspace: true,
    supportsComments: false,
    scope: "user",
  },
  {
    id: "claude-desktop",
    name: "Claude Desktop",
    detected: true,
    path: "~/Library/Application Support/Claude/claude_desktop_config.json",
    format: "json",
    supportsWorkspace: false,
    supportsComments: false,
    scope: "user",
  },
  {
    id: "antigravity",
    name: "Antigravity",
    detected: true,
    path: "~/.gemini/config/mcp_config.json",
    format: "json",
    supportsWorkspace: true,
    supportsComments: false,
    scope: "user",
  },
  {
    id: "copilot",
    name: "GitHub Copilot",
    detected: true,
    path: "~/.copilot/mcp-config.json",
    format: "json",
    supportsWorkspace: true,
    supportsComments: false,
    scope: "user",
  },
  {
    id: "vscode",
    name: "VS Code",
    detected: true,
    path: "~/Library/Application Support/Code/User/mcp.json",
    format: "jsonc",
    supportsWorkspace: true,
    supportsComments: true,
    scope: "user",
  },
  {
    id: "cursor",
    name: "Cursor",
    detected: true,
    path: "~/.cursor/mcp.json",
    format: "json",
    supportsWorkspace: true,
    supportsComments: true,
    scope: "user",
  },
  {
    id: "lm-studio",
    name: "LM Studio",
    detected: false,
    path: "~/.lmstudio/mcp.json",
    format: "json",
    supportsWorkspace: false,
    supportsComments: false,
    scope: "user",
  },
  {
    id: "rovo-cli",
    name: "Rovo CLI",
    detected: false,
    path: "~/.rovo/mcp.json",
    format: "json",
    supportsWorkspace: false,
    supportsComments: false,
    scope: "user",
  },
];

const mockMatrix: MatrixStatus = {
  cells: {
    "notes-id": {
      cursor: true,
      vscode: true,
      codex: true,
      "claude-code": true,
      "claude-desktop": false,
      antigravity: true,
      copilot: false,
      "lm-studio": false,
      "rovo-cli": false,
    },
    "context-hub-id": {
      cursor: true,
      vscode: true,
      codex: false,
      "claude-code": true,
      "claude-desktop": true,
      antigravity: true,
      copilot: true,
      "lm-studio": false,
      "rovo-cli": false,
    },
    "sqlite-explorer-id": {
      cursor: false,
      vscode: false,
      codex: false,
      "claude-code": false,
      "claude-desktop": false,
      antigravity: false,
      copilot: false,
      "lm-studio": false,
      "rovo-cli": false,
    },
  },
  drift: {
    "notes-id": {
      cursor: false,
      vscode: true,
      codex: false,
      "claude-code": false,
      "claude-desktop": false,
      antigravity: false,
      copilot: false,
      "lm-studio": false,
      "rovo-cli": false,
    },
    "context-hub-id": {
      cursor: false,
      vscode: false,
      codex: false,
      "claude-code": false,
      "claude-desktop": false,
      antigravity: false,
      copilot: false,
      "lm-studio": false,
      "rovo-cli": false,
    },
    "sqlite-explorer-id": {
      cursor: false,
      vscode: false,
      codex: false,
      "claude-code": false,
      "claude-desktop": false,
      antigravity: false,
      copilot: false,
      "lm-studio": false,
      "rovo-cli": false,
    },
  },
};

const mockReport: ConnectionReport = {
  success: true,
  tools: [
    {
      name: "search_issues",
      description: "Search open and closed issues by keyword, milestone, or assignee",
      inputSchema: {
        type: "object",
        properties: {
          query: { type: "string", description: "Search keyword or tag filter" },
          status: {
            type: "string",
            description: "Issue status filter",
            enum: ["open", "closed", "all"],
          },
          limit: { type: "integer", description: "Maximum number of results to return" },
        },
        required: ["query"],
      },
    },
    {
      name: "create_task",
      description: "Create a new project task with priority and metadata",
      inputSchema: {
        type: "object",
        properties: {
          title: { type: "string", description: "Task title" },
          description: { type: "string", description: "Detailed description of requirements" },
          priority: { type: "string", enum: ["low", "medium", "high", "urgent"] },
        },
        required: ["title"],
      },
    },
    {
      name: "get_project_summary",
      description: "Retrieve active milestone stats, burndown, and open blockers",
      inputSchema: {
        type: "object",
        properties: {
          milestone: { type: "string", description: "Target milestone name" },
        },
      },
    },
  ],
  logs: [
    "Child process spawned with PID 89412",
    "Sent JSON-RPC initialize request (protocol version 2024-11-05)",
    "Server responded: MCP Switch Fixture Protocol (tools capability enabled)",
    "Initialized successfully in 48ms",
    "Discovered 3 callable tools with valid JSON schemas",
  ],
  stderr: [],
};

const choice = (value: string, label: string, description = "") => ({ value, label, description });
const mockPermissions: ClientPermissions[] = [
  {
    target: { clientId: "claude-code", scope: "user" },
    name: "Claude Code", path: "~/.claude/settings.json", exists: true, format: "json", yolo: false, notes: [],
    fields: [
      { id: "defaultMode", label: "Default mode", description: "The permission mode new sessions start in.", key: "permissions.defaultMode", kind: "choice", value: "acceptEdits", yolo: "bypassPermissions",
        options: [choice("default", "Ask"), choice("acceptEdits", "Accept edits"), choice("plan", "Plan"), choice("auto", "Auto"), choice("dontAsk", "Don't ask"), choice("bypassPermissions", "Bypass permissions")] },
      { id: "allow", label: "Allow", description: "Run without asking, e.g. Bash(npm run test *), mcp__github__*.", key: "permissions.allow", kind: "list", value: ["Bash(npm run test *)"] },
      { id: "ask", label: "Ask", description: "Always ask first.", key: "permissions.ask", kind: "list", value: null },
      { id: "deny", label: "Deny", description: "Never run.", key: "permissions.deny", kind: "list", value: ["Read(./.env)"] },
    ],
  },
  {
    target: { clientId: "codex", scope: "user" },
    name: "Codex", path: "~/.codex/config.toml", exists: true, format: "toml", yolo: true,
    notes: ["YOLO mode matches codex --yolo."],
    fields: [
      { id: "approvalPolicy", label: "Approval policy", description: "When Codex stops to ask.", key: "approval_policy", kind: "choice", value: "never", yolo: "never", options: [choice("on-request", "On request"), choice("never", "Never")] },
      { id: "sandboxMode", label: "Sandbox", description: "What commands can read and write.", key: "sandbox_mode", kind: "choice", value: "danger-full-access", yolo: "danger-full-access", options: [choice("read-only", "Read only"), choice("workspace-write", "Workspace write"), choice("danger-full-access", "Full access")] },
    ],
  },
  {
    target: { clientId: "vscode", scope: "user" },
    name: "VS Code", path: "~/Library/Application Support/Code/User/settings.json", exists: true, format: "jsonc", yolo: false, notes: [],
    fields: [{ id: "globalAutoApprove", label: "Auto-approve all tools", description: "Agents run every tool without confirmation.", key: "chat.tools.global.autoApprove", kind: "toggle", value: null, yolo: true }],
  },
];

export const api = {
  listServers: async (query?: string) => {
    if (isTauri) return invoke<Server[]>("list_servers", { query });
    if (!query) return mockServers;
    return mockServers.filter((s) =>
      s.name.toLowerCase().includes(query.toLowerCase()) ||
      s.description.toLowerCase().includes(query.toLowerCase()),
    );
  },
  saveServer: async (server: Server) => {
    if (isTauri) return invoke<Server>("save_server", { server });
    return server;
  },
  deleteServer: async (id: string) => {
    if (isTauri) return invoke<boolean>("delete_server", { id });
    return true;
  },
  setEnabled: async (id: string, enabled: boolean) => {
    if (isTauri) return invoke<void>("set_server_enabled", { id, enabled });
    const match = mockServers.find((s) => s.id === id);
    if (match) match.enabled = enabled;
  },
  listClients: async (workspace?: string) => {
    if (isTauri) return invoke<ClientInfo[]>("list_clients", { workspace });
    return mockClients;
  },
  /** `enabled: false` previews removing the server from these clients. */
  preview: async (serverId: string, targets: ClientTarget[], enabled?: boolean) => {
    if (isTauri) return invoke<ConfigPreview[]>("preview_changes", { serverId, targets, enabled });
    return targets.map((t) => ({
      id: `preview-${t.clientId}`,
      target: t,
      path: mockClients.find((c) => c.id === t.clientId)?.path || `~/.${t.clientId}/config.json`,
      before: `{\n  // User preferences\n  "telemetry": false,\n  "mcpServers": {}\n}`,
      after: `{\n  // User preferences\n  "telemetry": false,\n  "mcpServers": {\n    "notes": {\n      "command": "/opt/notes/.venv/bin/python",\n      "args": ["/opt/notes/mcp_server.py"]\n    }\n  }\n}`,
      diff: `--- a/${t.clientId}/mcp.json\n+++ b/${t.clientId}/mcp.json\n@@ -2,3 +2,9 @@\n   // User preferences\n   "telemetry": false,\n-  "mcpServers": {}\n+  "mcpServers": {\n+    "notes": {\n+      "command": "/opt/notes/.venv/bin/python",\n+      "args": [\n+        "/opt/notes/mcp_server.py"\n+      ]\n+    }\n+  }\n }`,
      fingerprint: "sha256-mock-hash",
      existed: true,
    }));
  },
  apply: async (serverId: string, previews: ConfigPreview[], enabled?: boolean): Promise<ApplyResult[]> => {
    if (isTauri) return invoke<ApplyResult[]>("apply_changes", { serverId, previews, enabled });
    for (const p of previews) if (mockMatrix.drift[serverId]) mockMatrix.drift[serverId][p.target.clientId] = false;
    return previews.map((p) => ({
      clientId: p.target.clientId,
      path: p.path,
      success: true,
      backupId: `backup-${p.target.clientId}-123`,
    }));
  },
  test: async (serverId: string, timeoutSeconds = 15) => {
    if (isTauri) return invoke<ConnectionReport>("test_connection", { serverId, timeoutSeconds });
    return mockReport;
  },
  callTool: async (serverId: string, toolName: string, args: unknown) => {
    if (isTauri) return invoke<{ content: unknown; isError: boolean }>("call_tool", { serverId, toolName, arguments: args });
    return {
      content: {
        status: "success",
        matched_issues: [
          { id: "JLY-104", title: "Implement token auto-refresh", priority: "high", state: "open" },
          { id: "JLY-108", title: "Add token revocation hook", priority: "medium", state: "in_progress" },
        ],
        count: 2,
      },
      isError: false,
    };
  },
  listPermissions: async (workspace?: string) => {
    if (isTauri) return invoke<ClientPermissions[]>("list_permissions", { workspace });
    return workspace ? [] : (JSON.parse(JSON.stringify(mockPermissions)) as ClientPermissions[]);
  },
  previewPermissions: async (change: PermissionChange) => {
    if (isTauri) return invoke<ConfigPreview>("preview_permissions", { change });
    const client = mockPermissions.find((item) => item.target.clientId === change.target.clientId);
    const lines = Object.entries(change.values).map(([id, value]) => {
      const field = client?.fields.find((item) => item.id === id);
      return `-  ${field?.key}: ${JSON.stringify(field?.value ?? null)}\n+  ${field?.key}: ${JSON.stringify(value)}`;
    });
    const path = client?.path ?? "";
    return {
      id: crypto.randomUUID(), target: change.target, path, before: "", after: "",
      diff: `--- a/${path}\n+++ b/${path}\n@@ mock @@\n${lines.join("\n")}\n`,
      fingerprint: "sha256-mock-hash", existed: true,
    } satisfies ConfigPreview;
  },
  applyPermissions: async (change: PermissionChange, preview: ConfigPreview) => {
    if (isTauri) return invoke<ApplyResult>("apply_permissions", { change, preview });
    const client = mockPermissions.find((item) => item.target.clientId === change.target.clientId);
    for (const field of client?.fields ?? []) if (field.id in change.values) field.value = change.values[field.id];
    if (client) client.yolo = client.fields.some((field) => field.yolo !== undefined) && client.fields.every((field) => field.yolo === undefined || JSON.stringify(field.yolo) === JSON.stringify(field.value));
    return { clientId: change.target.clientId, path: preview.path, success: true, backupId: "mock-backup" } satisfies ApplyResult;
  },
  backups: async () => {
    if (isTauri) return invoke<Backup[]>("list_backups");
    return [
      { id: "b1", clientId: "cursor", path: "~/.cursor/mcp.json", createdAt: "2026-11-23T11:45:00Z", existed: true },
      { id: "b2", clientId: "vscode", path: "~/Library/Application Support/Code/User/mcp.json", createdAt: "2026-11-23T11:30:00Z", existed: true },
      { id: "b3", clientId: "codex", path: "~/.codex/config.toml", createdAt: "2026-11-23T09:15:00Z", existed: true },
      { id: "b4", clientId: "claude-code", path: "~/.claude.json", createdAt: "2026-11-22T16:00:00Z", existed: true },
    ];
  },
  rollback: async (backupId: string) => {
    if (isTauri) return invoke<string>("rollback", { backupId });
    return "Rolled back successfully";
  },
  previewImport: async (text: string): Promise<ImportPreview> => {
    if (isTauri) return invoke<ImportPreview>("preview_import", { text });
    return mockImportPreview(text);
  },
  deleteBackup: async (backupId: string) => {
    if (isTauri) return invoke<boolean>("delete_backup", { backupId });
    return true;
  },
  appInfo: async (): Promise<AppInfo> => {
    if (isTauri) return invoke<AppInfo>("app_info");
    return { version: "0.1.0", logDir: "~/Library/Application Support/dev.MCP-Switch.MCP-Switch/logs", secretsPersistent: true, updaterConfigured: false };
  },
  openLogsFolder: async () => {
    if (isTauri) return invoke<void>("open_logs_folder");
  },
  checkForUpdate: async (): Promise<AvailableUpdate | null> => {
    if (isTauri) return invoke<AvailableUpdate | null>("check_for_update");
    return null;
  },
  installUpdate: async () => {
    if (isTauri) return invoke<void>("install_update");
  },
  drift: async (serverId: string, clientId: string): Promise<DriftStatus> => {
    if (isTauri) return invoke<DriftStatus>("drift_status", { serverId, clientId });
    const path = mockClients.find((c) => c.id === clientId)?.path || "";
    const drifted = Boolean(mockMatrix.drift[serverId]?.[clientId]);
    if (!drifted) return { clientId, path, drifted, configured: Boolean(mockMatrix.cells[serverId]?.[clientId]), diff: "" };
    const managedEntry = { command: "/usr/local/bin/python", args: ["server.py"] };
    const externalEntry = { command: "/usr/local/bin/python", args: ["server.py", "--debug"], env: { LOG_LEVEL: "debug" } };
    return {
      clientId, path, drifted, configured: true, managedEntry, externalEntry,
      diff: `--- written by MCP Switch\n+++ now in ${path}\n@@ -1,6 +1,10 @@\n {\n   "args": [\n-    "server.py"\n+    "server.py",\n+    "--debug"\n   ],\n-  "command": "/usr/local/bin/python"\n+  "command": "/usr/local/bin/python",\n+  "env": {\n+    "LOG_LEVEL": "debug"\n+  }\n }\n`,
    };
  },
  /** Accepts the client's file as it is; returns the updated server, or null when the entry was removed there. */
  importExternal: async (serverId: string, target: ClientTarget): Promise<Server | null> => {
    if (isTauri) return invoke<Server | null>("import_external", { serverId, target });
    if (mockMatrix.drift[serverId]) mockMatrix.drift[serverId][target.clientId] = false;
    return mockServers.find((server) => server.id === serverId) ?? null;
  },
  saveAdapter: async (adapter: CustomAdapter) => {
    if (isTauri) return invoke<void>("save_custom_adapter", { adapter });
  },
  registry: async (query: string, baseUrl?: string): Promise<RegistryEntry[]> => {
    if (isTauri) return invoke<RegistryEntry[]>("registry_search", { query, baseUrl });
    return [
      {
        name: "github-tools",
        description: "Official GitHub tool server for issues, PRs, and repositories",
        version: "1.2.0",
        draft: {
          id: "draft-github",
          name: "github-tools",
          enabled: true,
          description: "Official GitHub tool server for issues, PRs, and repositories",
          secretFields: ["env:GITHUB_PERSONAL_ACCESS_TOKEN"],
          transport: {
            type: "stdio",
            command: "npx",
            args: ["-y", "@modelcontextprotocol/server-github"],
            env: { GITHUB_PERSONAL_ACCESS_TOKEN: "$GITHUB_TOKEN" },
          },
          createdAt: new Date().toISOString(),
          updatedAt: new Date().toISOString(),
        },
      },
    ];
  },
  createGatewayClient: async (input: { name: string; allowedTools: string[] }) => {
    if (isTauri) return invoke<{ client: GatewayClient; token: string }>("create_gateway_client", { input });
    return {
      client: { id: "client-cursor-dev", name: input.name, tokenReference: "tok-ref-1", allowedTools: input.allowedTools },
      token: "switch_live_sec_89f02b3c4d5e6a718293",
    };
  },
  deleteGatewayClient: async (id: string) => {
    if (isTauri) return invoke<boolean>("delete_gateway_client", { id });
    return true;
  },
  gatewayClients: async () => {
    if (isTauri) return invoke<GatewayClient[]>("list_gateway_clients");
    return [
      {
        id: "client-cursor-dev",
        name: "Cursor Development",
        tokenReference: "tok-1",
        allowedTools: ["notes__search_notes", "notes__create_note"],
      },
      {
        id: "client-claude-agent",
        name: "Claude Code Agent",
        tokenReference: "tok-2",
        allowedTools: ["context-hub__get_summary"],
      },
    ];
  },
  startGateway: async (port: number, serverIds: string[], clientIds: string[]) => {
    if (isTauri) return invoke<GatewayStatus>("start_gateway", { port, serverIds, clientIds });
    return {
      running: true,
      address: `127.0.0.1:${port}`,
      upstreams: { notes: true, "context-hub": true },
      logs: [
        `[12:30:00] Gateway listening on http://127.0.0.1:${port}/mcp/{client}`,
        "[12:30:01] Initialized upstream 'notes' (stdio)",
        "[12:30:01] Connected upstream 'context-hub' (Streamable HTTP)",
        "[12:30:10] Client 'Cursor Development' connected (allowed: 2 tools)",
        "[12:30:12] Health probe returned HTTP 200 OK",
      ],
    };
  },
  stopGateway: async () => {
    if (isTauri) return invoke<void>("stop_gateway");
  },
  gatewayStatus: async () => {
    if (isTauri) return invoke<GatewayStatus>("gateway_status");
    return {
      running: true,
      address: "127.0.0.1:8787",
      upstreams: { notes: true, "context-hub": true },
      logs: [
        "[12:30:00] Gateway listening on http://127.0.0.1:8787/mcp/{client}",
        "[12:30:01] Initialized upstream 'notes' (stdio)",
        "[12:30:01] Connected upstream 'context-hub' (Streamable HTTP)",
        "[12:30:10] Client 'Cursor Development' authorized with Bearer token",
        "[12:30:14] Enforced allowlist policy: notes__search_notes permitted",
      ],
    };
  },
  getMatrix: async (): Promise<MatrixStatus> => {
    if (isTauri) return invoke<MatrixStatus>("get_matrix");
    return {
      cells: JSON.parse(JSON.stringify(mockMatrix.cells)),
      drift: JSON.parse(JSON.stringify(mockMatrix.drift)),
    };
  },
  toggleClientServer: async (
    serverId: string,
    clientId: string,
    enabled: boolean,
  ): Promise<ApplyResult> => {
    if (isTauri) {
      return invoke<ApplyResult>("toggle_client_server", {
        serverId,
        clientId,
        enabled,
      });
    }
    if (!mockMatrix.cells[serverId]) mockMatrix.cells[serverId] = {};
    mockMatrix.cells[serverId][clientId] = enabled;
    return {
      clientId,
      path: mockClients.find((c) => c.id === clientId)?.path || "",
      success: true,
      backupId: `backup-${clientId}-${Date.now()}`,
    };
  },
  ollamaModels: async (endpoint: string) => {
    if (isTauri) return invoke<string[]>("ollama_models", { endpoint });
    return ["llama3.2:latest", "qwen2.5-coder:7b", "mistral-nemo:latest"];
  },
  ollamaPropose: async (endpoint: string, model: string, prompt: string, serverId: string, toolNames: string[]) => {
    if (isTauri) return invoke<ProposedCall>("ollama_propose", { endpoint, model, prompt, serverId, toolNames });
    return {
      model,
      toolName: toolNames[0] || "search_issues",
      arguments: { query: "auth token refresh", status: "open", limit: 5 },
      valid: true,
      message: "Model produced conforming arguments matching the inputSchema.",
    };
  },
  ollamaFollowUp: async (endpoint: string, proposal: ProposedCall, prompt: string, result: unknown) => {
    if (isTauri) return invoke<string>("ollama_follow_up", { endpoint, proposal, prompt, result });
    return "Based on the search results, there are two active tickets regarding auth token handling: JLY-104 (token auto-refresh) and JLY-108 (token revocation hook). Would you like to update their status?";
  },
};

/** Browser-preview stand-in for the Rust importer: handles mcpServers/servers JSON only. */
function mockImportPreview(text: string): ImportPreview {
  const parsed = JSON.parse(text) as Record<string, unknown>;
  const map = (parsed.mcpServers ?? parsed.servers) as Record<string, Record<string, unknown>> | undefined;
  if (!map) throw new Error("No MCP servers found (browser preview only understands mcpServers/servers)");
  const now = new Date().toISOString();
  return {
    format: parsed.mcpServers ? "mcpServers" : "vsCode",
    formatLabel: parsed.mcpServers ? "mcpServers config (Claude, Cursor, Copilot, Antigravity, LM Studio…)" : "VS Code mcp.json",
    candidates: Object.entries(map).map(([name, entry]) => {
      const existing = mockServers.find((server) => server.name.toLowerCase() === name.toLowerCase());
      const transport: Server["transport"] = typeof entry.command === "string"
        ? { type: "stdio", command: entry.command, args: (entry.args as string[]) ?? [], env: (entry.env as Record<string, string>) ?? {} }
        : { type: "streamableHttp", url: String(entry.url ?? ""), headers: (entry.headers as Record<string, string>) ?? {} };
      return {
        server: { id: crypto.randomUUID(), name, enabled: true, description: "", secretFields: [], transport, createdAt: now, updatedAt: now },
        source: `mcpServers.${name}`,
        warnings: [],
        existingId: existing?.id,
        identical: false,
      };
    }),
  };
}
