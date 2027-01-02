import { KamiruIcon } from "./brand";
import { InfoTip, useNav } from "./navigation";
import {
  useState,
  useRef,
  useCallback,
  useEffect,
  useLayoutEffect,
  useId,
} from "react";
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
  ListOrdered,
  Save,
  SlidersHorizontal,
  Move,
  X,
} from "lucide-react";
import { api, type Cam } from "./live";

type Operation = { action: string; x?: number; y?: number; preset?: string };
export type Position = { id: string; name: string };
export const presetManagerLabel = "Save/Manage Presets";
type OpenPresets = (trigger: HTMLButtonElement, selected: string) => void;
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
  if (res[id] === "Preset limits changed")
    throw new Error(
      "Movement limits changed. Refresh capabilities in Manage camera, then save the angle again.",
    );
  if (res[id] === "Preset limits unavailable")
    throw new Error(
      "Could not verify the camera’s movement limits. Check the connection and try again.",
    );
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
  openPresets,
}: {
  cam: Cam;
  admin?: boolean;
  ptz: ReturnType<typeof usePTZ>;
  allowAim: boolean;
  initial?: string;
  openPresets: OpenPresets;
}) {
  const [more, show] = useState(!!cam.presetOnly || initial !== undefined),
    [state, set] = useState<State>(),
    [failed, fail] = useState(false),
    [preset, choose] = useState(initial || "");
  const target = useRef("");
  const reads = useRef(0);
  const panel = useRef<HTMLDivElement>(null);
  const [updated, markUpdated] = useState(false);
  const [check, report] = useState<{
    id: string;
    state: keyof typeof results;
  }>();
  const cap = cam.capabilities;
  // In a small grid tile, keep the selected preset's next action visible
  // after the head stops. Leave focus on the control the user chose.
  useLayoutEffect(() => {
    if (!more || ptz.dir || !preset) return;
    panel.current
      ?.querySelector(updated ? ".preset-saved" : ".overwrite-position")
      ?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [more, preset, ptz.dir, updated, check, state]);
  useEffect(() => {
    if (!more || ptz.dir) {
      markUpdated(false);
      target.current = ptz.dir === "preset" && !cam.presetOnly ? preset : "";
      report(undefined);
      return;
    }
    const compare = ptz.error ? "" : target.current;
    const ticket = ++reads.current;
    const timer = window.setTimeout(
      () => {
        api(
          "positions/" +
            cam.id +
            (compare ? "?compare=" + encodeURIComponent(compare) : ""),
        )
          .then((s) => {
            if (ticket === reads.current) {
              target.current = "";
              report(
                s.comparison ? { id: compare, state: s.comparison } : undefined,
              );
              set(s);
              fail(false);
            }
          })
          .catch(() => {
            if (ticket === reads.current) {
              target.current = "";
              report(undefined);
              fail(true);
            }
          });
      },
      compare ? 350 : 0,
    );
    return () => {
      reads.current++;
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
                if (!preset) show(false);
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
        <div
          ref={panel}
          className={"move-panel" + (cam.presetOnly ? " only" : "")}
        >
          {!cam.presetOnly && (
            <>
              <div className="motion-tools">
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
                  markUpdated(false);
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
          {admin && !ptz.dir && !cam.presetOnly && (
            <PresetEditor
              key={preset}
              cam={cam}
              state={state ?? { presets: [] }}
              openPresets={openPresets}
              selected={preset}
              updated={updated}
              saved={(data, { action }) => {
                reads.current++;
                markUpdated(action === "overwrite");
                report(undefined);
                set({ ...data, feedback: data.feedback || state?.feedback });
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

type Change =
  | { action: "save"; name: string }
  | { action: "rename"; id: string; previous: string; name: string }
  | {
      action: "reorder";
      id: string;
      name: string;
      order: string[];
      index: number;
    }
  | { action: "overwrite" | "remove"; target: Position };
type PresetSaved = (data: State & { selected: string }, edit: Change) => void;

// All preset editors use the same confirmation and submit the
// entry the administrator reviewed. Never retry a failed save as a replace.
export function usePresetEdits(
  cam: Cam,
  enabled: boolean,
  saved: PresetSaved,
  canCapture = true,
) {
  const { ask } = useNav();
  const [busy, wait] = useState(false);
  const [error, warn] = useState("");
  const generation = useRef(0);
  const picture = useRef(0);
  useLayoutEffect(
    () => () => {
      generation.current++;
    },
    [cam.id, enabled],
  );
  // A lost picture invalidates a pending angle confirmation. Local list
  // operations and acknowledged writes still need to report their result.
  useLayoutEffect(() => {
    picture.current++;
  }, [canCapture]);
  async function apply(edit: Change) {
    if (
      !enabled ||
      busy ||
      (!canCapture && (edit.action === "overwrite" || edit.action === "save"))
    )
      return false;
    const ticket = generation.current;
    warn("");
    let body;
    if ("target" in edit) {
      const { id, name } = edit.target;
      const overwrite = edit.action === "overwrite";
      const preview = picture.current;
      const accepted = overwrite
        ? await ask(
            "Overwrite “" + name + "”?",
            "Save the current direction of " +
              cam.name +
              " in KamiruCho. The camera stays still and digital zoom is excluded. If the direction changes, viewers and apps limited to this preset will need permission again.",
            "Overwrite preset",
          )
        : await ask(
            "Delete “" + name + "”?",
            "Remove this preset for " +
              cam.name +
              " from KamiruCho. Viewers and apps will lose access to this position. The camera stays still and your recordings are kept.",
            "Delete preset",
          );
      if (!accepted || ticket !== generation.current) return false;
      if (overwrite && preview !== picture.current) {
        warn("The live view changed. Check the picture before overwriting.");
        return false;
      }
      body = {
        action: edit.action,
        id,
        name,
        confirm: true,
      };
    } else body = edit;
    wait(true);
    try {
      const result = await api("positions/" + cam.id, body);
      if (ticket !== generation.current) return false;
      saved(result, edit);
      return true;
    } catch (e) {
      if (ticket === generation.current) warn((e as Error).message);
      return false;
    } finally {
      wait(false);
    }
  }
  return { apply, busy, error, clear: () => warn("") };
}

function PresetEditor({
  cam,
  state,
  selected,
  updated,
  saved,
  openPresets,
}: {
  cam: Cam;
  state: State;
  selected: string;
  updated: boolean;
  saved: PresetSaved;
  openPresets: OpenPresets;
}) {
  const [renaming, edit] = useState(false);
  const actions = usePresetEdits(cam, true, (result, change) => {
    edit(false);
    saved(result, change);
  });
  const current = state.presets.find((p) => p.id === selected);
  const supported = cam.capabilities?.absolute && cam.capabilities?.feedback;
  if (renaming && current)
    return (
      <PresetForm
        actions={actions}
        positions={state.presets}
        rename={current}
        cancel={() => {
          actions.clear();
          edit(false);
        }}
      />
    );
  return (
    <>
      {!supported && <CheckPresets cam={cam} />}
      <div className="preset-shortcuts">
        {supported && current && (
          <button
            className="save-position overwrite-position"
            title={"Save the current direction over “" + current.name + "”"}
            disabled={actions.busy}
            onClick={() =>
              void actions.apply({ action: "overwrite", target: current })
            }
          >
            <Save size={15} /> {actions.busy ? "Working…" : "Overwrite preset"}
          </button>
        )}
        <button
          className={
            "save-position" + (current && supported ? " manage-position" : "")
          }
          disabled={actions.busy}
          aria-haspopup="dialog"
          onClick={(event) => openPresets(event.currentTarget, selected)}
        >
          <ListOrdered size={15} /> {presetManagerLabel}
        </button>
      </div>
      {updated && current && supported && !actions.error && !actions.busy && (
        <small role="status" className="preset-saved">
          Updated “{current.name}” in KamiruCho.
        </small>
      )}
      {current && (
        <div className="row edit-position">
          <button
            disabled={actions.busy}
            onClick={() => {
              actions.clear();
              edit(true);
            }}
          >
            <Pencil size={13} />
            Rename
          </button>
          <button
            disabled={actions.busy}
            onClick={() =>
              void actions.apply({ action: "remove", target: current })
            }
          >
            <Trash2 size={13} />
            Delete
          </button>
        </div>
      )}
      {actions.error && <PresetError message={actions.error} />}
    </>
  );
}

function PresetError({ message }: { message: string }) {
  const error = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    error.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [message]);
  return (
    <small ref={error} role="alert">
      {message}
    </small>
  );
}

export function PresetForm({
  actions,
  positions,
  rename,
  cancel,
  disabled = false,
}: {
  actions: ReturnType<typeof usePresetEdits>;
  positions: Position[];
  rename?: Position;
  cancel: () => void;
  disabled?: boolean;
}) {
  const inputId = useId();
  const [name, change] = useState(rename?.name ?? "");
  const clean = name.trim();
  const match =
    !rename &&
    positions.find((p) => p.name.toLowerCase() === clean.toLowerCase());
  const duplicate =
    rename &&
    positions.some(
      (p) => p.id !== rename.id && p.name.toLowerCase() === clean.toLowerCase(),
    );
  const { busy, error } = actions;
  async function apply(e: React.FormEvent) {
    e.preventDefault();
    if (busy || disabled || !clean || duplicate) return;
    await actions.apply(
      rename
        ? {
            action: "rename",
            id: rename.id,
            previous: rename.name,
            name: clean,
          }
        : match
          ? { action: "overwrite", target: match }
          : { action: "save", name: clean },
    );
  }
  return (
    <form className="preset-form" onSubmit={apply}>
      <div data-help-group="above">
        <div className="preset-name">
          <label htmlFor={inputId}>Preset name</label>
          {!rename && (
            <InfoTip label="saving a preset">
              You can use the same name on different cameras. KamiruCho asks before replacing a preset on this camera. Presets save the camera angle. They exclude digital zoom.
            </InfoTip>
          )}
        </div>
        <input
          id={inputId}
          autoFocus
          readOnly={busy}
          maxLength={48}
          type="text"
          required
          value={name}
          onChange={(e) => {
            change(e.target.value);
            actions.clear();
          }}
        />
      </div>
      {match && !error && (
        <small>
          “{match.name}” already exists on this camera. Overwrite its direction or enter a new name.
        </small>
      )}
      {duplicate && (
        <small role="alert">
          That name is already in use on this camera. Choose another name.
        </small>
      )}
      {error && <PresetError message={error} />}
      <div className="row">
        <button
          className="primary"
          type="submit"
          disabled={busy || disabled || !clean || duplicate}
        >
          {busy ? "Working…" : match ? "Overwrite" : "Save"}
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
