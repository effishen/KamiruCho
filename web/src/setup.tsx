import { KamiruIcon } from "./brand";
import { useNav } from "./navigation";
import { useEffect, useRef, useState } from "react";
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
type Result = Address & {
  info: {
    name?: string;
    hardware?: string;
    manufacturer?: string;
    model?: string;
    firmware?: string;
    direct: boolean;
    discovery: boolean;
    locations: string[];
    types: string[];
    profiles: string[];
  };
};
type SearchReport = {
  devices: Result[];
  alreadyAdded: boolean;
  missing: string[];
  subnets: string[] | null;
  conflicts: { ip: string; reported: string }[];
  restricted: string[];
  interface: string | null;
  sent: number;
  failed: number;
};

function isPrivate(ip: string) {
  const parts = ip.split(".");
  if (
    parts.length !== 4 ||
    parts.some((v) => !/^(0|[1-9]\d{0,2})$/.test(v) || Number(v) > 255)
  )
    return false;
  const [a, b] = parts.map(Number);
  return (
    a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168)
  );
}

function subnetRange(input: string) {
  const m = /^([\d.]+)\/(2[4-9]|30)$/.exec(input.trim());
  if (!m || !isPrivate(m[1])) return;
  const group = m[1].slice(0, m[1].lastIndexOf(".") + 1);
  const base = Number(m[1].slice(group.length));
  const size = 2 ** (32 - Number(m[2]));
  if (base % size) return;
  return {
    from: group + (base + 1),
    to: group + (base + size - 2),
    count: size - 2,
  };
}

function CameraResult({
  device,
  choose,
  disabled,
}: {
  device: Result;
  disabled: boolean;
  choose: (address: Address) => void;
}) {
  const { ip, port, info: d } = device;
  const model = [d.manufacturer, d.model].filter(Boolean).join(" ");
  const title = d.name || model || d.hardware || "ONVIF device";
  const items = [
    ["Model", model],
    ["Hardware", d.hardware],
    ["Firmware", d.firmware],
    ["Location", d.locations.join(" · ")],
    [
      "Device type",
      d.types
        .map((t) => (t === "video_encoder" ? "Video encoder" : t))
        .join(" · "),
    ],
    ["Profiles", d.profiles.join(" · ")],
  ].filter(([, v]) => v && v !== title);
  return (
    <li className="camera-match">
      <div className="camera-heading">
        <KamiruIcon />
        <div>
          <bdi>{title}</bdi>
          <code>
            {ip}:{port}
          </code>
        </div>
        <button
          type="button"
          disabled={disabled}
          aria-label={"Use address " + ip + ":" + port}
          onClick={() => choose({ ip, port })}
        >
          Use address <ArrowRight />
        </button>
      </div>
      {items.length > 0 && (
        <dl>
          {items.map(([k, v]) => (
            <div key={k}>
              <dt>{k}</dt>
              <dd>
                <bdi>{v}</bdi>
              </dd>
            </div>
          ))}
        </dl>
      )}
      <small>
        {d.discovery
          ? d.direct
            ? "Discovery reply and device information"
            : "ONVIF discovery reply"
          : "Direct ONVIF reply"}
      </small>
    </li>
  );
}

