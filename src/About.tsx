import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import type { AppInfo, AvailableUpdate } from "./types";

const AUTO_CHECK_KEY = "mcp-switch.autoCheckUpdates";

export function autoCheckEnabled(): boolean {
  try { return localStorage.getItem(AUTO_CHECK_KEY) !== "false"; } catch { return true; }
}

function setAutoCheck(enabled: boolean) {
  try { localStorage.setItem(AUTO_CHECK_KEY, String(enabled)); } catch { /* preference is optional */ }
}

type UpdateState =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "current" }
  | { kind: "available"; update: AvailableUpdate }
  | { kind: "installing" };

export default function About({ info, onError }: { info?: AppInfo; onError: (error: string) => void }) {
  const [state, setState] = useState<UpdateState>({ kind: "idle" });
  const [autoCheck, setAutoCheckState] = useState(autoCheckEnabled);
  const check = useCallback(async () => {
    setState({ kind: "checking" });
    try {
      const update = await api.checkForUpdate();
      setState(update ? { kind: "available", update } : { kind: "current" });
    } catch (reason) { setState({ kind: "idle" }); onError(String(reason)); }
  }, [onError]);
  async function install() {
    setState({ kind: "installing" });
    try { await api.installUpdate(); } catch (reason) { setState({ kind: "idle" }); onError(String(reason)); }
  }
  useEffect(() => { if (info?.updaterConfigured && autoCheckEnabled()) void check(); }, [info?.updaterConfigured, check]);

  return <section className="page"><header className="page-header"><div><p className="eyebrow">THIS INSTALLATION</p><h1>About</h1><p>MCP Switch {info ? `v${info.version}` : ""} · MIT licensed · no account, no telemetry.</p></div></header>
    <div className="about-grid">
      <div className="panel about-card"><h2>Updates</h2>
        {!info?.updaterConfigured ? <p>Automatic updates are not configured in this build. Download new versions from the project's releases page.</p> : <>
          <p>{state.kind === "checking" ? "Checking for updates…" : state.kind === "current" ? "You are on the latest version." : state.kind === "available" ? `Version ${state.update.version} is available.` : state.kind === "installing" ? "Downloading and installing… the app restarts when done." : "Updates are signed and verified before installing."}</p>
          {state.kind === "available" && state.update.notes && <pre className="muted">{state.update.notes}</pre>}
          {state.kind === "available" ? <button className="button primary" onClick={() => void install()}>Install and restart</button> : <button className="button secondary" disabled={state.kind === "checking" || state.kind === "installing"} onClick={() => void check()}>Check for updates</button>}
          <label className="inline"><input type="checkbox" checked={autoCheck} onChange={event => { setAutoCheck(event.target.checked); setAutoCheckState(event.target.checked); }} />Check automatically when the app starts</label>
        </>}
      </div>
      <div className="panel about-card"><h2>Diagnostics</h2><p>Logs rotate daily and are kept for 7 days. Attach them to bug reports after checking they contain nothing private.</p>{info && <code>{info.logDir}</code>}<button className="button secondary" onClick={() => void api.openLogsFolder().catch(reason => onError(String(reason)))}>Open logs folder</button></div>
      <div className="panel about-card"><h2>Secret storage</h2>{info?.secretsPersistent === false ? <p className="danger">No OS credential store is available. Secrets and gateway tokens will be lost when the app quits. On Linux, start GNOME Keyring or KWallet and restart MCP Switch.</p> : <p>Secrets and gateway tokens are stored in your operating system's credential store, never in the MCP Switch database.</p>}</div>
    </div>
  </section>;
}
