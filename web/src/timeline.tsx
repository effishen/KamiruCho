import { KamiruIcon } from "./brand";
import {
  memo,
  useEffectEvent,
  useState,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
} from "react";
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
  ArrowUpRight,
  ChevronDown,
  Grid2X2,
  VideoOff,
  Plus,
  Minus,
} from "lucide-react";
import { api } from "./live";
import {
  type HistoryCam,
  type Clip,
  type PlaybackProfile,
  matchCamera,
  playbackBlob,
  attachPlayback,
  hasPlaybackFrame,
  playbackReady,
} from "./review";

const time = (ms: number, precise = false) =>
  new Date(ms).toLocaleTimeString([], {
    hour: "2-digit",
    hourCycle: "h23",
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
const rates = [0.1, 0.25, 0.5, 1, 1.5, 2, 4, 8, 16, 32, 64, 128];

// Ask the browser about sustained HEVC decoding. If it is unsure, use
// server previews. A decoder failure also disables this path for the review.
async function efficientHevc() {
  const contentType = 'video/mp4; codecs="hvc1.1.6.L150.B0"';
  if (
    !navigator.mediaCapabilities ||
    document.createElement("video").canPlayType(contentType) !== "probably"
  )
    return false;
  const info = await navigator.mediaCapabilities.decodingInfo({
    type: "file",
    video: {
      contentType,
      width: 3840,
      height: 2160,
      bitrate: 8000000,
      framerate: 30,
    },
  });
  return info.supported && info.smooth && info.powerEfficient;
}

// A mounted clip owns one verified blob URL. Keep the adjacent clip mounted
// across the boundary so its decoded frame is ready when the clock reaches it.
function Segment({
  clip,
  active,
  visible,
  at,
  rate,
  playing,
  audio,
  initialProfile,
  fallback,
  screen,
  ready,
  failed,
}: {
  clip: Clip;
  active: boolean;
  visible: boolean;
  at: number;
  rate: number;
  playing: boolean;
  audio: boolean;
  initialProfile: PlaybackProfile;
  fallback: () => void;
  screen: React.RefObject<HTMLCanvasElement | null>;
  ready: () => void;
  failed: () => void;
}) {
  const [media, source] = useState<{ url: string; signal: AbortSignal }>();
  const src = media && !media.signal.aborted ? media.url : "";
  const [fault, fail] = useState(false);
  const video = useRef<HTMLVideoElement>(null);
  const id = clip.id;
  // Speed adjustments and pauses must not reload an in-flight clip.
  const [profile, setProfile] = useState(initialProfile);
  const [retried, retry] = useState(false);
  function decodeError() {
    if (profile !== "timeline-native") {
      if (!visible && !retried) retry(true);
      else fail(true);
      return;
    }
    fallback();
    setProfile("timeline-fast");
  }
  useLayoutEffect(() => {
    const element = video.current;
    if (!element || !src) return;
    // Hidden workspaces can still render while a read finishes. Attach
    // sources only in a visible layout and release them when it is hidden.
    element.src = src;
    return () => {
      element.pause();
      element.muted = true;
      element.removeAttribute("src");
      element.load();
    };
  }, [src]);
  useLayoutEffect(() => {
    source(undefined);
    fail(false);
    const cancel = new AbortController();
    playbackBlob(id, cancel.signal, profile)
      .then((blob) =>
        attachPlayback(blob, cancel.signal, (url) =>
          source({ url, signal: cancel.signal }),
        ),
      )
      .catch(() => {
        if (!cancel.signal.aborted) fail(true);
      });
    return () => cancel.abort();
  }, [id, profile, retried]);
  useEffect(() => {
    if (!active || visible || fault) return;
    const timer = setTimeout(() => fail(true), 90000);
    return () => clearTimeout(timer);
  }, [active, visible, fault]);
  useEffect(() => {
    if (!src || !active || visible || fault) return;
    const timer = setTimeout(
      () => {
        if (profile === "timeline-native") decodeError();
        else if (!retried) retry(true);
        else fail(true);
      },
      profile === "timeline-native" ? 3500 : 5500,
    );
    return () => clearTimeout(timer);
  }, [src, profile, active, visible, fault, retried]);
  // Keep the last presented frame during a seek. Some decoders discard
  // their video surface before assigning the next frame, even with a blob.
  const painted = useRef<number | undefined>(undefined);
  const seekFrame = useRef<number | undefined>(undefined);
  const desired = useRef(0);
  function cancelSeek() {
    if (seekFrame.current !== undefined)
      cancelAnimationFrame(seekFrame.current);
    seekFrame.current = undefined;
  }
  function reveal() {
    const v = video.current,
      canvas = screen.current;
    if (
      !active ||
      !canvas ||
      !v ||
      v.readyState < 2 ||
      v.seeking ||
      !v.videoWidth ||
      !v.videoHeight
    )
      return;
    if (!visible && (seekFrame.current !== undefined || !hasPlaybackFrame(v)))
      return;
    const context = canvas.getContext("2d", { alpha: false });
    if (!context) {
      fail(true);
      return;
    }
    if (canvas.width !== v.videoWidth || canvas.height !== v.videoHeight) {
      canvas.width = v.videoWidth;
      canvas.height = v.videoHeight;
    }
    context.drawImage(v, 0, 0);
    painted.current = v.currentTime;
    if (!visible) ready();
  }
  // At high speed a silent decoder's independent clock can advance by
  // several seconds while the browser is presenting other cameras. Drive
  // those frames from the shared playhead, just as for reverse playback.
  const forward =
    active && playing && rate >= 0.25 && rate <= 8 && (rate < 4 || audio);
  useLayoutEffect(() => {
    const v = video.current;
    if (!v || !forward || !visible || !v.requestVideoFrameCallback) return;
    let frame = v.requestVideoFrameCallback(paint);
    function paint() {
      reveal();
      frame = v!.requestVideoFrameCallback(paint);
    }
    return () => v.cancelVideoFrameCallback(frame);
  }, [src, forward, visible]);
  function quiet(player: HTMLVideoElement) {
    if (!audio || !forward) {
      if (!player.muted) player.muted = true;
      if (player.volume !== 0) player.volume = 0;
    }
  }
  const lastSeek = useRef<number | undefined>(undefined);
  function sync() {
    if (fault) {
      if (active) failed();
      return;
    }
    const v = video.current;
    if (!src || !v || !playbackReady(v)) return;
    if (audio && forward) {
      if (v.volume !== 1) v.volume = 1;
      v.muted = false;
    } else quiet(v);
    if (!forward && !v.paused) v.pause();
    const last = Math.max(0, v.duration - 0.5 / (clip.fps || 15));
    const t = active
      ? bound((at - start(clip)) / 1000, 0, last)
      : rate < 0
        ? last
        : 0;
    if (!Number.isFinite(t)) return;
    // A tick spans several frames at high speeds. Continually seeking to
    // correct one tick of drift can starve the decoder.
    const tolerance = forward ? Math.max(0.16, rate * 0.1) : 0.002;
    // Never interrupt a decoder flush. If the user scrubs again before it
    // finishes, the seeked event will pick up the latest paused position.
    if (
      !v.seeking &&
      Math.abs(v.currentTime - t) > tolerance &&
      (forward || lastSeek.current !== t)
    ) {
      // The decoder can finish between ticks before its seeked event
      // reaches React. Paint that surface before beginning the next seek.
      if (visible && !forward && playing && painted.current !== v.currentTime)
        reveal();
      if (forward) {
        cancelSeek();
        v.currentTime = t;
      } else {
        // A completed seek can still be presenting its frame. Starting
        // another from that event can flush the decoder before it paints.
        // Coalesce scrub requests and let the browser finish the frame.
        desired.current = t;
        seekFrame.current ??= requestAnimationFrame(() => {
          seekFrame.current = undefined;
          if (v !== video.current || !v.isConnected || v.seeking) return;
          lastSeek.current = desired.current;
          v.currentTime = desired.current;
        });
      }
    } else if (!v.seeking) cancelSeek();
    if (!visible || (forward && !v.requestVideoFrameCallback)) reveal();
    if (forward) {
      lastSeek.current = undefined;
      if (v.playbackRate !== rate) v.playbackRate = rate;
      if (v.paused && !v.ended) {
        const started = v.play();
        quiet(v);
        started.catch((e) => {
          if (e.name !== "NotAllowedError" || !v.isConnected || v.muted) return;
          v.muted = true;
          v.play().catch(() => {});
        });
      }
    }
  }
  useLayoutEffect(() => {
    lastSeek.current = undefined;
    painted.current = undefined;
    return cancelSeek;
  }, [src]);
  useLayoutEffect(() => {
    if (!active || visible || !src || fault) return;
    // Recheck a delayed first surface even if no further event arrives.
    const timer = setInterval(sync, 65);
    return () => clearInterval(timer);
  }, [src, active, visible, fault, at, playing, rate, audio]);
  useLayoutEffect(sync, [
    src,
    active,
    visible,
    at,
    playing,
    rate,
    audio,
    fault,
  ]);
  return src && !fault ? (
    <video
      key={src}
      ref={video}
      muted
      playsInline
      preload="auto"
      aria-hidden="true"
      data-active={active}
      onPlay={(e) => quiet(e.currentTarget)}
      onPlaying={(e) => quiet(e.currentTarget)}
      onVolumeChange={(e) => quiet(e.currentTarget)}
      onDurationChange={sync}
      onLoadedData={sync}
      onCanPlay={visible ? reveal : sync}
      onSeeked={(e) => {
        if (visible) reveal();
        const behind = Math.abs(
          at - start(clip) - e.currentTarget.currentTime * 1000,
        );
        if (!playing || !visible || (active && !forward && behind > 500))
          sync();
      }}
      onError={decodeError}
    />
  ) : null;
}

function continuous(a: Clip, b: Clip) {
  return end(a) === start(b) || end(b) === start(a);
}

function Tile({
  cam,
  clip,
  adjacent,
  loading,
  buffering,
  profile,
  fallback,
  onReady,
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
  adjacent?: Clip;
  loading: boolean;
  buffering: boolean;
  profile: PlaybackProfile;
  fallback: () => void;
  onReady: (camera: string, clip: string) => void;
  at: number;
  playing: boolean;
  rate: number;
  selected: boolean;
  select: (c: Clip) => void;
  admin: boolean;
  audio: boolean;
  toggle: () => void;
}) {
  const [zoom, scale] = useState(1);
  const [tools, showTools] = useState(false);
  const [offset, move] = useState({ x: 0, y: 0 });
  const pan = useRef<number[]>([]);
  const screen = useRef<HTMLCanvasElement>(null);
  const [displayed, show] = useState<Clip>();
  const [fault, fail] = useState("");
  const ready = clip && displayed?.id === clip.id;
  const unavailable = clip && clip.id === fault;
  const hold =
    playing &&
    clip &&
    displayed &&
    !ready &&
    !unavailable &&
    continuous(displayed, clip);
  useLayoutEffect(() => {
    if (!ready && !hold) show(undefined);
    if (!unavailable) fail("");
    onReady(cam.id, (ready || unavailable) && clip ? clip.id : "");
  }, [cam.id, clip?.id, ready, hold, unavailable]);
  // Never hold a picture across a gap, an error, a seek or a camera change.
  const layers: Clip[] = [];
  if (clip && !unavailable) {
    layers.push(clip);
    if (ready && playing && adjacent && continuous(clip, adjacent)) {
      const remaining = rate < 0 ? at - start(clip) : end(clip) - at;
      if (remaining <= Math.abs(rate) * 5000) layers.push(adjacent);
    }
  }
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
        style={{ touchAction: zoom > 1 ? "none" : "pan-y" }}
        onWheel={(e) => {
          const grid = e.currentTarget.closest(".review-grid");
          if (grid && grid.scrollHeight > grid.clientHeight) return;
          adjust(zoom + (e.deltaY < 0 ? 0.25 : -0.25));
        }}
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
        {clip && !unavailable && (
          <canvas
            ref={screen}
            role="img"
            aria-label={cam.name + " recording"}
            style={{
              visibility: ready || hold ? "visible" : "hidden",
              transform: `translate(${offset.x}%,${offset.y}%) scale(${zoom})`,
            }}
          />
        )}
        {layers.map((part) => (
          <Segment
            key={part.id}
            clip={part}
            active={part.id === clip?.id}
            visible={part.id === displayed?.id}
            at={at}
            playing={playing && !buffering}
            rate={rate}
            initialProfile={profile}
            fallback={fallback}
            audio={audio && !!cam.listen}
            screen={screen}
            ready={() => show(part)}
            failed={() => {
              show(undefined);
              fail(part.id);
            }}
          />
        ))}
        {!clip ? (
          <small>
            {loading ? "Reading timeline…" : "No footage at this time"}
          </small>
        ) : unavailable ? (
          <small role="alert">
            Footage unavailable <button onClick={() => fail("")}>Retry</button>
          </small>
        ) : hold ? (
          <small className="review-buffer">Buffering next frame…</small>
        ) : !ready ? (
          <small>Verifying clip…</small>
        ) : null}
      </div>
      <div className="review-controls">
        <b title={cam.name}>
          <KamiruIcon /> {cam.name}
        </b>
        <button
          className="tile-tools"
          aria-label={"Controls for " + cam.name}
          aria-expanded={tools}
          onClick={() => showTools(!tools)}
        >
          <span>{cam.name}</span>
          <ChevronDown />
        </button>
        <div className={"tile-actions" + (tools ? " expanded" : "")}>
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
      </div>
    </article>
  );
}

type Row = { cam: HistoryCam; clips: Clip[] };
const ranges = [1, 5, 15, 60, 360, 1440].map((m) => m * 60000);
const duration = (span: number) =>
  span < 3600000 ? span / 60000 + " min" : span / 3600000 + " h";

// Maximise the 16:9 picture area while leaving room for each tile's controls.
// On a small screen scroll the pictures independently of the time controls.
function useGrid(count: number) {
  const grid = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = grid.current;
    if (!el || !count) return;
    const size = () => {
      const width = el.clientWidth,
        height = el.clientHeight;
      const minimum = width < 480 && count >= 4 ? 145 : 198;
      const max = Math.min(
        count,
        Math.max(1, Math.floor((width + 8) / (minimum + 8))),
      );
      let best = 0,
        columns = 1;
      for (let cols = 1; cols <= max; cols++) {
        const lines = Math.ceil(count / cols);
        const w = (width + 8) / cols - 8;
        const h = (height + 8) / lines - 8;
        const picture = Math.min((w * 9) / 16, h - (w <= 218 ? 30 : 36));
        if (picture > best) {
          columns = cols;
          best = picture;
        }
      }
      if (best < 68) columns = max;
      const lines = Math.ceil(count / columns);
      el.style.gridTemplateColumns = "repeat(" + columns + ", minmax(0, 1fr))";
      const rowHeight = Math.floor((height + 8) / lines) - 8;
      el.style.gridAutoRows = Math.max(104, rowHeight) + "px";
    };
    const observer = new ResizeObserver(size);
    observer.observe(el);
    size();
    return () => observer.disconnect();
  }, [count]);
  return grid;
}