const scopes = ["Local network", "Other subnet", "Known IPs"] as const;
function Search({
  choose,
  disabled,
  added,
  editing,
}: {
  choose: (address: Address) => void;
  disabled: boolean;
  added: Address[];
  editing?: string;
}) {
  const { ask } = useNav();
  const finder = useRef<HTMLDetailsElement>(null);
  const summary = useRef<HTMLParagraphElement>(null);
  const [mode, setMode] = useState<(typeof scopes)[number]>("Local network"),
    [busy, wait] = useState(false),
    [note, message] = useState(""),
    [report, show] = useState<SearchReport>(),
    [targets, type] = useState(""),
    [subnet, setSubnet] = useState(""),
    [recent, setRecent] = useState<string[]>([]),
    [updating, setUpdating] = useState(false),
    [tapo, setTapo] = useState(true);
  const local = mode === "Local network",
    other = mode === "Other subnet";
  const range = subnetRange(subnet);
  const list = [
    ...new Set(
      targets
        .trim()
        .split(/[\s,]+/)
        .filter(Boolean),
    ),
  ];
  const valid =
    local ||
    (other
      ? !!range
      : list.length > 0 && list.length <= 8 && list.every(isPrivate));
  const clear = () => {
    show(undefined);
    message("");
  };
  // Keep the current search open. A successful save does not need another scan.
  const devices =
    report?.devices.filter(
      (d) => !added.some((a) => a.ip === d.ip && a.port === d.port),
    ) ?? [];
  const hidden =
    report && (report.alreadyAdded || devices.length < report.devices.length);
  const missing =
    report?.missing.filter((ip) => !added.some((a) => a.ip === ip)) ?? [];
  useEffect(() => {
    if (!added.length || !finder.current || !summary.current) return;
    finder.current.open = true;
    summary.current.focus({ preventScroll: true });
    summary.current.scrollIntoView({ block: "start" });
  }, [added]);
  async function search() {
    if (busy || disabled || !valid) return;
    if (
      local &&
      !(await ask(
        "Discover nearby cameras?",
        "Send one ONVIF multicast request on the server’s network. Other devices can see the request. No login details are sent.",
        "Discover locally",
      ))
    )
      return;
    if (
      other &&
      range &&
      !(await ask(
        "Search this private subnet?",
        "Send one ONVIF request to each of " +
          range.count +
          " addresses, from " +
          range.from +
          " to " +
          range.to +
          ". Only search networks you manage. No login details are sent.",
        "Search subnet",
      ))
    )
      return;
    wait(true);
    clear();
    try {
      const scope = local
        ? { multicast: true }
        : other
          ? { subnet: subnet.trim() }
          : { targets: list, checkTapo: tapo };
      const result: SearchReport = await api("discover", {
        ...scope,
        details: true,
        editing,
      });
      show(result);
      if (result.subnets) setRecent(result.subnets);
    } catch (e) {
      message((e as Error).message);
    } finally {
      wait(false);
    }
  }
  async function switchMode(next: typeof mode) {
    if (next === mode) return;
    clear();
    setMode(next);
    if (next !== "Other subnet") return;
    setUpdating(true);
    try {
      setRecent(await api("discover/subnets"));
    } catch {
      setRecent([]);
      message(
        "Could not load recent subnets. You can enter a subnet manually.",
      );
    } finally {
      setUpdating(false);
    }
  }
  async function forget(value: string) {
    if (
      !(await ask(
        "Forget " + value + "?",
        "Remove this subnet from recent searches. Your cameras and recordings will stay in place.",
        "Forget subnet",
      ))
    )
      return;
    setUpdating(true);
    try {
      setRecent(await api("discover/subnets", { remove: value }));
      message("");
      if (subnet.trim() === value) {
        setSubnet("");
        show(undefined);
      }
    } catch {
      message("Could not forget this subnet. Try again.");
    } finally {
      setUpdating(false);
    }
  }
  return (
    <details className="finder camera-finder" ref={finder}>
      <summary>Discover cameras</summary>
      <fieldset disabled={busy || disabled || updating}>
        <div
          className="search-options"
          role="group"
          aria-label="Where to search"
        >
          {scopes.map((s) => (
            <button
              key={s}
              type="button"
              aria-pressed={mode === s}
              onClick={() => switchMode(s)}
            >
              {s}
            </button>
          ))}
        </div>
        {local ? (
          <p>
            Search the server’s network. For a separate IoT network, choose{" "}
            <b>Other subnet</b> or <b>Known IPs</b>.
          </p>
        ) : other ? (
          <>
            {recent.length > 0 && (
              <>
                <p>Recent subnets</p>
                <ul className="recent-subnets" aria-label="Recent subnets">
                  {recent.map((value) => (
                    <li key={value}>
                      <button
                        type="button"
                        aria-label={"Use subnet " + value}
                        aria-pressed={subnet.trim() === value}
                        onClick={() => {
                          if (subnet.trim() !== value) clear();
                          setSubnet(value);
                        }}
                      >
                        {value}
                      </button>
                      <button
                        type="button"
                        title={"Forget subnet " + value}
                        aria-label={"Forget subnet " + value}
                        onClick={() => forget(value)}
                      >
                        <Trash2 />
                      </button>
                    </li>
                  ))}
                </ul>
              </>
            )}
            <label>
              Private subnet
              <input
                autoComplete="off"
                spellCheck={false}
                maxLength={18}
                placeholder="192.168.50.0/24"
                value={subnet}
                onChange={(e) => {
                  clear();
                  setSubnet(e.target.value);
                }}
              />
            </label>
            <p>
              {range
                ? range.from +
                  " – " +
                  range.to +
                  " · " +
                  range.count +
                  " addresses"
                : "Enter a private network address with /24 to /30. For example, 192.168.50.0/24 covers .1 to .254."}
            </p>
          </>
        ) : (
          <>
            <label>
              Camera IP addresses
              <textarea
                autoComplete="off"
                spellCheck={false}
                rows={2}
                maxLength={144}
                value={targets}
                onChange={(e) => {
                  clear();
                  type(e.target.value);
                }}
                placeholder="192.168.50.8, 192.168.50.12"
              />
            </label>
            <p>
              Enter up to eight private IPv4 addresses. Use spaces, commas or
              line breaks.
            </p>
            {targets.trim() && !valid && (
              <p role="alert">Check the address format and count.</p>
            )}
            <label className="tapo-check">
              <input
                type="checkbox"
                checked={tapo}
                onChange={(e) => {
                  clear();
                  setTapo(e.target.checked);
                }}
              />{" "}
              Also ask for Tapo device information on port 2020
            </label>
          </>
        )}
        <div className="search-go">
          <button type="button" disabled={!valid} onClick={search}>
            <Radar />
            {local
              ? "Discover locally"
              : other
                ? "Search subnet"
                : "Check addresses"}
          </button>
          <small>No login details sent</small>
        </div>
      </fieldset>
      <div role="status" aria-live="polite">
        {busy && (
          <p>
            {other
              ? "Checking " + range?.count + " addresses. Allow a few seconds…"
              : "Waiting for camera replies…"}
          </p>
        )}
        {note && <p>{note}</p>}
        {report && (
          <>
            <p ref={summary} tabIndex={-1}>
              {devices.length === 0 && hidden
                ? "No new cameras found"
                : devices.length === 1
                  ? "1 device found"
                  : devices.length + " devices found"}
              {" · "}
              {report.interface
                ? "Server interface " + report.interface
                : report.sent +
                  (report.sent === 1
                    ? " address checked"
                    : " addresses checked")}
            </p>
            {!!report.failed && (
              <p>
                Could not send {report.failed} discovery requests. Check the
                server’s route.
              </p>
            )}
            {report.conflicts.map((c) => (
              <p className="address-warning" key={c.ip}>
                Reply from {c.ip} advertised {c.reported}. Ignored that address.
                Check the camera’s current IP on your router.
              </p>
            ))}
            {!!report.restricted.length && (
              <p>
                Port 2020 requires login at {report.restricted.join(", ")}.
                Verify the IP before using Test connection.
              </p>
            )}
            {!!missing.length && (
              <p>No usable reply from {missing.join(", ")}.</p>
            )}
            {!devices.length && hidden ? (
              <p>KamiruCho hides cameras you already added.</p>
            ) : !devices.length ? (
              <p>
                {local
                  ? "Local discovery usually stops at the router. Try Other subnet for a separate network."
                  : other
                    ? "Check the route and UDP 3702 replies. Cameras that ignore discovery may still work through Known IPs."
                    : "Verify the address and ONVIF port, then use Test connection below."}
              </p>
            ) : (
              <p>
                Check the address before entering credentials. Test connection
                verifies the camera and reads its stream and PTZ capabilities.
              </p>
            )}
          </>
        )}
      </div>
      {devices.length > 0 && (
        <ul className="camera-results">
          {devices.map((d) => (
            <CameraResult
              key={d.ip + ":" + d.port}
              device={d}
              disabled={disabled}
              choose={choose}
            />
          ))}
        </ul>
      )}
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
  const connectForm = useRef<HTMLFormElement>(null);
  const [added, setAdded] = useState<Address[]>([]);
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
    [tip, notify] = useState("");
  function reset() {
    setPreview(undefined);
    setError("");
    setReady(false);
    notify("");
  }
  function change(c?: Cam) {
    reset();
    setAdded([]);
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
              disabled={busy}
              added={added}
              editing={edit?.id}
              choose={({ ip, port }) => {
                const form = connectForm.current;
                if (!form || busy) return;
                const input = (field: string) =>
                  form.elements.namedItem(field) as HTMLInputElement;
                reset();
                if (
                  input("ip").value !== ip ||
                  input("port").value !== String(port)
                ) {
                  input("user").value = "";
                  input("secret").value = "";
                }
                input("ip").value = ip;
                input("port").value = String(port);
                input(input("name").value ? "user" : "name").focus();
              }}
            />
            <form
              ref={connectForm}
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
                    if (edit) close();
                    else {
                      connectForm.current?.reset();
                      reset();
                      setAdded((previous) => [
                        ...previous,
                        { ip: String(fields.ip), port: Number(fields.port) },
                      ]);
                    }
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
                  <input name="ip" inputMode="decimal" required />
                </label>
                <label>
                  ONVIF port
                  <input
                    name="port"
                    type="number"
                    min="1"
                    max="65535"
                    defaultValue={2020}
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
