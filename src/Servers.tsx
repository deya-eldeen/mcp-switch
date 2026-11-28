import { useEffect, useState } from "react";
import { api } from "./api";
import { useConfirm } from "./Confirm";
import ImportServers from "./ImportServers";
import type { ClientInfo, ClientTarget, ConfigPreview, ConnectionReport, RegistryEntry, Schema, Server, Tool } from "./types";
import { emptyServer } from "./types";

interface Props { servers: Server[]; reload: (query?: string) => Promise<void>; onError: (error: string) => void }

export default function Servers({ servers, reload, onError }: Props) {
  const [selected, setSelected] = useState<string>();
  const [editing, setEditing] = useState<Server>();
  const [registry, setRegistry] = useState(false);
  const [importing, setImporting] = useState(false);
  const [preview, setPreview] = useState<Server>();
  const [inspector, setInspector] = useState<Server>();
  const [report, setReport] = useState<ConnectionReport>();
  const [busy, setBusy] = useState(false);
  const [query, setQuery] = useState("");
  const [confirm, confirmDialog] = useConfirm();
  const current = servers.find(server => server.id === selected) || servers[0];
  async function remove(server: Server) {
    if (!await confirm({ title: `Delete ${server.name}?`, message: "It is removed from the library together with its stored secrets. Client configuration files are not changed.", confirmLabel: "Delete", danger: true })) return;
    try { await api.deleteServer(server.id); await reload(); } catch (reason) { onError(String(reason)); }
  }

  useEffect(() => {
    const view = new URLSearchParams(window.location.search).get("view");
    if (!current) return;
    if (view === "preview") setPreview(current);
    else if (view === "inspector") setInspector(current);
    else if (view === "report") void test(current);
    // Deep links (?view=) open once per selected server, not on every re-render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [current?.id]);

  async function test(server: Server) {
    setBusy(true); setReport(undefined);
    try { const result = await api.test(server.id); setReport(result); await reload(); if (!result.success) onError(result.error || "Connection failed"); }
    catch (reason) { onError(String(reason)); }
    finally { setBusy(false); }
  }

  return <section className="page">
    <header className="page-header"><div><p className="eyebrow">YOUR LIBRARY</p><h1>Servers</h1><p>One definition, every MCP client.</p></div><div className="header-actions"><button className="button secondary" onClick={() => setImporting(true)}>Import config</button><button className="button secondary" onClick={() => setRegistry(true)}>Import registry</button><button className="button primary" onClick={() => setEditing(emptyServer())}>Add server</button></div></header>
    <div className="workflow"><span>1&nbsp; Add or import</span><i /><span>2&nbsp; Test connection</span><i /><span>3&nbsp; Preview changes</span><i /><span>4&nbsp; Apply</span></div>
    <div className="server-layout">
      <div className="server-list panel">
        <input className="search" placeholder="Search servers…" value={query} onChange={event => { setQuery(event.target.value); void reload(event.target.value); }} />
        {servers.length === 0 && <div className="empty"><strong>Start your library</strong><p>Add a command, import a config file from another client, or import a registry draft. Nothing is applied automatically.</p></div>}
        {servers.map(server => <button className={current?.id === server.id ? "server-row selected" : "server-row"} key={server.id} onClick={() => { setSelected(server.id); setReport(undefined); }}>
          <span className={server.enabled ? "server-icon enabled" : "server-icon"}>{server.name.slice(0, 1).toUpperCase()}</span>
          <span><strong>{server.name}</strong><small>{server.transport.type === "stdio" ? server.transport.command : server.transport.url}</small></span>
          <span className="chevron">›</span>
        </button>)}
      </div>
      {current ? <div className="server-detail panel">
        <div className="detail-heading"><div><div className="title-line"><h2>{current.name}</h2><span className={current.enabled ? "badge green" : "badge"}>{current.enabled ? "Enabled" : "Disabled"}</span></div><p>{current.description || (current.transport.type === "stdio" ? "Local stdio server" : "Remote Streamable HTTP server")}</p></div><button className="button ghost" onClick={() => setEditing(current)}>Edit</button></div>
        <div className="status-grid">
          <div><small>TRANSPORT</small><strong>{current.transport.type === "stdio" ? "Stdio" : "Streamable HTTP"}</strong></div>
          <div><small>DIRECT CONNECTION</small><strong>{current.lastTestPassedAt ? `Passed ${new Date(current.lastTestPassedAt).toLocaleDateString()}` : "Not tested"}</strong></div>
          <div><small>LIBRARY STATE</small><strong>{current.enabled ? "Available to apply" : "Excluded from apply"}</strong></div>
        </div>
        <div className="config-card"><small>LAUNCH CONFIGURATION</small><pre>{current.transport.type === "stdio" ? [current.transport.command, ...current.transport.args].join("\n") : current.transport.url}</pre></div>
        <div className="primary-actions"><button disabled={busy} className="button primary" onClick={() => void test(current)}>{busy ? "Testing…" : "Test connection"}</button><button className="button secondary" onClick={() => setPreview(current)}>Preview changes</button><button className="button secondary" onClick={() => setInspector(current)}>Tool inspector</button></div>
        {report && <div className={report.success ? "report success" : "report failure"}><strong>{report.success ? `Connected · ${report.tools.length} tools` : "Connection failed"}</strong>{report.error && <p>{report.error}</p>}<div className="log-columns"><pre>{report.logs.join("\n")}</pre>{report.stderr.length > 0 && <pre>{report.stderr.join("\n")}</pre>}</div></div>}
        <div className="detail-footer"><button className="text-button" onClick={() => void api.setEnabled(current.id, !current.enabled).then(() => reload()).catch(reason => onError(String(reason)))}>{current.enabled ? "Disable" : "Enable"}</button><button className="text-button danger" onClick={() => void remove(current)}>Delete</button></div>
      </div> : <div className="panel empty detail-empty"><strong>No server selected</strong></div>}
    </div>
    {importing && <ImportServers library={servers} onClose={() => setImporting(false)} onError={onError} onImported={async imported => { setImporting(false); await reload(); setSelected(imported[0]?.id); }} />}
    {editing && <Editor initial={editing} onClose={() => setEditing(undefined)} onError={onError} onSaved={async saved => { await reload(); setSelected(saved.id); setEditing(undefined); }} />}
    {registry && <Registry onClose={() => setRegistry(false)} onError={onError} onDraft={draft => { setRegistry(false); setEditing(draft); }} />}
    {preview && <Preview server={preview} onClose={() => setPreview(undefined)} onError={onError} />}
    {inspector && <Inspector server={inspector} onClose={() => setInspector(undefined)} onError={onError} />}
    {confirmDialog}
  </section>;
}

function Editor({ initial, onClose, onSaved, onError }: { initial: Server; onClose: () => void; onSaved: (server: Server) => void; onError: (error: string) => void }) {
  const [server, setServer] = useState(initial);
  const [raw, setRaw] = useState(JSON.stringify(initial, null, 2));
  const [tab, setTab] = useState<"form" | "raw">("form");
  const [saving, setSaving] = useState(false);
  const updateTransport = (transport: Server["transport"]) => setServer({ ...server, transport });
  async function save() {
    setSaving(true);
    try {
      const candidate = tab === "raw" ? JSON.parse(raw) as Server : server;
      const saved = await api.saveServer(candidate); onSaved(saved);
    } catch (reason) { onError(String(reason)); }
    finally { setSaving(false); }
  }
  const stdio = server.transport.type === "stdio" ? server.transport : undefined;
  const remote = server.transport.type === "streamableHttp" ? server.transport : undefined;
  return <Modal title={initial.name ? `Edit ${initial.name}` : "Add server"} onClose={onClose} wide>
    <div className="tabs"><button className={tab === "form" ? "active" : ""} onClick={() => setTab("form")}>Structured</button><button className={tab === "raw" ? "active" : ""} onClick={() => { setRaw(JSON.stringify(server, null, 2)); setTab("raw"); }}>Raw config</button></div>
    {tab === "raw" ? <textarea className="code-editor" value={raw} onChange={event => setRaw(event.target.value)} spellCheck={false} /> : <div className="form-grid">
      <label>Name<input autoFocus value={server.name} onChange={event => setServer({ ...server, name: event.target.value })} placeholder="filesystem" /></label>
      <label>Transport<select value={server.transport.type} onChange={event => updateTransport(event.target.value === "stdio" ? { type: "stdio", command: "", args: [], env: {} } : { type: "streamableHttp", url: "", headers: {} })}><option value="stdio">Local stdio</option><option value="streamableHttp">Streamable HTTP</option></select></label>
      <label className="span-2">Description<input value={server.description} onChange={event => setServer({ ...server, description: event.target.value })} /></label>
      {stdio && <>
        <label className="span-2">Command<input value={stdio.command} onChange={event => updateTransport({ ...stdio, command: event.target.value })} placeholder="/absolute/path/to/python" /></label>
        <label className="span-2">Arguments <small>one per line</small><textarea value={stdio.args.join("\n")} onChange={event => updateTransport({ ...stdio, args: event.target.value.split("\n").filter(Boolean) })} /></label>
        <label className="span-2">Working directory <small>optional</small><input value={stdio.cwd || ""} onChange={event => updateTransport({ ...stdio, cwd: event.target.value || undefined })} /></label>
        <label className="span-2">Environment <small>JSON object</small><textarea className="mono" defaultValue={JSON.stringify(stdio.env, null, 2)} onBlur={event => { try { updateTransport({ ...stdio, env: JSON.parse(event.target.value) }); } catch { onError("Environment must be a JSON object"); } }} /></label>
        <SecretKeys server={server} kind="env" onChange={secretFields => setServer({ ...server, secretFields })} />
      </>}
      {remote && <>
        <label className="span-2">URL<input value={remote.url} onChange={event => updateTransport({ ...remote, url: event.target.value })} placeholder="https://example.com/mcp" /></label>
        <label className="span-2">Headers <small>JSON object</small><textarea className="mono" defaultValue={JSON.stringify(remote.headers, null, 2)} onBlur={event => { try { updateTransport({ ...remote, headers: JSON.parse(event.target.value) }); } catch { onError("Headers must be a JSON object"); } }} /></label>
        <SecretKeys server={server} kind="header" onChange={secretFields => setServer({ ...server, secretFields })} />
      </>}
      <p className="form-note span-2">Values marked secret are saved in OS credential storage. Client files receive variable references, not credential values.</p>
    </div>}
    <div className="modal-actions"><button className="button ghost" onClick={onClose}>Cancel</button><button disabled={saving} className="button primary" onClick={() => void save()}>{saving ? "Saving…" : initial.name ? "Save changes" : "Save to library"}</button></div>
  </Modal>;
}

function SecretKeys({ server, kind, onChange }: { server: Server; kind: "env" | "header"; onChange: (fields: string[]) => void }) {
  const selected = server.secretFields.filter(field => field.startsWith(`${kind}:`)).map(field => field.slice(kind.length + 1)).join(", ");
  return <label className="span-2">Secret {kind === "env" ? "environment keys" : "header names"}<input value={selected} onChange={event => {
    const prefix = `${kind}:`;
    const updated = event.target.value.split(",").map(value => value.trim()).filter(Boolean).map(value => prefix + value);
    onChange([...server.secretFields.filter(field => !field.startsWith(prefix)), ...updated]);
  }} placeholder="API_KEY, AUTHORIZATION" /></label>;
}

function Registry({ onClose, onDraft, onError }: { onClose: () => void; onDraft: (server: Server) => void; onError: (error: string) => void }) {
  const [query, setQuery] = useState(""); const [baseUrl, setBaseUrl] = useState(""); const [entries, setEntries] = useState<RegistryEntry[]>([]); const [loading, setLoading] = useState(false);
  async function search() { setLoading(true); try { setEntries(await api.registry(query, baseUrl || undefined)); } catch (reason) { onError(String(reason)); } finally { setLoading(false); } }
  return <Modal title="Registry drafts" onClose={onClose} wide><p className="muted">Imports open in the editor for review. Nothing is saved or applied until you confirm.</p><div className="registry-search"><input value={query} onChange={event => setQuery(event.target.value)} onKeyDown={event => { if (event.key === "Enter") void search(); }} placeholder="Search the official registry" /><button className="button primary" onClick={() => void search()}>{loading ? "Searching…" : "Search"}</button></div><input value={baseUrl} onChange={event => setBaseUrl(event.target.value)} placeholder="Compatible registry URL (optional)" />
    <div className="registry-results">{entries.map(entry => <div className="registry-entry" key={`${entry.name}-${entry.version}`}><div><strong>{entry.name}</strong><small>{entry.version}</small><p>{entry.description}</p><code>{entry.draft.transport.type === "stdio" ? [entry.draft.transport.command, ...entry.draft.transport.args].join(" ") : entry.draft.transport.url}</code></div><button className="button secondary" onClick={() => onDraft(entry.draft)}>Review draft</button></div>)}</div>
  </Modal>;
}

function Preview({ server, onClose, onError }: { server: Server; onClose: () => void; onError: (error: string) => void }) {
  const [clients, setClients] = useState<ClientInfo[]>([]); const [selected, setSelected] = useState<string[]>([]); const [previews, setPreviews] = useState<ConfigPreview[]>([]); const [results, setResults] = useState<string>();
  const [scope, setScope] = useState<"user" | "workspace">("user"); const [workspace, setWorkspace] = useState("");
  useEffect(() => { void api.listClients().then(items => { setClients(items); setSelected(items.filter(item => item.detected).map(item => item.id + (item.profileId || ""))); }).catch(reason => onError(String(reason))); }, [onError]);
  async function generate() {
    try {
      const targets: ClientTarget[] = clients.filter(client => selected.includes(client.id + (client.profileId || ""))).map(client => ({ clientId: client.id, scope, workspace: scope === "workspace" ? workspace : undefined, profileId: client.profileId }));
      setPreviews(await api.preview(server.id, targets)); setResults(undefined);
    } catch (reason) { onError(String(reason)); }
  }
  async function apply() { try { const applied = await api.apply(server.id, previews); setResults(applied.map(result => `${result.clientId}: ${result.success ? "applied" : result.error}`).join("\n")); } catch (reason) { onError(String(reason)); } }
  return <Modal title={`Preview · ${server.name}`} onClose={onClose} wide><div className="scope-row"><select value={scope} onChange={event => setScope(event.target.value as "user" | "workspace")}><option value="user">User scope (default)</option><option value="workspace">Workspace scope (explicit)</option></select>{scope === "workspace" && <input value={workspace} onChange={event => setWorkspace(event.target.value)} placeholder="/absolute/workspace/path" />}</div>
    <div className="client-picker">{clients.map(client => <label key={client.id + (client.profileId || "")}><input type="checkbox" checked={selected.includes(client.id + (client.profileId || ""))} onChange={event => setSelected(event.target.checked ? [...selected, client.id + (client.profileId || "")] : selected.filter(id => id !== client.id + (client.profileId || "")))} /><span>{client.name}<small>{client.path}</small></span></label>)}</div>
    <button className="button secondary" onClick={() => void generate()} disabled={!selected.length || (scope === "workspace" && !workspace)}>Generate per-client diff</button>
    {previews.map(preview => <div className="diff-block" key={preview.id}><strong>{preview.path}</strong><pre>{preview.diff}</pre></div>)}
    {results && <pre className="report">{results}</pre>}
    <div className="modal-actions"><button className="button ghost" onClick={onClose}>Close</button><button className="button primary" disabled={!previews.length} onClick={() => void apply()}>Apply {previews.length} client{previews.length === 1 ? "" : "s"}</button></div>
  </Modal>;
}

function Inspector({ server, onClose, onError }: { server: Server; onClose: () => void; onError: (error: string) => void }) {
  const [tools, setTools] = useState<Tool[]>([]); const [tool, setTool] = useState<Tool>(); const [values, setValues] = useState<Record<string, unknown>>({}); const [result, setResult] = useState<unknown>(); const [confirmed, setConfirmed] = useState(false);
  useEffect(() => { void api.test(server.id).then(report => { if (!report.success) throw new Error(report.error); setTools(report.tools); }).catch(reason => onError(String(reason))); }, [server.id, onError]);
  async function call() { try { setResult(await api.callTool(server.id, tool!.name, values)); setConfirmed(false); } catch (reason) { onError(String(reason)); } }
  return <Modal title={`Tool inspector · ${server.name}`} onClose={onClose} wide><div className="inspector"><div className="tool-list">{tools.map(item => <button className={tool?.name === item.name ? "active" : ""} key={item.name} onClick={() => { setTool(item); setValues({}); setResult(undefined); setConfirmed(false); }}>{item.name}</button>)}</div><div className="tool-detail">{tool ? <><h3>{tool.name}</h3><p>{tool.description}</p><details><summary>Input schema</summary><pre>{JSON.stringify(tool.inputSchema, null, 2)}</pre></details><SchemaForm schema={tool.inputSchema} values={values} onChange={setValues} />{!confirmed ? <button className="button secondary" onClick={() => setConfirmed(true)}>Review tool call</button> : <div className="confirm-call"><p>Execute <strong>{tool.name}</strong> with the arguments shown? This can perform real actions.</p><pre>{JSON.stringify(values, null, 2)}</pre><button className="button danger-fill" onClick={() => void call()}>Approve and execute</button></div>}{result !== undefined && <pre className="tool-result">{JSON.stringify(result, null, 2)}</pre>}</> : <div className="empty">Select a tool to inspect its schema.</div>}</div></div></Modal>;
}

function SchemaForm({ schema, values, onChange }: { schema: Tool["inputSchema"]; values: Record<string, unknown>; onChange: (values: Record<string, unknown>) => void }) {
  return <div className="schema-form">{Object.entries(schema.properties || {}).map(([name, property]) => <SchemaField key={name} name={name} schema={property} required={schema.required?.includes(name) || false} value={values[name]} onChange={value => onChange({ ...values, [name]: value })} />)}</div>;
}

function SchemaField({ name, schema, required, value, onChange }: { name: string; schema: Schema; required: boolean; value: unknown; onChange: (value: unknown) => void }) {
  const type = Array.isArray(schema.type) ? schema.type[0] : schema.type;
  return <label>{name}{required && <em>required</em>}<small>{schema.description}</small>{type === "boolean" ? <input type="checkbox" checked={Boolean(value)} onChange={event => onChange(event.target.checked)} /> : schema.enum ? <select value={String(value ?? "")} onChange={event => onChange(event.target.value)}><option value="">Choose…</option>{schema.enum.map(item => <option key={String(item)}>{String(item)}</option>)}</select> : <input type={type === "number" || type === "integer" ? "number" : "text"} value={String(value ?? "")} onChange={event => onChange(type === "number" || type === "integer" ? Number(event.target.value) : event.target.value)} />}</label>;
}

export function Modal({ title, onClose, children, wide = false }: { title: string; onClose: () => void; children: React.ReactNode; wide?: boolean }) {
  return <div className="modal-backdrop" onMouseDown={event => { if (event.target === event.currentTarget) onClose(); }}><div className={wide ? "modal wide" : "modal"} role="dialog" aria-modal="true"><div className="modal-heading"><h2>{title}</h2><button className="close" onClick={onClose}>×</button></div>{children}</div></div>;
}
