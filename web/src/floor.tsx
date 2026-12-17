import { KamiruIcon } from "./brand";
import { useNav } from "./navigation";
import { useState, useEffect, useRef, type PointerEvent } from "react";
import { api, type Cam } from "./live";
import { when, type Observation, type Region } from "./scene";
export type Sight = Pick<Observation, "camera" | "stamp" | "clip">;
type Pair = { first: Sight; second: Sight; decision: string; note: string };
type Review = { pair: Pair; available: boolean; modified: number };
type Arrow = { x: number; y: number; bearing: number; angle: number };
type Plan = { walls: Region[]; points: Record<string, Arrow> };
type Notebook = { plan: Plan; reviews: Review[] };
type XY = [number, number];
const options: Record<string, string> = {
  possible: "Possible match",
  confirmed: "Confirmed by reviewer",
  different: "Different subjects",
};
function coords(e: PointerEvent<SVGSVGElement>): XY {
  const r = e.currentTarget.getBoundingClientRect();
  const bound = (n: number) =>
    Math.max(0, Math.min(1000, Math.round(n * 1000)));
  return [
    bound((e.clientX - r.left) / r.width),
    bound((e.clientY - r.top) / r.height),
  ];
}
function outline(a: Arrow) {
  const offset = ((a.angle / 2) * Math.PI) / 180;
  const x = Math.sin(offset) * 175,
    y = Math.cos(offset) * 175;
  return "M0 0 L" + -x + " " + -y + " A175 175 0 0 1 " + x + " " + -y + " Z";
}
function MapEditor({
  cams,
  plan,
  setPlan,
}: {
  cams: Cam[];
  plan: Plan;
  setPlan: (v: Plan) => void;
}) {
  const [which, select] = useState(cams[0]?.id || "");
  const [wall, mode] = useState(false);
  const [line, sketch] = useState<Region>();
  const cursor = useRef<XY | null>(null);
  const active = plan.points[which];
  function move(x: number, y: number) {
    if (!which) return;
    setPlan({
      ...plan,
      points: {
        ...plan.points,
        [which]: {
          bearing: 90,
          angle: 90,
          ...(plan.points[which] as Partial<Arrow>),
          x,
          y,
        },
      },
    });
  }
  function point(e: PointerEvent<SVGSVGElement>, end = false) {
    const start = cursor.current;
    if (!start) return;
    const [x, y] = coords(e);
    if (wall) {
      const next: Region = [...start, x, y];
      if (end) {
        sketch(undefined);
        if (
          plan.walls.length < 150 &&
          Math.hypot(x - start[0], y - start[1]) > 8
        )
          setPlan({ ...plan, walls: [...plan.walls, next] });
      } else sketch(next);
    } else move(x, y);
    if (end) cursor.current = null;
  }
  return (
    <>
      <div className="vision-tools">
        <select
          aria-label="Plan camera"
          value={which}
          onChange={(e) => {
            select(e.target.value);
            mode(false);
          }}
        >
          {cams.map((c, i) => (
            <option key={c.id} value={c.id}>
              {i + 1} · {c.name}
            </option>
          ))}
        </select>
        <button aria-pressed={!wall} onClick={() => mode(false)}>
          Place camera
        </button>
        <button aria-pressed={wall} onClick={() => mode(true)}>
          Draw walls
        </button>
        <button
          disabled={!plan.walls.length}
          onClick={() => setPlan({ ...plan, walls: plan.walls.slice(0, -1) })}
        >
          Undo wall
        </button>
      </div>
      <p>
        {wall
          ? "Drag to add a wall. " + plan.walls.length + " of 150 walls."
          : "Tap or drag to place the selected camera. Set its viewing direction below."}{" "}
        This sketch uses manual angles. It stays fixed when the camera moves.
      </p>
      <svg
        className="camera-map"
        aria-label="Camera floor plan"
        role="img"
        viewBox="0 0 1000 600"
        onPointerDown={(e) => {
          if (!e.isPrimary || e.button !== 0) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          cursor.current = coords(e);
          point(e);
        }}
        onPointerMove={(e) => {
          if (e.isPrimary) point(e);
        }}
        onPointerUp={(e) => {
          if (e.isPrimary) point(e, true);
        }}
        onLostPointerCapture={() => {
          cursor.current = null;
          sketch(undefined);
        }}
      >
        {plan.walls.concat(line ? [line] : []).map(([x, y, u, v], i) => (
          <line
            key={i}
            x1={x}
            y1={y * 0.6}
            x2={u}
            y2={v * 0.6}
            strokeWidth="7"
            strokeLinecap="round"
            stroke="currentColor"
          />
        ))}
        {cams.map((c, i) => {
          const a = plan.points[c.id];
          return (
            a && (
              <g
                key={c.id}
                transform={"translate(" + a.x + " " + a.y * 0.6 + ")"}
                className={which === c.id ? "selected" : ""}
              >
                <title>{c.name}</title>
                <g
                  transform={"rotate(" + a.bearing + ")"}
                  stroke="currentColor"
                  strokeWidth="3"
                >
                  <path d={outline(a)} fill="currentColor" fillOpacity=".17" />
                  <line y1="-25" y2="-152" strokeDasharray="10 8" />
                </g>
                <circle r="25" fill="currentColor" />
                <text
                  y="11"
                  textAnchor="middle"
                  fontSize="32"
                  fontWeight="700"
                  fill="var(--base)"
                >
                  {i + 1}
                </text>
              </g>
            )
          );
        })}
      </svg>
      {active && (
        <div className="vision-tools bearings">
          {(["bearing", "angle"] as const).map((k) => (
            <label key={k}>
              {k === "angle" ? "Field of view" : "Direction"} · {active[k]}°
              <input
                aria-label={k === "angle" ? "Field of view" : "Direction"}
                type="range"
                min={k === "angle" ? 10 : 0}
                max={k === "angle" ? 170 : 359}
                value={active[k]}
                onChange={(e) =>
                  setPlan({
                    ...plan,
                    points: {
                      ...plan.points,
                      [which]: { ...active, [k]: Number(e.target.value) },
                    },
                  })
                }
              />
            </label>
          ))}
          <button
            onClick={() => {
              const points = { ...plan.points };
              delete points[which];
              setPlan({ ...plan, points });
            }}
          >
            Remove marker
          </button>
        </div>
      )}
      <div className="vision-tools">
        {cams.map(
          (c, i) =>
            plan.points[c.id] && (
              <button
                key={c.id}
                aria-pressed={which === c.id}
                onClick={() => {
                  select(c.id);
                  mode(false);
                }}
              >
                <KamiruIcon />
                {i + 1} · {c.name}
              </button>
            ),
        )}
      </div>
    </>
  );
}
export function Floor({
  cams,
  choices,
  choose,
  review,
}: {
  cams: Cam[];
  choices: Sight[];
  choose: (rows: Sight[]) => void;
  review: (s: Sight) => void;
}) {
  const [plan, setPlan] = useState<Plan>();
  const [rows, list] = useState<Review[]>([]);
  const [note, write] = useState("");
  const [decision, decide] = useState("possible");
  const [message, tell] = useState("");
  const [failed, fail] = useState(false);
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLDetailsElement>(null);
  const ids = cams.map((c) => c.id).join(",");
  useEffect(() => {
    let stop = false;
    api("vision", { op: "reviews" })
      .then((data: Notebook) => {
        if (!stop) {
          setPlan(data.plan);
          list(data.reviews);
        }
      })
      .catch(() => {
        if (!stop) {
          tell("Could not open the floor plan and reviews.");
          fail(true);
        }
      });
    return () => {
      stop = true;
    };
  }, [ids]);
  useEffect(() => {
    if (choices.length && box.current) {
      box.current.open = true;
      box.current.scrollIntoView({ block: "nearest" });
    }
  }, [choices]);
  const { ask } = useNav();
  async function send(pair?: Pair) {
    if (
      pair?.decision === "remove" &&
      !(await ask(
        "Remove this review?",
        "Delete the comparison decision and note. The original recordings stay in place.",
        "Remove review",
      ))
    )
      return;
    setBusy(true);
    tell("");
    fail(false);
    try {
      const data: Notebook = await api(
        "vision",
        pair ? { op: "review", pair } : { op: "plan", plan },
      );
      list(data.reviews);
      if (pair) reset();
      else setPlan(data.plan);
      tell(
        !pair
          ? "Plan saved"
          : pair.decision === "remove"
            ? "Review removed"
            : "Review saved",
      );
    } catch {
      fail(true);
      tell(
        pair
          ? "Cannot save review. Check assignments, samples and note length."
          : "Cannot save this plan. Check the camera assignments.",
      );
    } finally {
      setBusy(false);
    }
  }
  function reset() {
    choose([]);
    decide("possible");
    write("");
    tell("");
  }
  function link(s: Sight) {
    return (
      <button key={s.camera} onClick={() => review(s)}>
        {cams.find((c) => c.id === s.camera)?.name} · {when(s.stamp)}
      </button>
    );
  }
  return (
    <div className="floor">
      <details>
        <summary>Floor plan &amp; viewing directions</summary>
        {plan && (
          <>
            <MapEditor cams={cams} plan={plan} setPlan={setPlan} />
            <button className="primary" disabled={busy} onClick={() => send()}>
              Save plan
            </button>
          </>
        )}
      </details>
      <details ref={box}>
        <summary>Cross-camera review · {rows.length}</summary>
        <p>
          Select Compare on two results from different cameras. A similar
          appearance alone cannot establish identity.
        </p>
        {choices.length > 0 && (
          <>
            <div className="vision-tools">
              {choices.map(link)}
              <button onClick={reset}>Clear comparison</button>
            </div>
            {choices.length === 2 && (
              <div className="vision-tools">
                <select
                  aria-label="Reviewer decision"
                  value={decision}
                  onChange={(e) => decide(e.target.value)}
                >
                  {Object.entries(options).map(([v, l]) => (
                    <option key={v} value={v}>
                      {l}
                    </option>
                  ))}
                </select>
                <input
                  placeholder="What did you see?"
                  aria-label="Review note"
                  value={note}
                  maxLength={180}
                  onChange={(e) => write(e.target.value)}
                />
                <button
                  className="primary"
                  disabled={busy}
                  onClick={() =>
                    send({
                      first: choices[0],
                      second: choices[1],
                      decision,
                      note: note.trim(),
                    })
                  }
                >
                  Save review
                </button>
              </div>
            )}
          </>
        )}
        <div className="reviewed">
          {rows.map(({ pair, available, modified }, i) => (
            <article key={i}>
              <strong>{options[pair.decision]}</strong>{" "}
              <small>
                · {when(modified)}
                {!available && " · Source observation expired"}
              </small>
              {pair.note && <p>{pair.note}</p>}
              <div className="vision-tools">
                {link(pair.first)}
                {link(pair.second)}
                <button
                  disabled={busy || !available}
                  onClick={() => {
                    choose([pair.first, pair.second]);
                    decide(pair.decision);
                    write(pair.note);
                    tell("");
                  }}
                >
                  Edit review
                </button>
                <button
                  disabled={busy}
                  onClick={() => send({ ...pair, decision: "remove" })}
                >
                  Remove review
                </button>
              </div>
            </article>
          ))}
        </div>
      </details>
      {message && <p role={failed ? "alert" : "status"}>{message}</p>}
    </div>
  );
}
