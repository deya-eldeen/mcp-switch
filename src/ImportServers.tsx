import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "./api";
import { Modal } from "./Servers";
import type { ImportCandidate, ImportPreview, Server } from "./types";

type Action = "add" | "replace" | "skip";
interface Choice { action: Action; name: string; secretFields: string[] }

const MAX_FILE_BYTES = 20 * 1024 * 1024;
const EXAMPLE = `{
  "mcpServers": {
    "filesystem": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-filesystem", "/path/to/folder"]
    }
  }
}`;

function readText(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(reader.error ?? new Error("Unable to read the file"));
    reader.readAsText(file);
  });
}

function defaultChoice(candidate: ImportCandidate): Choice {
  const action: Action = candidate.error || candidate.existingId ? "skip" : "add";
  return { action, name: candidate.server.name, secretFields: candidate.server.secretFields };
}

function describe(server: Server) {
  return server.transport.type === "stdio"
    ? [server.transport.command, ...server.transport.args].join(" ")
    : server.transport.url;
}

function secretOptions(server: Server) {
  return server.transport.type === "stdio"
    ? Object.keys(server.transport.env).map(key => `env:${key}`)
    : Object.keys(server.transport.headers).map(key => `header:${key}`);
}

export default function ImportServers({ library, onClose, onImported, onError }: {
  library: Server[];
  onClose: () => void;
  onImported: (servers: Server[]) => void;
  onError: (error: string) => void;
}) {
  const [text, setText] = useState("");
  const [fileName, setFileName] = useState<string>();
  const [preview, setPreview] = useState<ImportPreview>();
  const [problem, setProblem] = useState<string>();
  const [choices, setChoices] = useState<Choice[]>([]);
  const [detecting, setDetecting] = useState(false);
  const [saving, setSaving] = useState(false);
  const fileInput = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!text.trim()) { setPreview(undefined); setProblem(undefined); setChoices([]); return; }
    let cancelled = false;
    setDetecting(true);
    const timer = setTimeout(() => {
      api.previewImport(text)
        .then(result => { if (cancelled) return; setPreview(result); setProblem(undefined); setChoices(result.candidates.map(defaultChoice)); })
        .catch(reason => { if (cancelled) return; setPreview(undefined); setChoices([]); setProblem(String(reason).replace(/^Error: /, "")); })
        .finally(() => { if (!cancelled) setDetecting(false); });
    }, 350);
    return () => { cancelled = true; clearTimeout(timer); };
  }, [text]);

  async function loadFile(file: File | undefined) {
    if (!file) return;
    if (file.size > MAX_FILE_BYTES) { onError(`${file.name} is too large to be an MCP configuration`); return; }
    try { setText(await readText(file)); setFileName(file.name); }
    catch (reason) { onError(`Unable to read ${file.name}: ${String(reason)}`); }
    finally { if (fileInput.current) fileInput.current.value = ""; }
  }

  const update = (index: number, change: Partial<Choice>) =>
    setChoices(current => current.map((choice, i) => i === index ? { ...choice, ...change } : choice));

  const nameProblems = useMemo(() => {
    const problems: Record<number, string> = {};
    const taken = new Map(library.map(server => [server.name.toLowerCase(), server.id]));
    const chosen = new Map<string, number>();
    choices.forEach((choice, index) => {
      if (choice.action === "skip") return;
      const name = choice.name.trim();
      const key = name.toLowerCase();
      const candidate = preview?.candidates[index];
      if (!name) problems[index] = "Enter a name";
      else if (/[/\\]/.test(name)) problems[index] = "Names cannot contain slashes";
      else if (taken.has(key) && !(choice.action === "replace" && taken.get(key) === candidate?.existingId)) problems[index] = "A server with this name is already in the library";
      else if (chosen.has(key)) problems[index] = "Another imported server uses this name";
      chosen.set(key, index);
    });
    return problems;
  }, [choices, library, preview]);

  const selected = choices.filter(choice => choice.action !== "skip").length;
  const blocked = Object.keys(nameProblems).length > 0;

  async function save() {
    if (!preview) return;
    setSaving(true);
    const imported: Server[] = [];
    const failures: string[] = [];
    for (const [index, candidate] of preview.candidates.entries()) {
      const choice = choices[index];
      if (!choice || choice.action === "skip") continue;
      const server: Server = { ...candidate.server, name: choice.name.trim(), secretFields: choice.secretFields };
      if (choice.action === "replace" && candidate.existingId) {
        const existing = library.find(item => item.id === candidate.existingId);
        server.id = candidate.existingId;
        if (existing) server.createdAt = existing.createdAt;
      }
      try { imported.push(await api.saveServer(server)); }
      catch (reason) { failures.push(`${server.name}: ${String(reason)}`); }
    }
    setSaving(false);
    if (failures.length) onError(`Some servers were not imported:\n${failures.join("\n")}`);
    if (imported.length) onImported(imported);
  }

  return <Modal title="Import servers" onClose={onClose} wide>
    <p className="muted">Paste a client config or choose a file. The format is detected automatically: Claude, Cursor, Copilot, Antigravity, LM Studio, VS Code, Zed, Codex TOML, MCP registry <code>server.json</code>, or a single entry. Nothing is written to any client until you switch a server on.</p>
    <div className="import-source">
      <button className="button secondary" onClick={() => fileInput.current?.click()}>Choose file…</button>
      <input ref={fileInput} type="file" hidden accept=".json,.jsonc,.toml,.txt,application/json,application/toml,text/plain" aria-label="Configuration file" onChange={event => void loadFile(event.target.files?.[0])} />
      <span className="muted">{fileName ? `Loaded ${fileName}` : "or paste below"}</span>
    </div>
    <textarea className="code-editor import-text" aria-label="Configuration text" spellCheck={false} placeholder={EXAMPLE} value={text} onChange={event => { setText(event.target.value); setFileName(undefined); }} />
    <div className="import-status" role="status">
      {detecting ? <span className="muted">Detecting format…</span>
        : problem ? <span className="danger">{problem}</span>
        : preview ? <span><span className="badge green">{preview.formatLabel}</span> {preview.candidates.length} server{preview.candidates.length === 1 ? "" : "s"} found</span>
        : null}
    </div>
    {preview && <div className="import-list">{preview.candidates.map((candidate, index) => {
      const choice = choices[index];
      if (!choice) return null;
      const options = secretOptions(candidate.server);
      return <div className={choice.action === "skip" ? "import-row skipped" : "import-row"} key={candidate.source}>
        <div className="import-row-head">
          <input aria-label={`Name for ${candidate.source}`} value={choice.name} disabled={choice.action === "skip"} onChange={event => update(index, { name: event.target.value })} />
          <select aria-label={`Action for ${candidate.source}`} value={choice.action} disabled={Boolean(candidate.error)} onChange={event => update(index, { action: event.target.value as Action, ...(event.target.value === "replace" ? { name: library.find(s => s.id === candidate.existingId)?.name ?? choice.name } : {}) })}>
            <option value="add">{candidate.existingId ? "Add with a new name" : "Add to library"}</option>
            {candidate.existingId && <option value="replace">Replace existing</option>}
            <option value="skip">Skip</option>
          </select>
        </div>
        <code className="import-command">{describe(candidate.server) || "—"}</code>
        <small className="muted">from {candidate.source}{candidate.server.transport.type === "stdio" ? " · stdio" : " · Streamable HTTP"}{candidate.server.enabled ? "" : " · disabled in source"}</small>
        {candidate.error && <p className="danger">Can't import: {candidate.error}</p>}
        {candidate.existingId && <p className="note">{candidate.identical ? "Already in your library with the same command." : "A library server has this name but a different configuration."}</p>}
        {nameProblems[index] && <p className="danger">{nameProblems[index]}</p>}
        {options.length > 0 && choice.action !== "skip" && <div className="import-secrets"><span>Store in OS keychain:</span>{options.map(field => <label key={field}><input type="checkbox" checked={choice.secretFields.includes(field)} onChange={event => update(index, { secretFields: event.target.checked ? [...choice.secretFields, field] : choice.secretFields.filter(item => item !== field) })} />{field.replace(/^(env|header):/, "")}</label>)}</div>}
        {candidate.warnings.length > 0 && <ul className="import-warnings">{candidate.warnings.map(warning => <li key={warning}>{warning}</li>)}</ul>}
      </div>;
    })}</div>}
    <div className="modal-actions">
      <button className="button ghost" onClick={onClose}>Cancel</button>
      <button className="button primary" disabled={!preview || selected === 0 || blocked || saving} onClick={() => void save()}>{saving ? "Importing…" : `Import ${selected} server${selected === 1 ? "" : "s"}`}</button>
    </div>
  </Modal>;
}
