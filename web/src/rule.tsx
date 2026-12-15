import type { Cam } from "./live";
import type { Region } from "./scene";
export type Area = { camera: string; name: string; box: Region };
export type RulePlan = {
  camera: string;
  zone: string;
  box: Region | null;
  trigger: "change" | "object" | "schedule" | "offline";
  label: string;
  color: string;
  minimum: number;
  duration: number;
  days: number;
  start: number;
  end: number;
  action: "notify" | "record" | "both";
  repeat: number;
  reference: string;
  similarity: number;
};
const minutes = (v: string) => {
  const [h, m] = v.split(":").map(Number);
  return h * 60 + m || 0;
};
const time = (m: number) =>
  [Math.floor(m / 60), m % 60].map((v) => String(v).padStart(2, "0")).join(":");
const days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
export function RuleEditor({
  value: r,
  onChange,
  cams,
  zones,
}: {
  value: RulePlan;
  onChange: (v: RulePlan) => void;
  cams: Cam[];
  zones: Area[];
}) {
  const change = (fields: Partial<RulePlan>) => onChange({ ...r, ...fields });
  const choices = zones.filter((z) => z.camera === r.camera);
  const visual = r.trigger === "object" || r.trigger === "change";
  return (
    <section className="rule-view" aria-label="Rule conditions">
      <div className="rule-fields">
        <label>
          Camera
          <select
            aria-label="Rule camera"
            value={r.camera}
            onChange={(e) =>
              change({
                camera: e.target.value,
                zone: "",
                box: null,
                reference: "",
              })
            }
          >
            <option value="">Choose a camera</option>
            {cams.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        </label>
        <label>
          Trigger
          <select
            aria-label="Rule trigger"
            value={r.trigger}
            onChange={(e) => {
              const trigger = e.target.value as RulePlan["trigger"];
              change({
                trigger,
                label: trigger === "change" ? "change" : "",
                color: "",
                reference: "",
                minimum: 1,
                box: null,
                zone: "",
              });
            }}
          >
            <option value="object">Object present</option>
            <option value="change">Image changes</option>
            <option value="offline">Camera offline</option>
            <option value="schedule">Schedule only</option>
          </select>
        </label>
        {visual && (
          <label>
            Area
            <select
              aria-label="Rule area"
              value={r.zone}
              onChange={(e) => {
                const z = choices.find((z) => z.name === e.target.value);
                change({
                  zone: z?.name || "",
                  box: z?.box || null,
                  reference: "",
                });
              }}
            >
              <option value="">Whole picture</option>
              {!!r.zone && !choices.some((z) => z.name === r.zone) && (
                <option value={r.zone}>Saved coordinates · {r.zone}</option>
              )}
              {choices.map((z) => (
                <option key={z.name}>{z.name}</option>
              ))}
            </select>
          </label>
        )}
        {r.trigger === "object" && (
          <>
            <label>
              Object
              <input
                aria-label="Rule object"
                value={r.label}
                disabled={!!r.reference}
                placeholder="Any object"
                maxLength={60}
                onChange={(e) =>
                  change({ label: e.target.value.toLowerCase() })
                }
              />
            </label>
            <label>
              Minimum count
              <input
                type="number"
                min={1}
                max={32}
                disabled={!!r.box && !!r.reference}
                value={r.minimum}
                onChange={(e) => change({ minimum: Number(e.target.value) })}
              />
            </label>
          </>
        )}
        {visual && (
          <label>
            Colour
            <select
              aria-label="Rule colour"
              value={r.color}
              disabled={!!r.reference}
              onChange={(e) => change({ color: e.target.value })}
            >
              <option value="">Any colour</option>
              {[
                "black",
                "gray",
                "white",
                "red",
                "orange",
                "yellow",
                "green",
                "cyan",
                "blue",
                "purple",
                "pink",
              ].map((c) => (
                <option key={c}>{c}</option>
              ))}
            </select>
          </label>
        )}
        <label>
          Continuous seconds
          <input
            type="number"
            min={0}
            max={86400}
            value={r.duration}
            onChange={(e) => change({ duration: Number(e.target.value) })}
          />
        </label>
        <label>
          Action
          <select
            aria-label="Rule action"
            value={r.action}
            onChange={(e) =>
              change({ action: e.target.value as RulePlan["action"] })
            }
          >
            <option value="notify">Local notification</option>
            <option value="record">Trigger recording</option>
            <option value="both">Notify and record</option>
          </select>
        </label>
        <label>
          Repeat seconds
          <input
            type="number"
            min={0}
            max={86400}
            value={r.repeat}
            onChange={(e) => change({ repeat: Number(e.target.value) })}
          />
        </label>
        <label>
          Start time
          <input
            aria-label="Rule start time"
            type="time"
            value={time(r.start)}
            onChange={(e) => change({ start: minutes(e.target.value) })}
          />
        </label>
        <label>
          End time
          <input
            aria-label="Rule end time"
            type="time"
            value={time(r.end)}
            onChange={(e) => change({ end: minutes(e.target.value) })}
          />
        </label>
        {visual && r.reference && (
          <label>
            Reference match (%)
            <input
              type="number"
              min={20}
              max={100}
              value={r.similarity}
              onChange={(e) => change({ similarity: Number(e.target.value) })}
            />
          </label>
        )}
      </div>
      <div className="rule-days">
        {days.map((d, i) => (
          <label className="plugline" key={d}>
            <input
              type="checkbox"
              checked={!!(r.days & (1 << i))}
              onChange={() => change({ days: r.days ^ (1 << i) })}
            />
            {d}
          </label>
        ))}
      </div>
      <p>
        {r.start === r.end
          ? "All day"
          : time(r.start) +
            " – " +
            time(r.end) +
            (r.start > r.end ? " overnight" : "")}{" "}
        · Server time ·{" "}
        {r.duration % 60 === 0
          ? r.duration / 60 + " minutes"
          : r.duration + " seconds"}{" "}
        ·{" "}
        {r.repeat
          ? "Repeat every " + r.repeat + " seconds"
          : "Once per continuous event"}
      </p>
      {visual && r.reference && (
        <div className="vision-tools">
          <small>
            {r.box
              ? "Compare the whole selected area about once per second."
              : "Compare detected regions by appearance."}{" "}
            Label and colour filters are off.
          </small>
          <button onClick={() => change({ reference: "" })}>
            Remove rule reference
          </button>
        </div>
      )}
    </section>
  );
}
