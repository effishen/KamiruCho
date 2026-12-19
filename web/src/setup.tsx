import { KamiruIcon } from "./brand";
import { useNav } from "./navigation";
import { useState } from "react";
import { CameraSettings } from "./preferences";
import { CameraWifi } from "./wifi";
import type { Orientation } from "./orientation";
import {
  ArrowRight,
  ChevronLeft,
  Plus,
  Radar,
  Cable,
  RefreshCw,
  Trash2,
  X,
} from "lucide-react";
import { api, Tile, type Cam } from "./live";

type Address = { ip: string; port: number };

function Search({ choose }: { choose: (address: Address) => void }) {
  const [busy, wait] = useState(false),
    [note, message] = useState(""),
    [found, show] = useState<Address[]>([]),
    [targets, type] = useState("");
  async function search(multicast: boolean) {
    const list = targets.trim().split(/[\s,]+/);
    if (!multicast && (!targets.trim() || list.length > 8)) {
      message("Enter between one and eight private IPv4 addresses.");
      return;
    }
    if (
      multicast &&
      !confirm(
        "Send one ONVIF discovery request to the local network? Other devices can see the request. No account details are sent.",
      )
    )
      return;
    wait(true);
    message("");
    show([]);
    try {
      const result = await api(
        "discover",
        multicast ? { multicast } : { targets: list },
      );
      show(result);
      message(
        result.length
          ? "Select an address. Check the device before entering credentials."
          : multicast
            ? "No local replies. If the camera is on another network, try Check addresses or enter its address below."
            : "No discovery replies. Try the camera’s address and ONVIF port directly below.",
      );
    } catch {
      message("Discovery failed. Check the addresses and network interface.");
    } finally {
      wait(false);
    }
  }
  return (
    <details className="finder">
      <summary>Discover cameras</summary>
      <p>
        Discover locally sends a multicast request on this network. If your
        camera is on a different Wi-Fi network, use Check addresses with up to
        eight private IPv4 addresses separated by spaces or commas.
      </p>
      <label>
        Addresses to check
        <input
          autoComplete="off"
          maxLength={144}
          value={targets}
          onChange={(e) => type(e.target.value)}
        />
      </label>
      <div className="device-actions">
        <button
          disabled={busy || !targets.trim()}
          onClick={() => search(false)}
        >
          Check addresses
        </button>
        <button disabled={busy} onClick={() => search(true)}>
          <Radar /> Discover locally
        </button>
      </div>
      <p role="status">{busy ? "Waiting for camera replies…" : note}</p>
      <div className="device-actions">
        {found.map((v) => (
          <button key={v.ip + ":" + v.port} onClick={() => choose(v)}>
            {v.ip}:{v.port}
          </button>
        ))}
      </div>
    </details>
  );
}

function OrientationEditor({
  orientation,
  busy,
  save,
}: {
  orientation: Orientation;
  busy: boolean;
  save: (value: Orientation) => void;
}) {
  const [value, choose] = useState(orientation);
  return (
    <div className="orientation">
      <label htmlFor="camera-orientation">Orientation</label>
      <select
        id="camera-orientation"
        value={value}
        disabled={busy}
        onChange={(e) => choose(e.target.value as Orientation)}
      >
        <option value="normal">Normal</option>
        <option value="rotate180">Rotate 180° · ceiling mount</option>
        <option value="mirror">Mirror left and right</option>
        <option value="vertical">Flip top and bottom</option>
      </select>
      <small>
        Applies to all KamiruCho viewers, snapshots, analysis and new
        recordings. Existing clips and camera settings stay unchanged.
      </small>
      {value !== orientation && (
        <>
          <small>
            Recording on this camera starts a new clip and may have a short gap.
            Visual rules for this camera will pause. Check their zones before
            enabling them again.
          </small>
          <button
            className="primary"
            disabled={busy}
            onClick={() => save(value)}
          >
            Apply orientation
          </button>
        </>
      )}
    </div>
  );
}
function Capabilities({ cam }: { cam: Cam }) {
  const c = cam.capabilities;
  if (!c?.streamDiscovery)
    return <p>Refresh to check profiles and motion controls.</p>;
  return (
    <div className="capabilities">
      <b>{cam.model}</b>
      <p>{cam.firmware}</p>
      {cam.profiles.map((item, i) => (
        <small key={i}>
          {i ? "Low" : "Main"} · {item}
        </small>
      ))}
      <p>
        {[
          c.continuous && "Continuous pan and tilt",
          c.relative && "Relative moves",
          c.absolute && "Absolute moves",
          c.feedback && "Position feedback",
          c.home && "Home",
          c.presets > 0 &&
            c.presets + (c.presets === 1 ? " local preset" : " local presets"),
        ]
          .filter(Boolean)
          .join(" · ") || "No supported pan or tilt controls"}
      </p>
      <small>
        Clock offset at last check ·{" "}
        {c.clockDelta == null ? "Unavailable" : c.clockDelta + " s"}
      </small>
    </div>
  );
}

