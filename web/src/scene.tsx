import { useRef, useState, useEffect, type RefObject } from "react";
import { Pause, Play } from "lucide-react";
import type { Clip } from "./review";
export type Region = [number, number, number, number];
export type Finding = {
  label: string;
  color: string;
  track?: string;
  score?: number;
  box: Region;
  state: string;
  similarity?: number;
  signature: string;
};
export type Observation = {
  camera: string;
  stamp: number;
  clip?: string;
  objects: Finding[];
  gap: boolean;
  motion: number;
  detail?: boolean;
  lighting?: {
    direction: "brighter" | "darker";
    before: number;
    after: number;
  };
  model: string;
  version: string;
  sampled: boolean;
  latencyMs?: number;
  ageMs?: number;
  skipped?: number;
  jpeg?: string;
};
export type Playback = { clip: Clip; seek?: number; row?: Observation };
type SceneElement = HTMLImageElement | HTMLVideoElement;
export const when = (n: number) => new Date(n).toLocaleString();
export function fileFor(s: string) {
  const bytes = Uint8Array.from(atob(s), (c) => c.charCodeAt(0));
  return URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
}
export async function thumbnail(
  source: SceneElement | ImageBitmap,
  area?: Region,
  limit = 640,
) {
  const w =
    "videoWidth" in source
      ? source.videoWidth
      : "naturalWidth" in source
        ? source.naturalWidth
        : Number(source.width);
  const h =
    "videoHeight" in source
      ? source.videoHeight
      : "naturalHeight" in source
        ? source.naturalHeight
        : Number(source.height);
  const rect = area || [0, 0, 1000, 1000];
  const dx = (w * (rect[2] - rect[0])) / 1000,
    dy = (h * (rect[3] - rect[1])) / 1000;
  if (dx < 8 || dy < 8) throw Error();
  const factor = Math.min(limit / Math.max(dx, dy), 1);
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(8, Math.round(dx * factor));
  canvas.height = Math.max(8, Math.round(dy * factor));
  canvas
    .getContext("2d")!
    .drawImage(
      source,
      (w * rect[0]) / 1000,
      (h * rect[1]) / 1000,
      dx,
      dy,
      0,
      0,
      canvas.width,
      canvas.height,
    );
  return canvas.toDataURL("image/jpeg", 0.9).split(",")[1];
}
function draw(b: Region) {
  return {
    left: b[0] / 10 + "%",
    top: b[1] / 10 + "%",
    width: (b[2] - b[0]) / 10 + "%",
    height: (b[3] - b[1]) / 10 + "%",
  };
}
function limit(n: number) {
  return Math.round(Math.max(0, Math.min(1000, n)));
}
export function Scene({
  row,
  playback,
  area,
  mark,
  media,
  waiting = "Waiting for a fresh frame…",
}: {
  row?: Observation;
  playback?: Playback;
  area?: Region;
  mark?: (v: Region) => void;
  media: RefObject<SceneElement | null>;
  waiting?: string;
}) {
  const [preview, setPreview] = useState<string>();
  const [clip, setClip] = useState<{ url: string; id: string }>();
  const [failed, fail] = useState(false);
  const [pos, seek] = useState(0);
  const [duration, setDuration] = useState(0);
  const [playing, play] = useState(false);
  const pointer = useRef<{ x: number; y: number } | undefined>(undefined);
  const [drag, drawBox] = useState<Region>();
  const id = playback?.clip.id;
  const scene = playback
    ? (playback.clip.state === "archive" ? "archive:" : "local:") +
      playback.clip.camera
    : "";
  useEffect(() => {
    if (!row?.jpeg || id) {
      setPreview(undefined);
      return;
    }
    const url = fileFor(row.jpeg);
    setPreview(url);
    return () => URL.revokeObjectURL(url);
  }, [row?.jpeg, id]);
  useEffect(() => {
    fail(false);
    setClip(undefined);
    seek(0);
    setDuration(0);
    play(false);
    if (!id) return;
    const signal = new AbortController();
    let url = "";
    fetch("/api/recordings/" + id, {
      headers: { "X-Kamiru": "1", "X-Kamiru-Scene": scene },
      signal: signal.signal,
    })
      .then(async (r) => {
        if (!r.ok) throw Error();
        const blob = await r.blob();
        if (!signal.signal.aborted) {
          url = URL.createObjectURL(blob);
          setClip({ url, id });
        }
      })
      .catch(() => {
        if (!signal.signal.aborted) fail(true);
      });
    return () => {
      signal.abort();
      if (url) URL.revokeObjectURL(url);
    };
  }, [id, scene]);
  const jump = () => {
    const el = media.current;
    if (el instanceof HTMLVideoElement && el.readyState > 0) {
      const time = playback?.seek || 0;
      el.pause();
      const target = Math.max(0, Math.min(time, el.duration - 0.04));
      if (Math.abs(el.currentTime - target) > 0.001) el.currentTime = target;
      seek(el.currentTime);
    }
  };
  useEffect(jump, [playback]);
  const ref = (v: SceneElement | null) => {
    media.current = v;
  };
  const coordinates = (e: React.PointerEvent) => {
    const r = e.currentTarget.getBoundingClientRect();
    return {
      x: limit(((e.clientX - r.left) * 1000) / r.width),
      y: limit(((e.clientY - r.top) * 1000) / r.height),
    };
  };
  const rect = (e: React.PointerEvent): Region => {
    const { x, y } = coordinates(e),
      a = pointer.current!;
    return [
      Math.min(a.x, x),
      Math.min(a.y, y),
      Math.max(a.x, x),
      Math.max(a.y, y),
    ];
  };
  const display = id
    ? Math.abs((playback?.seek || 0) - pos) < 0.75
      ? playback?.row
      : undefined
    : row;
  const mediaReady = id ? clip?.id === id : !!preview;
  return (
    <>
      <div
        className={"vision-image " + (mark && mediaReady ? "selectable" : "")}
        aria-label="Camera image"
        onPointerDown={(e) => {
          if (!mediaReady || !mark || e.button !== 0) return;
          if (media.current instanceof HTMLVideoElement) media.current.pause();
          pointer.current = coordinates(e);
          e.currentTarget.setPointerCapture(e.pointerId);
          drawBox(rect(e));
        }}
        onPointerMove={(e) => {
          if (pointer.current) drawBox(rect(e));
        }}
        onPointerCancel={() => {
          pointer.current = undefined;
          drawBox(undefined);
        }}
        onPointerUp={(e) => {
          if (!pointer.current) return;
          const b = rect(e);
          pointer.current = undefined;
          drawBox(undefined);
          if (b[2] - b[0] >= 12 && b[3] - b[1] >= 12) mark?.(b);
        }}
      >
        {id ? (
          clip?.id === id ? (
            <video
              key={id}
              src={clip.url}
              preload="auto"
              ref={ref}
              muted
              playsInline
              onLoadedMetadata={(e) => {
                setDuration(e.currentTarget.duration);
                jump();
              }}
              onTimeUpdate={(e) => seek(e.currentTarget.currentTime)}
              onPlay={() => play(true)}
              onPause={() => play(false)}
              onError={() => fail(true)}
            />
          ) : (
            <p>
              {failed ? "This recording is unavailable." : "Opening recording…"}
            </p>
          )
        ) : preview ? (
          <img
            draggable={false}
            alt="Sample from the selected camera"
            src={preview}
            ref={ref}
          />
        ) : (
          <p>{waiting}</p>
        )}
        {mediaReady &&
          display?.objects
            .filter((o) => o.state !== "lost")
            .map((o, i) => (
              <div
                key={i}
                className={"finding " + (o.label === "change" ? "change" : "")}
                style={draw(o.box)}
              >
                {o.label !== "change" && (
                  <span>
                    {o.label} {o.score && Math.round(o.score * 100) + "%"}
                  </span>
                )}
              </div>
            ))}
        {mediaReady && (drag || area) && (
          <div className="chosen-area" style={draw((drag || area)!)} />
        )}
      </div>
      {id && clip?.id === id && failed && (
        <p role="alert">
          Playback failed. Check your browser codec support or try the clip in
          Recordings.
        </p>
      )}
      {id && clip?.id === id && (
        <div className="vision-play">
          <button
            aria-label={playing ? "Pause clip" : "Play clip"}
            onClick={() => {
              const el = media.current;
              if (el instanceof HTMLVideoElement)
                playing ? el.pause() : el.play().catch(() => fail(true));
            }}
          >
            {playing ? <Pause /> : <Play />}
          </button>
          <input
            aria-label="Clip time"
            type="range"
            min={0}
            max={Number.isFinite(duration) ? duration : 0}
            step={0.05}
            value={pos}
            onChange={(e) => {
              const el = media.current;
              if (el instanceof HTMLVideoElement) {
                el.currentTime = Number(e.target.value);
                seek(el.currentTime);
              }
            }}
          />
          <small>{pos.toFixed(1)}s</small>
        </div>
      )}
    </>
  );
}
