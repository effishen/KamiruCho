import { Activity as Preserve, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import {
  Bell,
  Move,
  Radio,
  Library,
  ScanSearch,
  LayoutGrid,
  PanelsTopLeft,
  Grid3x3,
  Columns2,
  Square,
  Sun,
  Moon,
  LogOut,
  Plus,
  Settings2,
  Expand,
  Check,
  ArrowRight,
  PanelTop,
} from "lucide-react";
import { Logo } from "./brand";
import { DataFolder } from "./data-folder";
import { Tile, api, type Cam } from "./live";
import { GroupMoves } from "./controls";
import { Setup } from "./setup";
import "./style.css";
import { Account, hoursLabel, type SessionPolicy } from "./account";
import { LibraryView } from "./recordings";
import { Workbench } from "./workbench";
import { InfoTip, Routes, Workspace, useRoutes, type Tab } from "./navigation";
import { type HistoryCam } from "./review";
import { Plugins } from "./plugins";
import { Health } from "./health";
import { Updates } from "./updates";
import { ServerTerminal } from "./terminal";

import { useWindows, type Layout } from "./windows";
import { Views, resize } from "./views";
import { Users } from "./users";
import { KamiruApi } from "./kamiru-api";
import "./workspace.css";
type Site = {
  dataSetup?: boolean;
  theme?: string;
  admin: boolean;
  history: HistoryCam[];
  username: string;
  cameras: Cam[];
  layout: Layout | null;
  version: string;
};
function Login({ done }: { done: () => void }) {
  const [error, setError] = useState("");
  const [policy, setPolicy] = useState<SessionPolicy>();
  const [remember, setRemember] = useState(false);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    api("session-policy").then(setPolicy).catch(() => setPolicy(undefined));
  }, []);
  return (
    <main className="signin">
      <form
        className="card"
        onSubmit={async (e) => {
          e.preventDefault();
          if (busy) return;
          setBusy(true);
          setError("");
          try {
            await api("login", {
              ...Object.fromEntries(new FormData(e.currentTarget)),
              trustedDays: remember ? policy?.trustedDays : 0,
            });
            done();
          } catch (e) {
            setError((e as Error).message);
            if (remember) {
              const next = await api("session-policy").catch(() => null);
              if (next && next.trustedDays !== policy?.trustedDays) {
                setRemember(false);
                setPolicy(next);
              }
            }
          } finally {
            setBusy(false);
          }
        }}
      >
        <Logo page="Sign in" />
        <h1>Sign in</h1>
        <p className="login-duration">{policy
          ? "Standard sign-in lasts " + hoursLabel(policy.hours) + "."
          : "Local account"}</p>
        <label>
          Username
          <input
            name="username"
            defaultValue="admin"
            autoComplete="username"
            required
          />
        </label>
        <label>
          Password
          <input
            name="password"
            type="password"
            autoComplete="current-password"
            required
            autoFocus
          />
        </label>
        {!!policy?.trustedDays && (
          <>
            <div className="remember-login">
              <label>
                <input type="checkbox" checked={remember} disabled={busy}
                  onChange={event => setRemember(event.target.checked)} />
                Keep me signed in for {policy.trustedDays} days
              </label>
              <InfoTip label="Keep me signed in">This browser stays signed in when you close it or restart KamiruCho. The time starts now. Sign out to remove access on this browser.</InfoTip>
            </div>
            {remember && <small className="remember-warning">Use only on a private device. Anyone who opens this browser can use your account.</small>}
          </>
        )}
        {error && <p role="alert">{error}</p>}
        <button className="primary" type="submit" disabled={busy}>
          Open live view <ArrowRight />
        </button>
      </form>
    </main>
  );
}
function Dashboard({ site }: { site: Site }) {
  const [stopping, shutdown] = useState(false);
  const [unread, setUnread] = useState(0);
  const [installed, installedRecording] = useState<boolean>();
  const devices = (streams: Record<string, string>, ready: boolean) => {
    showWriters(streams);
    installedRecording(ready);
  };
  const [writers, showWriters] = useState<Record<string, string>>({});
  useEffect(() => {
    if (!site.admin) return;
    const check = () => {
      if (document.hidden) return;
      api("automation")
        .then((v) => setUnread(v.count))
        .catch(() => setUnread(0));
      api("plugins")
        .then((v) => devices(v.streams, !!v.installed))
        .catch(() => showWriters({}));
    };
    check();
    const t = setInterval(check, 6000);
    return () => clearInterval(t);
  }, [site.admin]);
  const recording = Object.values(writers).filter(
    (s) => s === "Recording",
  ).length;
  const [owners, setOwners] = useState<Record<string, string>>({});
  useEffect(() => {
    const timer = window.setInterval(() => {
      if (!document.hidden)
        api("controllers")
          .then(setOwners)
          .catch(() => setOwners({}));
    }, 750);
    return () => clearInterval(timer);
  }, []);
  const [cams, setCams] = useState(site.cameras);
  const [history, setHistory] = useState(site.history);
  const former = history
    .filter((h) => h.removed)
    .map((h) => ({
      ...h,
      name: h.name + " · removed",
      model: "",
      firmware: "",
      ptz: false,
      profiles: [],
    }));
  useEffect(() => {
    let cancelled = false;
    const update = async () => {
      if (document.hidden) return;
      try {
        const latest: Site = await api("site");
        if (cancelled) return;
        setHistory(latest.history);
        setCams(latest.cameras);
        setView((prev) => {
          const ids = new Set(latest.cameras.map((c) => c.id));
          if (!prev.slots.some((s) => s && !ids.has(s))) return prev;
          return {
            ...prev,
            slots: prev.slots.map((id) => (ids.has(id) ? id : "")),
          };
        });
      } catch {}
    };
    let timer = 0,
      revision = 0;
    const watch = async () => {
      let delay = 200;
      try {
        const signal = await api("transition/" + revision);
        if (cancelled) return;
        if (signal.shutdown) {
          shutdown(true);
          return;
        }
        revision = signal.revision;
        await update();
      } catch {
        delay = 4000;
      }
      if (!cancelled) timer = window.setTimeout(watch, delay);
    };
    function visible() {
      if (!document.hidden) void update();
    }
    document.addEventListener("visibilitychange", visible);
    void watch();
    return () => {
      cancelled = true;
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", visible);
    };
  }, []);
  const [view, setView] = useState<Layout>(
    site.layout || {
      count: 4,
      slots: [0, 1, 2, 3].map((i) => cams[i]?.id || ""),
    },
  );
  const [focus, setFocus] = useState(-1),
    [dialog, open] = useState(""),
    [notice, notify] = useState(""),
    [light, theme] = useState(site.theme === "light");
  const windows = useWindows(view, setView, focus, setFocus);
  const nav = useRoutes(
    site.admin,
    history.map((c) => c.id),
  );
  const { area, page, go, seen } = nav;
  const settings: Tab[] = site.admin
    ? [
        ["cameras", "Cameras"],
        ["plugins", "Plugins"],
        ["drivers", "Drivers"],
        ["users", "Users"],
        ["api", "Kamiru API"],
        ["health", "System health"],
        ["updates", "Updates"],
        ["terminal", "Terminal"],
        ["account", "My account"],
      ]
    : [["account", "My account"]];
  const toLive = () => go("live");
  const areaTitle = {
    live: "Live",
    recordings: "Recordings",
    intelligence: "Intelligence",
    settings: "Settings",
  }[area];
  useEffect(() => {
    open("");
  }, [area]);
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (e.key === "Escape" && area === "live") {
        if (dialog) open("");
        else setFocus(-1);
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [dialog, area]);
  useEffect(() => {
    const t = setTimeout(() => notify(""), 2500);
    return () => clearTimeout(t);
  }, [notice]);
  function assign(i: number, id: string) {
    const slots = view.slots.slice();
    slots[i] = id;
    if (!id && focus === i) setFocus(-1);
    setView({
      ...view,
      slots,
      windows: view.windows?.map((b, j) =>
        i === j ? { ...b, open: !!view.floating && !id, minimised: false } : b,
      ),
    });
  }
  function swap(from: number, to: number) {
    if (from >= view.slots.length || from === to) return;
    const s = view.slots.slice();
    [s[from], s[to]] = [s[to], s[from]];
    setView({ ...view, slots: s });
  }
  useEffect(() => {
    if (!stopping) return;
    const timer = setInterval(async () => {
      try {
        if ((await fetch("/ready", { cache: "no-store" })).ok)
          location.reload();
      } catch {}
    }, 2000);
    return () => clearInterval(timer);
  }, [stopping]);
  if (stopping)
    return (
      <main className="signin">
        <div className="card" role="status">
          <Logo page="Reconnecting" />
          <h2>Core is stopping</h2>
          <p>
            Closing connections and finalising recordings. Reconnecting when
            Core is ready.
          </p>
        </div>
      </main>
    );
  return (
    <Routes.Provider value={nav}>
      <main className={light ? "app light" : "app"}>
        <header className="shell">
          <Logo page={areaTitle} />
          <nav aria-label="Main">
            <button
              title="Live"
              aria-current={area === "live" ? "page" : undefined}
              onClick={toLive}
            >
              <Radio />
              <span>Live</span>
            </button>
            {(site.admin || history.length > 0) && (
              <button
                title="Recordings"
                aria-current={area === "recordings" ? "page" : undefined}
                onClick={() => nav.enter("recordings")}
              >
                <Library />
                <span>Recordings</span>
                {recording > 0 && (
                  <b
                    className="recordcount"
                    aria-label={recording + " recording"}
                  >
                    <i />
                    {recording}
                  </b>
                )}
              </button>
            )}
            {site.admin && (
              <button
                title="Intelligence"
                aria-current={area === "intelligence" ? "page" : undefined}
                onClick={() => nav.enter("intelligence")}
              >
                <ScanSearch />
                <span>Intelligence</span>
              </button>
            )}
          </nav>
          <div className="row">
            {site.admin && (
              <button
                title="Notifications"
                aria-label={"Alerts, " + unread + " unread"}
                aria-pressed={page === "alerts"}
                onClick={() => go("alerts")}
              >
                <Bell />
                {unread > 0 && <b className="notification-count">{unread}</b>}
              </button>
            )}
            <button
              title="Settings"
              aria-current={area === "settings" ? "page" : undefined}
              onClick={() => nav.enter("settings")}
            >
              <Settings2 />
              <span>{site.admin ? "Settings" : "My account"}</span>
            </button>
            <button
              title="Theme"
              onClick={async () => {
                try {
                  await api("theme", light ? "dark" : "light");
                  theme(!light);
                } catch {
                  notify("Could not save the theme. Try again.");
                }
              }}
            >
              {light ? <Moon /> : <Sun />}
            </button>
            <button
              title="Sign out"
              onClick={async () => {
                await api("logout", {});
                window.history.replaceState(null, "", "#/live");
                location.reload();
              }}
            >
              <LogOut />
            </button>
          </div>
        </header>
        <Preserve mode={page === "live" ? "visible" : "hidden"}>
          <div className="toolbar spread">
            <div className="row">
              <h1>Live view</h1>
              <small>
                {cams.length} {cams.length === 1 ? "camera" : "cameras"}
              </small>
            </div>
            <div className="row">
              <div className="group">
                {[Square, Columns2, LayoutGrid].map((Icon, i) => (
                  <button
                    key={i}
                    title={[1, 2, 4][i] + " tiles"}
                    className={
                      !view.floating && view.count === [1, 2, 4][i] && focus < 0
                        ? "active"
                        : ""
                    }
                    onClick={() => {
                      setFocus(-1);
                      setView(resize(view, [1, 2, 4][i]));
                    }}
                  >
                    <Icon />
                  </button>
                ))}
                <button
                  title="Layouts and saved views"
                  aria-pressed={!view.floating && view.count > 4}
                  className={!view.floating && view.count > 4 ? "active" : ""}
                  onClick={() => open("views")}
                >
                  <Grid3x3 />
                </button>
                <button
                  title="Window layout"
                  aria-pressed={!!view.floating}
                  className={view.floating ? "active" : ""}
                  onClick={windows.open}
                >
                  <PanelsTopLeft />
                  <span>Windows</span>
                </button>
              </div>
              <button
                title="Save view"
                onClick={async () => {
                  try {
                    await api("layout", view);
                    notify("View saved");
                  } catch {
                    notify("Could not save view");
                  }
                }}
              >
                <PanelTop />
                <span>Save view</span>
              </button>
              {cams.filter((c) => c.ptz && !c.presetOnly).length > 1 && (
                <button title="Group movement" onClick={() => open("movement")}>
                  <Move />
                </button>
              )}
              <button
                title="Fullscreen"
                onClick={() =>
                  document.fullscreenElement
                    ? document.exitFullscreen()
                    : document.documentElement.requestFullscreen()
                }
              >
                <Expand />
              </button>
              {site.admin && (
                <button
                  title="Add Kamiru"
                  className="primary"
                  onClick={() => go("add")}
                >
                  <Plus />
                  <span>Add Kamiru</span>
                </button>
              )}
            </div>
          </div>
          <div
            ref={windows.area}
            className={
              view.floating
                ? "desktop"
                : "grid g" +
                  (focus >= 0 ? 1 : view.count) +
                  (focus < 0 && view.featured ? " featured" : "")
            }
          >
            {view.slots
              .slice(0, view.floating ? view.slots.length : view.count)
              .map((id, i) =>
                view.floating && !windows.visible(i) ? null : (
                  <div
                    className={focus >= 0 && focus !== i ? "hidden" : "slot"}
                    {...windows.props(i)}
                    key={i}
                  >
                    <Tile
                      key={id}
                      owner={owners[id]}
                      writer={writers[id]}
                      admin={site.admin}
                      manage={
                        site.admin
                          ? () => {
                              go("cameras", { camera: id });
                            }
                          : undefined
                      }
                      cam={cams.find((c) => c.id === id)}
                      floating={view.floating}
                      large={
                        focus === i || (!view.floating && view.count === 1)
                      }
                      expand={
                        !view.floating && view.count === 1
                          ? undefined
                          : () => setFocus(focus === i ? -1 : i)
                      }
                      index={i}
                      options={cams}
                      assign={(id) => assign(i, id)}
                      drop={(from) => swap(from, i)}
                    />
                    {windows.handles(i)}
                  </div>
                ),
              )}
            {view.floating && windows.overlay}
          </div>
          {view.floating && windows.dock(cams)}
          <footer>
            <button
              className="account-link"
              title="My account"
              onClick={() => go("account")}
            >
              <i />
              {site.username} · My account
            </button>
            <span>KamiruCho {site.version}</span>
          </footer>
          {dialog === "movement" && (
            <GroupMoves cams={cams} close={() => open("")} />
          )}
          {dialog === "views" && (
            <Views
              view={view}
              cameras={cams.map((c) => c.id)}
              use={(v) => {
                setView(v);
                setFocus(-1);
              }}
              notify={notify}
              close={() => open("")}
            />
          )}
        </Preserve>
        {(site.admin || history.length > 0) &&
          (seen.has("clips") ||
            seen.has("timeline") ||
            seen.has("incidents") ||
            seen.has("recording")) && (
            <Preserve mode={area === "recordings" ? "visible" : "hidden"}>
              <LibraryView
                installed={site.admin ? installed : true}
                admin={site.admin}
                cams={
                  site.admin
                    ? [...cams, ...former]
                    : history.map((h) =>
                        h.removed ? { ...h, name: h.name + " · removed" } : h,
                      )
                }
                settings={
                  site.admin ? (
                    <Plugins mode="recording" cams={cams} onChange={devices} />
                  ) : null
                }
              />
            </Preserve>
          )}
        {site.admin &&
          (seen.has("search") ||
            seen.has("visual") ||
            seen.has("rules") ||
            seen.has("alerts") ||
            seen.has("coverage") ||
            seen.has("models")) && (
            <Preserve mode={area === "intelligence" ? "visible" : "hidden"}>
              <Workbench
                key={nav.intelligenceRevision}
                cams={cams}
                onUnread={setUnread}
                unread={unread}
              />
            </Preserve>
          )}
        {area === "settings" && (
          <Workspace title="Settings" tabs={settings}>
            {page === "account" && (
              <Account close={toLive} name={site.username} admin={site.admin} />
            )}
            {site.admin && (page === "plugins" || page === "drivers") && (
              <Plugins
                key={page}
                mode={page === "drivers" ? "driver" : "plugin"}
                cams={cams}
                onChange={devices}
              />
            )}
            {site.admin && page === "health" && (
              <Health cams={cams} close={toLive} />
            )}
            {site.admin && page === "updates" && <Updates version={site.version} />}
            {site.admin && page === "terminal" && <ServerTerminal />}
            {site.admin && page === "api" && (
              <KamiruApi cams={cams} close={toLive} />
            )}
            {site.admin && page === "users" && (
              <Users cams={[...cams, ...former]} close={toLive} />
            )}
            {site.admin && (page === "add" || page === "cameras") && (
              <Setup
                key={page + nav.targets.cameras?.token}
                cams={cams}
                manage={page === "cameras"}
                initial={
                  page === "cameras"
                    ? cams.find((c) => c.id === nav.targets.cameras?.camera)
                    : undefined
                }
                close={toLive}
                drivers={() => go("drivers")}
                removed={(c) => {
                  setCams(cams.filter((cam) => cam.id !== c.id));
                  setHistory([
                    ...history.filter((h) => h.id !== c.id),
                    { id: c.id, name: c.name, removed: true },
                  ]);
                  if (focus >= 0 && view.slots[focus] === c.id) setFocus(-1);
                  setView({
                    ...view,
                    slots: view.slots.map((id) => (id === c.id ? "" : id)),
                  });
                  toLive();
                  notify("Camera removed. History retained.");
                }}
                saved={(c) => {
                  const found = cams.some((x) => x.id === c.id);
                  setCams(
                    found
                      ? cams.map((x) => (x.id === c.id ? c : x))
                      : [...cams, c],
                  );
                  const i = view.slots.findIndex(
                    (id, j) => !id && !view.windows?.[j].minimised,
                  );
                  if (i >= 0 && !found) assign(i, c.id);
                  notify(
                    c.managed
                      ? "Kamiru saved. Checking " +
                          c.managed +
                          " saved device settings."
                      : c.recognized
                        ? "Kamiru saved. Preferences restored."
                        : "Kamiru saved",
                  );
                }}
              />
            )}
          </Workspace>
        )}
        {nav.confirmation}
        {notice && (
          <div className="toast" role="status">
            <Check />
            {notice}
          </div>
        )}
      </main>
    </Routes.Provider>
  );
}
function App() {
  const [site, set] = useState<Site | null>();
  const load = () => {
    api("site")
      .then(async (site: Site) => {
        // Import a previous browser-only preference once for this account.
        if (!site.theme && ["dark", "light"].includes(localStorage.theme)) {
          try {
            const previous = localStorage.theme;
            await api("theme", previous);
            site.theme = previous;
            localStorage.removeItem("theme");
          } catch { /* Keep the old preference for the next sign-in. */ }
        }
        set(site);
      })
      .catch(() => set(null));
  };
  useEffect(load, []);
  if (site?.admin && site.dataSetup) {
    return <DataFolder later={() => set({ ...site, dataSetup: false })} />;
  }
  return site === undefined ? null : site ? (
    <Dashboard site={site} />
  ) : (
    <Login done={load} />
  );
}
createRoot(document.getElementById("root")!).render(<App />);
