import { useEffect, useRef, useState } from "react";
import { Download, ExternalLink, RefreshCw } from "lucide-react";
import { useNav } from "./navigation";
import type { Cam } from "./live";

const verdicts = {
  match: "Matches latest published build",
  newer: "Newer build published",
  ahead: "Camera is ahead of this listing",
  unverified: "Could not confirm a match",
  region: "No listing for this camera’s region",
  ambiguous: "Could not verify this listing",
  hardware: "Hardware revision unavailable",
};

export type Release = {
  result: keyof typeof verdicts;
  checkedAt: number;
  installed?: string;
  changed: boolean;
  hardware?: string;
  region?: string;
  variant?: string;
  latest?: string;
  published?: string;
  source?: string;
  ticket?: string;
  expired?: boolean;
  previousDriver?: boolean;
};

const problems: Record<number, string> = {
  403: "Check your driver permissions and camera assignments.",
  409: "The camera or driver is busy or changed. Check again.",
  412: "The camera identity or region could not be confirmed.",
  422: "The camera refused its local ONVIF login. Check the saved account.",
  424: "TP-Link’s release page could not be reached. Check the server’s internet connection.",
  429: "Other checks are in progress. Try again in a moment.",
  502: "Could not read the camera. Check its local connection.",
  503: "The Tapo driver is unavailable.",
  504: "The check timed out.",
};

export function FirmwareNotice() {
  return (
    <p className="firmware-notice">
      KamiruCho reads the camera locally and checks its model and hardware
      revision on TP-Link’s website. Only this server needs internet access.
      Nothing is installed.
    </p>
  );
}

type Attempt = { release?: Release; error?: string };

