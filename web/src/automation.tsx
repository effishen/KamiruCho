import { useEffect, useRef, useState } from "react";
import {
  Bell,
  BellRing,
  CalendarClock,
  CheckCheck,
  Pause,
  Pencil,
  Plus,
  ScanEye,
  Trash2,
  X,
} from "lucide-react";
import { api, type Cam } from "./live";
import { ModelReview } from "./model-review";
import { RuleEditor, type RulePlan, type Area } from "./rule";
import { when, Scene, thumbnail, type Playback } from "./scene";
import { useNav, type Target } from "./navigation";
import { Period, defaultDays } from "./period";
import { inputDate, footage } from "./vision";
import "./automation.css";

type Metrics = {
  samples: number;
  first: number | null;
  last: number | null;
  matches: number;
  alerts: number;
  suppressed: number;
  gaps: number;
  count: number | null;
  state: string;
  since: number | null;
};
type Saved = {
  id: string;
  title: string;
  enabled: boolean;
  plan: RulePlan;
  last: number | null;
  progress: Metrics | null;
};
type Entry = {
  id: string;
  rule: string;
  title: string;
  camera: string;
  stamp: number;
  action: string;
  recorded: string;
  seen: boolean;
};
type Status = {
  rules: Saved[];
  entries: Entry[];
  revision: string;
  vision: string[];
  armed: string[];
  zones: Area[];
  unread: number;
  fault: boolean;
};
type Test = {
  report: Metrics & { times: number[] };
  since: number;
  until: number;
  receipt: string;
};
type Edit = { title: string; plan: RulePlan; id?: string; revision: string };
const request = (op: string, data: object = {}) =>
  api("automation", { op, ...data });