type ConnectionReport = {
  status: "ready" | "partial" | "identity" | "account" | "offline";
  feedback?: boolean;
  clockDelta?: number | null;
  firmwareChanged?: boolean;
  sources?: {
    profile: number;
    codec: number;
    fresh: boolean;
    audio: boolean;
  }[];
};
const connectionLabel = {
  ready: "Camera identity verified. All video streams are advancing.",
  partial: "Camera identity verified. Check the streams below.",
  account:
    "The camera rejected its local account. Check the saved credentials.",
  identity:
    "A different device answered. Check the camera address before reconnecting.",
  offline: "Could not reach the camera. Check its power and local network.",
};
function LocalConnection({ cam, disabled }: { cam: Cam; disabled: boolean }) {
  const [report, show] = useState<ConnectionReport>(),
    [busy, wait] = useState(false),
    [error, warn] = useState("");
  async function check() {
    wait(true);
    show(undefined);
    warn("");
    try {
      show(await api("device/" + cam.id + "/local", {}));
    } catch {
      warn(
        "Could not finish the check. Verify the camera connection and try again.",
      );
    } finally {
      wait(false);
    }
  }
  return (
    <div className="local-check">
      <button type="button" disabled={busy || disabled} onClick={check}>
        <Cable />
        Check local connection
      </button>
      <div role="status" aria-live="polite">
        {busy && <small>Checking the camera and sampling its streams…</small>}
        {error && <p>{error}</p>}
        {report && (
          <>
            <p>
              <strong>{connectionLabel[report.status]}</strong>
            </p>
            {report.sources?.map((s) => (
              <div key={s.profile} className="local-profile">
                <b>{s.profile === 1 ? "Main" : "Low"}</b>
                <span>
                  {s.fresh
                    ? (s.codec === 265 ? "H.265" : "H.264") + " video"
                    : "No fresh video"}{" "}
                  · {s.audio ? "Audio detected" : "No audio detected"}
                </span>
              </div>
            ))}
            {report.sources && (
              <p>
                Clock offset ·{" "}
                {report.clockDelta == null
                  ? "Unavailable"
                  : report.clockDelta + " s"}
                {cam.capabilities?.feedback && (
                  <>
                    <br />
                    Position feedback ·{" "}
                    {report.feedback ? "Received" : "Unavailable"}
                  </>
                )}
              </p>
            )}
            {report.firmwareChanged && (
              <p>
                The camera reports different firmware. Use Refresh capabilities
                to update the saved device information.
              </p>
            )}
            {report.clockDelta != null && Math.abs(report.clockDelta) > 5 && (
              <p>
                Check the camera’s time source. Its clock differs from the
                server by more than five seconds.
              </p>
            )}
            <small>
              This test uses the local network. Check your router to confirm
              internet restrictions.
            </small>
          </>
        )}
      </div>
    </div>
  );
}

