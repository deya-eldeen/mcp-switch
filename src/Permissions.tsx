import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import { DiffView } from "./Drift";
import { Modal } from "./Servers";
import type { ClientPermissions, ConfigPreview, PermissionChange, PermissionField, Scope } from "./types";

const same = (a: unknown, b: unknown) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
/** The value as it would be saved: list rules trimmed, without blank lines. */
const normalized = (field: PermissionField, value: unknown) =>
  field.kind === "list" && Array.isArray(value) ? value.map(rule => String(rule).trim()).filter(Boolean) : value ?? null;

export default function Permissions({ onError }: { onError: (error: string) => void }) {
  const [scope, setScope] = useState<Scope>("user");
  const [workspace, setWorkspace] = useState("");
  const [clients, setClients] = useState<ClientPermissions[]>([]);
  const [loading, setLoading] = useState(false);

  const load = useCallback(async (scope: Scope, workspace: string) => {
    if (scope === "workspace" && !workspace.trim()) { setClients([]); return; }
    setLoading(true);
    try { setClients(await api.listPermissions(scope === "workspace" ? workspace.trim() : undefined)); }
    catch (reason) { setClients([]); onError(String(reason)); }
    finally { setLoading(false); }
  }, [onError]);
  useEffect(() => { if (scope === "user") void load("user", ""); else setClients([]); }, [scope, load]);

  return <section className="page">
    <header className="page-header">
      <div>
        <p className="eyebrow">APPROVALS</p>
        <h1>Permissions</h1>
        <p>How much each AI client may do without asking. YOLO mode turns its approval prompts off. Every change is previewed first and backed up, so it can be rolled back from Clients.</p>
      </div>
      <button className="button secondary" disabled={loading} onClick={() => void load(scope, workspace)}>{loading ? "Reading…" : "↻ Reload"}</button>
    </header>
    <div className="client-context permission-scope">
      <label>Settings for
        <select value={scope} onChange={event => setScope(event.target.value as Scope)}>
          <option value="user">Your user account</option>
          <option value="workspace">One project (workspace)</option>
        </select>
      </label>
      {scope === "workspace" && <form className="workspace-picker" onSubmit={event => { event.preventDefault(); void load("workspace", workspace); }}>
        <label>Project folder<input placeholder="/absolute/path/to/project" value={workspace} onChange={event => setWorkspace(event.target.value)} /></label>
        <button className="button secondary" disabled={!workspace.trim() || loading}>Load</button>
      </form>}
    </div>
    {scope === "workspace" && !clients.length && <p className="muted">Enter a project folder to edit its Claude Code and Cursor CLI permission rules. YOLO mode is only available for your user account.</p>}
    <div className="client-grid">
      {clients.map(client => <PermissionCard key={`${client.target.clientId}:${client.target.profileId ?? ""}:${client.path}`} permissions={client} onError={onError} onApplied={() => load(scope, workspace)} />)}
    </div>
    <p className="muted permission-footnote">Claude Desktop, Antigravity and LM Studio keep their approval settings inside the app, so they cannot be set from here.</p>
  </section>;
}

