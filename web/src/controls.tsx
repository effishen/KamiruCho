import { KamiruIcon } from "./brand";
import { useNav } from "./navigation";
import { useState, useRef, useCallback, useEffect } from "react";
import {
  ChevronUp,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Home,
  Square,
  LocateFixed,
  Pencil,
  Trash2,
  BookmarkPlus,
  SlidersHorizontal,
  Move,
  X,
} from "lucide-react";
import { api, type Cam } from "./live";

type Operation = { action: string; x?: number; y?: number; preset?: string };
export type Position = { id: string; name: string };
type State = { feedback?: [number, number]; presets: Position[] };
const results = {
  matched:
    "The camera reports the saved position. Check the picture for a small offset.",
  offset: "The camera stopped away from the saved position. Check the picture.",
  unstable: "The camera position is still changing.",
  unavailable: "The camera position could not be verified.",
};

const arrows = [
  ["up", 0, 1, ChevronUp],
  ["left", -1, 0, ChevronLeft],
  ["right", 1, 0, ChevronRight],
  ["down", 0, -1, ChevronDown],
] as const;
async function command(id: string, op: Operation) {
  const res = await api("control", { ids: [id], ...op });
  if (res[id] !== "Acknowledged") throw new Error(res[id] || "Unconfirmed");
}
// A browser can round a pointer coordinate to a whole CSS pixel while the
// control's centre lies between pixels. Keep the other axis stationary.
function axis(distance: number, size: number) {
  return Math.abs(distance) <= 1 ? 0 : distance / size;
}
export function usePTZ(id?: string) {
  const hold = useRef(""),
    generation = useRef(0),
    timer = useRef(0),
    limit = useRef(0),
    vector = useRef([0, 0]);
  const [error, warn] = useState(""),
    [dir, setDir] = useState(""),
    [speed, setSpeed] = useState(0.35),
    [aim, point] = useState(false);
  const stop = useCallback(() => {
    clearInterval(timer.current);
    clearTimeout(limit.current);
    generation.current++;
    if (!hold.current || !id) return;
    hold.current = "";
    setDir("");
    api("move/" + id + "/stop", {}).catch(() => warn("Stop unconfirmed"));
  }, [id]);
  useEffect(() => {
    function cancel() {
      stop();
      point(false);
    }
    window.addEventListener("blur", cancel);
    window.addEventListener("pagehide", cancel);
    document.addEventListener("visibilitychange", cancel);
    return () => {
      cancel();
      window.removeEventListener("blur", cancel);
      window.removeEventListener("pagehide", cancel);
      document.removeEventListener("visibilitychange", cancel);
    };
  }, [stop]);
  function start(d: string, op?: Operation) {
    if (!id || hold.current) return;
    const token = ++generation.current;
    warn("");
    hold.current = d;
    setDir(d);
    const arrow = arrows.find(([name]) => name === d);
    let pending = false,
      initial = true;
    async function send() {
      if (pending || generation.current !== token || !id) return;
      pending = true;
      try {
        if (arrow && speed === 0.35) await api("move/" + id + "/" + d, {});
        else if (arrow)
          await command(id, {
            action: "velocity",
            x: arrow[1] * speed,
            y: arrow[2] * speed,
          });
        else if (op) await command(id, initial ? op : { action: "renew" });
        else if (vector.current[0] || vector.current[1])
          await command(id, {
            action: "velocity",
            x: vector.current[0],
            y: vector.current[1],
          });
        initial = false;
        if (generation.current !== token && !hold.current)
          await api("move/" + id + "/stop", {});
      } catch (e) {
        if (generation.current === token) {
          warn((e as Error).message);
          stop();
        }
      } finally {
        pending = false;
      }
    }
    void send();
    if (op?.action !== "step")
      timer.current = window.setInterval(send, op ? 300 : 260);
    if (op)
      limit.current = window.setTimeout(
        stop,
        op.action === "step" ? 500 : 4400,
      );
  }
  function joystick(e: React.PointerEvent) {
    if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
    const box = e.currentTarget.getBoundingClientRect();
    const x = axis(e.clientX - box.left - box.width / 2, box.width / 2),
      y = axis(box.top + box.height / 2 - e.clientY, box.height / 2);
    const len = Math.hypot(x, y);
    if (len < 0.14) {
      if (hold.current === "stick") stop();
      vector.current = [0, 0];
      return;
    }
    const unit = speed / Math.max(1, len);
    vector.current = [x * unit, y * unit];
    start("stick");
  }
  function center(el: HTMLVideoElement, e: React.MouseEvent) {
    if (!aim || !id) return;
    point(false);
    const r = el.getBoundingClientRect(),
      k = Math.min(r.width / el.videoWidth, r.height / el.videoHeight);
    const x = axis(e.clientX - r.left - r.width / 2, k * el.videoWidth),
      y = axis(r.top + r.height / 2 - e.clientY, k * el.videoHeight);
    if (Math.abs(x) > 0.5 || Math.abs(y) > 0.5 || Math.hypot(x, y) < 0.02)
      return;
    start("step", { action: "step", x: x * 0.12, y: y * 0.09 });
  }
  function override() {
    if (id)
      command(id, { action: "override" })
        .then(() => warn(""))
        .catch(() => warn("Stop unconfirmed"));
  }
  return {
    start,
    stop,
    dir,
    error,
    warn,
    aim,
    point,
    center,
    override,
    speed,
    setSpeed,
    joystick,
  };
}

