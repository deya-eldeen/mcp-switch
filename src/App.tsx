import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import type { Server } from "./types";
import Switch from "./Switch";
import Servers from "./Servers";
import Clients from "./Clients";
import Gateway from "./Gateway";

type Page = "switch" | "servers" | "clients" | "gateway";

export default function App() {
  const queryParamPage = new URLSearchParams(window.location.search).get("page") as Page | null;
  const [page, setPage] = useState<Page>(
    queryParamPage && ["switch", "servers", "clients", "gateway"].includes(queryParamPage)
      ? queryParamPage
      : "switch"
  );
  const [servers, setServers] = useState<Server[]>([]);
  const [error, setError] = useState("");
  const reload = useCallback(async (query?: string) => {
    try { setServers(await api.listServers(query)); setError(""); }
    catch (reason) { setError(String(reason)); }
  }, []);
  useEffect(() => { void reload(); }, [reload]);

  return <div className="app-shell">
    <aside className="sidebar">
      <div className="brand"><span className="brand-mark">S</span><div><strong>MCP Switch</strong><small>Local control plane</small></div></div>
      <nav>
        {(["switch", "servers", "clients", "gateway"] as Page[]).map(item => <button key={item} className={page === item ? "nav-item active" : "nav-item"} onClick={() => setPage(item)}>
          <span className="nav-dot" />{item[0].toUpperCase() + item.slice(1)}
        </button>)}
      </nav>
      <div className="sidebar-note"><span className="status-dot" />Local-first<br /><small>No account. No telemetry.</small></div>
    </aside>
    <main className="main">
      {error && <div className="toast error" onClick={() => setError("")}>{error}</div>}
      {page === "switch" && <Switch servers={servers} reload={reload} onError={setError} />}
      {page === "servers" && <Servers servers={servers} reload={reload} onError={setError} />}
      {page === "clients" && <Clients servers={servers} onError={setError} />}
      {page === "gateway" && <Gateway servers={servers} onError={setError} />}
    </main>
  </div>;
}