function PermissionCard({ permissions, onError, onApplied }: { permissions: ClientPermissions; onError: (error: string) => void; onApplied: () => Promise<void> }) {
  const [draft, setDraft] = useState<Record<string, unknown>>({});
  const [review, setReview] = useState<{ change: PermissionChange; preview: ConfigPreview }>();
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const { fields, name } = permissions;
  const value = (field: PermissionField) => field.id in draft ? draft[field.id] : field.value;
  const changes = Object.fromEntries(fields
    .filter(field => field.id in draft && !same(normalized(field, draft[field.id]), field.value))
    .map(field => [field.id, normalized(field, draft[field.id])]));
  const dirty = Object.keys(changes).length > 0;
  const yoloFields = fields.filter(field => field.yolo !== undefined);
  const yoloOn = yoloFields.length > 0 && yoloFields.every(field => same(value(field), field.yolo));
  const set = (field: PermissionField, next: unknown) => { setNotice(""); setDraft(current => ({ ...current, [field.id]: next })); };
  const setYolo = (on: boolean) => { setNotice(""); setDraft(current => ({ ...current, ...Object.fromEntries(yoloFields.map(field => [field.id, on ? field.yolo : null])) })); };

  async function openReview() {
    const change = { target: permissions.target, values: changes };
    setBusy(true);
    try { setReview({ change, preview: await api.previewPermissions(change) }); }
    catch (reason) { onError(String(reason)); }
    finally { setBusy(false); }
  }
  async function apply() {
    if (!review) return;
    setBusy(true);
    try {
      const result = await api.applyPermissions(review.change, review.preview);
      if (!result.success) throw new Error(result.error || "The settings could not be written");
      setReview(undefined);
      setDraft({});
      await onApplied();
      setNotice(`Saved to ${result.path}. A backup was kept.`);
    } catch (reason) { onError(String(reason)); }
    finally { setBusy(false); }
  }

  const enablingYolo = yoloOn && !permissions.yolo;
  return <div className={permissions.yolo ? "client-card panel permission-card yolo" : "client-card panel permission-card"}>
    <div className="permission-card-head">
      <div className="client-card-title">
        <span className="client-letter">{name[0]}</span>
        <div><h3>{name}</h3>{permissions.yolo ? <span className="badge red">YOLO on</span> : <span className={permissions.exists ? "badge green" : "badge"}>{permissions.exists ? "Settings file found" : "No settings file yet"}</span>}{dirty && <span className="badge amber">Unsaved</span>}</div>
      </div>
      {yoloFields.length > 0 && <div className="yolo-control">
        <small>YOLO</small>
        <button role="switch" aria-checked={yoloOn} aria-label={`YOLO mode for ${name}`} disabled={Boolean(permissions.readError)} className={`switch-toggle ${yoloOn ? "on danger" : "off"}`} onClick={() => setYolo(!yoloOn)}>
          <span className="slider" /><span className="switch-label">{yoloOn ? "ON" : "OFF"}</span>
        </button>
      </div>}
    </div>
    <code>{permissions.path}</code>
    {permissions.readError && <p className="permission-error" role="alert">This file could not be read, so nothing can be changed until it is fixed: {permissions.readError}</p>}
    <div className="permission-fields">
      {fields.map(field => <FieldEditor key={field.id} field={field} value={value(field)} disabled={Boolean(permissions.readError)} onChange={next => set(field, next)} />)}
    </div>
    {permissions.notes.map(note => <p className="form-note" key={note}>{note}</p>)}
    {notice && <p className="drift-notice" role="status">{notice}</p>}
    <div className="permission-actions">
      <button className="button ghost" disabled={!dirty || busy} onClick={() => setDraft({})}>Discard</button>
      <button className="button primary" disabled={!dirty || busy} onClick={() => void openReview()}>Review changes</button>
    </div>
    {review && <Modal wide title={`Review · ${name}`} onClose={() => setReview(undefined)}>
      <p className="muted">File: <code>{review.preview.path}</code>{review.preview.existed ? "" : " (will be created)"}</p>
      {enablingYolo && <p className="permission-warning" role="alert"><strong>YOLO mode lets {name} act without asking you first.</strong> It can run commands, edit or delete files and call tools on its own. Turn it on only where a mistake is cheap to undo.</p>}
      <DiffView diff={review.preview.diff} />
      <div className="modal-actions">
        <button className="button ghost" onClick={() => setReview(undefined)}>Cancel</button>
        <button className={enablingYolo ? "button danger-fill" : "button primary"} disabled={busy} onClick={() => void apply()}>{enablingYolo ? "Turn on YOLO mode" : "Apply"}</button>
      </div>
    </Modal>}
  </div>;
}

function FieldEditor({ field, value, disabled, onChange }: { field: PermissionField; value: unknown; disabled: boolean; onChange: (value: unknown) => void }) {
  if (field.kind === "toggle") {
    return <label className="permission-toggle" title={field.key}>
      <input type="checkbox" checked={value === true} disabled={disabled} onChange={event => onChange(event.target.checked ? true : null)} />
      <span>{field.label}<small>{field.description}</small></span>
    </label>;
  }
  if (field.kind === "choice") {
    const current = typeof value === "string" ? value : "";
    const known = field.options.some(option => option.value === current);
    const selected = field.options.find(option => option.value === current);
    return <label title={field.key}>{field.label}
      <select value={current} disabled={disabled} onChange={event => onChange(event.target.value || null)}>
        <option value="">Client default</option>
        {field.options.map(option => <option key={option.value} value={option.value}>{option.label}{field.yolo === option.value ? " (YOLO)" : ""}</option>)}
        {current && !known && <option value={current}>{current} (not supported)</option>}
      </select>
      <small>{selected?.description || field.description}</small>
    </label>;
  }
  const lines = Array.isArray(value) ? value.map(String) : [];
  return <label title={field.key}>{field.label} <small>one rule per line</small>
    <textarea className="permission-rules" value={lines.join("\n")} disabled={disabled} placeholder="(none)" onChange={event => {
      const next = event.target.value.split("\n");
      const empty = next.every(line => !line.trim());
      onChange(empty ? (field.value === null ? null : []) : next);
    }} />
    <small>{field.description}</small>
  </label>;
}