async function send(path: string, body: object) {
  const response = await fetch("/api/tapo/" + path, {
    method: "POST",
    headers: { "X-Kamiru": "1", "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (response.status === 401) location.reload();
  return response;
}

export function useFirmwareChecks() {
  const nav = useNav();
  const [attempts, set] = useState<Record<string, Attempt>>({});
  const [active, show] = useState("");
  const [progress, say] = useState("");
  const running = useRef(false);
  const stopped = useRef(false);
  useEffect(
    () => () => {
      stopped.current = true;
    },
    [],
  );

  async function start(cams: Cam[]) {
    if (running.current || !cams.length) return;
    running.current = true;
    stopped.current = false;
    try {
      const batch = cams.length > 1;
      if (
        batch &&
        !(await nav.ask(
          "Check firmware for " + cams.length + " cameras?",
          "Read each camera once using its local account. KamiruCho will request public release pages from TP-Link using the model and hardware revision. No camera login details, serial numbers or recordings are sent. This does not install firmware.",
          "Check all",
        ))
      )
        return;
      let completed = 0,
        newer = 0,
        unknown = 0;
      say("");
      for (const cam of cams) {
        if (stopped.current) break;
        show(cam.id);
        if (batch)
          say(
            "Checking " +
              (completed + 1) +
              " of " +
              cams.length +
              " · " +
              cam.name,
          );
        let attempt: Attempt;
        try {
          const response = await send(cam.id, {
            action: "firmware",
            confirm: true,
          });
          if (!response.ok)
            throw Error(
              problems[response.status] || "The check did not finish.",
            );
          const report: Release = await response.json();
          if (report.result === "newer") newer++;
          else if (!["match", "ahead"].includes(report.result)) unknown++;
          attempt = { release: report };
        } catch (e) {
          unknown++;
          attempt = {
            error:
              e instanceof Error && !(e instanceof TypeError)
                ? e.message
                : "Lost contact with KamiruCho. Check the connection.",
          };
        }
        completed++;
        set((current) => ({
          ...current,
          [cam.id]: { release: current[cam.id]?.release, ...attempt },
        }));
      }
      if (batch)
        say(
          completed +
            " of " +
            cams.length +
            " checked · " +
            newer +
            " newer · " +
            unknown +
            " inconclusive",
        );
    } finally {
      show("");
      running.current = false;
    }
  }
  return { attempts, active, start, progress };
}

type Checks = ReturnType<typeof useFirmwareChecks>;

export function AllChecks({
  cameras,
  checks,
  loading,
}: {
  cameras: Cam[];
  checks: Checks;
  loading: boolean;
}) {
  return (
    <div className="firmware-all">
      <FirmwareNotice />
      {cameras.length > 1 && (
        <button
          type="button"
          onClick={() => checks.start(cameras)}
          disabled={loading || !!checks.active}
        >
          <RefreshCw aria-hidden="true" />
          Check all firmware
        </button>
      )}
      {checks.progress && <small role="status">{checks.progress}</small>}
    </div>
  );
}

function Archive({ report, cam }: { report: Release; cam: Cam }) {
  const nav = useNav();
  const [busy, work] = useState(false);
  const [error, fail] = useState("");
  const [sum, show] = useState("");
  async function download() {
    if (
      busy ||
      !report.ticket ||
      !(await nav.ask(
        "Download firmware for " + cam.name + "?",
        "Save the ZIP linked by TP-Link for " +
          cam.model +
          " V" +
          report.hardware +
          " (" +
          report.variant +
          "), " +
          report.latest +
          ". Check its authenticity with TP-Link before use. KamiruCho cannot verify the camera firmware signature or install the file.",
        "Download ZIP",
      ))
    )
      return;
    work(true);
    fail("");
    show("");
    try {
      const response = await send(cam.id + "/firmware", {
        ticket: report.ticket,
        confirm: true,
      });
      if (!response.ok) {
        fail(
          response.status === 412
            ? "This link expired or changed. Check firmware again."
            : "Could not retrieve the firmware archive from TP-Link.",
        );
        return;
      }
      const data = await response.arrayBuffer();
      const bytes = new Uint8Array(await crypto.subtle.digest("SHA-256", data));
      const digest = Array.from(bytes, (b) =>
        b.toString(16).padStart(2, "0"),
      ).join("");
      if (digest !== response.headers.get("x-content-sha256")) throw Error();
      const anchor = document.createElement("a");
      anchor.href = URL.createObjectURL(
        new Blob([data], { type: "application/zip" }),
      );
      anchor.download =
        (
          "Tapo-" +
          cam.model +
          "-V" +
          report.hardware +
          "-" +
          report.variant +
          "-" +
          report.latest
        ).replace(/[^A-Za-z0-9._-]/g, "-") + ".zip";
      anchor.click();
      window.setTimeout(() => URL.revokeObjectURL(anchor.href), 60000);
      show(digest);
    } catch {
      fail("Could not verify the transfer. No file was saved.");
    } finally {
      work(false);
    }
  }
  return (
    <>
      <button type="button" onClick={download} disabled={busy}>
        <Download aria-hidden="true" />
        {busy ? "Downloading…" : "Download firmware ZIP"}
      </button>
      {error && <small role="alert">{error}</small>}
      {sum && <small role="status">Downloaded ZIP · SHA-256 {sum}</small>}
    </>
  );
}

export function FirmwareCheck({
  cam,
  checks,
  saved,
  busy,
  compact = false,
}: {
  cam: Cam;
  checks: Checks;
  saved?: Release;
  busy?: boolean;
  compact?: boolean;
}) {
  const attempt = checks.attempts[cam.id];
  const report = attempt?.release ?? saved;
  const pending = checks.active === cam.id;
  return (
    <section
      className={"camera-firmware" + (compact ? " compact" : "")}
      aria-label={"Firmware for " + cam.name}
    >
      {!compact && (
        <>
          <h3>Camera firmware</h3>
          <FirmwareNotice />
        </>
      )}
      <div className="firmware-check">
        <button
          type="button"
          aria-label={compact ? "Check firmware for " + cam.name : undefined}
          disabled={busy || !!checks.active}
          onClick={() => checks.start([cam])}
        >
          <RefreshCw aria-hidden="true" />
          {pending ? "Checking…" : "Check firmware"}
        </button>
        {!report && !pending && !attempt?.error && <small>No checks yet</small>}
      </div>
      {attempt?.error && !pending && (
        <small role="alert">{attempt.error}</small>
      )}
      {report && (
        <details
          key={report.checkedAt}
          open={!compact || report.result === "newer"}
          className="firmware-result"
          data-result={report.result}
        >
          <summary>
            {report.previousDriver
              ? "Previous driver · "
              : attempt?.error && "Previous check · "}
            {verdicts[report.result]}
            {report.latest && <span> · {report.latest}</span>}
            <small>
              {report.variant && report.variant + " listing · "}
              Checked{" "}
              {new Date(report.checkedAt * 1000).toLocaleString(undefined, {
                dateStyle: "medium",
                timeStyle: "short",
              })}
            </small>
          </summary>
          <dl>
            <dt>Camera</dt>
            <dd>
              {cam.model}
              {report.hardware && " V" + report.hardware} ·{" "}
              {report.region || "Region unreported"}
            </dd>
            <dt>Installed</dt>
            <dd>{report.installed || "Version unavailable"}</dd>
            {report.latest && (
              <>
                <dt>Published</dt>
                <dd>
                  {report.latest} · {report.variant} · {report.published}
                </dd>
              </>
            )}
          </dl>
          {report.changed && (
            <p>
              The version has changed since registration. Use Refresh
              capabilities to update the saved camera details.
            </p>
          )}
          {report.result === "hardware" ? (
            <p>
              The camera did not report a usable hardware revision. No website
              was contacted.
            </p>
          ) : report.result === "ambiguous" ? (
            <p>
              The page did not contain a consistent release history for this
              model and hardware revision.
            </p>
          ) : report.result === "region" ? (
            <p>The published releases are for a different region.</p>
          ) : (
            <>
              <p>
                {!report.region && "The camera’s region is unknown. "}TP-Link
                rolls updates out in stages. A listing cannot confirm
                availability for this camera.
              </p>
              {!report.ticket && !report.previousDriver && (
                <small>
                  {report.expired
                    ? "The download link expired. Check firmware again."
                    : report.result === "newer" && !report.region
                      ? "A download needs a confirmed region and a matching official ZIP."
                      : "No matching newer firmware ZIP offered."}
                </small>
              )}
            </>
          )}
          {report.previousDriver && (
            <small>
              This check used the previous driver. Check firmware again to
              refresh the comparison and see available downloads.
            </small>
          )}
          <div className="firmware-actions">
            {report.source && (
              <a href={report.source} target="_blank" rel="noopener noreferrer">
                TP-Link release notes <ExternalLink aria-hidden="true" />
              </a>
            )}
            {report.ticket &&
              !report.previousDriver &&
              !pending &&
              !attempt?.error && (
                <Archive key={report.ticket} cam={cam} report={report} />
              )}
          </div>
        </details>
      )}
    </section>
  );
}
