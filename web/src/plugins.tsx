import { useEffect, useState, useRef } from "react";
import {
  Archive,
  Camera,
  Check,
  CircleStop,
  FileVideo,
  HardDrive,
  Play,
  Puzzle,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import { api, type Cam } from "./live";
import { ArchiveEditor, type ArchiveInfo } from "./archive";
import { useNav } from "./navigation";
import {
  CameraRule,
  StorageTools,
  defaults,
  validRule,
  type Storage,
  type Rule,
} from "./storage";
import { Period, validWindow } from "./period";
import "./plugins.css";
import {
  Assignments,
  Candidate,
  Details,
  Extension,
  label,
  useRegistry,
} from "./extensions";

type Bundle = {
  library?: boolean;
  hevc?: boolean;
  version: string;
  digest: string;
  id: string;
};
type Policy = {
  enabled: boolean;
  audio: boolean;
  cameras: string[];
  archive: boolean;
  hours: number;
  rolling: boolean;
  rules: Record<string, Rule>;
};
function policyWarnings(before: Policy, after: Policy, cams: Cam[]) {
  const messages: string[] = [];
  if (before.enabled && !after.enabled)
    messages.push(
      "All active recording will stop. Saved clips stay in the library.",
    );
  const removed = cams.filter(
    (c) => before.cameras.includes(c.id) && !after.cameras.includes(c.id),
  );
  if (removed.length)
    messages.push(
      "Recording will be unassigned for " +
        removed.map((c) => "“" + c.name + "”").join(", ") +
        ".",
    );
  if (before.audio && !after.audio)
    messages.push("New recordings will be silent.");
  if (before.archive && !after.archive)
    messages.push(
      "Automatic copying to the archive will stop. Existing archive files stay in place.",
    );
  if (before.rolling && !after.rolling && !after.archive)
    messages.push(
      "Automatic expiry will stop. Recording can pause when storage runs low.",
    );
  const restricted = after.cameras.some((id) => {
    const current = before.rules[id] || defaults;
    const next = after.rules[id] || defaults;
    return (
      (next.hours || after.hours) < (current.hours || before.hours) ||
      (next.quotaBytes > 0 &&
        (!current.quotaBytes || next.quotaBytes < current.quotaBytes))
    );
  });
  if (after.rolling && (!before.rolling || restricted))
    messages.push(
      "The new limits can permanently delete unprotected local clips, including existing recordings.",
    );
  if (after.archive && (!before.archive || restricted))
    messages.push(
      "Clips will be copied to the selected archive. Expired local copies may be removed after verification.",
    );
  if (
    before.enabled &&
    after.enabled &&
    before.cameras.some(
      (id) =>
        after.cameras.includes(id) &&
        (before.rules[id]?.mode || defaults.mode) === "continuous" &&
        (after.rules[id]?.mode || defaults.mode) !== "continuous",
    )
  )
    messages.push("Some cameras will stop recording continuously.");
  return messages;
}
type ClipSave = {
  lastSavedSeconds: number | null;
  awaiting: boolean;
  overdue: boolean;
  audioMissing: boolean;
};

function ClipProgress({ save }: { save?: ClipSave }) {
  if (!save) return null;
  const seconds = save.lastSavedSeconds;
  const age =
    seconds === null
      ? ""
      : seconds < 60
        ? seconds + " s"
        : Math.floor(seconds / 60) + " min";
  return (
    <small className={"clip-progress" + (save.overdue ? " overdue" : "")}>
      {save.audioMissing && (
        <span className="audio-missing" role="status">
          Recording video only. The camera’s audio is unavailable.
        </span>
      )}
      {age && "Last clip saved " + age + " ago. "}
      {save.overdue
        ? "No new clip for at least a minute. Check the camera and storage."
        : save.awaiting &&
          (age ? "Waiting for a new clip." : "Waiting for the first clip.")}
    </small>
  );
}

type Info = {
  installed: Bundle | null;
  previous: Bundle | null;
  available: Bundle[];
  policy: Policy;
  streams: Record<string, string>;
  saves?: Record<string, ClipSave>;
  destination: boolean;
  archive: ArchiveInfo;
  fault: string;
  serverClock: [number, number];
};
type Action =
  "upgrade" | "save" | "install" | "rollback" | "remove" | "restart";
type Page =
  "Installed" | "Discover" | "Add" | "Updates" | "Assignments" | "Recordings";
const repo = "effishen/KamiruCho-Plugin-Recording";
const official = "https://github.com/" + repo;
const tabs: Page[] = ["Installed", "Assignments", "Discover", "Add", "Updates"];

export function Plugins({
  cams,
  mode,
  onChange,
}: {
  cams: Cam[];
  mode: "recording" | "plugin" | "driver";
  onChange: (streams: Record<string, string>, ready: boolean) => void;
}) {
  const nav = useNav();
  const drivers = mode === "driver",
    library = mode === "recording";
  const [page, go] = useState<Page>(library ? "Recordings" : "Installed");
  const all = useRegistry(
    !library,
    mode === "plugin" ? nav.targets.plugins?.extension : undefined,
  );
  const registry = {
    ...all,
    items: all.items.filter((item) => item.pack.manifest.packageType === mode),
    available: all.available.filter(
      (pack) => pack.manifest.packageType === mode,
    ),
  };
  const title = drivers ? "Drivers" : "Plugins";
  const [credential, authorize] = useState("");
  useEffect(() => {
    if (page === "Discover" || page === "Updates") registry.discover();
  }, [page]);
  const [info, setInfo] = useState<Info>();
  const [draft, setDraft] = useState<Policy>();
  const [storage, setStorage] = useState<Storage>();
  const [repos, setRepos] = useState<string[]>();
  const [url, setUrl] = useState("");
  const [checking, look] = useState(false);
  const [remote, result] = useState<{ pack: Bundle; raw: string }>();
  async function github(source: string, secret?: string) {
    look(true);
    fail("");
    result(undefined);
    registry.clear();
    setPreview(undefined);
    authorize("");
    try {
      {
        const v = await api("extensions", {
          action: "github",
          source: source === "discover" ? "discover/" + mode : source,
          credential: secret || undefined,
        });
        if (source === "discover") setRepos(v.repositories);
        else if (source === official && !drivers) result(v);
        else if (v.pack?.manifest?.packageType === mode) registry.select(v);
        else
          fail(
            drivers
              ? "Open Plugins to install this package."
              : "Open Drivers to install this package.",
          );
      }
    } catch {
      fail(
        "No compatible signed release found. Check the repository, access and connection.",
      );
    } finally {
      look(false);
    }
  }
  const [preview, setPreview] = useState<{ pack: Bundle; raw: string }>();
  const [busy, setBusy] = useState(false);
  const [notice, tell] = useState("");
  const [error, fail] = useState("");
  const sequence = useRef(0);
  function received(v: Info, reset = false) {
    setInfo(v);
    onChange(v.streams, !!v.installed);
    setDraft((prev) => (reset || !prev ? v.policy : prev));
  }
  async function refresh() {
    const n = ++sequence.current;
    try {
      const v: Info = await api("plugins");
      if (sequence.current !== n) return;
      received(v);
      if (v.installed && !drivers) {
        const s = await api("recordings", { op: "status" });
        if (sequence.current === n) setStorage(s);
      }
    } catch {
      if (sequence.current === n)
        fail("Could not read plugin status. Check the service and storage.");
    }
  }
  useEffect(() => {
    if (busy) return;
    refresh();
    const timer = window.setInterval(() => {
      if (!document.hidden) refresh();
    }, 5000);
    return () => {
      sequence.current++;
      window.clearInterval(timer);
    };
  }, [busy]);
  function tab(next: Page) {
    registry.clear();
    setPreview(undefined);
    result(undefined);
    authorize("");
    go(next);
    fail("");
    tell("");
  }
  async function change(action: Action, extra: object = {}, stay = false) {
    if (action === "save" && info && "policy" in extra) {
      const policy = extra.policy as Policy;
      const effects = policyWarnings(info.policy, policy, cams);
      const stop = info.policy.enabled && !policy.enabled;
      if (
        effects.length &&
        !(await nav.ask(
          stop ? "Stop recording?" : "Change recording settings?",
          effects.join("\n\n"),
          stop ? "Stop recording" : "Apply changes",
        ))
      )
        return;
    }
    if (
      action === "remove" &&
      !(await nav.ask(
        "Remove Recording?",
        "Recording and playback will be unavailable until you install the plugin again. Your catalogue and media stay in place.",
        "Remove Recording",
      ))
    )
      return;
    if (
      action === "restart" &&
      !(await nav.ask(
        "Restart Recording?",
        "Recording will briefly pause on the assigned cameras. Saved clips stay in place.",
        "Restart Recording",
      ))
    )
      return;
    if (
      action === "upgrade" &&
      info?.policy.enabled &&
      !(await nav.ask(
        "Update Recording?",
        "Updating restarts active writers and leaves a brief gap. Saved clips and settings stay in place.",
        "Update Recording",
      ))
    )
      return;
    setBusy(true);
    fail("");
    tell("");
    try {
      const v = await api("plugins", { action, ...extra });
      received(v, true);
      if (!v.installed) setStorage(undefined);
      setPreview(undefined);
      if (!stay && !library) go("Installed");
      registry.focus("");
      tell(
        {
          save: "Settings saved",
          install: "Verified and installed",
          upgrade: "Recording updated. Checking the next clips.",
          rollback: "Previous version restored",
          remove: "Plugin removed. Recordings retained.",
          restart: "Recording restarted",
        }[action],
      );
    } catch {
      fail(
        "Could not apply the change. Check the package, storage and service status, then retry.",
      );
    } finally {
      setBusy(false);
    }
  }
  async function upload(f?: File) {
    setPreview(undefined);
    result(undefined);
    registry.clear();
    if (!f) return;
    setBusy(true);
    fail("");
    try {
      if (f.size > 524288) throw Error();
      const raw = await f.text();
      if (JSON.parse(raw).signer) {
        const pack = await api("extensions", {
          action: "preview",
          package: raw,
        });
        if (pack.manifest.packageType !== mode) {
          fail(
            drivers
              ? "Open Plugins to install this package."
              : "Open Drivers to install this package.",
          );
          return;
        }
        registry.select({ pack, raw });
      } else {
        const pack = await api("plugins", { action: "preview", package: raw });
        if (drivers) {
          fail("Open Plugins to install this package.");
          return;
        }
        setPreview({ pack, raw });
      }
    } catch {
      fail(
        "Rejected. Select a compatible package with both trusted publisher signatures.",
      );
    } finally {
      setBusy(false);
    }
  }
  function candidate(pack: Bundle, raw?: string) {
    const current = info?.installed?.digest === pack.digest;
    return (
      <div key={pack.digest} className="plugbox">
        <div className="plugtitle">
          <div className="plugicon">
            <FileVideo />
          </div>
          <div>
            <h2>Recording</h2>
            <small>effishen · {pack.version}</small>
          </div>
        </div>
        <p>
          Continuous video, optional audio, local playback and verified
          archiving. Only assigned cameras are available to the recorder.
        </p>
        <div className="trust">
          <ShieldCheck /> Ed25519 and ML-DSA-65 verified
        </div>
        <p>
          Needs local storage and access to assigned streams. Archive access
          requires a separate grant.
        </p>
        <p>
          Video access · {pack.hevc ? "H.264 and H.265 (HEVC)" : "H.264 only"}.
          Audio is optional.
        </p>
        {pack.hevc && info?.installed && !info.installed.hevc && (
          <p className="notice">
            This update adds H.265 video access on assigned cameras.
          </p>
        )}
        <button
          className="primary"
          disabled={busy || current}
          onClick={() => {
            change(info?.installed ? "upgrade" : "install", {
              digest: pack.digest,
              package: raw,
              expected: info?.installed?.digest,
            });
          }}
        >
          {current
            ? "Installed"
            : info?.policy.enabled
              ? "Update and restart Recording"
              : info?.installed
                ? "Update Recording"
                : "Install Recording"}
        </button>
      </div>
    );
  }
  const running = info?.policy.enabled;
  const update = (fields: Partial<Policy>) =>
    setDraft((d) => d && { ...d, ...fields });
  const installed = drivers ? undefined : info?.installed;
  const selected =
    registry.items.find((v) => v.pack.manifest.id === registry.selected) ||
    (!installed ? registry.items[0] : undefined);
  const done = () => go("Installed");
  const count = Object.values(storage?.counts || {}).reduce(
    (sum, n) => sum + n,
    0,
  );
  return (
    <section
      className="plugins packages"
      aria-label={library ? "Recording settings" : title}
    >
      {!library && (
        <>
          <h2>{title}</h2>
          <p>
            {drivers
              ? "Drivers add hardware features to compatible cameras. Assign cameras here, then open the camera settings to use the controls."
              : "Install, update or disable a plugin here. Open Recordings or Intelligence for everyday use."}
          </p>
          <nav aria-label={title}>
            {tabs.map((t) => (
              <button
                key={t}
                className={page === t ? "active" : ""}
                onClick={() => tab(t)}
              >
                {t}
              </button>
            ))}
          </nav>
        </>
      )}
      <div className="plugbody">
        {registry.fault && <p role="alert">{registry.fault}</p>}
        {registry.notice && (
          <div className="trust extnotice" role="status">
            <Check />
            {registry.notice}
          </div>
        )}
        {error && <p role="alert">{error}</p>}
        {notice && (
          <div className="trust" role="status">
            <Check />
            {notice}
          </div>
        )}
        {busy && <p role="status">Applying changes…</p>}
        {!drivers && info?.fault && <p role="alert">{info.fault}</p>}
        {!info && !error && <p>Reading package status…</p>}
        {info && draft && (
          <>
            {page === "Assignments" && (
              <Assignments
                cams={cams}
                registry={registry}
                busy={busy}
                recording={installed ? info.policy.cameras : undefined}
                setRecording={(cameras) =>
                  change(
                    "save",
                    {
                      policy: {
                        ...info.policy,
                        cameras,
                        enabled: info.policy.enabled && cameras.length > 0,
                      },
                    },
                    true,
                  )
                }
              />
            )}
            {page === "Installed" &&
              registry.items.length > 0 &&
              (installed || registry.items.length > 1) && (
                <div className="app-picker">
                  {installed && (
                    <button
                      className={!selected ? "active" : ""}
                      onClick={() => {
                        registry.clear();
                        registry.focus("");
                        tell("");
                        fail("");
                      }}
                    >
                      Recording
                    </button>
                  )}
                  {registry.items.map((v) => (
                    <button
                      key={v.pack.manifest.id}
                      title={v.pack.manifest.id}
                      className={selected === v ? "active" : ""}
                      onClick={() => {
                        registry.clear();
                        registry.focus(v.pack.manifest.id);
                        tell("");
                        fail("");
                      }}
                    >
                      {label(v.pack)}
                    </button>
                  ))}
                </div>
              )}
            {page === "Installed" && selected && (
              <Extension
                key={selected.revision}
                item={selected}
                cams={cams}
                registry={registry}
                assign={() => tab("Assignments")}
              />
            )}
            {((page === "Installed" && !selected) || page === "Recordings") &&
              !installed && (
                <div className="blank">
                  <Puzzle />
                  <h2>
                    {library
                      ? "Recording is not installed"
                      : "No " + title.toLowerCase() + " installed"}
                  </h2>
                  <p>
                    {library
                      ? "Install Recording from Settings to save and review clips."
                      : "Choose a signed package from this server or add one from your computer."}
                  </p>
                  <button
                    className="primary"
                    onClick={() =>
                      library ? nav.go("plugins") : tab("Discover")
                    }
                  >
                    {library
                      ? "Open Plugins"
                      : "Discover " + title.toLowerCase()}
                  </button>
                </div>
              )}
            {page === "Discover" && (
              <>
                <h2>Available on this server</h2>
                <p>
                  Packages from the local updates folder are verified before
                  they appear here.
                </p>
                {(drivers || !info.available.length) &&
                  !registry.available.length && (
                    <p>
                      No compatible packages found. Use Add to select a signed
                      package.
                    </p>
                  )}
                {!drivers && info.available.map((p) => candidate(p))}
                {registry.available.map((pack) => (
                  <Candidate
                    key={pack.digest}
                    registry={registry}
                    remote={{ pack }}
                    done={done}
                  />
                ))}
                <button disabled={checking} onClick={() => github("discover")}>
                  Search GitHub by topic
                </button>
                {repos?.length === 0 && (
                  <p>No public {title.toLowerCase()} found.</p>
                )}
                {repos?.map((r) => (
                  <div key={r} className="plugline">
                    <small>{r}</small>
                    <button
                      disabled={checking}
                      onClick={() => github("https://github.com/" + r)}
                    >
                      Check package
                    </button>
                  </div>
                ))}
              </>
            )}
            {page === "Add" && (
              <>
                <h2>Add a signed package</h2>
                <p>
                  Select a .kcp file. The server checks both signatures, the API
                  and permissions before installation.
                </p>
                <input
                  type="file"
                  accept=".kcp"
                  aria-label={drivers ? "Driver package" : "Plugin package"}
                  onChange={(e) => upload(e.target.files?.[0])}
                />
                {preview && candidate(preview.pack, preview.raw)}
                <p>Or check a GitHub repository for signed releases.</p>
                <input
                  type="url"
                  aria-label="GitHub repository"
                  value={url}
                  placeholder={
                    drivers ? "https://github.com/owner/driver" : official
                  }
                  onChange={(e) => setUrl(e.target.value)}
                />
                <details className="source-auth">
                  <summary>Private repository</summary>
                  <label>
                    Read-only GitHub token
                    <input
                      type="password"
                      autoComplete="off"
                      value={credential}
                      onChange={(e) => authorize(e.target.value)}
                    />
                  </label>
                  <p>
                    Limit access to this repository. Core uses the token for
                    this check only.
                  </p>
                </details>
                <button
                  disabled={
                    checking ||
                    !/^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/?$/.test(
                      url.trim(),
                    )
                  }
                  onClick={() =>
                    github(url.trim().replace(/\/$/, ""), credential)
                  }
                >
                  Check GitHub package
                </button>
              </>
            )}
            {page === "Updates" && (
              <>
                {registry.items.map((v) => (
                  <section
                    className="plugbox extension"
                    key={v.pack.manifest.id}
                  >
                    <h2>{label(v.pack)}</h2>
                    <p>
                      Installed {v.pack.manifest.version} · Review changes
                      before applying an update.
                    </p>
                    <button
                      disabled={checking}
                      onClick={() => github(v.pack.manifest.updateSource)}
                    >
                      Check {label(v.pack)} for updates
                    </button>
                    {v.previous && (
                      <details>
                        <summary>Restore {v.previous.manifest.version}</summary>
                        <Details pack={v.previous} older={v.pack} />
                        <p>
                          Restoring restarts this worker if active. Review its
                          permissions first.
                        </p>
                        <button
                          disabled={registry.busy}
                          onClick={() =>
                            registry.edit("rollback", v, {
                              digest: v.previous?.digest,
                            })
                          }
                        >
                          Approve and restore
                        </button>
                      </details>
                    )}
                    {registry.available
                      .filter(
                        (pack) =>
                          pack.manifest.id === v.pack.manifest.id &&
                          pack.digest !== v.pack.digest,
                      )
                      .map((pack) => (
                        <Candidate
                          key={pack.digest}
                          registry={registry}
                          remote={{ pack }}
                          done={done}
                        />
                      ))}
                  </section>
                ))}
                {!drivers && (
                  <>
                    <h2>Recording updates</h2>
                    {!installed ? (
                      <p>Install Recording first.</p>
                    ) : (
                      <>
                        <p>
                          Updating restarts active recordings with a brief gap.
                          Existing clips stay on disk.
                        </p>
                        {info.available
                          .filter((p) => p.digest !== installed.digest)
                          .map((p) => candidate(p))}
                        {!info.available.some(
                          (p) => p.digest !== installed.digest,
                        ) && <p>No different version in the updates folder.</p>}
                        <button
                          disabled={checking}
                          onClick={() => github(official)}
                        >
                          Check GitHub for updates
                        </button>
                        {info.previous && (
                          <button
                            disabled={busy || running}
                            onClick={() => change("rollback")}
                          >
                            <RotateCcw /> Restore {info.previous.version}
                          </button>
                        )}
                      </>
                    )}
                  </>
                )}
              </>
            )}
            {checking && <p>Checking GitHub for signed packages…</p>}
            {["Discover", "Add", "Updates"].includes(page) &&
              registry.remote && (
                <Candidate
                  key={registry.remote.pack.digest}
                  registry={registry}
                  remote={registry.remote}
                  done={done}
                />
              )}
            {["Discover", "Add", "Updates"].includes(page) &&
              remote &&
              (remote.pack.digest === installed?.digest ? (
                <p>The verified package matches the installed version.</p>
              ) : (
                candidate(remote.pack, remote.raw)
              ))}
            {page === "Installed" && installed && !selected && (
              <div className="extension" data-extension="effishen.recording">
                <div className="plugtitle">
                  <div className="plugicon">
                    <FileVideo />
                  </div>
                  <div>
                    <h2>Recording</h2>
                    <small>{installed.version} · Signed by effishen</small>
                  </div>
                  <span className={"badge " + (running ? "on" : "")}>
                    {running ? "Enabled" : "Disabled"}
                  </span>
                </div>
                <p>
                  Manage schedules, storage and archive locations in Recordings.
                </p>
                <div className="plugactions">
                  <button
                    className="primary"
                    onClick={() => nav.go("recording")}
                  >
                    Recording settings
                  </button>
                  <button onClick={() => nav.go("clips")}>Browse clips</button>
                </div>
                <details>
                  <summary>Remove plugin</summary>
                  <p>
                    {running
                      ? "Stop recording in Recording settings to remove this plugin."
                      : "Existing clips and the catalogue will be kept."}
                  </p>
                  <button
                    disabled={busy || running}
                    onClick={() => change("remove")}
                  >
                    <Trash2 />
                    Remove Recording
                  </button>
                </details>
              </div>
            )}
            {page === "Recordings" && installed && (
              <>
                <div className="plugtitle">
                  <div className="plugicon">
                    <FileVideo />
                  </div>
                  <div>
                    <h2>Recording</h2>
                    <small>{installed.version} · Signed by effishen</small>
                  </div>
                  <span className={"badge " + (running ? "on" : "")}>
                    {running ? "Enabled" : "Disabled"}
                  </span>
                </div>
                <div className="space">
                  <HardDrive />
                  {storage
                    ? (storage.freeBytes / 1e9).toFixed(1) +
                      " GB free · " +
                      count +
                      " saved clips"
                    : "Checking local disk…"}
                </div>
                {storage?.faults ? (
                  <p role="alert">
                    {storage.faults} clips need archive attention.
                  </p>
                ) : null}
                <fieldset disabled={busy}>
                  <legend>Camera recording</legend>
                  {cams.length === 0 && <p>Add a camera to live view first.</p>}
                  {cams.map((c) => (
                    <div key={c.id} className="cam-config">
                      <label className="plugline">
                        <input
                          type="checkbox"
                          checked={draft.cameras.includes(c.id)}
                          onChange={(e) =>
                            update({
                              cameras: e.target.checked
                                ? [...draft.cameras, c.id]
                                : draft.cameras.filter((id) => id !== c.id),
                            })
                          }
                        />
                        <Camera />
                        {c.name}
                        <small
                          className={
                            info.streams[c.id] === "Recording"
                              ? "recactive"
                              : ""
                          }
                        >
                          {info.streams[c.id] || "Off"}
                        </small>
                      </label>
                      <ClipProgress save={info.saves?.[c.id]} />
                      {installed.library && draft.cameras.includes(c.id) && (
                        <CameraRule
                          cam={c}
                          rule={draft.rules[c.id] || defaults}
                          serverClock={info.serverClock}
                          update={(rule) =>
                            update({ rules: { ...draft.rules, [c.id]: rule } })
                          }
                          canTrigger={
                            info.policy.enabled &&
                            info.policy.cameras.includes(c.id) &&
                            info.policy.rules[c.id]?.mode === "event"
                          }
                          refresh={refresh}
                        />
                      )}
                    </div>
                  ))}
                  <label className="plugline">
                    <input
                      type="checkbox"
                      checked={draft.audio}
                      onChange={(e) => update({ audio: e.target.checked })}
                    />
                    Include audio from assigned cameras
                  </label>
                </fieldset>
                <fieldset disabled={busy}>
                  <legend>Storage</legend>
                  <label className="plugline">
                    <Archive />
                    After recording
                    <select
                      aria-label="Storage policy"
                      value={
                        draft.archive
                          ? "archive"
                          : draft.rolling
                            ? "rolling"
                            : "hold"
                      }
                      onChange={(e) =>
                        update({
                          archive: e.target.value === "archive",
                          rolling: e.target.value === "rolling",
                        })
                      }
                    >
                      <option value="hold">Keep locally</option>
                      <option value="rolling" disabled={storage?.paired}>
                        Expire locally
                      </option>
                      <option value="archive" disabled={!info.destination}>
                        Copy to archive
                      </option>
                    </select>
                  </label>
                  <label className="plugline">
                    <HardDrive />
                    Local retention
                    <Period
                      label="Local retention"
                      unit={24}
                      value={draft.hours}
                      disabled={!draft.archive && !draft.rolling}
                      change={(hours) => update({ hours })}
                    />
                  </label>
                  <p className="retention-hint">
                    {draft.archive
                      ? "Copy to the selected archive. Local expiry waits for verification."
                      : draft.rolling
                        ? "KamiruCho permanently deletes unprotected clips when they reach the time or quota limit."
                        : "Keep locally turns off automatic deletion. The retention period and quotas do not apply. Recording pauses when space runs low."}
                  </p>
                  {installed.library && storage && (
                    <StorageTools
                      cams={cams}
                      selected={draft.cameras}
                      hours={draft.rolling || draft.archive ? draft.hours : 0}
                      rules={draft.rules}
                      storage={storage}
                      refresh={refresh}
                      enabled={info.policy.enabled}
                      archive={info.policy.archive}
                    />
                  )}
                  {installed.library ? (
                    <ArchiveEditor
                      info={info.archive}
                      paired={!!storage?.paired}
                      copying={info.policy.enabled && info.policy.archive}
                      onChange={async (removed) => {
                        if (removed && draft.archive)
                          update({ archive: false, rolling: false });
                        await refresh();
                      }}
                    />
                  ) : (
                    <small>
                      Update Recording to manage archive locations here.
                    </small>
                  )}
                </fieldset>
                <div className="plugactions">
                  <button
                    className="primary"
                    disabled={
                      busy ||
                      Object.values(draft.rules).some((r) => !validRule(r)) ||
                      !validWindow(draft.hours) ||
                      (!running && !draft.cameras.length)
                    }
                    onClick={() =>
                      change("save", { policy: { ...draft, enabled: true } })
                    }
                  >
                    {running ? <Check /> : <Play />}
                    {running ? "Apply changes" : "Start recording"}
                  </button>
                  {running ? (
                    <>
                      <button
                        disabled={busy}
                        onClick={() =>
                          change("save", {
                            policy: { ...info.policy, enabled: false },
                          })
                        }
                      >
                        <CircleStop />
                        Stop recording
                      </button>
                      <button
                        title="Restart Recording"
                        disabled={busy}
                        onClick={() => change("restart")}
                      >
                        <RefreshCw />
                      </button>
                    </>
                  ) : (
                    <>
                      <button
                        disabled={
                          busy ||
                          !validWindow(draft.hours) ||
                          Object.values(draft.rules).some((r) => !validRule(r))
                        }
                        onClick={() =>
                          change("save", {
                            policy: { ...draft, enabled: false },
                          })
                        }
                      >
                        Save settings
                      </button>
                    </>
                  )}
                </div>
              </>
            )}
          </>
        )}
      </div>
    </section>
  );
}
