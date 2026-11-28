import { useEffect, useState } from "react";
import { api } from "./api";
import { useConfirm } from "./Confirm";
import { Modal } from "./Servers";
import type { ClientInfo, ClientTarget, DriftStatus, Server } from "./types";

/** A unified diff with added and removed lines highlighted. */
export function DiffView({ diff }: { diff: string }) {
  const kind = (line: string) =>
    line.startsWith("+++") || line.startsWith("---") ? "meta"
      : line.startsWith("+") ? "add"
      : line.startsWith("-") ? "del"
      : line.startsWith("@@") ? "meta"
      : "";
  return <div className="diff-block"><pre>{diff.replace(/\n$/, "").split("\n").map((line, index) =>
    <span key={index} className={`diff-line ${kind(line)}`}>{line || " "}</span>)}</pre></div>;
}

function summary(server: Server, client: ClientInfo, status: DriftStatus) {
  if (status.readError) return `${client.name}'s file changed and can no longer be read.`;
  if (status.managedEntry == null) return `${server.name} was turned off for ${client.name}, but it is back in the file.`;
  if (status.externalEntry == null) return `${server.name} was removed from ${client.name}'s file outside MCP Switch.`;
  return `The entry for ${server.name} in ${client.name}'s file was edited outside MCP Switch.`;
}

/**
 * What changed in a client's file since MCP Switch last wrote this server's
 * entry, with the two ways to resolve it.
 */
export function DriftDetails({ server, client, onClose, onResolved, onError }: {
  server: Server;
  client: ClientInfo;
  onClose: () => void;
  /** Called with a short description of what was done. */
  onResolved: (message: string) => Promise<void> | void;
  onError: (error: string) => void;
}) {
  const [status, setStatus] = useState<DriftStatus>();
  const [busy, setBusy] = useState(false);
  const [confirm, confirmDialog] = useConfirm();
  const target: ClientTarget = { clientId: client.id, scope: "user", profileId: client.profileId };

  useEffect(() => {
    api.drift(server.id, client.id).then(setStatus).catch(reason => onError(String(reason)));
  }, [server.id, client.id, onError]);

  async function run(action: () => Promise<string | undefined>) {
    setBusy(true);
    try {
      const message = await action();
      if (message) await onResolved(message);
    } catch (reason) { onError(String(reason)); }
    finally { setBusy(false); }
  }

  const keepFile = () => run(async () => {
    const updated = await api.importExternal(server.id, target);
    return updated
      ? `Updated ${server.name} in the library from ${client.name}'s file.`
      : `${server.name} stays out of ${client.name}'s file; it is still in the library.`;
  });

  const restore = () => run(async () => {
    // Restore what MCP Switch last wrote: the entry, or its absence.
    const enabled = status?.managedEntry != null;
    const [preview] = await api.preview(server.id, [target], enabled);
    const write = await confirm({
      title: enabled ? `Restore ${server.name} in ${client.name}` : `Remove ${server.name} from ${client.name} again`,
      wide: true,
      confirmLabel: "Write file",
      message: <><p className="muted">Writes <code>{preview.path}</code>. A backup is made first.</p><DiffView diff={preview.diff} /></>,
    });
    if (!write) return undefined;
    const [result] = await api.apply(server.id, [preview], enabled);
    if (!result.success) throw new Error(result.error);
    return enabled ? `Restored ${server.name} in ${client.name}'s file.` : `Removed ${server.name} from ${client.name}'s file again.`;
  });

  return <><Modal title={`Drift · ${server.name} in ${client.name}`} onClose={onClose} wide>
    {!status ? <p className="muted">Checking…</p>
      : !status.drifted ? <p>No drift: the entry for {server.name} in this file matches what MCP Switch last wrote.</p>
      : <>
        <p>{summary(server, client, status)}</p>
        <p className="muted">File: <code>{status.path}</code></p>
        {status.readError
          ? <div className="report failure"><p>{status.readError}</p><span className="muted">Fix the file, or restore an earlier version from Backups.</span></div>
          : <DiffView diff={status.diff} />}
        <p className="form-note"><strong>Keep the file's version</strong> makes the file the new baseline{status.externalEntry != null ? ` and updates ${server.name} in your library to match` : ""}. <strong>Restore</strong> writes MCP Switch's version back to the file, after showing you the change.</p>
        <div className="modal-actions">
          <button className="button ghost" onClick={onClose}>Close</button>
          <button className="button secondary" disabled={busy || Boolean(status.readError)} onClick={() => void keepFile()}>Keep the file's version</button>
          <button className="button primary" disabled={busy || Boolean(status.readError)} onClick={() => void restore()}>{status.managedEntry == null ? "Remove it again" : "Restore MCP Switch's version"}</button>
        </div>
      </>}
  </Modal>{confirmDialog}</>;
}
