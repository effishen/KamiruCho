import { useNav } from "./navigation";
import { Period, validWindow, dayLabel } from "./period";
import { useState } from "react";
import { CalendarClock, Play, RefreshCw, HardDrive } from "lucide-react";
import { api, type Cam } from "./live";

export type Rule = {
  mode: "continuous" | "scheduled" | "event";
  days: number;
  start: number;
  end: number;
  seconds: number;
  hours: number;
  quotaBytes: number;
};
export const defaults: Rule = {
  mode: "continuous",
  days: 127,
  start: 480,
  end: 1080,
  seconds: 60,
  hours: 0,
  quotaBytes: 0,
};
export type Capacity = {
  camera: string;
  count: number;
  oldest: number;
  newest: number;
  localBytes: number;
  archiveBytes: number;
  protectedBytes: number;
  durationMs: number;
  totalBytes: number;
  quotaBytes: number;
};
export type Storage = {
  freeBytes: number;
  reserveBytes: number;
  paired: boolean;
  faults: number;
  counts: Record<string, number>;
  capacity?: Capacity[];
};
export function validRule(rule: Rule) {
  return (
    !!rule.days &&
    (rule.mode !== "scheduled" || rule.start !== rule.end) &&
    Number.isInteger(rule.seconds) &&
    rule.seconds >= 5 &&
    rule.seconds <= 86400 &&
    (rule.hours === 0 || validWindow(rule.hours)) &&
    (rule.quotaBytes === 0 ||
      (rule.quotaBytes >= 1048576 && Number.isSafeInteger(rule.quotaBytes)))
  );
}
const time = (n: number) =>
  String(Math.floor(n / 60)).padStart(2, "0") +
  ":" +
  String(n % 60).padStart(2, "0");
const minutes = (s: string) => {
  const [h, m] = s.split(":").map(Number);
  return h * 60 + m;
};
const weekdays = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const space = (bytes: number) =>
  bytes > 1e9
    ? (bytes / 1e9).toFixed(2) + " GB"
    : (bytes / 1e6).toFixed(1) + " MB";
