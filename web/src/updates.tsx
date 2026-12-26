import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { ArrowUpCircle, CheckCircle2, Download, ExternalLink, Info, RefreshCw, RotateCw, TriangleAlert } from "lucide-react";
import { api } from "./live";
import { useNav } from "./navigation";
import "./updates.css";

type Status = {
  version: string;
  mode: "manual" | "user" | "system";
  enabled: boolean;
  blocked?: string;
  automaticRestart?: boolean;
  phase: string;
  available?: string;
  newer: boolean;
  prepared?: string;
  checked?: number;
  ticket?: string;
  recordings: number;
  sessions: number;
};
const stages: Record<string, string> = {
  starting: "Starting the update",
  source: "Checking for changes on GitHub",
  verify: "Checking the download",
  build: "Building KamiruCho",
  web: "Building the web app",
  test: "Checking that your settings work with the update",
  restart: "Restarting KamiruCho",
};
const issues: Record<string, string> = {
  busy: "The launcher is busy. Wait for it to finish, then check again.",
  checkout: "Use the official KamiruCho folder on the main branch. Save any local changes elsewhere before you try again.",
  network: "Could not download the update. Check the server’s connection to GitHub.",
  mismatch: "The download doesn’t match the selected release. Wait a few minutes, then check for updates again.",
  dependencies: "Run ./kamirucho.sh doctor --fix on the server to check the build tools.",
  failed: "The update did not finish. Check the running version and use the launcher to review the installation.",
  changed: "The running app or checkout changed. Check again before you update.",
};
function moment(seconds: number) {
  return new Date(seconds * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

// A separate button keeps opening help independent of the action it describes.
function InfoTip({ label, children }: { label: string; children: string }) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLSpanElement>(null);
  const note = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    if (!open) return;
    const wrapper = anchor.current!, panel = note.current!;
    function position() {
      const rect = wrapper.getBoundingClientRect();
      if (rect.bottom <= 0 || rect.top >= innerHeight) {
        setOpen(false);
        return;
      }
      // Leave the other info buttons in the group accessible when rows stack.
      const group = wrapper.closest(".update-versions, .update-actions");
      const bounds = group?.getBoundingClientRect() ?? rect;
      const height = panel.scrollHeight + 2;
      const room = (box: DOMRect) => Math.max(box.top, innerHeight - box.bottom) - 16;
      const box = room(bounds) >= height ? bounds : rect;
      const above = box.top - 16, below = innerHeight - box.bottom - 16;
      const up = above >= height ? group?.classList.contains("update-actions") || below < height : above > below;
      panel.style.maxHeight = (up ? above : below) + "px";
      const left = rect.left + (rect.width - panel.offsetWidth) / 2;
      panel.style.left = Math.max(10, Math.min(left, innerWidth - panel.offsetWidth - 10)) + "px";
      panel.style.top = (up ? box.top - panel.offsetHeight - 6 : box.bottom + 6) + "px";
    }
    function outside(event: Event) {
      if (!wrapper.contains(event.target as Node)) setOpen(false);
    }
    function escape(event: KeyboardEvent) {
      if (event.key === "Escape") setOpen(false);
    }
    position();
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("focusin", outside);
    document.addEventListener("keydown", escape);
    document.addEventListener("scroll", position, true);
    window.addEventListener("resize", position);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("focusin", outside);
      document.removeEventListener("keydown", escape);
      document.removeEventListener("scroll", position, true);
      window.removeEventListener("resize", position);
    };
  }, [open]);
  return (
    <span className="update-help" ref={anchor}>
      <button type="button" aria-label={"About " + label} aria-expanded={open} aria-controls={id}
        aria-describedby={open ? id : undefined} onClick={() => setOpen(value => !value)}>
        <Info aria-hidden />
      </button>
      <span id={id} role="note" ref={note} hidden={!open}>{children}</span>
    </span>
  );
}

