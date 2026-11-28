import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import type { ClientInfo, ConfigPreview, MatrixStatus, Server } from "./types";
import { Modal } from "./Servers";
import { DriftDetails } from "./Drift";

interface Props {
  servers: Server[];
  reload: (query?: string) => Promise<void>;
  onError: (error: string) => void;
}

export default function Switch({ servers, reload, onError }: Props) {
  const [clients, setClients] = useState<ClientInfo[]>([]);
  const [matrix, setMatrix] = useState<MatrixStatus>({ cells: {}, drift: {} });
  const [loading, setLoading] = useState(false);
  const [busyCell, setBusyCell] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [transportFilter, setTransportFilter] = useState<"all" | "stdio" | "streamableHttp">("all");
  const [toast, setToast] = useState<string | null>(null);
  const [previewModal, setPreviewModal] = useState<{
    server: Server;
    client: ClientInfo;
    preview: ConfigPreview;
  } | null>(null);
  const [driftModal, setDriftModal] = useState<{ server: Server; client: ClientInfo } | null>(null);

  const loadData = useCallback(async () => {
    setLoading(true);
    try {
      const [fetchedClients, fetchedMatrix] = await Promise.all([
        api.listClients(),
        api.getMatrix(),
        reload(),
      ]);
      setClients(fetchedClients);
      setMatrix(fetchedMatrix);
    } catch (reason) {
      onError(String(reason));
    } finally {
      setLoading(false);
    }
  }, [onError, reload]);

  useEffect(() => {
    void loadData();
  }, [loadData]);

  const showToast = (message: string) => {
    setToast(message);
    setTimeout(() => setToast(null), 3500);
  };

  const handleToggle = async (server: Server, client: ClientInfo, currentVal: boolean) => {
    const cellKey = `${server.id}:${client.id}`;
    setBusyCell(cellKey);
    const nextVal = !currentVal;

    // Optimistically update
    setMatrix((prev) => ({
      ...prev,
      cells: {
        ...prev.cells,
        [server.id]: {
          ...(prev.cells[server.id] || {}),
          [client.id]: nextVal,
        },
      },
    }));

    try {
      const result = await api.toggleClientServer(server.id, client.id, nextVal);
      if (!result.success) {
        throw new Error(result.error || "Failed to update configuration");
      }
      showToast(
        nextVal
          ? `✓ Enabled ${server.name} for ${client.name}`
          : `⊘ Removed ${server.name} from ${client.name}`
      );
      // Refresh matrix to sync latest fingerprints and external drift
      const updated = await api.getMatrix();
      setMatrix(updated);
    } catch (reason) {
      // Revert optimistic update
      setMatrix((prev) => ({
        ...prev,
        cells: {
          ...prev.cells,
          [server.id]: {
            ...(prev.cells[server.id] || {}),
            [client.id]: currentVal,
          },
        },
      }));
      onError(String(reason));
    } finally {
      setBusyCell(null);
    }
  };

  const handleToggleRow = async (server: Server, enableAll: boolean) => {
    const targets = clients.map((c) => ({
      clientId: c.id,
      scope: "user" as const,
      profileId: c.profileId,
    }));
    try {
      setBusyCell(`row:${server.id}`);
      const previews = await api.preview(server.id, targets, enableAll);
      const results = await api.apply(server.id, previews, enableAll);
      const successful = results.filter((r) => r.success).length;
      const failed = results.filter((r) => !r.success);
      showToast(
        enableAll
          ? `Enabled ${server.name} across ${successful} providers`
          : `Removed ${server.name} across ${successful} providers`
      );
      if (failed.length > 0) {
        onError(failed.map((r) => `${r.clientId}: ${r.error ?? "failed"}`).join("\n"));
      }
      await loadData();
    } catch (reason) {
      onError(String(reason));
    } finally {
      setBusyCell(null);
    }
  };

  const handlePreview = async (server: Server, client: ClientInfo) => {
    try {
      const currentVal = Boolean(matrix.cells[server.id]?.[client.id]);
      const previews = await api.preview(
        server.id,
        [{ clientId: client.id, scope: "user", profileId: client.profileId }],
        !currentVal,
      );
      if (previews[0]) {
        setPreviewModal({ server, client, preview: previews[0] });
      }
    } catch (reason) {
      onError(String(reason));
    }
  };

  const filteredServers = servers.filter((s) => {
    const matchesSearch =
      s.name.toLowerCase().includes(search.toLowerCase()) ||
      s.description.toLowerCase().includes(search.toLowerCase());
    const matchesTransport =
      transportFilter === "all" || s.transport.type === transportFilter;
    return matchesSearch && matchesTransport;
  });

  const totalConnections = Object.values(matrix.cells).reduce(
    (acc, row) => acc + Object.values(row).filter(Boolean).length,
    0
  );

  return (
    <section className="page switch-page">
      <header className="page-header">
        <div>
          <p className="eyebrow">LIVE CONFIGURATION MATRIX</p>
          <h1>MCP Switch</h1>
          <p>
            Toggle servers on/off across all AI providers. Atomic writes protect comments and unrelated settings.
          </p>
        </div>
        <div className="header-actions">
          <button
            className="button secondary"
            onClick={() => void loadData()}
            disabled={loading}
          >
            {loading ? "Scanning…" : "↻ Rescan files"}
          </button>
        </div>
      </header>

      {toast && <div className="toast success-toast">{toast}</div>}

      <div className="switch-stats-bar">
        <div className="stat-card">
          <small>REGISTERED SERVERS</small>
          <strong>{servers.length}</strong>
        </div>
        <div className="stat-card">
          <small>AI CLIENT PROVIDERS</small>
          <strong>{clients.length}</strong>
        </div>
        <div className="stat-card highlight">
          <small>ACTIVE CONNECTIONS</small>
          <strong>{totalConnections}</strong>
        </div>
      </div>

      <div className="switch-controls">
        <input
          className="search switch-search"
          placeholder="Filter servers by name or description…"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        <div className="filter-pills">
          <button
            className={transportFilter === "all" ? "pill active" : "pill"}
            onClick={() => setTransportFilter("all")}
          >
            All transports
          </button>
          <button
            className={transportFilter === "stdio" ? "pill active" : "pill"}
            onClick={() => setTransportFilter("stdio")}
          >
            Stdio
          </button>
          <button
            className={transportFilter === "streamableHttp" ? "pill active" : "pill"}
            onClick={() => setTransportFilter("streamableHttp")}
          >
            Streamable HTTP
          </button>
        </div>
      </div>

      {servers.length === 0 ? (
        <div className="panel empty detail-empty">
          <strong>No MCP servers in library</strong>
          <p>Add a server or import a registry draft in the Servers tab to start switching.</p>
        </div>
      ) : (
        <div className="switch-matrix-container panel">
          <div className="table-responsive">
            <table className="switch-matrix-table">
              <thead>
                <tr>
                  <th className="sticky-col server-header-cell">
                    <div className="th-content">
                      <span>MCP Server</span>
                      <small className="muted">{filteredServers.length} servers</small>
                    </div>
                  </th>
                  {clients.map((client) => (
                    <th key={client.id} className="provider-header-cell">
                      <div className="provider-header-content">
                        <div className="provider-name-line">
                          <span
                            className={
                              client.detected
                                ? "status-dot detected"
                                : "status-dot undetected"
                            }
                            title={
                              client.detected
                                ? "Detected on disk"
                                : "Configuration will be created"
                            }
                          />
                          <strong>{client.name}</strong>
                        </div>
                        <div className="provider-sub">
                          <span className="badge small-badge">{client.format.toUpperCase()}</span>
                          <span className="badge small-badge">
                            {client.supportsComments ? "JSONC" : "Plain"}
                          </span>
                        </div>
                      </div>
                    </th>
                  ))}
                  <th className="actions-header-cell">Row Controls</th>
                </tr>
              </thead>
              <tbody>
                {filteredServers.map((server) => {
                  const isRowBusy = busyCell === `row:${server.id}`;
                  return (
                    <tr key={server.id} className="matrix-row">
                      <td className="sticky-col server-cell">
                        <div className="server-cell-content">
                          <span
                            className={
                              server.enabled ? "server-icon enabled" : "server-icon"
                            }
                          >
                            {server.name.slice(0, 1).toUpperCase()}
                          </span>
                          <div className="server-cell-info">
                            <strong>{server.name}</strong>
                            <small className="muted">
                              {server.transport.type === "stdio"
                                ? `stdio: ${server.transport.command}`
                                : `http: ${server.transport.url}`}
                            </small>
                          </div>
                        </div>
                      </td>
                      {clients.map((client) => {
                        const cellKey = `${server.id}:${client.id}`;
                        const isConfigured = Boolean(matrix.cells[server.id]?.[client.id]);
                        const isDrifted = Boolean(matrix.drift[server.id]?.[client.id]);
                        const isBusy = busyCell === cellKey || isRowBusy;

                        return (
                          <td key={client.id} className="matrix-toggle-cell">
                            <div className="toggle-wrapper">
                              <button
                                type="button"
                                role="switch"
                                aria-checked={isConfigured}
                                aria-label={`${server.name} for ${client.name}`}
                                disabled={isBusy}
                                className={`switch-toggle ${isConfigured ? "on" : "off"} ${
                                  isBusy ? "loading" : ""
                                }`}
                                onClick={() => void handleToggle(server, client, isConfigured)}
                                title={`${isConfigured ? "Turn OFF" : "Turn ON"} for ${
                                  client.name
                                } (${client.path})`}
                              >
                                <span className="slider" />
                                <span className="switch-label">
                                  {isBusy ? "…" : isConfigured ? "ON" : "OFF"}
                                </span>
                              </button>
                              {isDrifted && (
                                <button
                                  type="button"
                                  className="badge amber small-badge drift-pill"
                                  aria-label={`Review drift of ${server.name} in ${client.name}`}
                                  title="Changed outside MCP Switch. Click to see what changed."
                                  onClick={() => setDriftModal({ server, client })}
                                >
                                  DRIFT
                                </button>
                              )}
                              <button
                                className="cell-diff-btn"
                                aria-label="diff"
                                onClick={() => void handlePreview(server, client)}
                                title="Inspect per-client diff"
                              >
                                diff
                              </button>
                            </div>
                          </td>
                        );
                      })}
                      <td className="matrix-actions-cell">
                        <div className="row-actions">
                          <button
                            className="text-button"
                            disabled={isRowBusy}
                            onClick={() => void handleToggleRow(server, true)}
                            title="Turn ON for all detected providers"
                          >
                            All ON
                          </button>
                          <span className="divider">·</span>
                          <button
                            className="text-button danger"
                            disabled={isRowBusy}
                            onClick={() => void handleToggleRow(server, false)}
                            title="Turn OFF for all providers"
                          >
                            All OFF
                          </button>
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </div>
      )}

      {driftModal && (
        <DriftDetails
          server={driftModal.server}
          client={driftModal.client}
          onClose={() => setDriftModal(null)}
          onError={onError}
          onResolved={async (message) => {
            setDriftModal(null);
            showToast(message);
            await loadData();
          }}
        />
      )}

      {previewModal && (
        <Modal
          title={`Diff Preview · ${previewModal.server.name} → ${previewModal.client.name}`}
          onClose={() => setPreviewModal(null)}
          wide
        >
          <div className="diff-modal-body">
            <p className="muted">
              File path: <code>{previewModal.preview.path}</code>
            </p>
            <div className="diff-block">
              <pre>{previewModal.preview.diff || "(No changes detected)"}</pre>
            </div>
            <div className="modal-actions">
              <button
                className="button ghost"
                onClick={() => setPreviewModal(null)}
              >
                Cancel
              </button>
              <button
                className="button primary"
                onClick={async () => {
                  const targetModal = previewModal;
                  setPreviewModal(null);
                  const currentVal = Boolean(
                    matrix.cells[targetModal.server.id]?.[targetModal.client.id]
                  );
                  await handleToggle(
                    targetModal.server,
                    targetModal.client,
                    currentVal
                  );
                }}
              >
                Confirm & Apply
              </button>
            </div>
          </div>
        </Modal>
      )}
    </section>
  );
}
