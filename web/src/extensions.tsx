import { KamiruIcon } from "./brand";
import { useEffect, useRef, useState } from "react";
import {
  Power,
  Play,
  RefreshCw,
  ShieldCheck,
  Square,
  Blocks,
  BrainCircuit,
  Cctv,
  Trash2,
  SlidersHorizontal,
  ChevronDown,
  Check,
} from "lucide-react";
import { api, type Cam } from "./live";
import "./extensions.css";
import { Period } from "./period";
import { TapoGuide, TapoCameras } from "./tapo";
import { useNav } from "./navigation";

type Field = {
  label?: string;
  type: "integer" | "string" | "boolean";
  minimum: number;
  maximum: number;
  enum: string[];
};
type Config = Record<string, number | string | boolean>;
export type Spec = {
  id: string;
  publisher: string;
  version: string;
  packageType: string;
  updateSource: string;
  configuration: Record<string, Field>;
  capabilities: string[];
  dependencies: string[];
  resources: { memoryMiB: number; cpuPercent: number };
  gui: { label: string; view: string; command: string }[];
};
export type Pack = {
  manifest: Spec;
  official: boolean;
  fingerprint: string;
  digest: string;
};
export type Item = {
  pack: Pack;
  previous: Pack | null;
  enabled: boolean;
  revision: string;
  worker: {
    online: boolean;
    queued: number;
    failures: number;
    calls: number;
    latency: number;
    uptime: number;
  } | null;
  selection: { config: Config; cameras: string[]; archive?: boolean };
  events: { time: number; message: string; camera?: string }[];
};
export type Remote = { pack: Pack; raw?: string };
export const label = (p: Pack) =>
  p.manifest.gui.find((i) => i.view === "page")?.label || p.manifest.id;
const isTapo = (pack: Pack) =>
  pack.official && pack.manifest.id === "effishen.tapo";
const isIntelligence = (pack: Pack) =>
  pack.official && pack.manifest.id === "effishen.intelligence";

function PackageIcon({ pack }: { pack: Pack }) {
  const Icon = isTapo(pack)
    ? Cctv
    : isIntelligence(pack)
      ? BrainCircuit
      : Blocks;
  return (
    <div className="plugicon">
      <Icon aria-hidden="true" />
    </div>
  );
}

function Overview({ pack }: { pack: Pack }) {
  if (isTapo(pack))
    return (
      <TapoGuide
        releases={pack.manifest.capabilities.includes("tapo.releases")}
      />
    );
  if (isIntelligence(pack))
    return (
      <p className="package-summary">
        Analyse live video, search recordings and set rules and alerts with the
        built-in engine. Extra AI models are optional.
      </p>
    );
  return null;
}

type Edit = (
  action: string,
  item: Item | undefined,
  extra?: object,
) => Promise<boolean>;