const fixes: Record<string, [string, string]> = {
  folder_writable: ["Other accounts can change the KamiruCho folder.", "chmod go-w ."],
  file_writable: ["Other accounts can change the launcher.", "chmod go-w kamirucho.sh"],
  both_writable: ["Other accounts can change the KamiruCho folder and launcher.", "chmod go-w . kamirucho.sh"],
  not_executable: ["Your Linux account cannot run the launcher.", "chmod u+x kamirucho.sh"],
};
function EnableUpdates({ status }: { status: Status }) {
  const reason = status.blocked || "";
  const fix = fixes[reason];
  if (fix) return (
    <>
      <p>{fix[0]} If this is your private copy, open a terminal in the KamiruCho folder and run this command as the original installer.</p>
      <code className="update-command">{fix[1]}</code>
      <p>Then select <b>Check for updates</b> again.</p>
    </>
  );
  if (reason === "root") return <p>KamiruCho is running as root. Start it with the Linux account that installed it.</p>;
  if (reason === "file_owner" || reason === "folder_owner") return (
    <p>KamiruCho runs under a different Linux account from the owner of {reason === "file_owner" ? "kamirucho.sh" : "the KamiruCho folder"}. Run the app and launcher under the same account. Use <code>ls -ld . kamirucho.sh</code> in that folder to check both owners.</p>
  );
  const reasonText = {
    missing: "KamiruCho can’t find the launcher at its saved location.",
    invalid_path: "The launcher must be a regular file named kamirucho.sh. Open the original folder, without a shortcut or symbolic link.",
    access: "The Linux account running KamiruCho cannot access the launcher. Check the folder permissions.",
    no_launcher: "KamiruCho started without a link to the launcher.",
    service_account: "The service still uses the separate kamirucho account.",
  }[status.mode === "system" ? "service_account" : reason];
  return (
    <>
      <p>{reasonText || "KamiruCho can’t verify the launcher."}</p>
      {status.mode === "manual" ? <p>Start KamiruCho from its folder with <code>./kamirucho.sh</code> as the original installer.</p> :
        <><p>From a separate server terminal, open the KamiruCho folder as the original installer. Run this command to {status.mode === "system" ? "switch to your Linux account" : "register the current folder if it moved"}. A restart briefly pauses recording.</p>
        <code className="update-command">./kamirucho.sh --use-my-account</code></>}
    </>
  );
}

const interruption = "Restarting briefly pauses live view and recording. Everyone must sign in again.";

