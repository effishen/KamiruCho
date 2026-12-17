import { KamiruIcon } from "./brand";
import { useNav } from "./navigation";
import { useEffect, useRef, useState, type PointerEvent } from "react";
import {
  Clipboard,
  Download,
  Eye,
  Cable,
  X,
  Plus,
  RefreshCw,
  ShieldCheck,
  Unplug,
} from "lucide-react";
import { fileFor } from "./scene";
import type { Cam } from "./live";
import type { Orientation } from "./orientation";
import "./kamiru-api.css";

type Rect = [number, number, number, number];
type Model = { id: string; revision: string; name: string; allowHttp: boolean };
type Spec = {
  camera: string;
  alias: string;
  orientation: Orientation;
  crop: Rect;
  fps: number;
  change: number;
  objects: boolean;
  recent: boolean;
  audio: boolean;
  archive: boolean;
  presets: string[];
  provider?: Pick<Model, "id" | "revision">;
};
type Options = {
  id: string;
  orientation: Orientation;
  models: boolean;
  recording: boolean;
  objects: boolean;
  presets: { id: string; name: string }[];
};
type ExternalApp = {
  id: string;
  name: string;
  remaining: number | null;
  minutes: number;
  paired: boolean;
  views: { view: Spec; active: boolean }[];
};
type Status = {
  enabled: boolean;
  revision: string;
  apps: ExternalApp[];
  cameras: Options[];
  models: Model[];
};
type Ticket = { id: string; code: string; seconds: number; minutes: number };
const durations = [
  [0, "Until revoked"],
  [30, "30 minutes"],
  [60, "1 hour"],
  [1440, "24 hours"],
  [10080, "7 days"],
  [20160, "14 days"],
] as const;
function durationLabel(minutes: number) {
  return durations.find(([m]) => m === minutes)?.[1] ?? "Unknown";
}
const full: Rect = [0, 0, 1000, 1000];
const center: Rect = [250, 250, 750, 750];
const wide = (v: Rect) => v.every((n, i) => n === full[i]);
const pct = (n: number) => n / 10 + "%";
function time(n: number) {
  if (n < 60) return n + "s";
  if (n < 3600) return Math.floor(n / 60) + "m " + (n % 60) + "s";
  if (n < 86400)
    return Math.floor(n / 3600) + "h " + Math.floor((n % 3600) / 60) + "m";
  return Math.floor(n / 86400) + "d " + Math.floor((n % 86400) / 3600) + "h";
}
const descriptions: Record<number, string> = {
  400: "Choose a name and a different alias for each view. Check the crop and time limits.",
  403: "Check whether the API is enabled and review the camera permissions.",
  409: "Check the app name and permissions. An app cannot move a camera another app sees through a crop. Refresh if settings changed.",
  429: "The sharing limit has been reached. Revoke an unused app first.",
  503: "The camera or a requested service is unavailable.",
  504: "The camera did not send a new picture in time.",
};
async function send<T>(data: object): Promise<T> {
  const response = await fetch("/api/kamiru", {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-Kamiru": "1" },
    body: JSON.stringify(data),
  });
  if (response.status === 401) location.reload();
  if (!response.ok)
    throw new Error(
      descriptions[response.status] ||
        "Could not verify access. Refresh and try again.",
    );
  return response.json();
}
function area(v: Spec) {
  const [l, t, r, b] = v.crop;
  return (
    (wide(v.crop)
      ? "Full view"
      : "Crop " +
        [l, t].map(pct).join(", ") +
        " · " +
        pct(r - l) +
        " × " +
        pct(b - t)) +
    " · " +
    v.fps +
    " fps"
  );
}
function rights(v: Spec) {
  const rows = [
    v.objects && "Object detection",
    v.recent && "Recent footage",
    v.archive && "archive",
    v.audio && "clip audio",
    v.provider && "model questions",
    v.presets.length > 0 && "movement to " + v.presets.length + " positions",
  ].filter(Boolean);
  return rows.length ? rows.join(" · ") : "Live images only";
}
function Edge({
  value,
  min,
  max,
  apply,
}: {
  value: number;
  min: number;
  max: number;
  apply: (value: number) => void;
}) {
  const [draft, set] = useState<string>();
  return (
    <input
      type="number"
      inputMode="numeric"
      value={draft ?? value}
      min={min}
      max={max}
      required
      onChange={(event) => {
        const n = event.target.value;
        set(n);
        if (n && event.target.validity.valid) apply(Number(n));
      }}
      onBlur={() => set(undefined)}
    />
  );
}
function Crop({
  v,
  revision,
  update,
}: {
  v: Spec;
  revision: string;
  update: (crop: Rect) => void;
}) {
  const [photo, set] = useState<string>();
  const img = useRef<HTMLImageElement>(null);
  const [loading, load] = useState(false);
  const [message, warn] = useState("");
  const start = useRef<number[] | null>(null);
  useEffect(() => {
    if (!photo || !img.current) return;
    const uri = fileFor(photo);
    img.current.src = uri;
    const t = setTimeout(() => set(undefined), 45000);
    return () => {
      clearTimeout(t);
      URL.revokeObjectURL(uri);
    };
  }, [photo]);
  async function preview() {
    load(true);
    warn("");
    try {
      const result = await send<{ orientation: Orientation; jpeg: string }>({
        op: "preview",
        revision,
        camera: v.camera,
      });
      if (result.orientation !== v.orientation)
        throw new Error("The orientation changed. Select this camera again.");
      set(result.jpeg);
    } catch (e) {
      set(undefined);
      warn((e as Error).message);
    } finally {
      load(false);
    }
  }
  function point(e: PointerEvent<HTMLDivElement>) {
    const b = e.currentTarget.getBoundingClientRect();
    return [(e.clientX - b.left) / b.width, (e.clientY - b.top) / b.height].map(
      (n) => 10 * Math.max(0, Math.min(100, Math.round(n * 100))),
    );
  }
  const [l, t, r, b] = v.crop;
  return (
    <>
      <div
        className="api-crop"
        onPointerDown={(e) => {
          if (e.button !== 0 || !e.isPrimary) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          start.current = point(e);
        }}
        onPointerMove={(e) => {
          if (!start.current || !e.isPrimary) return;
          const [x, y] = start.current,
            [u, w] = point(e);
          if (Math.abs(x - u) >= 50 && Math.abs(y - w) >= 50)
            update([
              Math.min(x, u),
              Math.min(y, w),
              Math.max(x, u),
              Math.max(y, w),
            ]);
        }}
        onLostPointerCapture={() => (start.current = null)}
        onPointerCancel={() => (start.current = null)}
      >
        {photo ? (
          <img draggable={false} ref={img} alt="Temporary camera preview" />
        ) : (
          <span>Drag to set the shared area</span>
        )}
        <div
          className="api-frame"
          aria-hidden="true"
          style={{
            left: pct(l),
            top: pct(t),
            width: pct(r - l),
            height: pct(b - t),
          }}
        />
      </div>
      <div className="api-row">
        <button type="button" onClick={preview} disabled={loading}>
          {photo ? <RefreshCw /> : <Eye />}
          {loading ? "Loading…" : photo ? "Refresh picture" : "Preview camera"}
        </button>
        {photo && (
          <button type="button" onClick={() => set(undefined)}>
            Hide
          </button>
        )}
        <button type="button" onClick={() => update(center)}>
          Centre
        </button>
        <button type="button" onClick={() => update(full)}>
          Full view
        </button>
      </div>
      {message && <p role="alert">{message}</p>}
      <div className="api-edges">
        {["Left", "Top", "Right", "Bottom"].map((name, i) => (
          <label key={name}>
            {name} %
            <Edge
              min={i < 2 ? 0 : v.crop[i - 2] / 10 + 5}
              max={i < 2 ? v.crop[i + 2] / 10 - 5 : 100}
              value={v.crop[i] / 10}
              apply={(n) => {
                const next = [...v.crop] as Rect;
                next[i] = n * 10;
                update(next);
              }}
            />
          </label>
        ))}
      </div>
      <small>
        {area(v)}. The crop follows the picture when a person moves the camera.
      </small>
    </>
  );
}