export function Pad({
  cam,
  admin,
  ptz,
  allowAim,
  initial,
}: {
  cam: Cam;
  admin?: boolean;
  ptz: ReturnType<typeof usePTZ>;
  allowAim: boolean;
  initial?: string;
}) {
  const [more, show] = useState(!!cam.presetOnly || initial !== undefined),
    [state, set] = useState<State>(),
    [failed, fail] = useState(false),
    [preset, choose] = useState(initial || "");
  const target = useRef("");
  const [check, report] = useState<{
    id: string;
    state: keyof typeof results;
  }>();
  const cap = cam.capabilities;
  useEffect(() => {
    if (!more || ptz.dir) {
      target.current = ptz.dir === "preset" && !cam.presetOnly ? preset : "";
      report(undefined);
      return;
    }
    const compare = ptz.error ? "" : target.current;
    let alive = true;
    const timer = window.setTimeout(
      () => {
        api(
          "positions/" +
            cam.id +
            (compare ? "?compare=" + encodeURIComponent(compare) : ""),
        )
          .then((s) => {
            if (alive) {
              target.current = "";
              report(
                s.comparison ? { id: compare, state: s.comparison } : undefined,
              );
              set(s);
              fail(false);
            }
          })
          .catch(() => {
            if (alive) {
              target.current = "";
              report(undefined);
              fail(true);
            }
          });
      },
      compare ? 350 : 0,
    );
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [more, cam.id, cam.capabilities?.presets, ptz.dir, ptz.error]);
  const release = {
    onPointerUp: ptz.stop,
    onPointerCancel: ptz.stop,
    onLostPointerCapture: ptz.stop,
  };
  return (
    <>
      {!cam.presetOnly && (
        <div className="pad">
          {arrows.map(([d, , , Icon]) => (
            <button
              key={d}
              title={d}
              className={ptz.dir === d ? "active" : ""}
              onContextMenu={(e) => e.preventDefault()}
              onPointerDown={(e) => {
                if (e.button !== 0) return;
                e.currentTarget.setPointerCapture(e.pointerId);
                show(false);
                ptz.point(false);
                ptz.start(d);
              }}
              {...release}
            >
              <Icon />
            </button>
          ))}
          <button
            className="tune"
            title="Movement options"
            aria-pressed={more}
            aria-expanded={more}
            onClick={() => {
              if (more) {
                ptz.stop();
                ptz.point(false);
              }
              show(!more);
            }}
          >
            <SlidersHorizontal />
          </button>
        </div>
      )}
      {more && (
        <div className={"move-panel" + (cam.presetOnly ? " only" : "")}>
          {!cam.presetOnly && (
            <>
              <label>
                Speed · {Math.round(ptz.speed * 100)}%
                <input
                  type="range"
                  min={10}
                  max={75}
                  step={5}
                  value={Math.round(ptz.speed * 100)}
                  onChange={(e) => ptz.setSpeed(Number(e.target.value) / 100)}
                />
              </label>
              <div className="row">
                <button
                  className={
                    "joystick" + (ptz.dir === "stick" ? " active" : "")
                  }
                  title="Drag to move"
                  onPointerDown={(e) => {
                    if (e.button !== 0) return;
                    e.currentTarget.setPointerCapture(e.pointerId);
                    ptz.joystick(e);
                  }}
                  onPointerMove={ptz.joystick}
                  {...release}
                >
                  <Move />
                </button>
                {cap?.relative && allowAim && (
                  <button
                    title="Move towards a point"
                    className={ptz.aim ? "active" : ""}
                    onClick={() => ptz.point(!ptz.aim)}
                  >
                    <LocateFixed />
                  </button>
                )}
                {cap?.home && (
                  <button
                    title="Move home"
                    aria-disabled={!!ptz.dir}
                    onClick={() => ptz.start("home", { action: "home" })}
                  >
                    <Home />
                  </button>
                )}
              </div>
              {ptz.aim && (
                <small>
                  Tap a point to move towards it. Aim is approximate.
                </small>
              )}
            </>
          )}
          {state?.presets.length ? (
            <div className="row">
              <select
                aria-label="Named position"
                disabled={!!ptz.dir}
                value={state.presets.some((p) => p.id === preset) ? preset : ""}
                onChange={(e) => {
                  report(undefined);
                  choose(e.target.value);
                }}
              >
                <option value="">Presets</option>
                {state.presets.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
              <button
                title="Go to position"
                disabled={
                  !state.presets.some((p) => p.id === preset) || !cap?.absolute
                }
                aria-disabled={!!ptz.dir || !preset}
                onClick={() => {
                  // Keep focus until the move ends. Blurring the tile sends Stop.
                  if (!ptz.dir && preset)
                    ptz.start("preset", { action: "preset", preset });
                }}
              >
                Go
              </button>
            </div>
          ) : (
            cam.presetOnly && state && <small>No available positions</small>
          )}
          {!ptz.dir && !ptz.error && check?.id === preset && (
            <small role="status">{results[check.state]}</small>
          )}
          {admin && !ptz.dir && !cam.presetOnly && state && (
            <PresetEditor
              key={preset}
              cam={cam}
              state={state}
              selected={preset}
              saved={(data) => {
                report(undefined);
                set({ ...data, feedback: data.feedback || state.feedback });
                choose(data.selected);
                fail(false);
              }}
            />
          )}
          {state?.feedback && (
            <small>
              Pan {state.feedback[0].toFixed(2)} · Tilt{" "}
              {state.feedback[1].toFixed(2)}
            </small>
          )}
          {failed && <small>Positions unavailable</small>}
          {!!ptz.dir && (
            <button className="stop" title="Stop movement" onClick={ptz.stop}>
              <Square />
              Stop
            </button>
          )}
          {admin && !ptz.dir && (
            <button
              className="stop"
              title="Stop and take control"
              onClick={ptz.override}
            >
              <Square />
              Override
            </button>
          )}
        </div>
      )}
    </>
  );
}
export function CheckPresets({
  cam,
  menu = false,
}: {
  cam: Cam;
  menu?: boolean;
}) {
  const [status, tell] = useState<"idle" | "checking" | "failed" | "checked">(
    "idle",
  );
  const check = async () => {
    if (status === "checking") return;
    tell("checking");
    try {
      await api("positions/" + cam.id, { action: "check" });
      tell("checked");
    } catch {
      tell("failed");
    }
  };
  return (
    <>
      <small role={status === "failed" ? "alert" : "status"}>
        {status === "failed"
          ? "Could not verify position feedback and absolute movement. Check the camera connection and refresh its capabilities in Cameras."
          : status === "checked"
            ? "Position verified. Updating controls…"
            : "Check whether this camera can report and recall a position. The camera stays still."}
      </small>
      <button
        type="button"
        className={menu ? undefined : "save-position"}
        role={menu ? "menuitem" : undefined}
        disabled={status === "checking"}
        onClick={check}
      >
        <LocateFixed size={15} />
        <span>
          {status === "checking" ? "Checking…" : "Check preset support"}
        </span>
      </button>
    </>
  );
}

function PresetEditor({
  cam,
  state,
  selected,
  saved,
}: {
  cam: Cam;
  state: State;
  selected: string;
  saved: (data: State & { selected: string }) => void;
}) {
  const { ask } = useNav();
  const [mode, edit] = useState<"" | "save" | "rename">("");
  const [removing, wait] = useState(false);
  const [error, warn] = useState("");
  async function remove() {
    if (
      !current ||
      removing ||
      !(await ask(
        "Delete “" + current.name + "”?",
        "This removes the preset from KamiruCho. Viewers will lose access to this position. The camera will stay where it is.",
        "Delete preset",
      ))
    )
      return;
    wait(true);
    warn("");
    try {
      saved(
        await api("positions/" + cam.id, {
          action: "remove",
          id: current.id,
          confirm: true,
        }),
      );
    } catch (e) {
      warn((e as Error).message);
    } finally {
      wait(false);
    }
  }
  const current = state.presets.find((p) => p.id === selected);
  const supported = cam.capabilities?.absolute && cam.capabilities?.feedback;
  if (mode)
    return (
      <PresetForm
        cam={cam}
        mode={mode}
        selected={selected}
        initialName={mode === "save" ? "" : current?.name}
        cancel={() => edit("")}
        saved={(data) => {
          saved(data);
          edit("");
        }}
      />
    );
  return (
    <>
      {supported ? (
        <button
          className="save-position"
          disabled={removing || state.presets.length >= 128}
          onClick={() => {
            edit("save");
          }}
        >
          <BookmarkPlus size={15} /> Save current position
        </button>
      ) : (
        <CheckPresets cam={cam} />
      )}
      {current && (
        <div className="row edit-position">
          <button
            disabled={removing}
            onClick={() => {
              edit("rename");
            }}
          >
            <Pencil size={13} />
            Rename
          </button>
          <button disabled={removing} onClick={remove}>
            <Trash2 size={13} />
            Delete
          </button>
        </div>
      )}
      {error && <small role="alert">{error}</small>}
    </>
  );
}

export function PresetForm({
  mode,
  cam,
  initialName = "",
  selected = "",
  cancel,
  saved,
  disabled = false,
}: {
  mode: "save" | "rename";
  cam: Cam;
  initialName?: string;
  selected?: string;
  cancel: () => void;
  saved: (data: State & { selected: string }) => void;
  disabled?: boolean;
}) {
  const [name, change] = useState(initialName);
  const [busy, wait] = useState(false);
  const [error, warn] = useState("");
  async function apply(e: React.FormEvent) {
    e.preventDefault();
    if (busy || disabled) return;
    wait(true);
    warn("");
    try {
      const result = await api("positions/" + cam.id, {
        action: mode,
        name: name.trim(),
        id: mode === "save" ? undefined : selected,
      });
      saved(result);
    } catch (e) {
      warn((e as Error).message);
    } finally {
      wait(false);
    }
  }
  return (
    <form className="preset-form" onSubmit={apply}>
      <label>
        Preset name
        <input
          autoFocus
          readOnly={busy}
          maxLength={48}
          type="text"
          required
          value={name}
          onChange={(e) => {
            change(e.target.value);
            warn("");
          }}
        />
      </label>
      {mode === "save" && (
        <small>
          KamiruCho saves the camera’s direction. Digital zoom is excluded.
        </small>
      )}
      {error && <small role="alert">{error}</small>}
      <div className="row">
        <button
          className="primary"
          type="submit"
          disabled={busy || disabled || !name.trim()}
        >
          {busy ? "Working…" : "Save"}
        </button>
        <button type="button" disabled={busy} onClick={cancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}

export function GroupMoves({
  cams,
  close,
}: {
  cams: Cam[];
  close: () => void;
}) {
  const [ids, select] = useState<string[]>([]),
    [busy, wait] = useState(false),
    [error, warn] = useState(""),
    [results, show] = useState<Record<string, string>>({});
  const eligible = cams.filter((c) => c.ptz && !c.presetOnly);
  const selected = eligible.filter((c) => ids.includes(c.id));
  const current = useRef<string[]>([]);
  useEffect(() => {
    function stop() {
      if (current.current.length)
        api("control", { action: "stop", ids: current.current }).catch(
          () => {},
        );
      current.current = [];
    }
    window.addEventListener("pagehide", stop);
    window.addEventListener("blur", stop);
    document.addEventListener("visibilitychange", stop);
    return () => {
      stop();
      window.removeEventListener("pagehide", stop);
      window.removeEventListener("blur", stop);
      document.removeEventListener("visibilitychange", stop);
    };
  }, []);
  async function send(op: Operation) {
    wait(true);
    show({});
    warn("");
    current.current = selected.map((c) => c.id);
    try {
      show(await api("control", { ids: current.current, ...op }));
      if (op.action !== "stop")
        await new Promise((resolve) => setTimeout(resolve, 700));
    } catch {
      warn("Command unconfirmed. Check each camera.");
    } finally {
      current.current = [];
      wait(false);
    }
  }
  const off = busy || !selected.length;
  return (
    <div className="shade">
      <section
        role="dialog"
        aria-label="Group movement"
        className="card group-moves"
      >
        <div className="spread">
          <h2>Group movement</h2>
          <button title="Close" onClick={close}>
            <X />
          </button>
        </div>
        <p>
          Select up to 12 cameras. Each arrow sends one short step. Check the
          live images to confirm the movement.
        </p>
        {eligible.map((c) => (
          <label key={c.id} className="device">
            <input
              type="checkbox"
              disabled={busy || (!ids.includes(c.id) && ids.length >= 12)}
              checked={ids.includes(c.id)}
              onChange={(e) => {
                select(
                  e.target.checked
                    ? [...ids, c.id]
                    : ids.filter((id) => id !== c.id),
                );
                show({});
              }}
            />
            <KamiruIcon />
            {c.name}
            <b>
              {results[c.id] || (!c.capabilities?.relative ? "No step" : "")}
            </b>
          </label>
        ))}
        <div className="device-actions">
          {arrows.map(([d, x, y, Icon]) => (
            <button
              key={d}
              disabled={off}
              title={"Step " + d}
              onClick={() =>
                send({ action: "step", x: x * 0.025, y: y * 0.025 })
              }
            >
              <Icon />
            </button>
          ))}
          <button disabled={off} onClick={() => send({ action: "stop" })}>
            <Square />
            Stop
          </button>
        </div>
        {error && <p role="alert">{error}</p>}
      </section>
    </div>
  );
}