export function Updates({ version }: { version: string }) {
  const { ask } = useNav();
  const [status, show] = useState<Status>();
  const [error, warn] = useState("");
  const [busy, setBusy] = useState(false);
  const [checking, setChecking] = useState(false);
  const sequence = useRef(0);
  const phase = status?.phase || "";
  const running = Boolean(stages[phase]);
  const message = error || issues[phase];
  const available = status?.available;
  const prepared = Boolean(status?.newer && status?.prepared === available);
  const canApply = !!(status?.enabled && status.ticket && status.newer && !message && !running);
  const stale = version !== (status?.version ?? version);
  useEffect(() => {
    if (busy) return;
    let closed = false, timer = 0;
    async function poll() {
      const id = ++sequence.current;
      let delay = 12000;
      try {
        const next: Status = await api("updates");
        if (closed || sequence.current !== id) return;
        show(next);
        if (stages[next.phase]) delay = 1200;
        warn((old) => old.startsWith("Connection lost") ? "" : old);
      } catch {
        if (closed || sequence.current !== id) return;
        warn("Connection lost. Checking the server again…");
        delay = 3000;
      }
      if (!closed) timer = window.setTimeout(poll, delay);
    }
    void poll();
    return () => { closed = true; clearTimeout(timer); };
  }, [busy]);

  async function check() {
    sequence.current++;
    setBusy(true);
    setChecking(true);
    warn("");
    try {
      show(await api("updates", {}));
    } catch {
      warn("Could not check GitHub. Check the server’s internet connection and try again.");
    } finally {
      setBusy(false);
      setChecking(false);
    }
  }
  async function install(restart: boolean) {
    if (!canApply || busy || !status) return;
    const action = restart ? (prepared ? "Restart now" : "Update and restart") : "Prepare update";
    if (!(await ask(
      !restart ? "Prepare " + available + " for later?" :
        prepared ? "Restart KamiruCho now?" : "Update to " + available + " and restart automatically?",
      !restart
        ? "Live view and recording will continue. Come back to Updates and select Restart now when you’re ready to switch."
        : (prepared ? "KamiruCho will switch to " + available + ". " : "KamiruCho will restart as soon as the update is ready. ") + interruption,
      action,
    ))) return;
    sequence.current++;
    setBusy(true);
    warn("");
    try {
      show(await api("updates/apply", { ticket: status.ticket, action: restart ? "restart" : "prepare" }));
    } catch {
      warn("Could not confirm the request. Check the current status before you try again.");
    } finally {
      setBusy(false);
    }
  }

  const heading = checking ? "Checking GitHub…" : stages[phase] ||
    (message ? "Update needs attention" : prepared ? "Ready to restart" :
    status?.newer ? "Update available" : available ? "KamiruCho is up to date" : "KamiruCho");
  return (
    <section className="core-updates" aria-label="KamiruCho updates">
      <div className="update-head">
        <div className="update-icon" aria-hidden>
          {message ? <TriangleAlert /> : prepared || (available && !status?.newer) ? <CheckCircle2 /> : <ArrowUpCircle />}
        </div>
        <div aria-live="polite">
          <h2>{heading}</h2>
          <p>{status?.checked ? "Last checked " + moment(status.checked) : "Check GitHub for a new release."}</p>
        </div>
        <div className="update-control">
          <button disabled={busy || running} className={canApply ? "" : "primary"} onClick={check}>
            <RefreshCw />{checking ? "Checking…" : "Check for updates"}
          </button>
          <InfoTip label="Check for updates">Checks GitHub for a newer version. Nothing is installed and recording continues.</InfoTip>
        </div>
      </div>
      <dl className="update-versions">
        <div><dt>Running <InfoTip label="Running">The version your server is using now. Preparing an update leaves this version running.</InfoTip></dt><dd>{status?.version ?? version}</dd></div>
        <div><dt>Latest release <InfoTip label="Latest release">The newest version found on GitHub at the last check. Select the version number to read the release notes in a new tab.</InfoTip></dt><dd>{available ?
          <a target="_blank" rel="noopener noreferrer" href={"https://github.com/effishen/KamiruCho/releases/tag/v" + encodeURIComponent(available)}>
            {available}<ExternalLink aria-label="Release notes" /></a> : "Not checked"}</dd></div>
        <div><dt>Prepared <InfoTip label="Prepared">An update built on this server and ready to use. Select Restart now to switch to it.</InfoTip></dt><dd>{status?.prepared || "None"}</dd></div>
      </dl>
      {message && <p role="alert">{message}</p>}
      {stale ? <button className="primary" onClick={() => location.reload()}>Reload KamiruCho</button> :
        running ? (
          <div className="update-running" role="status">
            <progress aria-label={heading} />
            <p>{phase === "restart" ? "Waiting for the server to come back. Sign in again when it’s ready."
              : status?.automaticRestart ? "KamiruCho will restart automatically when the update is ready. " + interruption
              : "Recording continues. You can leave this page and come back to restart KamiruCho later."}</p>
          </div>
        ) : status && !status.enabled ? (
          <div className="update-note">
            <div className="update-label">
              <h3>Enable web updates</h3>
              <InfoTip label="web updates">Checking for releases still works. To update from a separate server terminal, run ./kamirucho.sh in the KamiruCho folder and choose 3 → 3. This restarts the app if needed.</InfoTip>
            </div>
            <EnableUpdates status={status} />
          </div>
        ) : canApply ? (
          <div className="update-note">
            <h3>{prepared ? "Restart to use " + available : "When should KamiruCho restart?"}</h3>
            <div className="update-actions">
              {!prepared && <div>
                <div className="update-control">
                  <button className="primary" disabled={busy} onClick={() => install(false)}><Download />Prepare update</button>
                  <InfoTip label="Prepare update">KamiruCho downloads, checks and builds the update in the background. Recording continues. Return here and select Restart now when you’re ready.</InfoTip>
                </div>
                <p>You choose when to restart.</p>
              </div>}
              <div>
                <div className="update-control">
                  <button className={prepared ? "primary" : ""} disabled={busy} onClick={() => install(true)}>
                    <RotateCw />{prepared ? "Restart now" : "Update and restart"}
                  </button>
                  {prepared ?
                    <InfoTip label="Restart now">Switches to the prepared version. Only KamiruCho restarts. Recording pauses briefly and everyone must sign in again.</InfoTip> :
                    <InfoTip label="Update and restart">KamiruCho downloads, checks and builds the update, then restarts automatically. Recording pauses briefly during the restart. You can leave this page.</InfoTip>}
                </div>
                <p>{prepared ? "Recording continues until you restart." : "Restarts automatically when ready."}</p>
              </div>
            </div>
            <div className="update-impact">
              <div>{status!.recordings} {status!.recordings === 1 ? "camera" : "cameras"} recording · {status!.sessions} active {status!.sessions === 1 ? "session" : "sessions"}</div>
              <p>{interruption}</p>
            </div>
          </div>
        ) : status?.newer && !message && !busy && <p>Select <b>Check for updates</b> again to confirm the version before you continue.</p>}
    </section>
  );
}
