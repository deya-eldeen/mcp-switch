import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import { useConfirm } from "./Confirm";
import type { Backup, ClientInfo, CustomAdapter, Server } from "./types";

export default function Clients({ servers, onError }: { servers: Server[]; onError: (error: string) => void }) {
  const [clients, setClients] = useState<ClientInfo[]>([]);
  const [serverId, setServerId] = useState(servers[0]?.id || "");
  const [custom, setCustom] = useState(false);
  const [backups, setBackups] = useState<Backup[]>([]);
  const [confirm, confirmDialog] = useConfirm();
  useEffect(() => {
    if (!serverId && servers.length > 0) {
      setServerId(servers[0].id);
    }
  }, [servers, serverId]);
  const reload = useCallback(async () => {
    try { setClients(await api.listClients()); setBackups(await api.backups()); }
    catch (reason) { onError(String(reason)); }
  }, [onError]);
  useEffect(() => { void reload(); }, [reload]);
  async function rollback(backup: Backup) {
    if (!await confirm({ title: "Restore this backup?", message: <p>The current content of <code>{backup.path}</code> will be replaced by the backup from {new Date(backup.createdAt).toLocaleString()}.</p>, confirmLabel: "Restore" })) return;
    try { await api.rollback(backup.id); await reload(); } catch (reason) { onError(String(reason)); }
  }
  async function deleteBackup(backup: Backup) {
    if (!await confirm({ title: "Delete this backup?", message: <p>The backup of <code>{backup.path}</code> from {new Date(backup.createdAt).toLocaleString()} cannot be restored afterwards.</p>, confirmLabel: "Delete", danger: true })) return;
    try { await api.deleteBackup(backup.id); await reload(); } catch (reason) { onError(String(reason)); }
  }
  return <section className="page"><header className="page-header"><div><p className="eyebrow">DESTINATIONS</p><h1>Clients</h1><p>User-level by default. Workspace writes always require an explicit scope selection.</p></div><button className="button secondary" onClick={() => setCustom(true)}>Custom adapter</button></header>
    <div className="client-context"><label>Check configuration for<select value={serverId} onChange={event => setServerId(event.target.value)}><option value="">Select a server…</option>{servers.map(server => <option key={server.id} value={server.id}>{server.name}</option>)}</select></label><span>Drift compares the current file fingerprint with the last apply.</span></div>
    <div className="client-grid">{clients.map(client => <div className="client-card panel" key={client.id + (client.profileId || "")}><div className="client-card-title"><span className="client-letter">{client.name[0]}</span><div><h3>{client.name}</h3><span className={client.detected ? "badge green" : "badge"}>{client.detected ? "Detected" : "Not detected"}</span></div></div><code>{client.path}</code><div className="client-meta"><span>{client.format.toUpperCase()}</span><span>{client.supportsComments ? "Comments preserved" : "Structured JSON"}</span><span>{client.supportsWorkspace ? "User + workspace" : "User only"}</span></div>{serverId && <Drift server={servers.find(server => server.id === serverId)!} client={client} onError={onError} onChanged={reload} />}</div>)}</div>
    <div className="panel backups"><div className="detail-heading"><div><p className="eyebrow">SAFETY NET</p><h2>Backups & rollback</h2></div><button className="button ghost" onClick={() => void reload()}>Refresh</button></div>{backups.length === 0 ? <p className="muted">Backups appear after the first apply.</p> : backups.slice(0, 20).map(backup => <div className="backup-row" key={backup.id}><div><strong>{backup.clientId}</strong><small>{backup.path}</small></div><span>{new Date(backup.createdAt).toLocaleString()}</span><div className="backup-actions"><button className="button secondary" onClick={() => void rollback(backup)}>Rollback</button><button className="button ghost" aria-label={`Delete backup of ${backup.path}`} onClick={() => void deleteBackup(backup)}>Delete</button></div></div>)}<p className="muted backup-note">The newest 20 backups of each config file are kept.</p></div>
    {custom && <CustomAdapterForm onClose={() => setCustom(false)} onSaved={() => { setCustom(false); void reload(); }} onError={onError} />}
    {confirmDialog}
  </section>;
}

