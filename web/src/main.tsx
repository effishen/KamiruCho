import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import {
  Aperture,
  Puzzle,
  Library,
  Activity,
  UsersRound,
  LayoutGrid,
  PanelsTopLeft,
  Columns2,
  Square,
  Sun,
  Moon,
  LogOut,
  Plus,
  Settings2,
  X,
  Expand,
  Check,
  ArrowRight,
  PanelTop,
  Video,
} from "lucide-react";
import { Tile, api, type Cam } from "./live";
import "./style.css";
import { History } from "./recordings";
import { type HistoryCam } from "./review";
import { Plugins } from "./plugins";
import { Health } from "./health";

import { useWindows, type Layout } from "./windows";
import { Users } from "./users";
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
function Setup({
  close,
  saved,
  cams,
  manage,
}: {
  close: () => void;
  saved: (c: Cam) => void;
  cams: Cam[];
  manage: boolean;
}) {
  const [preview, setPreview] = useState<Cam>(),
    [ready, setReady] = useState(false),
    [error, setError] = useState(""),
    [busy, setBusy] = useState(false);
  const [list, toggle] = useState(manage),
    [edit, setEdit] = useState<Cam>();
  return (
    <div className="shade">
      <section className="card">
        <div className="spread">
          <h2>{list ? "Kamirus" : edit ? "Update Kamiru" : "Add Kamiru"}</h2>
          <button title="Close" onClick={close}>
            <X />
          </button>
        </div>
        {list ? (
          <>
            <div>
              {cams.map((c) => (
                <div key={c.id} className="device">
                  <Video />
                  <div>
                    <b>{c.name}</b>
                    <p>
                      {c.model} · {c.firmware}
                    </p>
                    <small>{c.profiles.join(" / ")}</small>
                  </div>
                  <button
                    onClick={() => {
                      setEdit(c);
                      toggle(false);
                    }}
                  >
                    Edit
                  </button>
                </div>
              ))}
            </div>
            <button className="primary" onClick={() => toggle(false)}>
              <Plus />
              Add Kamiru
            </button>
          </>
        ) : (
          <form
            autoComplete="off"
            onChange={() => {
              setPreview(undefined);
              setReady(false);
              setError("");
            }}
            onSubmit={async (e) => {
              e.preventDefault();
              const fields = Object.fromEntries(new FormData(e.currentTarget));
              setBusy(true);
              setError("");
              try {
                const c = await api("cameras", {
                  ...fields,
                  save: !!preview,
                  expected: edit?.id,
                });
                if (preview) saved(c);
                else setPreview(c);
              } catch (e) {
                setError((e as Error).message);
              } finally {
                setBusy(false);
              }
            }}
          >
            <p>
              {edit
                ? "Confirm the device address and account to update it."
                : "Connect using the local ONVIF camera account."}
            </p>
            <div className="fields">
              <label>
                Name
                <input
                  name="name"
                  defaultValue={edit?.name}
                  required
                  maxLength={60}
                  autoFocus
                />
              </label>
              <label>
                Private IPv4 address
                <input name="ip" inputMode="decimal" required />
              </label>
              <label>
                Camera username
                <input name="user" required />
              </label>
              <label>
                Camera password
                <input
                  name="secret"
                  type="password"
                  autoComplete="new-password"
                  required
                />
              </label>
            </div>
            {preview && (
              <>
                <div className="preview">
                  <Tile cam={preview} preview onReady={setReady} />
                </div>
                <p>
                  {preview.model} · {preview.profiles[0]}
                </p>
              </>
            )}
            {error && <p role="alert">{error}</p>}
            <button
              className="primary"
              disabled={busy || (!!preview && !ready)}
            >
              {busy
                ? "Connecting…"
                : preview
                  ? "Save Kamiru"
                  : "Test connection"}
              <ArrowRight />
            </button>
          </form>
        )}
      </section>
    </div>
  );
}

function Dashboard({ site }: { site: Site }) {
  const [writers, showWriters] = useState<Record<string, string>>({});
  useEffect(() => {
    if (!site.admin) return;
    const check = () => {
      if (!document.hidden)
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
  const [target, setTarget] = useState(-1);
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
    setView({ ...view, slots });
  }
  function swap(from: number, to: number) {
    const s = view.slots.slice();
    [s[from], s[to]] = [s[to], s[from]];
    setView({ ...view, slots: s });
  }
  function add(i = -1) {
    setTarget(i);
    open("add");
  }
  return (
    <main className={light ? "app light" : "app"}>
      <header>
        <Logo />
        <div className="row">
          {!site.admin && site.history?.length > 0 && (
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
                  setTarget(-1);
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
                  setView({ ...view, floating: false, count: [1, 2, 4][i] });
                }}
              >
                <Icon />
              </button>
            ))}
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
              onClick={() => add()}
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
          view.floating ? "desktop" : "grid g" + (focus >= 0 ? 1 : view.count)
        }
      >
        {view.slots.slice(0, view.floating ? 4 : view.count).map((id, i) => (
          <div
            className={
              (focus >= 0 && focus !== i) ||
              (view.floating && !windows.visible(i))
                ? "hidden"
                : "slot"
            }
            {...windows.props(i)}
            key={i}
          >
            <Tile
              key={id}
              owner={owners[id]}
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
              add={site.admin ? () => add(i) : undefined}
            />
            {windows.handles(i)}
          </div>
        ))}
        {view.floating && windows.overlay}
      </div>
      {view.floating && windows.dock(cams)}
      <footer>
        <span>
          <i />
          {site.username} · Local session
        </span>
        <span>KamiruCho {site.version}</span>
      </footer>
      {notice && (
        <div className="toast" role="status">
          <Check />
          {notice}
        </div>
      )}
      {!site.admin && dialog === "library" && (
        <History cams={site.history} close={() => open("")} />
      )}
      {site.admin && (dialog === "plugins" || dialog === "library") && (
        <Plugins
          cams={cams}
          close={() => open("")}
          library={dialog === "library"}
          onChange={showWriters}
        />
      )}
      {site.admin && dialog === "health" && (
        <Health cams={cams} close={() => open("")} />
      )}
      {dialog === "users" && <Users cams={cams} close={() => open("")} />}
      {site.admin && (dialog === "add" || dialog === "manage") && (
        <Setup
          cams={cams}
          manage={dialog === "manage"}
          close={() => open("")}
          saved={(c) => {
            const found = cams.some((x) => x.id === c.id);
            setCams(
              found ? cams.map((x) => (x.id === c.id ? c : x)) : [...cams, c],
            );
            const i = target >= 0 ? target : view.slots.indexOf("");
            if (i >= 0 && (!found || target >= 0)) assign(i, c.id);
            open("");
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