function Settings({
  revision,
  v,
  info,
  models,
  update,
}: {
  v: Spec;
  revision: string;
  info: Options;
  models: Model[];
  update: (change: Partial<Spec>) => void;
}) {
  const changed = info.orientation !== v.orientation;
  const available = info.models && models.length > 0;
  return (
    <div className="api-settings">
      <div className="api-pair">
        <label>
          Name shown to the app
          <input
            required
            maxLength={48}
            value={v.alias}
            onChange={(e) => update({ alias: e.target.value })}
          />
        </label>
        <label>
          Frames per second
          <select
            aria-label="Frames per second"
            value={v.fps}
            onChange={(e) => update({ fps: Number(e.target.value) })}
          >
            {[1, 2, 3, 4, 5, 6].map((n) => (
              <option key={n}>{n}</option>
            ))}
          </select>
        </label>
      </div>
      {changed ? (
        <p role="alert">
          The orientation changed. Select this camera again to reset the crop.
        </p>
      ) : (
        <Crop
          revision={revision}
          v={v}
          update={(crop) =>
            update({ crop, presets: wide(crop) ? v.presets : [] })
          }
        />
      )}
      <details>
        <summary>Additional permissions</summary>
        <label className="api-permission">
          <input
            type="checkbox"
            disabled={!info.objects && !v.objects}
            checked={v.objects}
            onChange={(e) => update({ objects: e.target.checked })}
          />
          Object detection
        </label>
        <small>
          {info.objects
            ? "Intelligence checks only the shared area. Results depend on the local detector."
            : "Include this camera in Intelligence to share object counts and locations."}
        </small>
        <label className="api-permission">
          <input
            type="checkbox"
            disabled={!info.recording && !v.recent}
            checked={v.recent}
            onChange={(e) =>
              update({ recent: e.target.checked, audio: false, archive: false })
            }
          />
          Recent recordings
        </label>
        <small>
          {info.recording
            ? "Only complete clips from the last 10 minutes, starting when the app opens this view."
            : "Enable Recording for this camera to grant access."}
        </small>
        {v.recent && (
          <>
            <label className="api-permission">
              <input
                type="checkbox"
                checked={v.audio}
                onChange={(e) => update({ audio: e.target.checked })}
              />
              Include clip audio
            </label>
            {v.audio && (
              <small>Audio can include sounds outside the crop.</small>
            )}
            <label className="api-permission">
              <input
                type="checkbox"
                checked={v.archive}
                onChange={(e) => update({ archive: e.target.checked })}
              />
              Include archived clips in that period
            </label>
          </>
        )}
        <h4>Questions about this view</h4>
        {available ? (
          <label>
            Local model
            <select
              aria-label="Local model"
              value={v.provider?.id || ""}
              onChange={(e) => {
                const p = models.find((m) => m.id === e.target.value);
                update({
                  provider: p ? { id: p.id, revision: p.revision } : undefined,
                });
              }}
            >
              <option value="">Off</option>
              {models.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                  {p.allowHttp ? " · Unencrypted HTTP" : ""}
                </option>
              ))}
            </select>
          </label>
        ) : (
          <small>
            Assign Intelligence and allow still images on a local model first.
          </small>
        )}
        {v.provider && (
          <small>
            A question sends one cropped picture to the selected model.
          </small>
        )}
        {v.provider &&
          models.some((m) => m.id === v.provider?.id && m.allowHttp) && (
            <p role="alert">
              This model uses unencrypted HTTP. People on the LAN could see the
              app’s questions, images and model key. Use HTTPS when possible.
            </p>
          )}
        <h4>Move to a saved position</h4>
        {!wide(v.crop) ? (
          <small>Movement is unavailable with a crop.</small>
        ) : info.presets.length ? (
          <>
            <small>
              This moves the physical camera for everyone. Only allow trusted
              apps.
            </small>
            {info.presets.map((p) => (
              <label className="api-permission" key={p.id}>
                <input
                  type="checkbox"
                  checked={v.presets.includes(p.id)}
                  onChange={(e) =>
                    update({
                      presets: e.target.checked
                        ? [...v.presets, p.id]
                        : v.presets.filter((id) => id !== p.id),
                    })
                  }
                />
                {p.name}
              </label>
            ))}
          </>
        ) : (
          <small>This camera has no usable local presets.</small>
        )}
      </details>
      <details>
        <summary>Change detection</summary>
        <label>
          Area that must change
          <select
            value={v.change}
            onChange={(e) => update({ change: Number(e.target.value) })}
          >
            {[1, 2, 5, 10, 15, 20, 25, 50].map((n) => (
              <option key={n} value={n}>
                {n}%
              </option>
            ))}
          </select>
        </label>
        <small>Compare consecutive samples within the shared area.</small>
      </details>
      <div className="api-rights">
        <ShieldCheck />
        {rights(v)}
      </div>
    </div>
  );
}
function PairForm({
  cams,
  state,
  create,
  busy,
  cancel,
}: {
  cams: Cam[];
  state: Status;
  create: (name: string, minutes: number, views: Spec[]) => void;
  busy: boolean;
  cancel: () => void;
}) {
  const [name, title] = useState("");
  const [minutes, limit] = useState(0);
  const [views, set] = useState<Spec[]>([]);
  const invalid = views.some((v) => {
    const c = state.cameras.find((c) => c.id === v.camera);
    return (
      !v.alias.trim() ||
      !c ||
      c.orientation !== v.orientation ||
      (v.recent && !c.recording) ||
      (v.objects && !c.objects) ||
      v.presets.some((id) => !c.presets.some((p) => p.id === id)) ||
      (v.provider &&
        (!c.models ||
          !state.models.some(
            (p) =>
              p.id === v.provider!.id && p.revision === v.provider!.revision,
          )))
    );
  });
  const duplicate =
    new Set(views.map((v) => v.alias.trim().toLowerCase())).size !==
    views.length;
  return (
    <form
      className="api-form"
      onSubmit={(e) => {
        e.preventDefault();
        create(
          name.trim(),
          minutes,
          views.map((v) => ({ ...v, alias: v.alias.trim() })),
        );
      }}
    >
      <div className="api-pair">
        <label>
          App name
          <input
            autoComplete="off"
            placeholder="Choose a unique name"
            required
            maxLength={48}
            value={name}
            onChange={(e) => title(e.target.value)}
          />
        </label>
        <label>
          Time limit
          <select
            aria-label="Time limit"
            value={minutes}
            onChange={(e) => limit(Number(e.target.value))}
          >
            {durations.map(([m, label]) => (
              <option key={m} value={m}>
                {label}
              </option>
            ))}
          </select>
        </label>
      </div>
      <p>
        {minutes === 0
          ? "The app can reconnect after restarts until you revoke its access. Choose this only for an app you trust."
          : "Access starts when you create the code. Using or reconnecting the app does not extend it. After expiry, create a new code."}{" "}
        The app must use the code once within five minutes.
      </p>
      <p>
        Select up to eight cameras. Drag inside a picture to limit what the app
        can see.
      </p>
      {cams.map((c, i) => {
        const v = views.find((v) => v.camera === c.id);
        const info = state.cameras.find((r) => r.id === c.id);
        if (!info) return null;
        return (
          <div key={c.id} className="api-choice">
            <label className="api-permission">
              <input
                type="checkbox"
                checked={!!v}
                disabled={!v && views.length >= 8}
                onChange={(e) =>
                  set(
                    e.target.checked
                      ? [
                          ...views,
                          {
                            camera: c.id,
                            alias: "Camera " + (i + 1),
                            orientation: info.orientation,
                            crop: center,
                            fps: 2,
                            change: 5,
                            objects: false,
                            recent: false,
                            archive: false,
                            audio: false,
                            presets: [],
                          },
                        ]
                      : views.filter((o) => o.camera !== c.id),
                  )
                }
              />
              <KamiruIcon />
              {c.name}
            </label>
            {v && (
              <Settings
                revision={state.revision}
                v={v}
                info={info}
                models={state.models}
                update={(patch) =>
                  set((prev) =>
                    prev.map((o) =>
                      o.camera === c.id ? { ...o, ...patch } : o,
                    ),
                  )
                }
              />
            )}
          </div>
        );
      })}
      {duplicate && <p role="alert">Give each camera a different name.</p>}
      {invalid && (
        <p role="alert">
          Check each name and permission. Select a camera again if its settings
          changed.
        </p>
      )}
      <p>
        App access · <strong>{durationLabel(minutes)}</strong>
      </p>
      <div className="api-row">
        <button
          disabled={
            busy || !views.length || !name.trim() || invalid || duplicate
          }
          className="primary"
        >
          Create pairing code
        </button>
        <button type="button" disabled={busy} onClick={cancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}

export function KamiruApi({ cams, close }: { cams: Cam[]; close: () => void }) {
  const { ask } = useNav();
  const [state, store] = useState<Status>();
  const [error, warn] = useState("");
  const [failed, status] = useState("");
  const [busy, working] = useState(false);
  const [draft, open] = useState<string>();
  const [ticket, show] = useState<Ticket>();
  const [copied, mark] = useState(false);
  const generation = useRef(0);
  async function refresh() {
    const request = ++generation.current;
    try {
      const result = await send<Status>({ op: "state" });
      if (generation.current !== request) return;
      store(result);
      open((key) =>
        result.enabled && key === result.revision ? key : undefined,
      );
      status("");
      show((t) =>
        t && result.apps.some((g) => g.id === t.id && !g.paired)
          ? t
          : undefined,
      );
    } catch {
      if (request === generation.current)
        status("Cannot confirm app access. Refresh to check access.");
    }
  }
  useEffect(() => {
    refresh();
    const timer = setInterval(refresh, 3500);
    return () => {
      clearInterval(timer);
      generation.current++;
    };
  }, []);
  useEffect(() => {
    if (!ticket) return;
    const t = setTimeout(() => show(undefined), 1000 * ticket.seconds);
    return () => clearTimeout(t);
  }, [ticket]);
  async function edit(
    data:
      | { op: "create"; name: string; minutes: number; views: Spec[] }
      | { op: "configure"; enabled: boolean }
      | { op: "revoke"; id: string; camera?: string },
  ) {
    if (
      data.op === "configure" &&
      !data.enabled &&
      !(await ask(
        "Disable Kamiru API?",
        "Close all app views, revoke every app and cancel every unused pairing code. Apps will need new codes even if you enable the API again.",
        state?.apps.length ? "Disable and revoke all" : "Disable API",
      ))
    )
      return;
    if (data.op === "revoke") {
      const app = state?.apps.find((a) => a.id === data.id);
      const camera = cams.find((c) => c.id === data.camera);
      if (
        !app ||
        !(await ask(
          data.camera
            ? "Revoke camera access?"
            : "Revoke access for “" + app.name + "”?",
          data.camera
            ? "“" +
                app.name +
                "” will lose access to “" +
                (camera?.name || "this camera") +
                "”. Its other camera permissions stay in place."
            : "Close this app’s views and invalidate its pairing. Reconnecting requires a new code.",
          "Revoke access",
        ))
      )
        return;
    }
    working(true);
    warn("");
    try {
      const result = await send<Ticket>({
        ...data,
        ...(data.op === "create"
          ? { revision: draft }
          : data.op === "configure"
            ? { revision: state?.revision }
            : {}),
      });
      generation.current++;
      if (data.op === "create") {
        open(undefined);
        mark(false);
        show(result);
      } else if (data.op === "configure") {
        open(undefined);
        show(undefined);
      } else if (ticket?.id === data.id) show(undefined);
      await refresh();
    } catch (e) {
      warn((e as Error).message);
      await refresh();
    } finally {
      working(false);
    }
  }
  return (
    <div className="settings-pane">
      <section className="card api-panel" aria-label="Kamiru API">
        <div className="spread">
          <h2 className="row">
            <Cable />
            Kamiru API
          </h2>
          <button
            type="button"
            title="Close"
            aria-label="Close"
            onClick={close}
          >
            <X />
          </button>
        </div>
        <p>
          Pair trusted apps on your network. Each app gets its own cameras,
          visible areas and time limit. Your camera logins stay in KamiruCho.
        </p>
        <div className="api-row">
          <strong>
            {!state
              ? "Checking access…"
              : state.enabled
                ? "API enabled"
                : "API off"}
          </strong>
          <button
            type="button"
            title="Refresh apps"
            aria-label="Refresh apps"
            disabled={busy}
            onClick={refresh}
          >
            <RefreshCw />
          </button>
          {state && (
            <button
              type="button"
              className={state.enabled ? "" : "primary"}
              disabled={busy}
              onClick={() => edit({ op: "configure", enabled: !state.enabled })}
            >
              {state.enabled
                ? state.apps.length
                  ? "Disable and revoke all"
                  : "Disable API"
                : "Enable API"}
            </button>
          )}
        </div>
        {state && !state.enabled && (
          <p>
            Enabling the API alone shares no cameras. KamiruCho saves your
            choice across restarts.
          </p>
        )}
        {state?.enabled && !draft && !ticket && (
          <>
            <p>
              New apps start with a silent centre crop at two frames per second.
              KamiruCho keeps paired apps across restarts. Disabling the API
              revokes every app and unused code.
            </p>
            {cams.length ? (
              <button
                className="primary"
                disabled={busy || !!failed}
                onClick={() => {
                  open(state.revision);
                  warn("");
                }}
              >
                <Plus /> Pair an app
              </button>
            ) : (
              <p>Add a Kamiru before pairing an app.</p>
            )}
          </>
        )}
        {failed && <p role="alert">{failed}</p>}
        {state?.enabled && draft === state.revision && (
          <PairForm
            cams={cams}
            state={state}
            create={(name, minutes, views) =>
              edit({ op: "create", name, minutes, views })
            }
            busy={busy || !!failed}
            cancel={() => {
              open(undefined);
              warn("");
            }}
          />
        )}
        {ticket && (
          <div className="api-ticket">
            <b>One-time pairing code</b>
            <p>
              App access · <strong>{durationLabel(ticket.minutes)}</strong>
            </p>
            <p>
              Enter this code in your app within{" "}
              {Math.ceil(ticket.seconds / 60)}{" "}
              {ticket.seconds <= 60 ? "minute" : "minutes"}. Keep it private.
              You can’t display it again.
            </p>
            <code>{ticket.code}</code>
            <p>Server · {location.origin}</p>
            <div className="api-row">
              <button
                onClick={async () => {
                  try {
                    await navigator.clipboard.writeText(ticket.code);
                    mark(true);
                  } catch {
                    warn("Select the code and copy it manually.");
                  }
                }}
              >
                <Clipboard />
                {copied ? "Copied" : "Copy code"}
              </button>
              <button onClick={() => show(undefined)}>Hide code</button>
            </div>
          </div>
        )}
        {error && <p role="alert">{error}</p>}
        {state?.apps.map((g) => (
          <div className="api-card" key={g.id}>
            <div className="api-row">
              <strong>{g.name}</strong>
              <span className={"badge" + (g.paired ? " on" : "")}>
                {g.paired ? "Paired" : "Code expires in"}
                {g.paired ? " · " : " "}
                {g.remaining === null
                  ? "Until revoked"
                  : time(g.remaining) + (g.paired ? " left" : "")}
              </span>
              {!g.paired && (
                <small>App access · {durationLabel(g.minutes)}</small>
              )}
              <button
                disabled={busy}
                onClick={() => edit({ op: "revoke", id: g.id })}
              >
                <Unplug />
                Revoke
              </button>
            </div>
            {g.views.map(({ view: v, active }) => (
              <div key={v.camera} className="api-grant">
                <KamiruIcon /> <b>{v.alias}</b> ·{" "}
                {cams.find((c) => c.id === v.camera)?.name}{" "}
                {active ? " · Open" : ""}
                <small>{area(v)}</small>
                <small>{rights(v)}</small>
                {g.views.length > 1 && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() =>
                      edit({ op: "revoke", id: g.id, camera: v.camera })
                    }
                  >
                    Revoke this camera
                  </button>
                )}
              </div>
            ))}
          </div>
        ))}
        <details>
          <summary>Connect an app</summary>
          <p>Send HTTPS requests to this address</p>
          <code>{location.origin}/api/kamiru/v1</code>
          <p>
            If KamiruCho uses its own HTTPS certificate, verify it on a trusted
            connection and import the public certificate into the app before
            pairing. Keep codes and tokens private.
          </p>
          <button
            type="button"
            onClick={async () => {
              try {
                const { pem } = await send<{ pem: string }>({
                  op: "certificate",
                });
                const link = document.createElement("a");
                link.href = URL.createObjectURL(
                  new Blob([pem], { type: "application/x-pem-file" }),
                );
                link.download = "KamiruCho.crt";
                link.click();
                setTimeout(() => URL.revokeObjectURL(link.href), 1000);
              } catch (e) {
                warn((e as Error).message);
              }
            }}
          >
            <Download />
            Download public certificate
          </button>
        </details>
      </section>
    </div>
  );
}
