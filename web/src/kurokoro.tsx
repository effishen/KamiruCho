import { useEffect, useRef, useState, type PointerEvent } from "react";
import {
  Clipboard,
  Download,
  Eye,
  Gamepad2,
  RefreshCw,
  ShieldCheck,
  Unplug,
} from "lucide-react";
import { fileFor } from "./scene";
import type { Cam } from "./live";
import type { Orientation } from "./orientation";
import "./kurokoro.css";

type Rect = [number, number, number, number];
type Model = { id: string; revision: string; name: string };
type Spec = {
  camera: string;
  alias: string;
  orientation: Orientation;
  crop: Rect;
  fps: number;
  recent: boolean;
  audio: boolean;
  archive: boolean;
  presets: string[];
  provider?: Omit<Model, "name">;
};
type Options = {
  id: string;
  orientation: Orientation;
  models: boolean;
  recording: boolean;
  presets: { id: string; name: string }[];
};
type Game = {
  id: string;
  name: string;
  remaining: number;
  paired: boolean;
  eyes: { view: Spec; active: boolean }[];
};
type Status = { games: Game[]; cameras: Options[]; models: Model[] };
type Ticket = { id: string; code: string; seconds: number };
const full: Rect = [0, 0, 1000, 1000];
const center: Rect = [250, 250, 750, 750];
const wide = (v: Rect) => v.every((n, i) => n === full[i]);
const pct = (n: number) => n / 10 + "%";
const time = (n: number) =>
  n < 60 ? n + "s" : Math.floor(n / 60) + "m " + (n % 60) + "s";
