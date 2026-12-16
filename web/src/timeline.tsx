import { useState, useEffect, useMemo, useRef } from "react";
import {
  Play,
  Pause,
  SkipBack,
  SkipForward,
  ChevronLeft,
  ChevronRight,
  ZoomIn,
  ZoomOut,
  Volume2,
  VolumeX,
  Pin,
  Check,
  RotateCcw,
} from "lucide-react";
import { api } from "./live";
import { type HistoryCam, type Clip, matchCamera } from "./review";

const time = (ms: number, precise = false) =>
  new Date(ms).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    ...(precise ? { fractionalSecondDigits: 3 } : {}),
  });
const day = (ms: number) =>
  new Date(ms).toLocaleDateString([], { month: "short", day: "numeric" });
const start = (c: Clip) => c.startMs || c.start * 1000;
const end = (c: Clip) => c.endMs || c.end * 1000;
const human = (v: number) => v.toString().padStart(2, "0");
function inputDate(ms: number) {
  const d = new Date(ms);
  return (
    d.getFullYear() +
    "-" +
    human(d.getMonth() + 1) +
    "-" +
    human(d.getDate()) +
    "T" +
    human(d.getHours()) +
    ":" +
    human(d.getMinutes())
  );
}
function bound(value: number, min: number, max: number) {
  return Math.max(min, Math.min(max, value));
}

// Browsers that cannot play backwards or faster than 8x use time-based seeks.
const rates = [
  -128, -32, -8, -4, -2, -1, -0.5, -0.1, 0.1, 0.25, 0.5, 1, 1.5, 2, 4, 8, 16,
  32, 64, 128,
];

