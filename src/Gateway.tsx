import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import { useConfirm } from "./Confirm";
import type { GatewayClient, GatewayStatus, ProposedCall, Server, Tool } from "./types";

export default function Gateway({ servers, onError }: { servers: Server[]; onError: (error: string) => void }) {
  const [status, setStatus] = useState<GatewayStatus>({ running: false, upstreams: {}, logs: [] });
  const [selectedServers, setSelectedServers] = useState<string[]>([]);
  const [clients, setClients] = useState<GatewayClient[]>([]);
  const [selectedClients, setSelectedClients] = useState<string[]>([]);
  const [port, setPort] = useState(8787);
  const [creating, setCreating] = useState(false);
  const [newToken, setNewToken] = useState("");
  const [confirm, confirmDialog] = useConfirm();
  const reload = useCallback(async () => { try { setClients(await api.gatewayClients()); setStatus(await api.gatewayStatus()); } catch (reason) { onError(String(reason)); } }, [onError]);
  useEffect(() => { void reload(); const timer = setInterval(() => { void api.gatewayStatus().then(setStatus).catch(() => undefined); }, 2000); return () => clearInterval(timer); }, [reload]);
  async function revoke(client: GatewayClient) {
    if (!await confirm({ title: `Revoke ${client.name}?`, message: "Its token stops working immediately and cannot be restored.", confirmLabel: "Revoke", danger: true })) return;
    try { await api.deleteGatewayClient(client.id); setSelectedClients(selected => selected.filter(id => id !== client.id)); await reload(); } catch (reason) { onError(String(reason)); }
  }
  async function start() { try { setStatus(await api.startGateway(port, selectedServers, selectedClients)); } catch (reason) { onError(String(reason)); } }
  return <section className="page"><header className="page-header"><div><p className="eyebrow">ONE STABLE ENDPOINT</p><h1>Gateway</h1><p>Loopback-only Streamable HTTP with per-client credentials and tool policies.</p></div><span className={status.running ? "badge green" : "badge"}>{status.running ? "Running" : "Stopped"}</span></header>
    <div className="gateway-layout"><div className="panel gateway-control"><div className="detail-heading"><h2>Upstream selection</h2><label className="port-label">Port<input type="number" value={port} onChange={event => setPort(Number(event.target.value))} /></label></div>{servers.filter(server => server.enabled).map(server => <label className="selection-row" key={server.id}><input type="checkbox" checked={selectedServers.includes(server.id)} onChange={event => setSelectedServers(event.target.checked ? [...selectedServers, server.id] : selectedServers.filter(id => id !== server.id))} /><span>{server.name}</span>{status.upstreams[namespace(server.name)] !== undefined && <span className={status.upstreams[namespace(server.name)] ? "badge green" : "badge amber"}>{status.upstreams[namespace(server.name)] ? "Gateway running" : "Gateway failed"}</span>}</label>)}
      <div className="detail-heading"><h2>Client access</h2><button className="text-button" onClick={() => setCreating(true)}>New client token</button></div>{clients.map(client => <label className="selection-row" key={client.id}><input type="checkbox" checked={selectedClients.includes(client.id)} onChange={event => setSelectedClients(event.target.checked ? [...selectedClients, client.id] : selectedClients.filter(id => id !== client.id))} /><span>{client.name}<small>{client.allowedTools.length} allowed tools</small></span>{status.running && <code>http://{status.address}/mcp/{client.id}</code>}<button className="text-button danger" aria-label={`Revoke ${client.name}`} onClick={event => { event.preventDefault(); void revoke(client); }}>Revoke</button></label>)}
      <div className="primary-actions"><button className="button primary" disabled={status.running || !selectedServers.length || !selectedClients.length} onClick={() => void start()}>Start gateway</button><button className="button secondary" disabled={!status.running} onClick={() => void api.stopGateway().then(reload).catch(reason => onError(String(reason)))}>Stop</button></div></div>
      <div className="panel gateway-logs"><div className="detail-heading"><h2>Live logs</h2><span className="status-dot" /></div><pre>{status.logs.join("\n") || "Gateway events will appear here."}</pre><small>Health check: {status.running ? `http://${status.address}/health` : "Unavailable while stopped"}</small></div></div>
    {newToken && <div className="token-reveal"><strong>Copy this token now</strong><p>It is stored in OS credential storage and will not be shown again.</p><code>{newToken}</code><button className="button ghost" onClick={() => setNewToken("")}>Done</button></div>}
    {creating && <NewClient onClose={() => setCreating(false)} onError={onError} onCreated={token => { setCreating(false); setNewToken(token); void reload(); }} />}
    <Ollama servers={servers} onError={onError} />
    {confirmDialog}
  </section>;
}

function NewClient({ onClose, onCreated, onError }: { onClose: () => void; onCreated: (token: string) => void; onError: (error: string) => void }) {
  const [name, setName] = useState(""); const [tools, setTools] = useState("");
  async function create() { try { const result = await api.createGatewayClient({ name, allowedTools: tools.split("\n").map(value => value.trim()).filter(Boolean) }); onCreated(result.token); } catch (reason) { onError(String(reason)); } }
  return <div className="modal-backdrop"><div className="modal"><div className="modal-heading"><h2>Gateway client</h2><button className="close" onClick={onClose}>×</button></div><label>Name<input value={name} onChange={event => setName(event.target.value)} placeholder="Personal Cursor" /></label><label>Allowed namespaced tools <small>one per line; empty denies all</small><textarea className="mono" value={tools} onChange={event => setTools(event.target.value)} placeholder={"filesystem__read_file\ngithub__search_issues"} /></label><p className="form-note">Clients authenticate with Bearer tokens. Allowlists apply to both tools/list and tools/call.</p><div className="modal-actions"><button className="button ghost" onClick={onClose}>Cancel</button><button className="button primary" disabled={!name} onClick={() => void create()}>Create token</button></div></div></div>;
}

function Ollama({ servers, onError }: { servers: Server[]; onError: (error: string) => void }) {
  const [endpoint, setEndpoint] = useState("http://127.0.0.1:11434"); const [models, setModels] = useState<string[]>([]); const [model, setModel] = useState("");
  const [serverId, setServerId] = useState(""); const [tools, setTools] = useState<Tool[]>([]); const [selectedTools, setSelectedTools] = useState<string[]>([]); const [prompt, setPrompt] = useState("");
  const [proposal, setProposal] = useState<ProposedCall>(); const [result, setResult] = useState<unknown>(); const [followUp, setFollowUp] = useState(""); const [busy, setBusy] = useState(false);
  async function loadTools(id: string) { setServerId(id); setTools([]); setSelectedTools([]); setProposal(undefined); setResult(undefined); if (!id) return; try { const report = await api.test(id); if (!report.success) throw new Error(report.error); setTools(report.tools); } catch (reason) { onError(String(reason)); } }
  async function propose() { setBusy(true); setProposal(undefined); setResult(undefined); setFollowUp(""); try { setProposal(await api.ollamaPropose(endpoint, model, prompt, serverId, selectedTools)); } catch (reason) { onError(String(reason)); } finally { setBusy(false); } }
  async function execute() { if (!proposal) return; setBusy(true); try { const toolResult = await api.callTool(serverId, proposal.toolName, proposal.arguments); setResult(toolResult); setFollowUp(await api.ollamaFollowUp(endpoint, proposal, prompt, toolResult)); } catch (reason) { onError(String(reason)); } finally { setBusy(false); } }
  return <div className="panel ollama"><div className="detail-heading"><div><p className="eyebrow">BOUNDED LOCAL EXPERIMENT</p><h2>Ollama tool-call test</h2></div><span className="badge">Independent of LM Studio config</span></div><div className="ollama-settings"><input value={endpoint} onChange={event => setEndpoint(event.target.value)} /><button className="button secondary" onClick={() => void api.ollamaModels(endpoint).then(items => { setModels(items); setModel(items[0] || ""); }).catch(reason => onError(String(reason)))}>List models</button><select value={model} onChange={event => setModel(event.target.value)}><option value="">Choose model…</option>{models.map(item => <option key={item}>{item}</option>)}</select></div><div className="ollama-grid"><div><label>MCP server<select value={serverId} onChange={event => void loadTools(event.target.value)}><option value="">Choose…</option>{servers.map(server => <option value={server.id} key={server.id}>{server.name}</option>)}</select></label><div className="tool-picker">{tools.map(tool => <label key={tool.name}><input type="checkbox" checked={selectedTools.includes(tool.name)} onChange={event => setSelectedTools(event.target.checked ? [...selectedTools, tool.name] : selectedTools.filter(name => name !== tool.name))} />{tool.name}</label>)}</div></div><div><label>Prompt<textarea value={prompt} onChange={event => setPrompt(event.target.value)} placeholder="Ask for one concrete tool call…" /></label><button className="button primary" disabled={busy || !model || !serverId || !selectedTools.length || !prompt} onClick={() => void propose()}>{busy ? "Waiting…" : "Get proposed call"}</button></div></div>{proposal && <div className="proposal"><small>MODEL PROPOSAL · NOT EXECUTED</small><strong>{proposal.toolName}</strong><pre>{JSON.stringify(proposal.arguments, null, 2)}</pre>{result === undefined ? <button className="button danger-fill" onClick={() => void execute()}>Approve execution & follow-up</button> : <><small>TOOL RESULT</small><pre>{JSON.stringify(result, null, 2)}</pre><small>MODEL FOLLOW-UP</small><p>{followUp || "Waiting for follow-up…"}</p></>}</div>}</div>;
}

// Must match `namespace_part` in crates/core/src/gateway.rs.
function namespace(value: string) {
  const collapsed = value.replace(/[^a-zA-Z0-9-]/g, "_").replace(/_+/g, "_").replace(/^_+|_+$/g, "");
  return collapsed || "server";
}