const descriptions: Record<number, string> = {
  400: "Choose a name and a different alias for each view. Check the crop and time limits.",
  403: "Check the camera assignments, movement permissions and model access.",
  409: "Check the game name and permissions. A cropped view and game movement can’t share one camera. Refresh if a camera changed.",
  429: "The game limit has been reached. Revoke an unused game first.",
  503: "The worker or camera is unavailable. Check its status.",
  504: "The camera did not send a new picture in time.",
};
async function send<T>(data: object): Promise<T> {
  const response = await fetch("/api/kurokoro", {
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
function Crop({ v, update }: { v: Spec; update: (crop: Rect) => void }) {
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
        className="game-crop"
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
          <span>Drag to set the visible area</span>
        )}
        <i
          style={{
            left: pct(l),
            top: pct(t),
            width: pct(r - l),
            height: pct(b - t),
          }}
        />
      </div>
      <div className="game-row">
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
      <div className="game-edges">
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
  v,
  info,
  models,
  update,
}: {
  v: Spec;
  info: Options;
  models: Model[];
  update: (change: Partial<Spec>) => void;
}) {
  const changed = info.orientation !== v.orientation;
  const available = info.models && models.length > 0;
  return (
    <div className="game-settings">
      <div className="game-pair">
        <label>
          Name in Eyes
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
          v={v}
          update={(crop) =>
            update({ crop, presets: wide(crop) ? v.presets : [] })
          }
        />
      )}
      <details>
        <summary>Additional permissions</summary>
        <label className="plugline">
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
            ? "Only complete clips from the last 10 minutes since the game added this eye."
            : "Enable Recording for this camera to grant access."}
        </small>
        {v.recent && (
          <>
            <label className="plugline">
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
            <label className="plugline">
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
        <h4>Move to a saved position</h4>
        {!wide(v.crop) ? (
          <small>Movement is unavailable with a crop.</small>
        ) : info.presets.length ? (
          <>
            <small>
              This moves the physical camera for everyone. Only allow trusted
              games.
            </small>
            {info.presets.map((p) => (
              <label className="plugline" key={p.id}>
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
      <div className="game-rights">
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
  const [minutes, limit] = useState(30);
  const [views, set] = useState<Spec[]>([]);
  const invalid = views.some((v) => {
    const c = state.cameras.find((c) => c.id === v.camera);
    return (
      !v.alias.trim() ||
      !c ||
      c.orientation !== v.orientation ||
      (v.recent && !c.recording) ||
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
      className="game-form"
      onSubmit={(e) => {
        e.preventDefault();
        create(
          name.trim(),
          minutes,
          views.map((v) => ({ ...v, alias: v.alias.trim() })),
        );
      }}
    >
      <div className="game-pair">
        <label>
          Game name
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
            {[1, 5, 15, 30, 60, 120, 240, 480, 1440].map((m) => (
              <option key={m} value={m}>
                {m < 60 ? m + " min" : m / 60 + " h"}
              </option>
            ))}
          </select>
        </label>
      </div>
      <p>
        Select up to eight cameras. Drag inside a picture to limit what the game
        can see.
      </p>
      {cams.map((c, i) => {
        const v = views.find((v) => v.camera === c.id);
        const info = state.cameras.find((r) => r.id === c.id);
        if (!info) return null;
        return (
          <div key={c.id} className="game-choice">
            <label className="plugline">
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
                            alias: "Eye " + (i + 1),
                            orientation: info.orientation,
                            crop: center,
                            fps: 2,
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
              {c.name}
            </label>
            {v && (
              <Settings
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
      {duplicate && <p role="alert">Give each eye a different name.</p>}
      {invalid && (
        <p role="alert">
          Check each name and permission. Select a camera again if its settings
          changed.
        </p>
      )}
      <p>
        Access starts when you create the code. Stopping or restarting the
        plugin ends all games.
      </p>
      <div className="game-row">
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

export function KuroKoro({
  cams,
  revision,
}: {
  cams: Cam[];
  revision: string;
}) {
  const [state, store] = useState<Status>();
  const [error, warn] = useState("");
  const [failed, status] = useState("");
  const [busy, working] = useState(false);
  const [draft, open] = useState(false);
  const [ticket, show] = useState<Ticket>();
  const [copied, mark] = useState(false);
  const generation = useRef(0);
  async function refresh() {
    const request = ++generation.current;
    try {
      const result = await send<Status>({ op: "state" });
      if (generation.current !== request) return;
      store(result);
      status("");
      show((t) =>
        t && result.games.some((g) => g.id === t.id && !g.paired)
          ? t
          : undefined,
      );
    } catch {
      if (request === generation.current)
        status("Cannot confirm the active games. Refresh to check access.");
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
      | { op: "revoke"; id: string },
  ) {
    working(true);
    warn("");
    try {
      const result = await send<Ticket>({
        ...data,
        ...(data.op === "create" ? { revision } : {}),
      });
      generation.current++;
      if (data.op === "create") {
        open(false);
        mark(false);
        show(result);
      } else if (ticket?.id === data.id) show(undefined);
      await refresh();
    } catch (e) {
      warn((e as Error).message);
    } finally {
      working(false);
    }
  }
  if (!cams.length) return <p>Assign a camera before pairing a game.</p>;
  return (
    <section className="game-eyes" aria-label="KuroKoro Eyes">
      <div className="game-row">
        <h3>
          <Eye />
          Eyes
        </h3>
        <button
          title="Refresh games"
          aria-label="Refresh games"
          onClick={refresh}
        >
          <RefreshCw />
        </button>
        {!draft && !ticket && (
          <button
            className="primary"
            disabled={!state || busy}
            onClick={() => {
              open(true);
              warn("");
            }}
          >
            <Gamepad2 />
            Pair a game
          </button>
        )}
      </div>
      {!draft && !ticket && (
        <p>
          Each game can select its own views. Pairing leaves live layouts and
          recording settings unchanged.
        </p>
      )}
      {failed && <p role="alert">{failed}</p>}
      {state && draft && (
        <PairForm
          cams={cams}
          state={state}
          create={(name, minutes, views) =>
            edit({ op: "create", name, minutes, views })
          }
          busy={busy}
          cancel={() => {
            open(false);
            warn("");
          }}
        />
      )}
      {ticket && (
        <div className="game-ticket">
          <b>One-time pairing code</b>
          <p>
            Enter this code in your local game within{" "}
            {Math.ceil(ticket.seconds / 60)}{" "}
            {ticket.seconds <= 60 ? "minute" : "minutes"}. Keep it private. You
            can’t display it again.
          </p>
          <code>{ticket.code}</code>
          <p>Server · {location.origin}</p>
          <div className="game-row">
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
      {state?.games.map((g) => (
        <div className="game-card" key={g.id}>
          <div className="game-row">
            <strong>{g.name}</strong>
            <span className={"badge" + (g.paired ? " on" : "")}>
              {g.paired ? "Paired" : "Waiting"} · {time(g.remaining)}
            </span>
            <button
              disabled={busy}
              onClick={() => edit({ op: "revoke", id: g.id })}
            >
              <Unplug />
              Revoke
            </button>
          </div>
          {g.eyes.map(({ view: v, active }) => (
            <div key={v.camera} className="game-grant">
              <b>{v.alias}</b> · {cams.find((c) => c.id === v.camera)?.name}{" "}
              {active ? " · Added" : ""}
              <small>{area(v)}</small>
              <small>{rights(v)}</small>
            </div>
          ))}
        </div>
      ))}
      <details>
        <summary>Connect a local game</summary>
        <p>
          Use {location.origin} in your game. If KamiruCho uses its own HTTPS
          certificate, import this public certificate in the game before
          pairing. Check the server on a trusted connection first.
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
  );
}