function Tile({
  cam,
  clip,
  at,
  playing,
  rate,
  selected,
  select,
  admin,
  audio,
  toggle,
}: {
  cam: HistoryCam;
  clip?: Clip;
  at: number;
  playing: boolean;
  rate: number;
  selected: boolean;
  select: (c: Clip) => void;
  admin: boolean;
  audio: boolean;
  toggle: () => void;
}) {
  const [url, show] = useState<{ src: string; id: string }>();
  const [fault, fail] = useState(false),
    [zoom, scale] = useState(1);
  const [offset, move] = useState({ x: 0, y: 0 });
  const pan = useRef<number[]>([]);
  const video = useRef<HTMLVideoElement>(null);
  const id = clip?.id;
  const src = id === url?.id ? url?.src : undefined;
  useEffect(() => {
    show(undefined);
    if (!id) return;
    let link = "";
    const cancel = new AbortController();
    fail(false);
    async function load() {
      for (let n = 0; n < 4; n++) {
        const r = await fetch("/api/recordings/" + id, {
          headers: { "X-Kamiru": "1", "X-Kamiru-Playback": "compatible" },
          signal: cancel.signal,
        });
        if (r.status === 401) location.reload();
        if (r.status === 429 && !cancel.signal.aborted) {
          await new Promise((resolve) => setTimeout(resolve, 250 * (n + 1)));
          continue;
        }
        if (!r.ok) throw Error();
        const b = await r.blob();
        if (!cancel.signal.aborted && id) {
          link = URL.createObjectURL(b);
          fail(false);
          show({ id, src: link });
        }
        return;
      }
      throw Error();
    }
    load().catch(() => {
      if (!cancel.signal.aborted) fail(true);
    });
    return () => {
      cancel.abort();
      if (link) URL.revokeObjectURL(link);
    };
  }, [id]);
  const sync = () => {
    const v = video.current;
    if (!src || !clip || !v || v.readyState < 1) return;
    const forward = playing && rate >= 0.25 && rate <= 8;
    const t = bound(
      (at - start(clip)) / 1000,
      0,
      Math.max(0, v.duration - 0.001),
    );
    if (!Number.isFinite(t)) return;
    if (
      Math.abs(v.currentTime - t) > (forward ? 0.16 : 0.002) &&
      (!v.seeking || !playing)
    )
      v.currentTime = t;
    v.muted = !audio || !forward || !cam.listen;
    if (forward) {
      v.playbackRate = rate;
      if (v.paused && !v.ended)
        v.play().catch(() => {
          v.muted = true;
          v.play().catch(() => {});
        });
    } else v.pause();
  };
  useEffect(sync, [src, at, playing, rate, audio]);
  function adjust(z: number) {
    const value = bound(z, 1, 6);
    scale(value);
    move(({ x, y }) => ({
      x: bound(x, (1 - value) * 50, (value - 1) * 50),
      y: bound(y, (1 - value) * 50, (value - 1) * 50),
    }));
  }
  return (
    <article className="review-slot">
      <div
        className="review-screen"
        onWheel={(e) => adjust(zoom + (e.deltaY < 0 ? 0.25 : -0.25))}
        onPointerDown={(e) => {
          if (zoom <= 1) return;
          pan.current = [e.clientX, e.clientY, offset.x, offset.y];
          e.currentTarget.setPointerCapture(e.pointerId);
        }}
        onPointerMove={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId)) {
            const [x, y, u, v] = pan.current,
              r = e.currentTarget.getBoundingClientRect(),
              w = (zoom - 1) * 50;
            move({
              x: bound(u + (100 * (e.clientX - x)) / r.width, -w, w),
              y: bound(v + (100 * (e.clientY - y)) / r.height, -w, w),
            });
          }
        }}
      >
        {!clip ? (
          <small>No footage at this time</small>
        ) : fault ? (
          <small role="alert">Footage unavailable</small>
        ) : src ? (
          <video
            key={src}
            ref={video}
            muted
            playsInline
            src={src}
            onLoadedMetadata={sync}
            onError={() => fail(true)}
            style={{
              transform:
                "translate(" +
                offset.x +
                "%," +
                offset.y +
                "%) scale(" +
                zoom +
                ")",
            }}
          />
        ) : (
          <small>Verifying clip…</small>
        )}
      </div>
      <div className="review-controls">
        <b>{cam.name}</b>
        {cam.listen && (
          <button
            title={"Listen to " + cam.name}
            className={audio ? "active" : ""}
            onClick={toggle}
          >
            {audio ? <Volume2 /> : <VolumeX />}
          </button>
        )}
        <button
          title={"Zoom out " + cam.name}
          disabled={zoom <= 1}
          onClick={() => adjust(zoom - 0.5)}
        >
          <ZoomOut />
        </button>
        <button
          title={"Zoom in " + cam.name}
          disabled={zoom >= 6}
          onClick={() => adjust(zoom + 0.5)}
        >
          <ZoomIn />
        </button>
        {admin && (
          <button
            title={"Select clip for " + cam.name}
            aria-pressed={selected}
            className={selected ? "active" : ""}
            disabled={!clip}
            onClick={() => clip && select(clip)}
          >
            {selected ? <Check /> : <Pin />}
          </button>
        )}
      </div>
    </article>
  );
}