export function useRegistry(active: boolean, initial = "") {
  const nav = useNav();
  const [items, set] = useState<Item[]>([]);
  const [loaded, mark] = useState(false);
  const [available, local] = useState<Pack[]>([]);
  const [discovering, scanning] = useState(false);
  const [remote, select] = useState<Remote>();
  const [busy, working] = useState(false);
  const [fault, warn] = useState("");
  const [unavailable, offline] = useState(false);
  const [quarantined, block] = useState(0);
  const [notice, say] = useState("");
  const [target, focus] = useState(initial);
  const n = useRef(0);
  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => say(""), 4000);
    return () => clearTimeout(timer);
  }, [notice]);
  useEffect(() => {
    if (!active || busy) return;
    const refresh = async () => {
      const id = ++n.current;
      try {
        const data = await api("extensions");
        if (n.current === id) {
          set(data.installed);
          mark(true);
          offline(false);
          block(data.quarantined || 0);
        }
      } catch {
        if (n.current === id) offline(true);
      }
    };
    refresh();
    const timer = window.setInterval(() => {
      if (!document.hidden) refresh();
    }, 3500);
    return () => {
      n.current++;
      clearInterval(timer);
    };
  }, [active, busy]);
  const discover = async () => {
    scanning(true);
    try {
      local((await api("extensions", { action: "discover" })).available);
    } catch {
      warn("Could not read the updates folder.");
    } finally {
      scanning(false);
    }
  };
  const edit: Edit = async (action, item, extra = {}) => {
    const smart = item?.pack.manifest.id === "effishen.intelligence";
    if (item) {
      const name = label(item.pack);
      if (
        action === "disable" &&
        !(await nav.ask(
          "Disable " + name + "?",
          smart
            ? "Live analysis, recording indexing, searches and rules will stop until you enable Intelligence again. Camera choices, settings and indexed results stay saved. Recording continues independently."
            : "This stops the " +
                item.pack.manifest.packageType +
                " and keeps it off after a restart. Its settings and camera assignments stay saved.",
          "Disable " + name,
        ))
      )
        return false;
      if (
        action === "stop" &&
        !(await nav.ask(
          "Stop " + name + "?",
          "Its features will be unavailable until you start it again or restart KamiruCho. Settings and assignments stay saved.",
          "Stop " + name,
        ))
      )
        return false;
      if (
        action === "restart" &&
        !(await nav.ask(
          "Restart " + name + "?",
          "This briefly interrupts its features. Settings and assignments stay saved.",
          "Restart " + name,
        ))
      )
        return false;
      if (action === "remove") {
        const keep = "keep" in extra && extra.keep === true;
        const effect = smart
          ? "This stops analysis and removes camera assignments, saved models and server keys. Recordings and CLI sign-ins are unchanged. "
          : "This stops the " +
            item.pack.manifest.packageType +
            " and removes its camera assignments and access. ";
        if (
          !(await nav.ask(
            "Remove " + name + "?",
            effect +
              (keep
                ? smart
                  ? "Keep settings, indexed results and paused rules for a future install."
                  : "Keep saved settings for a future install."
                : smart
                  ? "Permanently delete settings, indexed results, rules and alerts."
                  : "Permanently delete its settings and data."),
            keep ? "Remove " + name : "Remove and delete data",
          ))
        )
          return false;
      }
      if (
        item.selection.archive === true &&
        (action === "archives" || action === "enable") &&
        "archive" in extra &&
        extra.archive === false &&
        !(await nav.ask(
          "Stop including archives?",
          "Intelligence will stop reading archives and remove archive-only search results. Archived recordings stay in place.",
          "Stop including archives",
        ))
      )
        return false;
    }
    working(true);
    n.current++;
    warn("");
    say("");
    try {
      const v = await api("extensions", {
        action,
        id: item?.pack.manifest.id,
        revision: item?.revision,
        ...extra,
      });
      if (v.installed) set(v.installed);
      if (action === "remove") focus("");
      if (smart && ["stop", "disable", "remove"].includes(action))
        nav.resetIntelligence();
      if (action === "install") select(undefined);
      say(
        v.message ||
          (
            {
              enable: "Enabled",
              disable: "Disabled",
              archives: "Archive preference saved",
              save: "Changes saved",
              install: "Package installed",
              remove:
                item?.pack.manifest.packageType === "driver"
                  ? "Driver removed"
                  : "Plugin removed",
              rollback: "Previous version restored",
            } as Record<string, string>
          )[action] ||
          "Status updated",
      );
      return true;
    } catch {
      warn(
        "Could not apply the change. Check permissions, dependencies and worker health. If settings changed elsewhere, review the latest values.",
      );
      return false;
    } finally {
      working(false);
    }
  };
  function clear() {
    say("");
    warn("");
    select(undefined);
  }
  return {
    items,
    loaded,
    available,
    discovering,
    remote,
    select,
    busy,
    fault:
      fault ||
      (unavailable
        ? "Could not refresh the installed plugins and drivers. KamiruCho will try again."
        : "") ||
      (quarantined
        ? "A saved extension failed verification. Install a trusted copy to restore it."
        : ""),
    notice,
    target,
    focus,
    edit,
    discover,
    clear,
  };
}