function Drift({ server, client, onError, onChanged }: { server: Server; client: ClientInfo; onError: (error: string) => void; onChanged: () => Promise<void> }) {
  const [status, setStatus] = useState<{ drifted: boolean; configured: boolean }>();
  const [confirm, confirmDialog] = useConfirm();
  const load = useCallback(() => api.drift(server.id, client.id).then(setStatus).catch(reason => onError(String(reason))), [server.id, client.id, onError]);
  useEffect(() => { void load(); }, [load]);
  async function importChanges() { try { await api.importExternal(server.id, { clientId: client.id, scope: "user", profileId: client.profileId }); await onChanged(); await load(); } catch (reason) { onError(String(reason)); } }
  async function reapply() {
    try {
      const [preview] = await api.preview(server.id, [{ clientId: client.id, scope: "user", profileId: client.profileId }]);
      const write = await confirm({
        title: `Reapply ${server.name} to ${client.name}`,
        wide: true,
        confirmLabel: "Write file",
        message: <><p className="muted">Writes <code>{preview.path}</code>. A backup is made first.</p><div className="diff-block"><pre>{preview.diff || "(No changes)"}</pre></div></>,
      });
      if (!write) return;
      const [result] = await api.apply(server.id, [preview]);
      if (!result.success) throw new Error(result.error);
      await onChanged(); await load();
    } catch (reason) { onError(String(reason)); }
  }
  return <div className="drift"><div><span className={status?.configured ? "badge blue" : "badge"}>{status?.configured ? "Configured" : "Not configured"}</span>{status?.drifted && <span className="badge amber">External drift</span>}</div>{status?.drifted && <div className="drift-actions"><button className="text-button" onClick={() => void importChanges()}>Import external entry</button><button className="text-button" onClick={() => void reapply()}>Reapply managed entry</button></div>}{confirmDialog}</div>;
}

function CustomAdapterForm({ onClose, onSaved, onError }: { onClose: () => void; onSaved: () => void; onError: (error: string) => void }) {
  const [adapter, setAdapter] = useState<CustomAdapter>({ id: crypto.randomUUID(), name: "", path: "", format: "jsonc", rootKey: "mcpServers", httpUrlKey: "url", remoteType: "http" });
  async function save() { try { await api.saveAdapter(adapter); onSaved(); } catch (reason) { onError(String(reason)); } }
  return <div className="modal-backdrop"><div className="modal"><div className="modal-heading"><h2>Custom client adapter</h2><button className="close" onClick={onClose}>×</button></div><p className="muted">Uses the same preview, external-change check, atomic write, backup, and rollback path as built-in clients.</p><div className="form-grid"><label>Name<input value={adapter.name} onChange={event => setAdapter({ ...adapter, name: event.target.value })} /></label><label>Format<select value={adapter.format} onChange={event => setAdapter({ ...adapter, format: event.target.value as CustomAdapter["format"] })}><option value="json">JSON</option><option value="jsonc">JSONC</option><option value="toml">TOML (Codex mapping)</option></select></label><label className="span-2">Absolute file path<input value={adapter.path} onChange={event => setAdapter({ ...adapter, path: event.target.value })} /></label><label>Server map key<input value={adapter.rootKey} onChange={event => setAdapter({ ...adapter, rootKey: event.target.value })} /></label><label>Remote URL key<input value={adapter.httpUrlKey} onChange={event => setAdapter({ ...adapter, httpUrlKey: event.target.value })} /></label></div><div className="modal-actions"><button className="button ghost" onClick={onClose}>Cancel</button><button className="button primary" onClick={() => void save()}>Save adapter</button></div></div></div>;
}