type Row = { cam: HistoryCam; clips: Clip[] };
export function Timeline({
  cams,
  anchor,
  stamp,
  admin,
  selected,
  select,
  openClip,
}: {
  cams: HistoryCam[];
  anchor?: Clip;
  stamp?: number;
  admin: boolean;
  selected: Clip[];
  select: (c: Clip) => void;
  openClip: (clip: Clip, stamp: number) => void;
}) {
  const [focus, setFocus] = useState(
    () => stamp ?? (anchor ? start(anchor) : Date.now() - 60 * 1000),
  );
  const [span, zoom] = useState(15 * 60 * 1000);
  const [at, seek] = useState(focus),
    [playing, play] = useState(false),
    [rate, speed] = useState(1);
  const [skip, gaps] = useState(true),
    [audio, listen] = useState("");
  const [list, include] = useState(() => {
    const first = anchor && cams.find((c) => matchCamera(c, anchor));
    return (first ? [first, ...cams.filter((c) => c.id !== first.id)] : cams)
      .slice(0, 4)
      .map((c) => c.id);
  });
  const [data, set] = useState<Clip[]>([]),
    [busy, wait] = useState(false),
    [error, fail] = useState(""),
    [rev, reload] = useState(0);
  const isDragging = useRef(false);
  const left = focus - span / 2,
    right = focus + span / 2;
  const rows = useMemo<Row[]>(
    () =>
      list
        .map((id) => cams.find((c) => c.id === id))
        .filter((c): c is HistoryCam => c !== undefined)
        .map((cam) => ({
          cam,
          clips: data.filter((c) => matchCamera(cam, c)),
        })),
    [cams, list, data],
  );
  const all = useMemo(() => rows.flatMap((r) => r.clips), [rows]);
  useEffect(() => {
    let alive = true;
    wait(true);
    fail("");
    set([]);
    async function load() {
      const clips: Clip[] = [];
      let more = true;
      while (more && alive && clips.length < 60000) {
        const r = await api("recordings", {
          op: "timeline",
          since: Math.max(0, Math.floor(left / 1000)),
          until: Math.ceil(right / 1000),
          limit: 5000,
          offset: clips.length,
        });
        clips.push(...r.clips);
        more = r.more;
        if (!r.clips.length) break;
      }
      if (alive) {
        set(clips);
        if (more)
          fail("Too many clips to display. Choose a shorter time range.");
      }
    }
    load()
      .catch(() => {
        if (alive) fail("Could not read the timeline.");
      })
      .finally(() => {
        if (alive) wait(false);
      });
    return () => {
      alive = false;
    };
  }, [left, right, rev]);
  const active = rows.map(({ clips }) =>
    clips.find((c) => start(c) <= at && end(c) > at),
  );
  const current = active.find(Boolean);
  const jump = (at: number) => {
    play(false);
    seek(at);
    if (at < left || at >= right) setFocus(at);
  };
  function adjacent(target: number, reverse: boolean) {
    let point = reverse ? -Infinity : Infinity;
    for (const c of all) {
      if (reverse && end(c) <= target) point = Math.max(point, end(c) - 1);
      else if (!reverse && start(c) > target) point = Math.min(point, start(c));
    }
    return point;
  }
  useEffect(() => {
    if (!playing || busy) return;
    let last = performance.now();
    const timer = setInterval(() => {
      const now = performance.now();
      const delta = Math.min(now - last, 200) * rate;
      last = now;
      seek((t) => {
        let target = t + delta;
        if (skip && !all.some((c) => start(c) <= target && end(c) > target)) {
          const next = adjacent(target, rate < 0);
          if (Number.isFinite(next)) target = next;
          else if (all.length) target = rate < 0 ? left : right;
        }
        return bound(target, left, right);
      });
    }, 40);
    return () => clearInterval(timer);
  }, [playing, busy, all, rate, skip, left, right]);
  useEffect(() => {
    if ((rate > 0 && at >= right) || (rate < 0 && at <= left)) play(false);
  }, [at, left, right, rate]);
  const move = (e: React.PointerEvent<HTMLDivElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    seek(left + bound((e.clientX - rect.left) / rect.width, 0, 1) * span);
  };
  function step(sign: number) {
    const t = at + (sign * 1000) / (current?.fps || 15);
    if (skip && !all.some((c) => start(c) <= t && end(c) > t)) {
      const next = adjacent(t, sign < 0);
      if (Number.isFinite(next)) {
        jump(next);
        return;
      }
    }
    jump(t);
  }
  function shift(n: number) {
    const next = Math.max(span / 2, focus + n * span);
    play(false);
    setFocus(next);
    seek(next);
  }
  async function latest() {
    try {
      const r = await api("recordings", { op: "list" });
      if (!r.clips.length) {
        fail("No clips yet.");
        return;
      }
      const target = start(r.clips[0]);
      setFocus(target);
      jump(target);
      reload((x) => x + 1);
    } catch {
      fail("Could not read recent clips.");
    }
  }
  const rateOptions = rates.map((r) => (
    <option key={r} value={r}>
      {r < 0 ? "Reverse " : ""}
      {Math.abs(r)}×
    </option>
  ));
  return (
    <div className="timeline">
      <div className="filters">
        <button title="Previous interval" onClick={() => shift(-1)}>
          <ChevronLeft />
        </button>
        <input
          aria-label="Timeline date and time"
          type="datetime-local"
          value={inputDate(focus)}
          onChange={(e) => {
            const t = new Date(e.target.value).getTime();
            if (Number.isFinite(t) && t > 0) {
              setFocus(t);
              jump(t);
            }
          }}
        />
        <button title="Next interval" onClick={() => shift(1)}>
          <ChevronRight />
        </button>
        <select
          aria-label="Timeline range"
          value={span}
          onChange={(e) => {
            play(false);
            setFocus(at);
            zoom(Number(e.target.value));
          }}
        >
          {[1, 5, 15, 60, 360, 1440].map((m) => (
            <option key={m} value={m * 60000}>
              {m < 60 ? m + " min" : m / 60 + " h"}
            </option>
          ))}
        </select>
        <button onClick={latest}>
          <RotateCcw />
          Latest clip
        </button>
      </div>
      <div className="filters cam-pick">
        {cams.map((c) => (
          <button
            key={c.id}
            className={list.includes(c.id) ? "active" : ""}
            aria-pressed={list.includes(c.id)}
            disabled={list.includes(c.id) ? list.length <= 1 : list.length >= 6}
            onClick={() =>
              include((ids) =>
                ids.includes(c.id)
                  ? ids.filter((id) => id !== c.id)
                  : [...ids, c.id],
              )
            }
          >
            {c.name}
          </button>
        ))}
      </div>
      {error && <p role="alert">{error}</p>}
      <div className={"review-grid count-" + rows.length}>
        {rows.map(({ cam }, i) => (
          <Tile
            key={cam.id}
            cam={cam}
            clip={active[i]}
            at={at}
            playing={playing}
            rate={rate}
            audio={cam.id === audio}
            toggle={() => listen(audio === cam.id ? "" : cam.id)}
            admin={admin}
            selected={selected.some((c) => c.id === active[i]?.id)}
            select={select}
          />
        ))}
      </div>
      <div className="transport">
        <span>
          {day(at)} · {time(at, true)}
        </span>
        <button title="Previous frame" onClick={() => step(-1)}>
          <SkipBack />
        </button>
        <button
          title={playing ? "Pause timeline" : "Play timeline"}
          disabled={busy || !all.length}
          onClick={() => play(!playing)}
        >
          {playing ? <Pause /> : <Play />}
        </button>
        <button title="Next frame" onClick={() => step(1)}>
          <SkipForward />
        </button>
        <select
          aria-label="Timeline speed"
          value={rate}
          onChange={(e) => speed(Number(e.target.value))}
        >
          {rateOptions}
        </select>
        <label>
          <input
            type="checkbox"
            checked={skip}
            onChange={(e) => gaps(e.target.checked)}
          />
          Skip gaps
        </label>
        {current && (
          <button onClick={() => openClip(current, at)}>Open clip</button>
        )}
      </div>
      <div className="scale-row">
        <small>{time(left)}</small>
        <small>{time(focus)}</small>
        <small>{time(right)}</small>
      </div>
      <div
        className="time-axis"
        aria-label="Shared playhead"
        role="slider"
        tabIndex={0}
        aria-valuemin={Math.floor(left)}
        aria-valuemax={Math.ceil(right)}
        aria-valuenow={Math.floor(at)}
        aria-valuetext={time(at, true)}
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
            e.preventDefault();
            step(e.key === "ArrowLeft" ? -1 : 1);
          } else if (e.key === " ") {
            e.preventDefault();
            play(!playing);
          }
        }}
        onPointerDown={(e) => {
          play(false);
          isDragging.current = true;
          e.currentTarget.setPointerCapture(e.pointerId);
          move(e);
        }}
        onPointerMove={(e) => {
          if (isDragging.current) move(e);
        }}
        onLostPointerCapture={() => {
          isDragging.current = false;
        }}
      >
        {rows.map((r) => (
          <div className="time-lane" key={r.cam.id} title={r.cam.name}>
            {r.clips.map((c) => (
              <i
                key={c.id}
                className={
                  c.fault ? "fault" : c.pinned || c.held ? "protected" : ""
                }
                style={{
                  left: (100 * (start(c) - left)) / span + "%",
                  width: (100 * (end(c) - start(c))) / span + "%",
                }}
              />
            ))}
          </div>
        ))}
        <div
          className="playhead"
          style={{ left: (100 * (at - left)) / span + "%" }}
        />
      </div>
      <small>
        {busy
          ? "Reading timeline…"
          : !all.length
            ? "No footage in this interval. Try Latest clip or choose a different time."
            : "Drag to scrub all views. Gold marks protected clips. Blank areas have no footage."}
      </small>
    </div>
  );
}
