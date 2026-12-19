import { KamiruIcon } from "./brand";
import { useEffect, useState, useRef } from "react";
import {
  Archive,
  Check,
  CircleStop,
  FileVideo,
  HardDrive,
  Play,
  Puzzle,
  RefreshCw,
  RotateCcw,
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
  PackageIntegrity,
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
  fileSha256: string;
  id: string;
};
type Quality = "main" | "adaptive" | "low";
type Policy = {
  enabled: boolean;
  audio: boolean;
  cameras: string[];
  archive: boolean;
  hours: number;
  rolling: boolean;
  rules: Record<string, Rule>;
  quality?: Record<string, Quality>;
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
  const changed = cams.filter(
    (c) =>
      after.cameras.includes(c.id) &&
      (before.quality?.[c.id] ?? "main") !== (after.quality?.[c.id] ?? "main"),
  );
  if (changed.length)
    messages.push(
      "Change recording quality for " +
        changed.map((c) => "“" + c.name + "”").join(", ") +
        "? Active recordings on these cameras will restart briefly. Existing clips stay unchanged." +
        (changed.some((c) => (after.quality?.[c.id] ?? "main") !== "main")
          ? " The smaller stream records less detail."
          : ""),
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
  profiles?: Record<string, number>;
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
  const [recordingError, recordingFailed] = useState(false);
  const entries = useRef<HTMLDivElement>(null);
  const [repos, setRepos] = useState<string[]>();
  const [url, setUrl] = useState("");
  const [checking, look] = useState(false);
  const [remote, result] = useState<{
    pack: Bundle;
    raw: string;
    source: string;
  }>();
  const [approved, approve] = useState("");
  async function github(source: string, secret?: string) {
    look(true);
    approve("");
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
        else if (v.pack?.id === "effishen.recording" && !drivers)
          result({ ...v, source });
        else if (v.pack?.manifest?.packageType === mode)
          registry.select({ ...v, source });
        else
          fail(
            drivers
              ? "Open Plugins to install this package."
              : "Open Drivers to install this package.",
          );
      }
    } catch {
      fail(
        "No compatible release found. Check the repository, access and connection.",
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
      recordingFailed(false);
      if (v.installed && library) {
        const s = await api("recordings", { op: "status" });
        if (sequence.current === n) setStorage(s);
      }
    } catch {
      if (sequence.current === n) recordingFailed(true);
    }
  }
  useEffect(() => {
    if (busy || drivers) return;
    refresh();
    const timer = window.setInterval(() => {
      if (!document.hidden) refresh();
    }, 5000);
    return () => {
      sequence.current++;
      window.clearInterval(timer);
    };
  }, [busy, drivers]);
  function tab(next: Page) {
    registry.clear();
    setPreview(undefined);
    result(undefined);
    authorize("");
    go(next);
    approve("");
    fail("");
    tell("");
  }
  async function change(action: Action, extra: object = {}, stay = false) {
    if (action === "save" && info && "policy" in extra) {
      const policy = extra.policy as Policy;
      const quality = Object.fromEntries(
        Object.entries(policy.quality ?? {}).filter(
          ([id, mode]) =>
            mode !== "main" &&
            policy.cameras.includes(id) &&
            cams.some((c) => c.id === id && c.profiles.length > 1),
        ),
      );
      extra = { ...extra, policy: { ...policy, quality } };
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
      approve("");
      recordingFailed(false);
      if (!v.installed) setStorage(undefined);
      setPreview(undefined);
      if (!stay && !library) {
        go("Installed");
        registry.focus(v.installed ? "effishen.recording" : "");
      }
      tell(
        {
          save: "Settings saved",
          install: "Recording installed",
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
    approve("");
    setPreview(undefined);
    result(undefined);
    registry.clear();
    if (!f) return;
    setBusy(true);
    fail("");
    try {
      if (f.size > 524288) throw Error();
      const raw = await f.text();
      const pack = await api("extensions", { action: "preview", package: raw });
      const recording = pack.id === "effishen.recording";
      if ((recording ? "plugin" : pack.manifest.packageType) !== mode) {
        fail(
          drivers
            ? "Open Plugins to install this package."
            : "Open Drivers to install this package.",
        );
        return;
      }
      if (recording) setPreview({ pack, raw });
      else registry.select({ pack, raw, source: "File from your computer" });
    } catch {
      fail(
        "Could not open this package. Check the file, checksum and compatibility with this version of Core.",
      );
    } finally {
      setBusy(false);
    }
  }
  function candidate(pack: Bundle, raw?: string, source?: string) {
    const current = info?.installed?.digest === pack.digest;
    return (
      <div key={pack.fileSha256} className="plugbox">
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
        <PackageIntegrity
          hash={pack.fileSha256}
          source={
            current
              ? undefined
              : (source ??
                (raw ? "File from your computer" : "Server updates folder"))
          }
        />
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
        {!current && (
          <label className="plugline">
            <input
              type="checkbox"
              checked={approved === pack.fileSha256}
              onChange={(e) => approve(e.target.checked ? pack.fileSha256 : "")}
            />
            I trust this source and approve Recording access
          </label>
        )}
        <button
          className="primary"
          disabled={busy || !info || current || approved !== pack.fileSha256}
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
  const loadingRecording = !drivers && !info && !recordingError;
  const installedCount =
    registry.loaded && !registry.fault && !recordingError && (drivers || info)
      ? registry.items.length + Number(!!installed)
      : undefined;
  useEffect(() => {
    // Open a specific entry once when returning from Coverage or an install.
    // A periodic status refresh must never move the operator's focus.
    if (page !== "Installed" || !registry.target || !entries.current) return;
    const el = Array.from(
      entries.current.querySelectorAll<HTMLElement>("[data-extension]"),
    ).find((row) => row.dataset.extension === registry.target);
    if (!el) return;
    el.focus({ preventScroll: true });
    el.scrollIntoView({ block: "nearest" });
    registry.focus("");
  }, [page, registry.target, registry.focus, registry.items, installed]);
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
          <div className="package-heading">
            <h2>{title}</h2>
            {installedCount !== undefined && (
              <span>{installedCount} installed</span>
            )}
          </div>
          <p>
            {drivers
              ? "Assign a driver to the cameras that need its extra features."
              : "Manage installed plugins here. Use Recordings and Intelligence for everyday tasks."}
          </p>
          <nav aria-label={title}>
            {tabs.map((t) => (
              <button
                key={t}
                aria-current={page === t ? "page" : undefined}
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
        {recordingError && (
          <p role="alert">
            Could not refresh Recording status. KamiruCho will try again.
          </p>
        )}
        {loadingRecording && <p role="status">Checking Recording…</p>}
        {!library && !registry.loaded && !registry.fault && (
          <p role="status">
            {drivers ? "Checking drivers…" : "Checking other plugins…"}
          </p>
        )}
        {page === "Assignments" && (
          <>
            <Assignments
              cams={cams}
              registry={registry}
              busy={busy}
              recording={installed ? info?.policy.cameras : undefined}
              setRecording={(cameras) =>
                info &&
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
            <button
              disabled={busy || registry.busy}
              onClick={() => tab("Installed")}
            >
              Back to Installed
            </button>
          </>
        )}
        {page === "Installed" && (installed || registry.items.length > 0) && (
          <div
            className="installed-list"
            role="region"
            aria-label={drivers ? "Installed drivers" : "Installed plugins"}
            ref={entries}
          >
            {installed && info && (
              <article
                className="extension"
                data-extension="effishen.recording"
                aria-label="Recording plugin"
                tabIndex={-1}
              >
                <div className="plugtitle">
                  <div className="plugicon">
                    <FileVideo />
                  </div>
                  <div>
                    <h2>Recording</h2>
                    <small>{installed.version} · effishen</small>
                  </div>
                  <span className={"badge " + (running ? "on" : "")}>
                    {running ? "Enabled" : "Disabled"}
                  </span>
                </div>
                <p className="package-summary">
                  Save video and optional audio, review clips on the timeline
                  and archive recordings.
                </p>
                <small className="assignment-count">
                  {info.policy.cameras.length} of {cams.length} cameras assigned
                </small>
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
              </article>
            )}

            {registry.items.map((item) => (
              <Extension
                key={item.pack.manifest.id + ":" + item.revision}
                item={item}
                cams={cams}
                registry={registry}
                assign={() => {
                  registry.focus(item.pack.manifest.id);
                  tab("Assignments");
                }}
              />
            ))}
          </div>
        )}
        {((page === "Installed" && installedCount === 0) ||
          (page === "Recordings" && info && !installed)) && (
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
                : "Choose a package from this server or add one from your computer."}
            </p>
            <button
              className="primary"
              onClick={() => (library ? nav.go("plugins") : tab("Discover"))}
            >
              {library ? "Open Plugins" : "Discover " + title.toLowerCase()}
            </button>
          </div>
        )}
        {page === "Discover" && (
          <>
            <h2>Available on this server</h2>
            <p>
              Core checks each file in the updates folder for damage and
              compatibility.
            </p>
            {registry.discovering && (
              <p role="status">Checking local packages…</p>
            )}
            {!registry.discovering &&
              !registry.fault &&
              (drivers || (info && !info.available.length)) &&
              !registry.available.length && (
                <p>
                  No compatible packages found. Use Add to select a package.
                </p>
              )}
            {!drivers && info?.available.map((p) => candidate(p))}
            {registry.available.map((pack) => (
              <Candidate
                key={pack.fileSha256}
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
            <h2>Add a package</h2>
            <p>
              Select a .kcp file from a source you trust. Core checks its
              checksum, API and requested permissions before installation.
            </p>
            <input
              type="file"
              accept=".kcp"
              aria-label={drivers ? "Driver package" : "Plugin package"}
              onChange={(e) => upload(e.target.files?.[0])}
            />
            {preview && candidate(preview.pack, preview.raw)}
            <p>Or check a GitHub repository for releases.</p>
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
                Limit access to this repository. Core uses the token for this
                check only.
              </p>
            </details>
            <button
              disabled={
                checking ||
                !/^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/?$/.test(url.trim())
              }
              onClick={() => github(url.trim().replace(/\/$/, ""), credential)}
            >
              Check GitHub package
            </button>
          </>
        )}
        {page === "Updates" && (
          <>
            {registry.items.map((v) => (
              <section className="plugbox extension" key={v.pack.manifest.id}>
                <h2>{label(v.pack)}</h2>
                <p>
                  Installed {v.pack.manifest.version} · Review changes before
                  applying an update.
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
                    <Details
                      pack={v.previous}
                      older={v.pack}
                      source="Previous installation"
                    />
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
                      key={pack.fileSha256}
                      registry={registry}
                      remote={{ pack }}
                      done={done}
                    />
                  ))}
              </section>
            ))}
            {!drivers && info && (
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
        {checking && <p>Checking GitHub for packages…</p>}
        {["Discover", "Add", "Updates"].includes(page) && registry.remote && (
          <Candidate
            key={registry.remote.pack.fileSha256}
            registry={registry}
            remote={registry.remote}
            done={done}
          />
        )}
        {["Discover", "Add", "Updates"].includes(page) &&
          remote &&
          (remote.pack.digest === installed?.digest ? (
            <p>The package matches the installed version.</p>
          ) : (
            candidate(remote.pack, remote.raw, remote.source)
          ))}
        {page === "Recordings" && info && draft && installed && (
          <>
            <div className="plugtitle">
              <div className="plugicon">
                <FileVideo />
              </div>
              <div>
                <h2>Recording</h2>
                <small>{installed.version} · effishen</small>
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
              <p role="alert">{storage.faults} clips need archive attention.</p>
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
                    <KamiruIcon />
                    {c.name}
                    <small
                      className={
                        info.streams[c.id] === "Recording" ? "recactive" : ""
                      }
                    >
                      {info.streams[c.id] || "Off"}
                    </small>
                  </label>
                  <ClipProgress save={info.saves?.[c.id]} />
                  {draft.cameras.includes(c.id) && c.profiles.length > 1 && (
                    <div className="record-quality">
                      <label>
                        Recording quality
                        <select
                          aria-label={"Recording quality for " + c.name}
                          value={draft.quality?.[c.id] ?? "main"}
                          onChange={(e) =>
                            update({
                              quality: {
                                ...draft.quality,
                                [c.id]: e.target.value as Quality,
                              },
                            })
                          }
                        >
                          <option value="main">Main stream</option>
                          <option value="adaptive">Adaptive</option>
                          <option value="low">Low bandwidth</option>
                        </select>
                      </label>
                      <small>
                        {draft.quality?.[c.id] === "adaptive"
                          ? "Use the main stream first. If it drops, save the smaller stream until the main stream is stable again. Switching can leave a brief gap."
                          : draft.quality?.[c.id] === "low"
                            ? "Share the smaller stream with Auto live view and Intelligence to reduce Wi-Fi traffic. Clips have less detail."
                            : "Keep the main stream for maximum detail. A slow connection can leave gaps."}
                      </small>
                      {info.profiles?.[c.id] && (
                        <small className="record-source">
                          {info.streams[c.id] === "Recording"
                            ? "Recording from "
                            : "Selected source · "}
                          {info.profiles[c.id] === 1 ? "main" : "low bandwidth"}
                          {" · " + c.profiles[info.profiles[c.id] - 1]}
                        </small>
                      )}
                    </div>
                  )}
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
      </div>
    </section>
  );
}