export function Details({ pack, older }: { pack: Pack; older?: Pack }) {
  const m = pack.manifest;
  const added = m.capabilities.filter(
    (c) => !older?.manifest.capabilities.includes(c),
  );
  return (
    <div className="extinfo">
      <div className="trust">
        <ShieldCheck />
        Both signatures verified ·{" "}
        {pack.official ? "Built-in publisher" : "Check publisher fingerprint"}
      </div>
      <p>
        {m.packageType === "driver" ? "Driver" : "Plugin"} · {m.id} ·{" "}
        {m.version}
      </p>
      <p>{m.updateSource}</p>
      <p>Needs {m.dependencies.join(", ") || "the extension runtime"}.</p>
      <p>
        Up to {m.resources.cpuPercent}% of one CPU and {m.resources.memoryMiB}{" "}
        MiB of address space.
      </p>
      <p>Permissions · {m.capabilities.join(", ") || "None"}</p>
      {isTapo(pack) && m.capabilities.includes("tapo.releases") && (
        <p>
          Firmware checks use a local read and public TP-Link release pages on
          request. No camera sign-in details or recordings are sent to TP-Link.
        </p>
      )}
      {older && added.length > 0 && (
        <strong>Additional access · {added.join(", ")}</strong>
      )}
      <small>Publisher SHA-256</small>
      <code>{pack.fingerprint}</code>
      <small>Package SHA-256</small>
      <code>{pack.digest}</code>
    </div>
  );
}

export function Candidate({
  remote,
  registry,
  done,
}: {
  remote: Remote;
  registry: ReturnType<typeof useRegistry>;
  done: () => void;
}) {
  const { pack, raw } = remote;
  const m = pack.manifest;
  const current = registry.items.find((v) => v.pack.manifest.id === m.id);
  const same = current?.pack.digest === pack.digest;
  const [trust, setTrust] = useState("");
  const [approve, check] = useState(false);
  const [preview, show] = useState(false);
  const [validity, supported] = useState<{
    allowed: boolean;
    problem: string;
  }>();
  useEffect(() => {
    if (!preview || same) return;
    let alive = true;
    supported(undefined);
    api("extensions", {
      action: "compatibility",
      id: m.id,
      digest: pack.digest,
      package: raw,
      revision: current?.revision,
    })
      .then((v) => {
        if (alive) supported(v);
      })
      .catch(() => {
        if (alive)
          supported({
            allowed: false,
            problem: "The package could not be verified.",
          });
      });
    return () => {
      alive = false;
    };
  }, [preview, same, current?.revision, pack.digest]);
  const known =
    pack.official ||
    registry.items.some(
      (i) =>
        i.pack.fingerprint === pack.fingerprint &&
        i.pack.manifest.publisher === m.publisher,
    );
  return (
    <section
      className="plugbox extension"
      aria-label={label(pack) + " package"}
    >
      <div className="plugtitle">
        <PackageIcon pack={pack} />
        <div>
          <h2>{label(pack)}</h2>
          <small>
            {m.publisher} · {m.version}
          </small>
        </div>
        {same ? (
          <span className="badge on">Installed</span>
        ) : (
          <button className="end" onClick={() => show(!preview)}>
            {preview ? "Close" : "Review"}
          </button>
        )}
      </div>
      <Overview pack={pack} />
      {preview && !same && (
        <>
          <Details pack={pack} older={current?.pack} />
          {!known && (
            <>
              <p>
                Get the fingerprint from the publisher through a trusted
                channel. Compare all 64 characters before trusting this
                publisher.
              </p>
              <label>
                Last 12 fingerprint characters
                <input
                  aria-label="Fingerprint confirmation"
                  value={trust}
                  autoComplete="off"
                  onChange={(e) =>
                    setTrust(e.target.value.trim().toLowerCase())
                  }
                />
              </label>
            </>
          )}
          <p>
            {current
              ? "Only this extension restarts if it is running. Existing assignments carry over."
              : "Core tests the worker without camera access. New installations stay disabled."}
          </p>
          {validity && !validity.allowed ? (
            <p role="alert">{validity.problem}</p>
          ) : (
            <>
              <label className="plugline">
                <input
                  type="checkbox"
                  checked={approve}
                  onChange={(e) => check(e.target.checked)}
                />
                I approve the publisher and permissions
              </label>
              <button
                className="primary"
                disabled={
                  registry.busy ||
                  !approve ||
                  !validity?.allowed ||
                  (!known && trust !== pack.fingerprint.slice(-12))
                }
                onClick={async () => {
                  if (
                    await registry.edit("install", current, {
                      id: m.id,
                      package: raw,
                      digest: pack.digest,
                      trust: pack.fingerprint,
                    })
                  ) {
                    registry.focus(m.id);
                    done();
                  }
                }}
              >
                {current ? "Update " : "Install "}
                {label(pack)}
              </button>
            </>
          )}
        </>
      )}
    </section>
  );
}

