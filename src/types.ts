export type Transport =
  | { type: "stdio"; command: string; args: string[]; cwd?: string; env: Record<string, string> }
  | { type: "streamableHttp"; url: string; headers: Record<string, string> };

export interface Server {
  id: string;
  name: string;
  transport: Transport;
  enabled: boolean;
  description: string;
  secretFields: string[];
  createdAt: string;
  updatedAt: string;
  lastTestPassedAt?: string;
}

export interface Tool {
  name: string;
  description?: string;
  inputSchema: { type?: string; properties?: Record<string, Schema>; required?: string[]; [key: string]: unknown };
}

export interface Schema {
  type?: string | string[];
  description?: string;
  default?: unknown;
  enum?: unknown[];
  properties?: Record<string, Schema>;
  items?: Schema;
}

export type Scope = "user" | "workspace";
export interface ClientTarget { clientId: string; scope: Scope; workspace?: string; profileId?: string }
export interface ClientInfo {
  id: string; name: string; detected: boolean; path: string;
  format: "json" | "jsonc" | "toml"; supportsWorkspace: boolean; supportsComments: boolean;
  scope: Scope; profileId?: string;
}
export interface ConfigPreview {
  id: string; target: ClientTarget; path: string; before: string; after: string;
  diff: string; fingerprint: string; existed: boolean;
}
export interface ApplyResult { clientId: string; path: string; success: boolean; backupId?: string; error?: string }
export interface ConnectionReport { success: boolean; tools: Tool[]; logs: string[]; stderr: string[]; error?: string }
export interface Backup { id: string; clientId: string; path: string; createdAt: string; existed: boolean }
export interface RegistryEntry { name: string; description: string; version: string; draft: Server }
export interface CustomAdapter { id: string; name: string; path: string; format: "json" | "jsonc" | "toml"; rootKey: string; httpUrlKey: string; remoteType: string }
export interface GatewayClient { id: string; name: string; tokenReference: string; allowedTools: string[] }
export interface GatewayStatus { running: boolean; address?: string; upstreams: Record<string, boolean>; logs: string[] }
export interface ProposedCall { model: string; toolName: string; arguments: unknown; valid: boolean; message: string }
export type ImportFormat = "mcpServers" | "vsCode" | "vsCodeSettings" | "zed" | "codexToml" | "registry" | "mcpSwitch" | "serverMap" | "singleEntry";
export interface ImportCandidate { server: Server; source: string; warnings: string[]; error?: string; existingId?: string; identical: boolean }
export interface ImportPreview { format: ImportFormat; formatLabel: string; candidates: ImportCandidate[] }
export interface AppInfo { version: string; logDir: string; secretsPersistent: boolean; updaterConfigured: boolean }
export interface AvailableUpdate { version: string; notes?: string }
/** This server's entry in a client's file compared with what MCP Switch last wrote there. */
export interface DriftStatus {
  clientId: string;
  path: string;
  drifted: boolean;
  configured: boolean;
  externalEntry?: unknown;
  /** Absent when the server was turned off for this client. */
  managedEntry?: unknown;
  diff: string;
  readError?: string;
}
export interface MatrixStatus {
  cells: Record<string, Record<string, boolean>>;
  drift: Record<string, Record<string, boolean>>;
}

export function emptyServer(): Server {
  const now = new Date().toISOString();
  return {
    id: crypto.randomUUID(), name: "", enabled: true, description: "", secretFields: [],
    transport: { type: "stdio", command: "", args: [], env: {} }, createdAt: now, updatedAt: now,
  };
}
