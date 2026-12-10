import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import type { AppInfo, Server } from "./types";
import Switch from "./Switch";
import Servers from "./Servers";
import Clients from "./Clients";
import Permissions from "./Permissions";
import Gateway from "./Gateway";
import About from "./About";

type Page = "switch" | "servers" | "clients" | "permissions" | "gateway" | "about";
const PAGES: Page[] = ["switch", "servers", "clients", "permissions", "gateway", "about"];

export default function App() {
  const queryParamPage = new URLSearchParams(window.location.search).get("page") as Page | null;
  const [page, setPage] = useState<Page>(
    queryParamPage && PAGES.includes(queryParamPage)
      ? queryParamPage
      : "switch"
  );
  const [servers, setServers] = useState<Server[]>([]);
  const [error, setError] = useState("");
  const [info, setInfo] = useState<AppInfo>();
  const reload = useCallback(async (query?: string) => {
    try { setServers(await api.listServers(query)); setError(""); }
    catch (reason) { setError(String(reason)); }
  }, []);
  useEffect(() => { void reload(); }, [reload]);
  useEffect(() => { void api.appInfo().then(setInfo).catch(reason => setError(String(reason))); }, []);

  return <div className="app-shell">
    <aside className="sidebar">
      <div className="brand"><span className="brand-mark">S</span><div><strong>MCP Switch</strong><small>Local control plane</small></div></div>
      <nav>
        {PAGES.map(item => <button key={item} className={page === item ? "nav-item active" : "nav-item"} onClick={() => setPage(item)}>
          <span className="nav-dot" />{item[0].toUpperCase() + item.slice(1)}
        </button>)}
      </nav>
      <div className="sidebar-note"><span className="status-dot" />Local-first<br /><small>No account. No telemetry.</small></div>
    </aside>
    <main className="main">
      {info?.secretsPersistent === false && <div className="warning-banner" role="alert">No OS credential store is available, so secrets and gateway tokens will be lost when MCP Switch quits. See About for details.</div>}
      {error && <div className="toast error" onClick={() => setError("")}>{error}</div>}
      {page === "switch" && <Switch servers={servers} reload={reload} onError={setError} />}
      {page === "servers" && <Servers servers={servers} reload={reload} onError={setError} />}
      {page === "clients" && <Clients servers={servers} onError={setError} />}
      {page === "permissions" && <Permissions onError={setError} />}
      {page === "gateway" && <Gateway servers={servers} onError={setError} />}
      {page === "about" && <About info={info} onError={setError} />}
    </main>
  </div>;
}