function fields(m: Spec, config: Config, set: (v: Config) => void) {
  return Object.entries(m.configuration).map(([k, s]) => {
    const change = (v: string | number | boolean) => set({ ...config, [k]: v });
    return (
      <label key={k} className="plugline">
        {s.label || k}
        {m.id === "effishen.intelligence" && ["hours", "days"].includes(k) ? (
          <Period
            label={s.label || k}
            value={Number(config[k])}
            change={change}
            unit={k === "hours" ? 24 : 1}
          />
        ) : s.type === "integer" ? (
          <input
            type="number"
            required
            min={s.minimum}
            max={s.maximum}
            value={String(config[k])}
            onChange={(e) =>
              change(e.target.value === "" ? "" : Number(e.target.value))
            }
          />
        ) : s.type === "boolean" ? (
          <input
            className="end"
            type="checkbox"
            checked={!!config[k]}
            onChange={(e) => change(e.target.checked)}
          />
        ) : (
          <select
            value={String(config[k])}
            onChange={(e) => change(e.target.value)}
          >
            {s.enum.map((s) => (
              <option key={s}>{s}</option>
            ))}
          </select>
        )}
      </label>
    );
  });
}

export type Registry = ReturnType<typeof useRegistry>;
export function SettingsForm({
  item,
  registry,
}: {
  item: Item;
  registry: Registry;
}) {
  const {
    selection,
    pack: { manifest: m },
  } = item;
  const [config, set] = useState(selection.config);
  return (
    <form
      className="extension-config"
      onSubmit={(e) => {
        e.preventDefault();
        registry.edit("save", item, { selection: { ...selection, config } });
      }}
    >
      <fieldset disabled={registry.busy}>
        <legend>Settings in KamiruCho</legend>
        {fields(m, config, set)}
        {isTapo(item.pack) && (
          <p>
            This permission is stored in KamiruCho. Each manual change needs
            confirmation. KamiruCho saves the choice and applies it on the
            camera, where it can remain after you disable Tapo.
          </p>
        )}
        <button
          className="primary"
          disabled={JSON.stringify(config) === JSON.stringify(selection.config)}
        >
          <Check />
          Save settings
        </button>
      </fieldset>
    </form>
  );
}