export function Setup({
  close,
  saved,
  removed,
  cams,
  initial,
  manage,
  drivers,
}: {
  drivers?: () => void;
  close: () => void;
  saved: (c: Cam) => void;
  removed: (c: Cam) => void;
  cams: Cam[];
  manage: boolean;
  initial?: Cam;
}) {
  const [revision, bump] = useState(0);
  const changed = () => bump((v) => v + 1);
  const [preview, setPreview] = useState<Cam>(),
    [ready, setReady] = useState(false),
    [error, setError] = useState(""),
    [busy, setBusy] = useState(false);
  const [pane, go] = useState<"list" | "edit" | "connect">(
      initial ? "edit" : manage ? "list" : "connect",
    ),
    [edit, setEdit] = useState<Cam | undefined>(initial),
    [name, rename] = useState(initial?.name || ""),
    [address, setAddress] = useState<Address>(),
    [tip, notify] = useState("");
  function reset() {
    setPreview(undefined);
    setError("");
    setReady(false);
    notify("");
  }
  function change(c?: Cam) {
    reset();
    setAddress(undefined);
    setEdit(c);
    rename(c?.name || "");
    go(c ? "edit" : "connect");
  }
  const { ask } = useNav();
  async function operate(action: string, orientation?: Orientation) {
    if (!edit) return;
    if (
      action === "remove" &&
      !(await ask(
        "Remove “" + edit.name + "”?",
        "Disconnect the camera and remove its login, live access and assignments. KamiruCho will remember its name, orientation, local presets and saved device settings. Existing recordings and retention settings remain.",
        "Remove camera",
      ))
    )
      return;
    setBusy(true);
    reset();
    try {
      const c = await api("device/" + edit.id, {
        action,
        name: action === "rename" ? name : undefined,
        confirm: action === "remove",
        orientation,
        expected: orientation ? edit.orientation : undefined,
      });
      if (action === "remove") removed(edit);
      else {
        saved(c);
        setEdit(c);
        rename(c.name);
        notify(
          action === "orientation"
            ? "Orientation saved"
            : action === "rename"
              ? "Name saved"
              : "Capabilities refreshed",
        );
      }
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  function reconnect() {
    reset();
    setAddress(undefined);
    go("connect");
  }
  const title =
    pane === "list"
      ? "Kamirus"
      : pane === "edit"
        ? "Manage Kamiru"
        : edit
          ? "Update Kamiru"
          : "Add Kamiru";
  return (
    <div className="settings-pane">
      <section className="card setup" aria-label={title}>
        <div className="spread">
          {pane !== "list" && manage && (
            <button
              disabled={busy}
              title="Back"
              onClick={() => {
                reset();
                go(pane === "connect" && edit ? "edit" : "list");
              }}
            >
              <ChevronLeft />
            </button>
          )}
          <h2>
            {pane !== "list" && <KamiruIcon />} {title}
          </h2>
          <button title="Close" disabled={busy} onClick={close}>
            <X />
          </button>
        </div>
        {pane === "list" ? (
          <>
            {cams.map((c) => (
              <div key={c.id} className="device">
                <KamiruIcon />
                <div>
                  <b>{c.name}</b>
                  <p>
                    {c.model} · {c.firmware}
                  </p>
                  <small>{c.profiles.join(" / ")}</small>
                </div>
                <button onClick={() => change(c)}>Edit</button>
              </div>
            ))}
            <button className="primary" onClick={() => change()}>
              <Plus />
              Add Kamiru
            </button>
          </>
        ) : pane === "edit" && edit ? (
          <>
            <Capabilities cam={edit} />
            <LocalConnection
              key={edit.id + edit.firmware}
              cam={edit}
              disabled={busy}
            />
            <CameraWifi
              key={JSON.stringify([
                edit.id,
                edit.name,
                edit.firmware,
                revision,
              ])}
              cam={edit}
              disabled={busy}
              reconnect={reconnect}
            />
            <div className="settings-origin">
              <h3>Stored in KamiruCho</h3>
              <p>
                Name, orientation, PTZ presets, schedules and retention are
                stored here. Your local camera login is encrypted and removed
                when you disconnect the camera.
              </p>
            </div>
            <OrientationEditor
              key={edit.id + edit.orientation}
              orientation={edit.orientation || "normal"}
              busy={busy}
              save={(o) => operate("orientation", o)}
            />
            <label>
              Name
              <input
                maxLength={60}
                value={name}
                onChange={(e) => {
                  rename(e.target.value);
                  notify("");
                }}
              />
            </label>
            <div className="device-actions">
              <button
                disabled={busy || !name.trim() || name.trim() === edit.name}
                onClick={() => operate("rename")}
              >
                Save name
              </button>
              <button disabled={busy} onClick={() => operate("refresh")}>
                <RefreshCw />
                Refresh capabilities
              </button>
              <button disabled={busy} onClick={reconnect}>
                Change address or credentials
              </button>
            </div>
            <p role="status">{busy ? "Checking camera…" : tip}</p>
            <p>
              New stream profiles or credentials can briefly interrupt live view
              and recording for this camera.
            </p>
            <CameraSettings
              key={edit.id}
              camera={edit}
              revision={revision}
              changed={changed}
              drivers={drivers}
            />
            <button
              disabled={busy}
              className="danger"
              onClick={() => operate("remove")}
            >
              <Trash2 />
              Remove camera
            </button>
          </>
        ) : (
          <>
            <p>
              {edit
                ? "Test the same camera with its new address or account."
                : "Connect using the local ONVIF camera account."}
            </p>
            <Search
              choose={(v) => {
                reset();
                setAddress(v);
              }}
            />
            <form
              autoComplete="off"
              onChange={reset}
              onSubmit={async (e) => {
                e.preventDefault();
                const fields = Object.fromEntries(
                  new FormData(e.currentTarget),
                );
                setBusy(true);
                setError("");
                try {
                  const c = await api("cameras", {
                    ...fields,
                    port: Number(fields.port),
                    save: !!preview,
                    expected: edit?.id,
                  });
                  if (preview) {
                    saved(c);
                    close();
                  } else setPreview(c);
                } catch (e) {
                  setError((e as Error).message);
                  setPreview(undefined);
                  setReady(false);
                } finally {
                  setBusy(false);
                }
              }}
            >
              <fieldset disabled={busy} className="fields">
                <label className="wide">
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
                  <input
                    key={address?.ip}
                    name="ip"
                    inputMode="decimal"
                    defaultValue={address?.ip}
                    required
                  />
                </label>
                <label>
                  ONVIF port
                  <input
                    key={address?.port}
                    name="port"
                    type="number"
                    min="1"
                    max="65535"
                    defaultValue={address?.port || 2020}
                    required
                  />
                </label>
                <label>
                  Camera username
                  <input name="user" autoComplete="off" required />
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
              </fieldset>
              {preview && (
                <>
                  <div className="preview">
                    <Tile cam={preview} preview onReady={setReady} />
                  </div>
                  <Capabilities cam={preview} />
                  {preview.recognized && (
                    <p className="notice">
                      Recognized {preview.name}. Saving keeps its name, presets
                      and orientation. KamiruCho checks saved device settings
                      and restores differences where it has verified access.
                      Previously enabled tracking can move the camera. If you
                      removed the camera, check driver access and recording
                      assignments after saving.
                    </p>
                  )}
                </>
              )}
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
          </>
        )}
        {error && <p role="alert">{error}</p>}
      </section>
    </div>
  );
}