export function CameraRule({
  cam,
  rule,
  update,
  serverClock,
  canTrigger,
  refresh,
}: {
  cam: Cam;
  rule: Rule;
  update: (rule: Rule) => void;
  serverClock: [number, number];
  canTrigger: boolean;
  refresh: () => Promise<void>;
}) {
  const [result, report] = useState("");
  const change = (fields: Partial<Rule>) => {
    report("");
    update({ ...rule, ...fields });
  };
  async function trigger() {
    try {
      const r = await api("recordings", { op: "trigger", camera: cam.id });
      report("Recording requested for " + r.seconds + " seconds.");
      await refresh();
    } catch {
      report("Apply the event settings before sending a trigger.");
    }
  }
  return (
    <details className="cam-rule">
      <summary>
        <CalendarClock />{" "}
        {rule.mode === "continuous"
          ? "Continuous"
          : rule.mode === "event"
            ? "On event"
            : "Scheduled"}{" "}
        · {rule.hours ? dayLabel(rule.hours / 24) : "Default retention"}
        {rule.quotaBytes > 0 ? " · " + space(rule.quotaBytes) : ""}
      </summary>
      <label className="plugline">
        Capture
        <select
          aria-label={"Recording mode for " + cam.name}
          value={rule.mode}
          onChange={(e) => change({ mode: e.target.value as Rule["mode"] })}
        >
          <option value="continuous">Continuous</option>
          <option value="scheduled">Scheduled</option>
          <option value="event">On event</option>
        </select>
      </label>
      {rule.mode === "scheduled" && (
        <>
          <div className="week">
            {weekdays.map((day, i) => (
              <button
                key={day}
                aria-pressed={!!(rule.days & (1 << i))}
                className={rule.days & (1 << i) ? "active" : ""}
                onClick={() => change({ days: rule.days ^ (1 << i) })}
              >
                {day}
              </button>
            ))}
          </div>
          <div className="plugactions hours">
            <label>
              Start{" "}
              <input
                type="time"
                value={time(rule.start)}
                onChange={(e) =>
                  e.target.value && change({ start: minutes(e.target.value) })
                }
              />
            </label>
            <label>
              End{" "}
              <input
                type="time"
                value={time(rule.end)}
                onChange={(e) =>
                  e.target.value && change({ end: minutes(e.target.value) })
                }
              />
            </label>
          </div>
          <small>
            Server time · {weekdays[serverClock[0]]} {time(serverClock[1])}
            {rule.end < rule.start ? " · Ends the next day" : ""}
          </small>
        </>
      )}
      {rule.mode === "event" && (
        <>
          <label className="plugline">
            After each event
            <input
              aria-label="Event duration"
              type="number"
              min="5"
              max="86400"
              value={rule.seconds || ""}
              onChange={(e) => change({ seconds: Number(e.target.value) })}
            />{" "}
            sec
          </label>
          <button disabled={!canTrigger} onClick={trigger}>
            <Play />
            Send event
          </button>
          <small>
            {result || "A new event extends the current recording."}
          </small>
        </>
      )}
      <label className="plugline">
        Local retention
        <Period
          label={"Retention for " + cam.name}
          value={rule.hours}
          unit={24}
          inherit="Use global setting"
          change={(hours) => change({ hours })}
        />
      </label>
      <label className="plugline">
        Local quota
        <input
          aria-label={"Quota for " + cam.name}
          type="number"
          step="0.01"
          min="0"
          max="9000000"
          value={rule.quotaBytes / 1e9 || ""}
          placeholder="None"
          onChange={(e) =>
            change({ quotaBytes: Math.round(Number(e.target.value) * 1e9) })
          }
        />
        GB
      </label>
      <small>
        With expiry or archiving, the first limit reached applies. Protected
        clips stay.
      </small>
      {!validRule(rule) && (
        <p role="alert">Check the limits, days and start and end times.</p>
      )}
    </details>
  );
}
export function StorageTools({
  cams,
  selected,
  hours,
  rules,
  storage,
  refresh,
  enabled,
  archive,
}: {
  cams: Cam[];
  selected: string[];
  hours: number;
  rules: Record<string, Rule>;
  storage: Storage;
  refresh: () => Promise<void>;
  enabled: boolean;
  archive: boolean;
}) {
  const [progress, set] = useState(""),
    [busy, work] = useState(false);
  const clips = storage.capacity || [];
  const rate = (c: Capacity) =>
    (c.totalBytes * 1000) / Math.max(1, c.durationMs);
  const measured = clips.filter(
    (c) =>
      c.durationMs > 0 &&
      c.totalBytes > 0 &&
      selected.some((id) => id.replaceAll("-", "") === c.camera),
  );
  const bps = measured.reduce((total, c) => total + rate(c), 0);
  const available = Math.max(0, storage.freeBytes - storage.reserveBytes);
  const forecast = measured.reduce((sum, c) => {
    const rule =
      rules[selected.find((id) => id.replaceAll("-", "") === c.camera)!];
    const span = (rule?.hours || hours) * 3600;
    return sum + Math.min(rate(c) * span, rule?.quotaBytes || Infinity);
  }, 0);
  const reusable = measured.reduce(
    (sum, c) => sum + Math.max(0, c.localBytes - c.protectedBytes),
    0,
  );
  const { ask } = useNav();
  async function job(rebuild: boolean, remote = false) {
    if (
      !rebuild &&
      !(await ask(
        "Apply retention now?",
        "The saved storage policy can remove expired local copies. Protected recordings stay protected.",
        "Apply retention",
      ))
    )
      return;
    work(true);
    set("Checking storage…");
    let checked = 0,
      recovered = 0,
      failed = 0,
      cursor = "";
    try {
      if (rebuild) {
        do {
          const r = await api("recordings", {
            op: "rebuild",
            archive: remote,
            cursor,
          });
          cursor = r.cursor;
          checked += r.checked;
          recovered += r.recovered;
          failed += r.failed;
          set(
            checked +
              " checked · " +
              recovered +
              " recovered · " +
              failed +
              " failed",
          );
        } while (cursor);
      } else {
        const r = await api("recordings", { op: "sweep" });
        set(
          (r.checked === undefined ? "" : r.checked + " checked · ") +
            r.evicted +
            " local copies removed",
        );
      }
      await refresh();
    } catch {
      set(
        "Storage check interrupted. Check access and the active policy, then retry.",
      );
    } finally {
      work(false);
    }
  }
  return (
    <>
      {available < Math.max(64 * 1024 ** 2, bps * 3600) && (
        <p role="alert">
          Low free space. Recording pauses before the reserved space is used.
        </p>
      )}
      {selected.length > 0 && (
        <div className="recording-estimate">
          <strong>Continuous recording estimate</strong>
          {bps > 0 && (
            <p>
              {space(bps * 86400)} per day · {space(bps * 604800)} per week
            </p>
          )}
          {bps > 0 && hours > 0 && (
            <>
              <p>
                Estimated local storage for the selected limits ·{" "}
                <strong>{space(forecast)}</strong>
              </p>
              {forecast > available + reusable && (
                <p role="alert">
                  The selected limits may exceed this disk’s capacity. Choose a
                  shorter window or a separate archive volume with a shorter
                  local window.
                </p>
              )}
              {measured.some((c) => c.protectedBytes > 0) && (
                <small>Protected recordings may use additional space.</small>
              )}
            </>
          )}
          {measured.length < selected.length && (
            <small>
              Completed clips available for {measured.length} of{" "}
              {selected.length} selected cameras. Estimates exclude cameras
              without samples.
            </small>
          )}
          {bps > 0 && (
            <small>
              {space(available)} available after the reserve. At the measured
              rates, free space would last{" "}
              {(available / bps / 86400).toFixed(1)} days without expiry.
              Activity, lighting, audio and schedules can change actual use.
            </small>
          )}
        </div>
      )}
      <details className="cam-rule">
        <summary>
          <HardDrive />
          Storage use and maintenance
        </summary>
        <p>
          {space(available)} available after reserving{" "}
          {space(storage.reserveBytes)}.
        </p>
        {clips.map((c) => (
          <div className="storage-row" key={c.camera}>
            <b>
              {cams.find((v) => v.id.replaceAll("-", "") === c.camera)?.name ||
                "Removed camera"}
            </b>
            <small>
              {c.count} clips · {((rate(c) * 8) / 1e6).toFixed(2)} Mbps ·{" "}
              {space(c.localBytes)} local · {space(c.archiveBytes)} archived ·{" "}
              {space(c.protectedBytes)} protected locally
            </small>
          </div>
        ))}
        <p>
          Rebuild checks file hashes and recovers missing index entries as
          protected clips.
        </p>
        <div className="plugactions">
          <button disabled={busy} onClick={() => job(true)}>
            <RefreshCw />
            Rebuild local index
          </button>
          {storage.paired && (
            <button disabled={busy} onClick={() => job(true, true)}>
              Rebuild archive index
            </button>
          )}
          {enabled && archive && (
            <button disabled={busy} onClick={() => job(false)}>
              Archive now
            </button>
          )}
        </div>
        {progress && <p role="status">{progress}</p>}
      </details>
    </>
  );
}
