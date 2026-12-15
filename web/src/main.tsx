import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import {
  Aperture,
  Bell,
  Move,
  Puzzle,
  Library,
  Activity,
  UsersRound,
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
import { Tile, api, type Cam } from "./live";
import { GroupMoves } from "./controls";
import { Setup } from "./setup";
import "./style.css";
import { Account } from "./account";
import { History } from "./recordings";
import { type HistoryCam } from "./review";
import { Plugins } from "./plugins";
import { Health } from "./health";

import { useWindows, type Layout } from "./windows";
import { Views, resize } from "./views";
import { Users } from "./users";
import { KamiruApi } from "./kamiru-api";
type Site = {
  admin: boolean;
  history: HistoryCam[];
  username: string;
  cameras: Cam[];
  layout: Layout | null;
  version: string;
};
function Logo() {
  return (
    <strong>
      <Aperture />
      KamiruCho
    </strong>
  );
}
function Login({ done }: { done: () => void }) {
  const [error, setError] = useState("");
  return (
    <main className="signin">
      <form
        className="card"
        onSubmit={async (e) => {
          e.preventDefault();
          setError("");
          try {
            await api(
              "login",
              Object.fromEntries(new FormData(e.currentTarget)),
            );
            done();
          } catch (e) {
            setError((e as Error).message);
          }
        }}
      >
        <Logo />
        <h1>Sign in</h1>
        <p>Local account</p>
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
        {error && <p role="alert">{error}</p>}
        <button className="primary">
          Open live view <ArrowRight />
        </button>
      </form>
    </main>
  );
}
function Dashboard({ site }: { site: Site }) {
  const [stopping, shutdown] = useState(false);
  const [unread, setUnread] = useState(0);
  const [writers, showWriters] = useState<Record<string, string>>({});
  useEffect(() => {
    if (!site.admin) return;
    const check = () => {
      if (document.hidden) return;
      api("automation")
        .then((v) => setUnread(v.count))
        .catch(() => setUnread(0));
      api("plugins")
        .then((v) => showWriters(v.streams))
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
    [light, theme] = useState(localStorage.theme === "light");
  const windows = useWindows(view, setView, focus, setFocus);
  const [selected, selectCamera] = useState<string>();
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (dialog) open("");
        else setFocus(-1);
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [dialog]);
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
          <Logo />
          <h2>Core is stopping</h2>
          <p>
            Closing connections and finalising recordings. Reconnecting when
            Core is ready.
          </p>
        </div>
      </main>
    );
  return (
    <main className={light ? "app light" : "app"}>
      <header>
        <Logo />
        <div className="row">
          {!site.admin && history?.length > 0 && (
            <button title="Recordings" onClick={() => open("library")}>
              <Library />
              <span>Recordings</span>
            </button>
          )}
          {site.admin && (
            <>
              <button title="Recordings" onClick={() => open("library")}>
                <Library />
                <span>Recordings</span>
                {recording > 0 && (
                  <b className="recordcount">
                    <i />
                    {recording}
                  </b>
                )}
              </button>
              {unread > 0 && (
                <button
                  title="Notifications"
                  aria-label={unread + " unread notifications"}
                  onClick={() => open("alerts")}
                >
                  <Bell />
                  <b className="notification-count">{unread}</b>
                </button>
              )}
              <button title="Plugins" onClick={() => open("plugins")}>
                <Puzzle />
                <span>Plugins</span>
              </button>
              <button title="System health" onClick={() => open("health")}>
                <Activity />
                <span>Health</span>
              </button>
              <button title="Users" onClick={() => open("users")}>
                <UsersRound />
                <span>Users</span>
              </button>
              <button
                title="Manage Kamirus"
                onClick={() => {
                  selectCamera(undefined);
                  open("manage");
                }}
              >
                <Settings2 />
                <span>Kamirus</span>
              </button>
            </>
          )}
          <button
            title="Theme"
            onClick={() => {
              localStorage.theme = light ? "dark" : "light";
              theme(!light);
            }}
          >
            {light ? <Moon /> : <Sun />}
          </button>
          <button
            title="Sign out"
            onClick={async () => {
              await api("logout", {});
              location.reload();
            }}
          >
            <LogOut />
          </button>
        </div>
      </header>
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
              onClick={() => open("add")}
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
                          selectCamera(id);
                          open("manage");
                        }
                      : undefined
                  }
                  cam={cams.find((c) => c.id === id)}
                  floating={view.floating}
                  large={focus === i || (!view.floating && view.count === 1)}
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
          onClick={() => open("account")}
        >
          <i />
          {site.username} · My account
        </button>
        <span>KamiruCho {site.version}</span>
      </footer>
      {notice && (
        <div className="toast" role="status">
          <Check />
          {notice}
        </div>
      )}
      {!site.admin && dialog === "library" && (
        <History
          cams={history.map((h) =>
            h.removed ? { ...h, name: h.name + " · removed" } : h,
          )}
          close={() => open("")}
        />
      )}
      {site.admin &&
        (dialog === "plugins" ||
          dialog === "library" ||
          dialog === "alerts") && (
          <Plugins
            former={former}
            cams={cams}
            close={() => open("")}
            library={dialog === "library"}
            alerts={dialog === "alerts"}
            onUnread={setUnread}
            onChange={showWriters}
          />
        )}
      {site.admin && dialog === "health" && (
        <Health cams={cams} close={() => open("")} />
      )}
      {dialog === "movement" && (
        <GroupMoves cams={cams} close={() => open("")} />
      )}
      {dialog === "views" && (
        <Views
          view={view}
          use={(v) => {
            setView(v);
            setFocus(-1);
          }}
          notify={notify}
          close={() => open("")}
        />
      )}
      {dialog === "account" && (
        <Account close={() => open("")} name={site.username} />
      )}
      {site.admin && dialog === "api" && (
        <KamiruApi cams={cams} close={() => open("")} />
      )}
      {site.admin && dialog === "users" && (
        <Users
          cams={[...cams, ...former]}
          close={() => open("")}
          openApi={() => open("api")}
        />
      )}
      {site.admin && (dialog === "add" || dialog === "manage") && (
        <Setup
          cams={cams}
          manage={dialog === "manage"}
          initial={
            dialog === "manage"
              ? cams.find((c) => c.id === selected)
              : undefined
          }
          close={() => open("")}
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
            open("");
            notify("Camera removed. History retained.");
          }}
          saved={(c) => {
            const found = cams.some((x) => x.id === c.id);
            setCams(
              found ? cams.map((x) => (x.id === c.id ? c : x)) : [...cams, c],
            );
            const i = view.slots.findIndex(
              (id, j) => !id && !view.windows?.[j].minimised,
            );
            if (i >= 0 && !found) assign(i, c.id);
            notify("Kamiru saved");
          }}
        />
      )}
    </main>
  );
}
function App() {
  const [site, set] = useState<Site | null>();
  const load = () => {
    api("site")
      .then(set)
      .catch(() => set(null));
  };
  useEffect(load, []);
  return site === undefined ? null : site ? (
    <Dashboard site={site} />
  ) : (
    <Login done={load} />
  );
}
createRoot(document.getElementById("root")!).render(<App />);