export function Extension({
  item,
  cams,
  registry,
  assign,
}: {
  item: Item;
  cams: Cam[];
  registry: ReturnType<typeof useRegistry>;
  assign: () => void;
}) {
  const { pack, worker, enabled, selection } = item;
  const m = pack.manifest;
  const nav = useNav();
  const smart = isIntelligence(pack);
  const tapo = isTapo(pack);
  const { edit, busy } = registry;
  const [keep, preserve] = useState(true);
  const running = !!worker?.online;
  const actions = m.gui.filter((i) => i.view === "action");
  const controls = m.gui.filter((i) => i.view === "camera");
  const assigned = cams.filter((c) => selection.cameras.includes(c.id));
  const state = !enabled
    ? "Disabled"
    : !worker
      ? "Stopped"
      : running
        ? "Running"
        : "Retrying";
  return (
    <article
      className="extension"
      data-extension={m.id}
      aria-label={label(pack) + " " + m.packageType}
      tabIndex={-1}
    >
      <div className="plugtitle">
        <PackageIcon pack={pack} />
        <div>
          <h2>{label(pack)}</h2>
          <small>
            {m.version} · {pack.official ? "Signed by " : ""}
            {m.publisher}
          </small>
        </div>
        <span className={"badge " + (running ? "on" : "")}>{state}</span>
      </div>
      <Overview pack={pack} />
      <small className="assignment-count">
        {assigned.length} of {cams.length} cameras assigned
      </small>
      {smart && enabled && (
        <div className="plugactions">
          <button className="primary" onClick={() => nav.go("coverage")}>
            Camera coverage and settings
          </button>
          {running && (
            <button onClick={() => nav.go("search")}>Open Intelligence</button>
          )}
        </div>
      )}
      {tapo && !running && (
        <p className="driver-next">
          {!cams.length
            ? "Add a camera in Settings → Cameras to get started."
            : enabled
              ? worker
                ? "Camera controls will return when the driver is running."
                : "Select Start to use Tapo again."
              : !assigned.length
                ? "Select Assign cameras, then return here to enable Tapo."
                : "Enable Tapo to use the driver for the assigned cameras."}
        </p>
      )}
      <div className="plugactions">
        {tapo && (
          <button className={assigned.length ? "" : "primary"} onClick={assign}>
            <SlidersHorizontal />
            {assigned.length ? "Edit assignments" : "Assign cameras"}
          </button>
        )}
        <button
          disabled={busy}
          className={enabled || (tapo && !assigned.length) ? "" : "primary"}
          onClick={() =>
            smart && !enabled
              ? nav.go("coverage")
              : edit(enabled ? "disable" : "enable", item)
          }
        >
          <Power />
          {enabled ? "Disable" : smart ? "Set up Intelligence" : "Enable"}
        </button>
        {enabled && (
          <>
            <button
              disabled={busy}
              onClick={() => edit(worker ? "stop" : "start", item)}
            >
              {worker ? (
                <>
                  <Square />
                  Stop
                </>
              ) : (
                <>
                  <Play />
                  Start
                </>
              )}
            </button>
            {worker && (
              <button disabled={busy} onClick={() => edit("restart", item)}>
                <RefreshCw />
                Restart
              </button>
            )}
          </>
        )}
      </div>
      {enabled && !worker && (
        <p>Stopped until the next Core start. Disable to keep it off.</p>
      )}
      {worker && !running && (
        <p role="alert">
          The worker is unavailable. Core will retry automatically.
        </p>
      )}
      {!smart && !tapo && (
        <button className="extassign" onClick={assign}>
          <SlidersHorizontal />
          {assigned.length
            ? assigned.map((c) => c.name).join(", ")
            : "Assign cameras"}
        </button>
      )}
      {tapo &&
        running &&
        (assigned.length ? (
          <section className="driver-controls">
            <h3>Assigned cameras</h3>
            <p>Choose Manage for stream checks and camera controls.</p>
            <TapoCameras key={item.revision} cams={assigned} />
          </section>
        ) : (
          <p className="driver-next">
            {cams.length
              ? "Tapo is running. Choose Assign cameras to make its controls available."
              : "Add a camera in Settings → Cameras to get started."}
          </p>
        ))}
      {!smart && Object.keys(m.configuration).length > 0 && (
        <SettingsForm item={item} registry={registry} />
      )}
      {running && (actions.length > 0 || controls.length > 0) && (
        <fieldset disabled={busy}>
          <legend>Actions</legend>
          <div className="plugactions">
            {actions.map((g) => (
              <button
                key={g.command}
                onClick={() => edit("invoke", item, { command: g.command })}
              >
                {g.label}
              </button>
            ))}
          </div>
          {controls.length > 0 &&
            assigned.map((c) => (
              <div className="plugline" key={c.id}>
                <KamiruIcon />
                {c.name}
                {controls.map((g) => (
                  <button
                    key={g.command}
                    onClick={() =>
                      edit("invoke", item, { camera: c.id, command: g.command })
                    }
                  >
                    {g.label}
                  </button>
                ))}
              </div>
            ))}
        </fieldset>
      )}
      {item.events.length > 0 && (
        <details>
          <summary>Recent events</summary>
          {item.events.map((e, i) => (
            <p key={i}>
              <small>
                {new Date(e.time * 1000).toLocaleString()}{" "}
                {assigned.find((c) => c.id === e.camera)?.name}
              </small>
              <br />
              {e.message}
            </p>
          ))}
        </details>
      )}
      <details>
        <summary>Diagnostics and permissions</summary>
        {worker && (
          <p>
            Uptime {worker.uptime}s · {worker.calls} replies · Last response{" "}
            {worker.latency} ms · {worker.queued} queued · {worker.failures}{" "}
            failures
          </p>
        )}
        <Details pack={pack} />
      </details>
      <details>
        <summary>Remove {m.packageType}</summary>
        <label className="plugline">
          <input
            type="checkbox"
            checked={keep}
            onChange={(e) => preserve(e.target.checked)}
          />
          Keep settings and data
        </label>
        <p>Removal clears assignments and revokes access.</p>
        <button disabled={busy} onClick={() => edit("remove", item, { keep })}>
          <Trash2 />
          Remove {label(pack)}
        </button>
      </details>
    </article>
  );
}

