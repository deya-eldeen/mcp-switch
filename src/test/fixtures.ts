import type { ClientInfo, Server } from "../types";

export function server(overrides: Partial<Server> = {}): Server {
  return {
    id: "srv-1",
    name: "fixture",
    enabled: true,
    description: "Test server",
    secretFields: [],
    transport: { type: "stdio", command: "/opt/fixture", args: [], env: {} },
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
    ...overrides,
  };
}

export function client(overrides: Partial<ClientInfo> = {}): ClientInfo {
  return {
    id: "cursor",
    name: "Cursor",
    detected: true,
    path: "/home/test/.cursor/mcp.json",
    format: "json",
    supportsWorkspace: true,
    supportsComments: false,
    scope: "user",
    ...overrides,
  };
}