// The shared clock ticks up to 25 times per second. Rebuild the clip markers
// only for a new interval or selection. Merge touching markers on dense days.
const Markers = memo(function Markers({
  rows,
  left,
  span,
}: {
  rows: Row[];
  left: number;
  span: number;
}) {
  return rows.map(({ cam, clips }) => {
    const bars: { from: number; to: number; kind: string }[] = [];
    for (const clip of clips) {
      const from = Math.max(left, start(clip));
      const to = Math.min(left + span, end(clip));
      if (to <= from) continue;
      const kind = clip.fault
        ? "fault"
        : clip.pinned || clip.held
          ? "protected"
          : "";
      const last = bars.at(-1);
      if (clips.length > 300 && last?.kind === kind && last.to >= from)
        last.to = Math.max(last.to, to);
      else bars.push({ from, to, kind });
    }
    return (
      <div className="time-lane" key={cam.id} title={cam.name}>
        {bars.map(({ from, to, kind }, i) => (
          <i
            key={i}
            className={kind}
            style={{
              left: (100 * (from - left)) / span + "%",
              width: (100 * (to - from)) / span + "%",
            }}
          />
        ))}
      </div>
    );
  });
});

type Gesture = {
  id: number;
  x: number;
  width: number;
  origin: number;
  scrub: boolean;
  moved: boolean;
};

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
  const [span, zoom] = useState(15 * 60 * 1000);
  const [at, seek] = useState(
    () => stamp ?? (anchor ? start(anchor) : Date.now() - 60000),
  );
  // On first open show the last 15 minutes. Keep explicit clip jumps centred.
  const [focus, setFocus] = useState(() =>
    stamp !== undefined || anchor ? at : at + 60000 - span / 2,
  );
  const [playing, play] = useState(false),
    [rate, speed] = useState(1);
  const [skip, gaps] = useState(true),
    [audio, listen] = useState("");
  const [native, preferNative] = useState(false);
  useEffect(() => {
    let active = true;
    efficientHevc()
      .then((supported) => {
        if (active && supported) preferNative(true);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);
  const [list, include] = useState<string[] | null>(() => {
    const first = anchor && cams.find((c) => matchCamera(c, anchor));
    return (first ? [first, ...cams.filter((c) => c.id !== first.id)] : cams)
      .slice(0, 4)
      .map((c) => c.id);
  });
  const [picker, showPicker] = useState(false);
  const pickerPanel = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!picker) return;
    function outside(e: Event) {
      if (!pickerPanel.current?.contains(e.target as Node)) showPicker(false);
    }
    function escape(e: KeyboardEvent) {
      if (e.key === "Escape") showPicker(false);
    }
    document.addEventListener("pointerdown", outside);
    document.addEventListener("focusin", outside);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("focusin", outside);
      document.removeEventListener("keydown", escape);
    };
  }, [picker]);
  const [data, set] = useState<Clip[]>([]),
    [busy, wait] = useState(true),
    [error, fail] = useState(""),
    [rev, reload] = useState(0);
  const axis = useRef<HTMLDivElement>(null);
  const gesture = useRef<Gesture | null>(null);
  const [offset, preview] = useState(0);
  const latestRequest = useRef(0);
  // React preserves the timeline position across workspaces. Resume paused.
  useLayoutEffect(() => {
    play(false);
    preview(0);
    showPicker(false);
    return () => {
      gesture.current = null;
      latestRequest.current++;
    };
  }, []);
  const left = focus - span / 2,
    right = focus + span / 2;
  const byCamera = useMemo(() => {
    const map = new Map<string, Clip[]>();
    for (const clip of data) {
      const clips = map.get(clip.camera);
      if (clips) clips.push(clip);
      else map.set(clip.camera, [clip]);
    }
    for (const clips of map.values()) clips.sort((a, b) => start(a) - start(b));
    return map;
  }, [data]);
  const rows = useMemo<Row[]>(() => {
    // Restrict every refresh to cameras this account can still review.
    const allowed = new Map(cams.map((c) => [c.id, c]));
    const chosen =
      list === null
        ? cams
        : list.map((id) => allowed.get(id)).filter((c): c is HistoryCam => !!c);
    return (chosen.length ? chosen : cams.slice(0, 1)).map((cam) => ({
      cam,
      clips: byCamera.get(cam.id.replaceAll("-", "")) ?? [],
    }));
  }, [cams, list, byCamera]);
  const tracks = useRef<HTMLDivElement>(null);
  const [overflow, pageTracks] = useState(false);
  useLayoutEffect(() => {
    const el = tracks.current;
    if (!el) return;
    const observer = new ResizeObserver(() =>
      pageTracks(el.scrollHeight > el.clientHeight + 1),
    );
    observer.observe(el);
    return () => observer.disconnect();
  }, [rows.length]);
  function scrollTracks(direction: number) {
    const el = tracks.current;
    if (el) el.scrollBy(0, direction * (el.clientHeight - 31));
  }
  const grid = useGrid(rows.length);
  const shown = rows.map((r) => r.cam.id);
  const allSelected = shown.length === cams.length;
  function choose(ids: string[] | null) {
    latestRequest.current++;
    include(ids);
    if (ids && !ids.includes(audio)) listen("");
  }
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
    // Coalesce consecutive date edits and rapid changes of scale.
    const timer = setTimeout(
      () =>
        load()
          .catch(() => {
            if (alive) fail("Could not read the timeline.");
          })
          .finally(() => {
            if (alive) wait(false);
          }),
      90,
    );
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [left, right, rev]);
  const indices = rows.map(({ clips }) =>
    clips.findIndex((c) => start(c) <= at && end(c) > at),
  );
  const active = rows.map(({ clips }, i) => clips[indices[i]]);
  const current = active.find(Boolean);
  const [ready, report] = useState<Record<string, string>>({});
  function onReady(camera: string, id: string) {
    report((v) => (v[camera] === id ? v : { ...v, [camera]: id }));
  }
  // Pause the shared clock at a slow handoff. Keep verified pictures visible
  // and allow the other cameras to continue once a failed tile has reported.
  const buffering =
    playing &&
    Math.abs(rate) <= 8 &&
    active.some((clip, i) => clip && ready[rows[i].cam.id] !== clip.id);
  const jump = (at: number) => {
    latestRequest.current++;
    play(false);
    seek(at);
    if (at < left || at >= right) setFocus(Math.max(at, span / 2));
  };
  function adjacent(target: number, reverse: boolean) {
    let point = reverse ? -Infinity : Infinity;
    for (const c of all) {
      if (reverse && end(c) <= target) point = Math.max(point, end(c) - 1);
      else if (!reverse && start(c) > target) point = Math.min(point, start(c));
    }
    return point;
  }
  // At normal review speeds, land on the first available frame of the
  // adjoining clip before advancing again. A delayed render can otherwise
  // carry the clock past a handoff while the old tile is still on screen.
  const edge = active.reduce(
    (nearest, c) => {
      if (!c || Math.abs(rate) > 8) return nearest;
      return rate < 0
        ? Math.max(nearest, start(c) - 1)
        : Math.min(nearest, end(c));
    },
    rate < 0 ? -Infinity : Infinity,
  );
  useLayoutEffect(() => {
    if (!playing || busy || buffering) return;
    let last = performance.now();
    const timer = setInterval(
      () => {
        const now = performance.now();
        // A busy display can deliver timers in bursts. Bound catch-up
        // steps so a delayed paint does not skip a long span of footage.
        const delta = Math.min(now - last, 110) * rate;
        last = now;
        seek((t) => {
          let target =
            rate < 0 ? Math.max(edge, t + delta) : Math.min(edge, t + delta);
          if (skip && !all.some((c) => start(c) <= target && end(c) > target)) {
            const next = adjacent(target, rate < 0);
            if (Number.isFinite(next)) target = next;
            else if (all.length) target = rate < 0 ? left : right;
          }
          return bound(target, left, right);
        });
      },
      // Leave time for a seek and paint before asking for the next one.
      Math.abs(rate) >= 4 ? 80 : 40,
    );
    return () => clearInterval(timer);
  }, [playing, busy, buffering, all, rate, skip, left, right, edge]);
  useEffect(() => {
    if ((rate > 0 && at >= right) || (rate < 0 && at <= left)) play(false);
  }, [at, left, right, rate]);
  function pan(delta: number) {
    latestRequest.current++;
    play(false);
    const shift = Math.max(-left, delta);
    setFocus(focus + shift);
    seek(at + shift);
  }
  function resize(next: number) {
    if (!next || next === span || gesture.current) return;
    latestRequest.current++;
    play(false);
    // Keep the same instant under the playhead when changing scale.
    setFocus(Math.max(next / 2, at + ((focus - at) * next) / span));
    zoom(next);
  }
  const range = ranges.indexOf(span);
  const scrollZoom = useEffectEvent((direction: number) =>
    resize(ranges[range + direction]),
  );
  const haveCameras = cams.length > 0;
  useEffect(() => {
    const el = axis.current;
    if (!el) return;
    let last = -Infinity;
    function wheel(event: WheelEvent) {
      if (event.ctrlKey || event.metaKey || event.shiftKey || !event.deltaY)
        return;
      event.preventDefault();
      const now = performance.now();
      if (now - last < 130) return;
      last = now;
      scrollZoom(Math.sign(event.deltaY));
    }
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
  }, [haveCameras]);
  function move(e: React.PointerEvent<HTMLDivElement>, finish = false) {
    const drag = gesture.current;
    if (!drag || drag.id !== e.pointerId) return;
    const distance = e.clientX - drag.x;
    if (Math.abs(distance) > 4) drag.moved = true;
    if (finish) {
      gesture.current = null;
      preview(0);
    }
    if (drag.scrub || (!drag.moved && finish)) {
      // Dragging the handle scrubs. A simple tap seeks on any camera lane.
      if (drag.scrub && !drag.moved && !finish) return;
      seek(left + bound((e.clientX - drag.origin) / drag.width, 0, 1) * span);
    } else if (drag.moved) {
      // Move the tracks under the fixed playhead. Fetch only on release.
      const shift = Math.max(
        -left,
        Math.round((-distance * span) / drag.width),
      );
      if (finish) pan(shift);
      else preview(shift);
    }
  }
  function step(sign: number) {
    const t = Math.max(0, at + (sign * 1000) / (current?.fps || 15));
    if (skip && !all.some((c) => start(c) <= t && end(c) > t)) {
      const next = adjacent(t, sign < 0);
      if (Number.isFinite(next)) {
        jump(next);
        return;
      }
    }
    jump(t);
  }
  function goToDate(value: string) {
    const t = new Date(value).getTime();
    if (Number.isFinite(t) && t > 0) {
      setFocus(t);
      jump(t);
    }
  }
  async function latest() {
    const request = ++latestRequest.current;
    play(false);
    try {
      const r = await api("recordings", { op: "list" });
      let newest: Clip | undefined = r.clips.find((c: Clip) =>
        rows.some(({ cam }) => matchCamera(cam, c)),
      );
      if (!newest && r.more) {
        for (const { cam } of rows) {
          if (request !== latestRequest.current) return;
          const result = await api("recordings", {
            op: "list",
            camera: cam.id,
          });
          const clip: Clip | undefined = result.clips[0];
          if (clip && (!newest || start(clip) > start(newest))) newest = clip;
        }
      }
      if (request !== latestRequest.current) return;
      if (!newest) {
        fail("No clips for the selected cameras.");
        return;
      }
      const target = start(newest);
      const tail = Math.min(span / 2, Math.max(60000, end(newest) - target));
      setFocus(Math.max(span / 2, target - span / 2 + tail));
      seek(target);
      reload((x) => x + 1);
    } catch {
      if (request === latestRequest.current)
        fail("Could not read recent clips.");
    }
  }
  function transport(direction: 1 | -1) {
    latestRequest.current++;
    if (playing && Math.sign(rate) === direction) {
      play(false);
      return;
    }
    speed(Math.abs(rate) * direction);
    play(true);
  }
  const forward = playing && rate > 0,
    reverse = playing && rate < 0;
  const rateOptions = rates.map((r) => (
    <option key={r} value={r}>
      {r}×
    </option>
  ));
  if (!cams.length)
    return (
      <div className="blank">
        <VideoOff />
        <h2>No cameras to review</h2>
        <p>
          Recordings appear here when you have access to a camera’s history.
        </p>
      </div>
    );
  return (
    <div className="timeline">
      <div className="review-stage">
        <aside
          ref={pickerPanel}
          className="cam-pick"
          aria-label="Timeline cameras"
        >
          <div className="cam-heading">
            <b>Cameras</b>
            <button
              aria-expanded={picker}
              aria-controls="timeline-cameras"
              onClick={() => showPicker(!picker)}
            >
              Cameras <ChevronDown />
            </button>
            <small>
              {rows.length} of {cams.length}
            </small>
          </div>
          <button
            className={"pick-all" + (allSelected ? " active" : "")}
            aria-pressed={allSelected}
            onClick={() => {
              choose(null);
              showPicker(false);
            }}
          >
            <Grid2X2 /> All cameras
          </button>
          <div
            id="timeline-cameras"
            className={"cam-list" + (picker ? " expanded" : "")}
          >
            {cams.map((cam) => {
              const checked = shown.includes(cam.id);
              return (
                <button
                  key={cam.id}
                  title={cam.name}
                  aria-pressed={checked}
                  disabled={checked && shown.length === 1}
                  onClick={() =>
                    choose(
                      checked
                        ? shown.filter((id) => id !== cam.id)
                        : [...shown, cam.id],
                    )
                  }
                >
                  <i>{checked && <Check />}</i>
                  <span>{cam.name}</span>
                </button>
              );
            })}
          </div>
        </aside>
        <div className="review-grid" ref={grid}>
          {rows.map(({ cam, clips }, i) => (
            <Tile
              key={cam.id}
              cam={cam}
              clip={active[i]}
              loading={busy}
              buffering={buffering}
              profile={
                rows.length > 1 && Math.abs(rate) >= 4
                  ? native
                    ? "timeline-native"
                    : "timeline-fast"
                  : "compatible"
              }
              fallback={() => preferNative(false)}
              onReady={onReady}
              adjacent={clips[indices[i] + (rate < 0 ? -1 : 1)]}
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
      </div>
      <div className="review-dock">
        <div className="transport">
          <div className="review-clock">
            <small>{day(at + offset)}</small>
            <b>{time(at + offset, true)}</b>
            {buffering && <small>Buffering</small>}
          </div>
          <div className="play-buttons">
            <button title="Previous frame" onClick={() => step(-1)}>
              <SkipBack />
            </button>
            <button
              title={reverse ? "Pause reverse playback" : "Reverse play"}
              disabled={busy || !all.length}
              className={reverse ? "active" : ""}
              onClick={() => transport(-1)}
            >
              {reverse ? (
                <Pause />
              ) : (
                <Play style={{ transform: "scaleX(-1)" }} />
              )}
            </button>
            <button
              title={forward ? "Pause timeline" : "Play timeline"}
              disabled={busy || !all.length}
              className="primary"
              onClick={() => transport(1)}
            >
              {forward ? <Pause /> : <Play />}
            </button>
            <button title="Next frame" onClick={() => step(1)}>
              <SkipForward />
            </button>
            <select
              aria-label="Timeline speed"
              value={Math.abs(rate)}
              onChange={(e) => speed(Math.sign(rate) * Number(e.target.value))}
            >
              {rateOptions}
            </select>
          </div>
          <div className="play-options">
            <label>
              <input
                type="checkbox"
                checked={skip}
                onChange={(e) => gaps(e.target.checked)}
              />
              Skip gaps
            </label>
            <button
              disabled={!current}
              onClick={() => current && openClip(current, at)}
            >
              Open clip <ArrowUpRight />
            </button>
          </div>
        </div>
        <div className="time-controls">
          <div className="time-shift">
            <button
              title="Previous interval"
              onClick={() => pan(-span)}
              disabled={left <= 0}
            >
              <ChevronLeft /> Earlier
            </button>
            <button title="Next interval" onClick={() => pan(span)}>
              Later <ChevronRight />
            </button>
          </div>
          <label className="time-entry">
            <span>Go to</span>
            <input
              aria-label="Timeline date and time"
              type="datetime-local"
              value={inputDate(at)}
              onChange={(e) => goToDate(e.target.value)}
              onFocus={() => play(false)}
            />
          </label>
          <button className="to-latest" onClick={latest}>
            <RotateCcw /> Latest clip
          </button>
          <div className="time-zoom">
            <button
              title="Zoom out timeline"
              disabled={range === ranges.length - 1}
              onClick={() => resize(ranges[range + 1])}
            >
              <Minus />
            </button>
            <select
              aria-label="Timeline range"
              value={span}
              onChange={(e) => resize(Number(e.target.value))}
            >
              {ranges.map((r) => (
                <option key={r} value={r}>
                  {duration(r)}
                </option>
              ))}
            </select>
            <button
              title="Zoom in timeline"
              disabled={range === 0}
              onClick={() => resize(ranges[range - 1])}
            >
              <Plus />
            </button>
          </div>
        </div>
        {error && (
          <p role="alert">
            {error} <button onClick={() => reload((v) => v + 1)}>Retry</button>
          </p>
        )}
        <div
          ref={tracks}
          className={"time-tracks" + (rows.length > 4 ? " dense" : "")}
          aria-label="Recording tracks"
          role="group"
        >
          <div className="track-names">
            <div className="track-scroll">
              {overflow && (
                <>
                  <button
                    title="Previous camera tracks"
                    onClick={() => scrollTracks(-1)}
                  >
                    <ChevronDown style={{ transform: "rotate(180deg)" }} />
                  </button>
                  <button
                    title="More camera tracks"
                    onClick={() => scrollTracks(1)}
                  >
                    <ChevronDown />
                  </button>
                  <small>{rows.length} tracks</small>
                </>
              )}
            </div>
            {rows.map(({ cam }) => (
              <span key={cam.id} title={cam.name}>
                {cam.name}
              </span>
            ))}
          </div>
          <div
            ref={axis}
            className="time-axis"
            aria-label="Shared playhead"
            role="slider"
            tabIndex={0}
            aria-valuemin={Math.floor(left + offset)}
            aria-valuemax={Math.ceil(right + offset)}
            aria-valuenow={Math.floor(at + offset)}
            aria-valuetext={day(at + offset) + " " + time(at + offset, true)}
            onKeyDown={(e) => {
              if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
                e.preventDefault();
                step(e.key === "ArrowLeft" ? -1 : 1);
              } else if (e.key === "PageUp" || e.key === "PageDown") {
                e.preventDefault();
                pan(e.key === "PageUp" ? -span : span);
              } else if (e.key === " ") {
                e.preventDefault();
                if (!busy && all.length) play(!playing);
              }
            }}
            onPointerDown={(e) => {
              if (!e.isPrimary || e.button !== 0 || gesture.current) return;
              latestRequest.current++;
              play(false);
              const { left: origin, width } =
                e.currentTarget.getBoundingClientRect();
              const x = e.clientX;
              const scrub =
                Math.abs(x - origin - ((at - left) * width) / span) <= 10;
              gesture.current = {
                id: e.pointerId,
                x,
                origin,
                width,
                scrub,
                moved: false,
              };
              e.currentTarget.setPointerCapture(e.pointerId);
            }}
            onPointerMove={(e) => move(e)}
            onPointerUp={(e) => move(e, true)}
            onLostPointerCapture={(e) => {
              if (gesture.current?.id === e.pointerId) {
                gesture.current = null;
                preview(0);
              }
            }}
          >
            <div className="scale-row">
              {[0, 1, 2, 3, 4].map((i) => {
                const stamp = left + offset + (i * span) / 4;
                const crossDay = day(left + offset) !== day(right + offset);
                return (
                  <small key={i}>
                    {crossDay && (i === 0 || i === 4) ? day(stamp) + " · " : ""}
                    {time(stamp)}
                  </small>
                );
              })}
            </div>
            <div className="time-window">
              <div
                style={{
                  transform: "translateX(" + (-100 * offset) / span + "%)",
                }}
              >
                <Markers rows={rows} left={left} span={span} />
              </div>
            </div>
            <div
              className="playhead"
              style={{ left: (100 * (at - left)) / span + "%" }}
            />
          </div>
        </div>
        <div className="timeline-guide">
          <small role="status">
            {offset
              ? "Release to load the selected time."
              : busy
                ? "Reading timeline…"
                : !all.length
                  ? "No footage in this interval. Try Latest clip or choose a different time."
                  : "Drag the tracks to move through time. Drag the playhead to scrub. Scroll to zoom."}
          </small>
          <div className="track-key">
            <small>Recording</small>
            <small>Protected</small>
            <small>Fault</small>
          </div>
        </div>
      </div>
    </div>
  );
}
