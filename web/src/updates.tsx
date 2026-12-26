import { useEffect, useRef, useState } from "react";
import { ArrowUpCircle, CheckCircle2, ExternalLink, RefreshCw, RotateCw, TriangleAlert } from "lucide-react";
import { api } from "./live";
import { useNav } from "./navigation";
import "./updates.css";

type Status = {
  version: string;
  mode: "manual" | "user" | "system";
  enabled: boolean;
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
  source: "Checking the source",
  verify: "Verifying the release archive",
  build: "Building KamiruCho",
  web: "Building the web app",
  test: "Checking your settings and the new build",
  restart: "Restarting KamiruCho",
};
const issues: Record<string, string> = {
  busy: "The launcher is busy. Wait for it to finish, then check again.",
  checkout: "Check that the official KamiruCho checkout is on main with no local changes.",
  network: "Could not fetch the source. Check the server’s connection to GitHub.",
  mismatch: "The source and the selected release don’t match. Wait for publication to finish and check again.",
  dependencies: "Run ./kamirucho.sh doctor --fix on the server to check the build tools.",
  failed: "The update did not finish. Check the running version and use the launcher to review the installation.",
  changed: "The running app or checkout changed. Check again before you update.",
};
function moment(seconds: number) {
  return new Date(seconds * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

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
      restart ? "Switch to " + available + "?" : "Prepare " + available + "?",
      restart
        ? "KamiruCho will verify the update first. A restart briefly stops viewing and recording. Everyone will need to sign in again."
        : "KamiruCho will download, verify and build this release. Viewing and recording continue until you restart.",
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
    (message ? "Check the update" : prepared ? "Ready to restart" :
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
        <button disabled={busy || running} className={canApply ? "" : "primary"} onClick={check}>
          <RefreshCw />{checking ? "Checking…" : "Check for updates"}
        </button>
      </div>
      <dl className="update-versions">
        <div><dt>Running</dt><dd>{status?.version ?? version}</dd></div>
        <div><dt>Latest release</dt><dd>{available ?
          <a target="_blank" rel="noopener noreferrer" href={"https://github.com/effishen/KamiruCho/releases/tag/v" + encodeURIComponent(available)}>
            {available}<ExternalLink aria-label="Release notes" /></a> : "Not checked"}</dd></div>
        <div><dt>Prepared</dt><dd>{status?.prepared || "None"}</dd></div>
      </dl>
      {message && <p role="alert">{message}</p>}
      {stale ? <button className="primary" onClick={() => location.reload()}>Reload KamiruCho</button> :
        running ? (
          <div className="update-running" role="status">
            <progress aria-label={heading} />
            <p>{phase === "restart" ? "Waiting for the server to come back. Sign in again when it’s ready."
              : "You can leave this page. The update will continue on the server."}</p>
          </div>
        ) : status && !status.enabled ? (
          <div className="update-note">
            <h3>Enable web updates</h3>
            {status.mode === "system" ? (
              <p>Switch the service to your Linux account. As the original installer, open a separate server terminal and run <code>./kamirucho.sh --use-my-account</code> in the KamiruCho checkout. This restarts the service and briefly stops recording.</p>
            ) : (
              <>
                <p>Check that you own the KamiruCho checkout and launcher. Only your account should have write access to them.</p>
                <p>{status.mode === "user" ?
                  <>If you moved the checkout, run <code>./kamirucho.sh --use-my-account</code> there from a separate server terminal.</> :
                  "Start the app with the current launcher from your KamiruCho checkout."}</p>
              </>
            )}
          </div>
        ) : canApply ? (
          <div className="update-note">
            <h3>{prepared ? "Switch to the new version" : "Choose when to restart"}</h3>
            <p>{!prepared && "Prepare the update while your cameras keep running. "}A restart briefly stops viewing and recording and signs everyone out.</p>
            <p>{status!.recordings} {status!.recordings === 1 ? "camera" : "cameras"} recording · {status!.sessions} active {status!.sessions === 1 ? "session" : "sessions"}</p>
            <div className="update-actions">
              {!prepared && <button className="primary" disabled={busy} onClick={() => install(false)}>Prepare update</button>}
              <button className={prepared ? "primary" : ""} disabled={busy} onClick={() => install(true)}>
                <RotateCw />{prepared ? "Restart now" : "Update and restart"}
              </button>
            </div>
          </div>
        ) : status?.newer && !message && !busy && <p>Check again to confirm the release before you install it.</p>}
    </section>
  );
}