export function Assignments({
  cams,
  registry,
  recording,
  busy,
  setRecording,
}: {
  cams: Cam[];
  registry: ReturnType<typeof useRegistry>;
  recording?: string[];
  busy: boolean;
  setRecording: (ids: string[]) => void;
}) {
  const nav = useNav();
  const [pending, tick] = useState<{
    camera: string;
    app: string;
    value: boolean;
  }>();
  const apps: {
    key: string;
    name: string;
    cameras: string[];
    set: (ids: string[]) => void;
  }[] = registry.items.map((item) => ({
    key: item.pack.manifest.id,
    name: label(item.pack),
    cameras: item.selection.cameras,
    set: (cameras) =>
      registry.edit("save", item, {
        selection: { ...item.selection, cameras },
      }),
  }));
  if (recording)
    apps.unshift({
      key: "effishen.recording",
      name: "Recording",
      cameras: recording,
      set: setRecording,
    });
  return (
    <div className="extension">
      <h2>Camera assignments</h2>
      <p>
        Changes apply immediately. Each box grants access to one camera. Camera
        assignments are stored in KamiruCho.
      </p>
      {!apps.length ? (
        <p>Install a plugin or driver to get started.</p>
      ) : !cams.length ? (
        <p>Add cameras to Live View first.</p>
      ) : (
        <div className="matrix">
          <table>
            <thead>
              <tr>
                <th>Camera</th>
                {apps.map((a) => (
                  <th key={a.key} title={a.key}>
                    {a.name}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {cams.map((c) => (
                <tr key={c.id}>
                  <th scope="row">
                    <KamiruIcon /> {c.name}
                  </th>
                  {apps.map((a) => (
                    <td key={a.key}>
                      <input
                        type="checkbox"
                        aria-label={c.name + " · " + a.name}
                        checked={
                          (busy || registry.busy) &&
                          pending?.camera === c.id &&
                          pending?.app === a.key
                            ? pending.value
                            : a.cameras.includes(c.id)
                        }
                        disabled={busy || registry.busy}
                        onChange={async (e) => {
                          const checked = e.target.checked;
                          if (
                            !checked &&
                            a.key !== "effishen.recording" &&
                            !(await nav.ask(
                              "Remove “" + c.name + "” from " + a.name + "?",
                              a.key === "effishen.intelligence"
                                ? "This camera will leave live analysis and recording searches. Its active rules will pause. Recordings stay in place."
                                : a.key === "effishen.tapo"
                                  ? "The driver will lose access to this camera. Reassigning it may require trusting its certificate again."
                                  : "This extension will lose access to the camera. The camera stays in KamiruCho.",
                              "Remove assignment",
                            ))
                          )
                            return;
                          tick({
                            camera: c.id,
                            app: a.key,
                            value: checked,
                          });
                          a.set(
                            checked
                              ? [...a.cameras, c.id]
                              : a.cameras.filter((id) => id !== c.id),
                          );
                        }}
                      />
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