function blank(camera: string): RulePlan {
  return {
    camera,
    zone: "",
    box: null,
    trigger: "change",
    label: "change",
    color: "",
    minimum: 1,
    duration: 0,
    days: 127,
    start: 0,
    end: 0,
    action: "notify",
    repeat: 0,
    reference: "",
    similarity: 68,
  };
}
const eventName = {
  schedule: "Schedule",
  offline: "Camera offline",
  change: "Image changes",
  object: "Object present",
};
function explanation(r: RulePlan) {
  const event = r.reference ? "Appearance match" : eventName[r.trigger];
  return [
    event,
    r.zone,
    !r.reference && r.trigger === "object" ? r.label : "",
    r.duration ? r.duration + "s continuous" : "",
    r.action === "notify"
      ? "Notify"
      : r.action === "record"
        ? "Trigger clip"
        : "Notify and trigger clip",
  ]
    .filter(Boolean)
    .join(" · ");
}
function validate(p: RulePlan, cams: Cam[]) {
  if (!cams.some((c) => c.id === p.camera))
    return "Choose a camera included in Intelligence.";
  if (!p.days) return "Choose at least one day.";
  if (!Number.isInteger(p.minimum) || p.minimum < 1 || p.minimum > 32)
    return "Choose a count from 1 to 32.";
  if (!Number.isInteger(p.duration) || p.duration < 0 || p.duration > 86400)
    return "Choose 0 to 86,400 whole seconds.";
  if (
    !Number.isInteger(p.repeat) ||
    p.repeat < 0 ||
    p.repeat > 86400 ||
    (p.repeat > 0 && p.repeat < 5)
  )
    return "Use zero to alert once or repeat every 5 to 86,400 seconds.";
  if (
    p.reference &&
    (!Number.isInteger(p.similarity) || p.similarity < 20 || p.similarity > 100)
  )
    return "Choose 20–100% similarity.";
  if (
    p.trigger === "object" &&
    !p.reference &&
    ["parcel", "package", "toolbox"].includes(p.label.trim().toLowerCase())
  )
    return "The standard detector has no class for this item. Select an area and use a reference picture, or change the object.";
  return "";
}
function Counters({ value: v }: { value: Metrics }) {
  return (
    <div className="rule-totals">
      {(
        [
          ["Samples", v.samples],
          ["Matches", v.matches],
          ["Alerts", v.alerts],
          ["Suppressed", v.suppressed],
          ["Gaps", v.gaps],
        ] as const
      ).map(([name, value]) => (
        <div key={name}>
          <small>{name}</small>
          <b>{value.toLocaleString()}</b>
        </div>
      ))}
    </div>
  );
}
export function Automation({
  cams,
  target,
  archive,
  alerts,
  onUnread,
}: {
  cams: Cam[];
  target?: Target;
  archive: boolean;
  alerts: boolean;
  onUnread: (n: number) => void;
}) {
  const [reviewing, explain] = useState("");
  const [info, show] = useState<Status>();
  const [edit, setEdit] = useState<Edit>();
  const [result, report] = useState<Test>();
  const [message, tell] = useState("");
  const [fault, warn] = useState("");
  const [offline, stale] = useState(false);
  const [playback, play] = useState<Playback>();
  const media = useRef<HTMLImageElement | HTMLVideoElement>(null);
  const [busy, working] = useState("");
  const nav = useNav();
  const consumed = useRef<number>(0);
  const [period, setPeriod] = useState(defaultDays);
  const [from, start] = useState("");
  const [to, end] = useState("");
  const [more, limit] = useState(12);
  const count = useRef(0);
  const [limitAt, expire] = useState(0);
  const [now, clock] = useState(Date.now());
  const update = (s: Status) => {
    show(s);
    onUnread(s.unread);
    stale(false);
    clock(Date.now());
  };
  useEffect(() => {
    if (busy) return;
    const check = async () => {
      if (document.hidden) return;
      const serial = ++count.current;
      try {
        const value = await request("status");
        if (serial === count.current) update(value);
      } catch {
        if (serial === count.current) stale(true);
      }
    };
    check();
    const timer = setInterval(check, 2400);
    return () => {
      count.current++;
      clearInterval(timer);
    };
  }, [busy]);
  useEffect(() => {
    if (!info || !target || consumed.current === target.token || alerts) return;
    consumed.current = target.token;
    const plan =
      target.plan ||
      (target.camera && cams.some((c) => c.id === target.camera)
        ? blank(target.camera)
        : undefined);
    if (!plan) return;
    if (edit && !window.confirm("Replace the unsaved rule draft?")) return;
    setEdit({ title: "", plan, revision: info.revision });
    report(undefined);
    warn("");
    tell(
      target.plan
        ? "Draft from Search. Test the conditions before enabling."
        : "",
    );
  }, [info, target, alerts]);
  useEffect(() => {
    play(undefined);
    warn("");
    if (alerts) tell("");
  }, [alerts]);
  const name = (id: string) =>
    cams.find((c) => c.id === id)?.name || "Choose a camera";
  const begin = (rule?: Saved) => {
    if (!info) return;
    setEdit({
      id: rule?.id,
      title: rule?.title || "",
      plan: rule?.plan || blank(cams[0]?.id || ""),
      revision: info.revision,
    });
    report(undefined);
    play(undefined);
    tell("");
    warn("");
  };
  const run = async (
    label: string,
    task: () => Promise<void>,
    failure: string,
  ) => {
    if (busy) return;
    count.current++;
    working(label);
    warn("");
    tell("");
    try {
      await task();
    } catch {
      warn(failure);
    } finally {
      working("");
    }
  };
  const change = (op: string, extra: object = {}, success = "") =>
    run(
      "Saving",
      async () => {
        const value = await request(op, {
          revision: op === "save" ? edit?.revision : info?.revision,
          ...extra,
        });
        update(value);
        tell(success);
        if (op === "save") {
          setEdit(undefined);
          report(undefined);
        }
      },
      "Could not save the change. Check assignments, rule limits and recording mode. Reopen the rule and test again.",
    );
  const replay = () =>
    run(
      "Testing history",
      async () => {
        report(undefined);
        const end = Date.now();
        const data = await request("test", {
          plan: edit?.plan,
          since: period
            ? end - period * 86400000
            : from
              ? Date.parse(from)
              : undefined,
          until: period ? end : to ? Date.parse(to) : undefined,
        });
        report(data);
        expire(Date.now() + 900000);
      },
      "Could not test history. Check camera access and the selected time range.",
    );
  const reference = (file?: File) =>
    run(
      "Measuring the reference",
      async () => {
        if (!edit) return;
        const plan = edit.plan;
        let jpeg: string | undefined;
        if (file) {
          if (
            !["image/png", "image/jpeg", "image/webp"].includes(file.type) ||
            file.size > 10000000
          )
            throw Error();
          const bitmap = await createImageBitmap(file);
          try {
            jpeg = await thumbnail(bitmap);
          } finally {
            bitmap.close();
          }
        }
        const ref = await request("reference", {
          camera: plan.camera,
          jpeg,
          box: file ? undefined : plan.box,
        });
        setEdit({
          ...edit,
          plan: { ...plan, reference: ref.signature, minimum: 1 },
        });
        report(undefined);
        tell(
          "Reference ready. Only the appearance descriptor is used in the rule.",
        );
      },
      "Use a JPEG, PNG or WebP up to 10 MB or wait for a fresh camera frame.",
    );
  const review = (camera: string, stamp: number, recorded = false) =>
    run(
      "Finding video",
      async () => {
        play(undefined);
        const matches = await footage(
          camera,
          stamp - 1000,
          stamp + (recorded ? 15000 : 1000),
          archive,
          32,
        );
        const clip =
          matches.clips.find((c) => c.startMs <= stamp && c.endMs > stamp) ||
          (recorded
            ? matches.clips
                .filter((c) => c.startMs >= stamp && c.startMs <= stamp + 15000)
                .sort((a, b) => a.startMs - b.startMs)[0]
            : undefined);
        if (!clip) throw Error();
        play({ clip, seek: Math.max(0, (stamp - clip.startMs) / 1000) });
        if (clip.startMs > stamp)
          tell(
            "The nearest recording starts " +
              ((clip.startMs - stamp) / 1000).toFixed(1) +
              " seconds after this alert.",
          );
      },
      archive
        ? "No accessible video at this time. If a clip is still recording, try again after it closes."
        : "No available local recording at this time. Check Recordings for archived footage.",
    );
  const p = edit?.plan;
  const visual = p?.trigger === "change" || p?.trigger === "object";
  const see = p && !!info?.vision.includes(p.camera);
  const needsEvent =
    p && p.action !== "notify" && !info?.armed.includes(p.camera);
  const conflict = edit && edit.revision !== info?.revision;
  const condition = p ? validate(p, cams) : "";
  const range = !!(
    !period &&
    from &&
    (Date.parse(from) >= (to ? Date.parse(to) : now) ||
      (to ? Date.parse(to) : now) - Date.parse(from) > 14 * 86400000)
  );
  const testable =
    !condition && !busy && !range && !conflict && !offline && (!visual || see);
  const titled =
    !!edit?.title.trim() && new TextEncoder().encode(edit.title).length <= 96;
  const expired = result && now >= limitAt;
  const save = async (enabled: boolean) => {
    if (!edit) return;
    if (
      !enabled &&
      info?.rules.some((r) => r.id === edit.id && r.enabled) &&
      !(await nav.ask(
        "Save and pause this rule?",
        "The changes will be saved. The rule will stop triggering actions until you enable it again.",
        "Save and pause",
      ))
    )
      return;
    return change(
      "save",
      {
        plan: edit.plan,
        id: edit.id,
        title: edit.title.trim(),
        enabled,
        receipt: enabled ? result?.receipt : undefined,
      },
      enabled ? "Rule enabled." : "Saved as a paused rule.",
    );
  };
  return (
    <section
      aria-label={alerts ? "Alert inbox" : "Rules"}
      className="vision-panel automation"
    >
      {!alerts && (
        <div className="vision-head">
          <h3>
            <CalendarClock /> Rules
          </h3>
          <small>
            {info?.rules.filter((r) => r.enabled).length || 0} active ·{" "}
            {info?.rules.length || 0} saved
          </small>
          {!edit && (
            <button
              className="primary"
              disabled={!info || !cams.length || !!busy || offline}
              onClick={() => begin()}
            >
              <Plus />
              New rule
            </button>
          )}
        </div>
      )}
      {!cams.length && (
        <p>Assign cameras to create rules and see their notifications.</p>
      )}
      {offline && <p role="alert">Status unavailable. Waiting for Core.</p>}
      {info?.fault && (
        <p role="alert">
          Rule evaluation failed. Check plugin diagnostics before relying on
          alerts.
        </p>
      )}
      {(message || busy) && <p role="status">{busy ? busy + "…" : message}</p>}
      {fault && <p role="alert">{fault}</p>}
      {!alerts && (
        <>
          {edit && p && info && (
            <fieldset disabled={!!busy} className="rule-edit">
              <legend>{edit.id ? "Edit rule" : "New rule"}</legend>
              <div className="rule-fields">
                <label>
                  Rule name
                  <input
                    value={edit.title}
                    aria-label="Rule name"
                    placeholder="Name the alert"
                    maxLength={96}
                    onChange={(e) =>
                      setEdit({ ...edit, title: e.target.value })
                    }
                  />
                </label>
              </div>
              <RuleEditor
                value={p}
                cams={cams}
                zones={info.zones}
                onChange={(plan) => {
                  setEdit({ ...edit, plan });
                  report(undefined);
                  tell("");
                  warn("");
                }}
              />
              {visual && (
                <>
                  {!see && (
                    <p>
                      Include this camera in Intelligence to use this condition.
                    </p>
                  )}
                  {p.trigger === "object" && (
                    <>
                      <p>
                        Use an exact detector label such as person. A saved area
                        with a reference can match stationary items. Reanalyse
                        older clips in Visual search to add area samples.
                      </p>
                      <div className="vision-tools">
                        {!!p.box && (
                          <button disabled={!see} onClick={() => reference()}>
                            <ScanEye />
                            Use current area
                          </button>
                        )}
                        <label className="reference-file">
                          Reference image
                          <input
                            type="file"
                            aria-label="Rule reference image"
                            disabled={!see}
                            accept="image/png,image/jpeg,image/webp"
                            onChange={(e) => {
                              const file = e.target.files?.[0];
                              if (file) reference(file);
                              e.target.value = "";
                            }}
                          />
                        </label>
                      </div>
                    </>
                  )}
                  {p.box && (
                    <p>
                      Coordinates are copied into this rule. Reselect the area
                      to use later changes.
                    </p>
                  )}
                </>
              )}
              {p.trigger === "offline" && (
                <p>
                  Core monitors incoming video for this camera. A loss must
                  exceed the grace period before the duration starts. History is
                  available only during monitoring.
                </p>
              )}
              {p.trigger === "schedule" && (
                <p>
                  The schedule is evaluated on the server. Equal times mean all
                  day. A continuous selection across days counts as one event.
                </p>
              )}
              {needsEvent && (
                <p role="alert">
                  Arm this camera in Recording using Event mode before enabling
                  the rule.
                </p>
              )}
              {condition && <p role="alert">{condition}</p>}
              {conflict && (
                <p role="alert">
                  The saved rules changed in another session. Close and reopen
                  this editor.
                </p>
              )}
              <div className="rule-preview">
                <div>
                  <Bell />
                  <b>{edit.title.trim() || "Preview"}</b>
                </div>
                <small>
                  {name(p.camera)} · {explanation(p)}
                </small>
              </div>
              <div className="vision-tools">
                <label>
                  Test period
                  <Period
                    value={period}
                    label="Test period"
                    inherit="Custom range"
                    change={(v) => {
                      setPeriod(v);
                      start(
                        v ? "" : inputDate(Date.now() - defaultDays * 86400000),
                      );
                      end("");
                      report(undefined);
                    }}
                  />
                </label>
                <label>
                  From
                  <input
                    type="datetime-local"
                    value={from}
                    onChange={(e) => {
                      setPeriod(0);
                      start(e.target.value);
                      report(undefined);
                    }}
                  />
                </label>
                <label>
                  Until
                  <input
                    type="datetime-local"
                    value={to}
                    onChange={(e) => {
                      setPeriod(0);
                      end(e.target.value);
                      report(undefined);
                    }}
                  />
                </label>
                <button
                  className="primary"
                  disabled={!testable}
                  onClick={replay}
                >
                  Test history
                </button>
              </div>
              <p>
                Choose up to 14 days. A blank end date means now. Testing runs
                no actions.
              </p>
              {range && (
                <p role="alert">
                  Choose a range of up to 14 days ending after the start.
                </p>
              )}
              {result && (
                <section className="rule-report" aria-label="Historical test">
                  <b>Historical test</b>
                  <small>
                    {when(result.since)} – {when(result.until)}
                  </small>
                  <Counters value={result.report} />
                  {!result.report.samples ? (
                    <p role="alert">
                      No matching source samples were available. This test
                      cannot predict alerts.
                    </p>
                  ) : (
                    <p>
                      First sample {when(result.report.first!)}
                      {result.report.last &&
                        " · Last sample " + when(result.report.last)}
                      . Matches count samples. Missing data breaks continuous
                      time.
                    </p>
                  )}
                  {!!result.report.times.length && (
                    <details>
                      <summary>First 30 alert times</summary>
                      <div className="vision-tools">
                        {result.report.times.map((t) => (
                          <button key={t} onClick={() => review(p.camera, t)}>
                            {when(t)}
                          </button>
                        ))}
                      </div>
                    </details>
                  )}
                  {expired && (
                    <p role="alert">
                      Test expired. Test history again to enable this rule.
                    </p>
                  )}
                </section>
              )}
              <p>
                {!titled ? "Enter a short rule name to save. " : ""}
                {!result ? "Test this version to enable it. " : ""}
                {edit.id && "Saving paused stops the existing rule."}
              </p>
              <div className="vision-tools">
                <button
                  className="primary"
                  disabled={
                    !testable || !result || !!expired || !titled || !!needsEvent
                  }
                  onClick={() => save(true)}
                >
                  Enable rule
                </button>
                <button
                  disabled={!titled || !!condition || !!conflict || offline}
                  onClick={() => save(false)}
                >
                  Save paused
                </button>
                <button
                  onClick={() => {
                    setEdit(undefined);
                    report(undefined);
                    warn("");
                    tell("");
                  }}
                >
                  Cancel
                </button>
              </div>
            </fieldset>
          )}
          {!edit && !!info?.rules.length && (
            <div className="rule-list">
              {info.rules.map((rule) => {
                const m = rule.progress;
                return (
                  <article key={rule.id}>
                    <div>
                      <b>{rule.title}</b>
                      <span className={"badge " + (rule.enabled ? "on" : "")}>
                        {rule.enabled ? m?.state || "Waiting" : "Paused"}
                      </span>
                      <small>
                        {name(rule.plan.camera)} · {explanation(rule.plan)}
                      </small>
                      {rule.last && (
                        <small>Last action {when(rule.last)}</small>
                      )}
                      {rule.enabled &&
                        rule.plan.action !== "notify" &&
                        !info.armed.includes(rule.plan.camera) && (
                          <p role="alert">
                            Recording is no longer armed for events.
                          </p>
                        )}
                      {m && (
                        <details>
                          <summary>Since worker start</summary>
                          <Counters value={m} />
                          {m.since && (
                            <small>Matching since {when(m.since)}</small>
                          )}
                        </details>
                      )}
                    </div>
                    <div className="vision-tools">
                      {rule.enabled && (
                        <button
                          disabled={!!busy || offline}
                          onClick={async () => {
                            if (
                              await nav.ask(
                                "Pause “" + rule.title + "”?",
                                "This rule will stop triggering actions until you enable it again.",
                                "Pause rule",
                              )
                            )
                              change("pause", { id: rule.id }, "Rule paused.");
                          }}
                        >
                          <Pause />
                          Pause
                        </button>
                      )}
                      <button
                        disabled={!!busy || offline}
                        onClick={() => begin(rule)}
                      >
                        <Pencil />
                        Edit
                      </button>
                      <button
                        disabled={!!busy || offline}
                        onClick={async () => {
                          if (
                            await nav.ask(
                              "Delete “" + rule.title + "”?",
                              "This permanently removes the rule. Its action history and recordings stay in place.",
                              "Delete rule",
                            )
                          )
                            change(
                              "delete",
                              { id: rule.id },
                              "Rule deleted. Action history kept.",
                            );
                        }}
                      >
                        <Trash2 /> Delete
                      </button>
                    </div>
                  </article>
                );
              })}
            </div>
          )}
          {!edit && info && !info.rules.length && !!cams.length && (
            <p>
              Create a schedule or an alert for movement, objects or a camera
              going offline. Test it against history before enabling it.
            </p>
          )}
        </>
      )}
      {playback && (
        <div className="rule-play">
          <div className="vision-tools">
            <b>Recorded video · {when(playback.clip.startMs)}</b>
            <button
              onClick={() =>
                nav.go("clips", {
                  clip: playback.clip,
                  stamp: playback.clip.startMs + (playback.seek || 0) * 1000,
                })
              }
            >
              Open recording
            </button>
            <button onClick={() => play(undefined)}>
              <X />
              Close video
            </button>
          </div>
          <Scene playback={playback} media={media} />
        </div>
      )}
      {alerts && (
        <>
          <div className="vision-head">
            <h3>
              <BellRing /> Alerts
            </h3>
            <small>{info?.unread || 0} unread</small>
            {!!info?.unread && (
              <button
                disabled={!!busy || offline}
                onClick={() => change("read")}
              >
                <CheckCheck />
                Mark all read
              </button>
            )}
            {info?.entries.some((e) => e.seen) && (
              <button
                disabled={!!busy || offline}
                onClick={async () => {
                  if (
                    await nav.ask(
                      "Clear read alerts?",
                      "Permanently remove read alerts from the shared inbox for all administrators. Recordings stay in place.",
                      "Clear read alerts",
                    )
                  )
                    change("clear");
                }}
              >
                Clear read
              </button>
            )}
          </div>
          {!info?.entries.length && (
            <p>
              Local notifications and recording requests appear here. All
              administrators share this inbox.
            </p>
          )}
          <div className="rule-list">
            {info?.entries.slice(0, more).map((e) => (
              <article key={e.id} className={e.seen ? "" : "unread"}>
                <div>
                  <b>{e.title}</b>
                  <small>
                    {name(e.camera)}
                    {e.recorded !== "none" &&
                      " · Recording " +
                        (e.recorded === "triggered" ? "requested" : e.recorded)}
                  </small>
                </div>
                <div className="vision-tools">
                  <button
                    disabled={!!busy}
                    title="Find recorded video"
                    onClick={() =>
                      review(e.camera, e.stamp, e.recorded === "triggered")
                    }
                  >
                    {when(e.stamp)}
                  </button>
                  <button
                    onClick={() =>
                      nav.go("search", { camera: e.camera, stamp: e.stamp })
                    }
                  >
                    Investigate
                  </button>
                  <button
                    aria-expanded={reviewing === e.id}
                    onClick={() => explain(reviewing === e.id ? "" : e.id)}
                  >
                    Explain alert
                  </button>
                  {!e.seen && (
                    <button
                      disabled={!!busy || offline}
                      onClick={() => change("read", { id: e.id })}
                    >
                      Mark read
                    </button>
                  )}
                </div>
                {reviewing === e.id && (
                  <ModelReview
                    activity="alerts"
                    close={() => explain("")}
                    summary={
                      "The rule “" +
                      e.title +
                      "” triggered at " +
                      when(e.stamp) +
                      ". " +
                      (e.recorded === "none"
                        ? "This alert has no recording request."
                        : e.recorded === "triggered"
                          ? "The rule requested a recording. Check the clip to confirm what happened."
                          : "The recording request was marked " +
                            e.recorded +
                            ". Check recording status.")
                    }
                    suggestion={
                      "Explain the alert and what I should verify. Rule “" +
                      e.title +
                      "” triggered at " +
                      when(e.stamp) +
                      ". Recording request state is " +
                      e.recorded +
                      "."
                    }
                  />
                )}
              </article>
            ))}
            {info && info.entries.length > more && (
              <button onClick={() => limit(more + 20)}>Show older</button>
            )}
          </div>
        </>
      )}
    </section>
  );
}
