import { useState, useEffect, useRef } from "react";
import {
  ChevronRight,
  ChevronLeft,
  Download,
  Pin,
  RefreshCw,
  Film,
  PinOff,
  ArrowRight,
} from "lucide-react";
import { api, type Cam } from "./live";
type Clip = {
  id: string;
  camera: string;
  start: number;
  end: number;
  state: "local" | "both" | "archive";
  pinned: number;
  bytes: number;
  fault: string | null;
};
const clock = (n: number) =>
  new Date(n * 1000).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
const date = (n: number) =>
  new Date(n * 1000).toLocaleDateString([], {
    month: "short",
    day: "numeric",
    year: "numeric",
  });
export function LibraryView({ cams }: { cams: Cam[] }) {
  const [cam, filter] = useState(""),
    [day, onDay] = useState(""),
    [pinned, onlyPins] = useState(false);
  const [offset, page] = useState(0),
    [more, next] = useState(false),
    [clips, list] = useState<Clip[]>([]);
  const [pick, select] = useState(""),
    [file, setFile] = useState<{ id: string; url: string }>();
  const [error, fail] = useState(""),
    [loading, setLoading] = useState(true),
    [refresh, change] = useState(0);
  const video = useRef<HTMLVideoElement>(null);
  const [speed, setSpeed] = useState(1);
  const [auto, advance] = useState(false);
  const seq = useRef(0);
  const name = (c: Clip) =>
    cams.find((v) => v.id.replaceAll("-", "") === c.camera)?.name ||
    "Removed camera";
  const update = () => change((x) => x + 1);
  useEffect(() => {
    let alive = true;
    async function load() {
      const range: Record<string, number> = {};
      if (day) {
        const t = new Date(day + "T00:00:00");
        range.since = Math.floor(+t / 1000);
        t.setDate(t.getDate() + 1);
        range.until = Math.floor(+t / 1000);
      }
      try {
        const r = await api("recordings", {
          op: "list",
          camera: cam,
          pinned,
          offset,
          ...range,
        });
        if (alive) {
          list(r.clips);
          next(r.more);
          select((current) =>
            r.clips.some((c: Clip) => c.id === current)
              ? current
              : r.clips[0]?.id || "",
          );
        }
      } catch {
        if (alive) fail("Could not read the recording catalogue.");
      } finally {
        if (alive) setLoading(false);
      }
    }
    setLoading(true);
    fail("");
    load();
    const timer = window.setInterval(() => {
      if (!document.hidden && !pick) load();
    }, 10000);
    return () => {
      alive = false;
      clearInterval(timer);
    };
  }, [cam, day, pinned, offset, refresh]);
  const index = clips.findIndex((c) => c.id === pick);
  const clip = clips[index];
  const url = file?.id === pick ? file.url : undefined;
  useEffect(() => {
    if (!pick) return;
    let link: string | undefined;
    const controller = new AbortController();
    const n = ++seq.current;
    fail("");
    fetch("/api/recordings/" + pick, {
      headers: { "X-Kamiru": "1" },
      signal: controller.signal,
    })
      .then(async (r) => {
        if (r.status === 401) location.reload();
        if (!r.ok) throw Error();
        const blob = await r.blob();
        if (!controller.signal.aborted && n === seq.current) {
          link = URL.createObjectURL(blob);
          setFile({ id: pick, url: link });
        }
      })
      .catch(() => {
        if (!controller.signal.aborted)
          fail("Clip unavailable. Check the disk, archive and file integrity.");
      });
    return () => {
      controller.abort();
      if (link) URL.revokeObjectURL(link);
    };
  }, [pick, refresh]);
  async function pin() {
    try {
      await api("recordings", { op: "pin", id: clip.id, value: !clip.pinned });
      if (pinned) update();
      else
        list((old) =>
          old.map((c) =>
            c.id === clip.id ? { ...c, pinned: c.pinned ? 0 : 1 } : c,
          ),
        );
    } catch {
      fail("Could not change protection. Refresh and try again.");
    }
  }
  function reset() {
    page(0);
    advance(false);
    select("");
    list([]);
  }
  const older = clips.slice(index + 1).find((r) => r.camera === clip?.camera);
  const newer = clips
    .slice(0, Math.max(0, index))
    .reverse()
    .find((r) => r.camera === clip?.camera);
  function skip(c: Clip) {
    advance(true);
    select(c.id);
  }
  return (
    <>
      <div className="plugtitle">
        <h2>Recordings</h2>
        <button title="Refresh recordings" disabled={loading} onClick={update}>
          <RefreshCw />
        </button>
      </div>
      <div className="filters">
        <select
          aria-label="Filter camera"
          value={cam}
          onChange={(e) => {
            reset();
            filter(e.target.value);
          }}
        >
          <option value="">All cameras</option>
          {cams.map((c) => (
            <option key={c.id} value={c.id}>
              {c.name}
            </option>
          ))}
        </select>
        <input
          type="date"
          aria-label="Recording date"
          value={day}
          onChange={(e) => {
            reset();
            onDay(e.target.value);
          }}
        />
        <button
          aria-pressed={pinned}
          className={pinned ? "active" : ""}
          onClick={() => {
            reset();
            onlyPins(!pinned);
          }}
        >
          <Pin />
          Protected
        </button>
        {(day || cam || pinned) && (
          <button
            onClick={() => {
              reset();
              onDay("");
              filter("");
              onlyPins(false);
            }}
          >
            Clear
          </button>
        )}
      </div>
      {error && <p role="alert">{error}</p>}
      {!clip ? (
        <div className="blank">
          <Film />
          <h2>{loading ? "Reading catalogue…" : "No clips here"}</h2>
          {!loading && (
            <p>
              Check the filters or enable a camera in Installed. New clips
              appear after each segment closes.
            </p>
          )}
        </div>
      ) : (
        <div className="library">
          <div>
            <div className="screen">
              {url ? (
                <video
                  key={url}
                  controls
                  playsInline
                  ref={video}
                  src={url}
                  onLoadedMetadata={(e) => {
                    e.currentTarget.playbackRate = speed;
                    if (auto)
                      e.currentTarget.play().catch(() => advance(false));
                  }}
                  onPlay={() => advance(true)}
                  onEnded={() => {
                    if (auto && newer && newer.start <= clip.end + 2)
                      skip(newer);
                  }}
                  onError={() =>
                    fail(
                      "This browser could not decode the clip. Try exporting the MP4.",
                    )
                  }
                />
              ) : (
                <small>{error ? "Unavailable" : "Verifying clip…"}</small>
              )}
            </div>
            <div className="clipmeta">
              <b>{name(clip)}</b>
              <small>
                {date(clip.start)} · {clock(clip.start)} – {clock(clip.end)} ·{" "}
                {(clip.bytes / 1e6).toFixed(1)} MB
              </small>
            </div>
            <div className="plugactions">
              <button
                title="Earlier clip"
                disabled={!older}
                onClick={() => older && skip(older)}
              >
                <ChevronLeft />
              </button>
              <select
                aria-label="Playback speed"
                value={speed}
                onChange={(e) => {
                  const x = Number(e.target.value);
                  setSpeed(x);
                  if (video.current) video.current.playbackRate = x;
                }}
              >
                {[0.25, 0.5, 1, 1.5, 2, 4, 8].map((x) => (
                  <option key={x} value={x}>
                    {x}×
                  </option>
                ))}
              </select>
              <button
                title="Later clip"
                disabled={!newer}
                onClick={() => newer && skip(newer)}
              >
                <ChevronRight />
              </button>
              <button disabled={clip.state === "archive"} onClick={pin}>
                {clip.pinned ? (
                  <>
                    <PinOff />
                    Unprotect
                  </>
                ) : (
                  <>
                    <Pin />
                    Protect
                  </>
                )}
              </button>
              {url && (
                <a
                  className="export"
                  href={url}
                  download={
                    "KamiruCho-" +
                    clip.start +
                    "-" +
                    clip.id.slice(0, 8) +
                    ".mp4"
                  }
                >
                  <Download />
                  Export MP4
                </a>
              )}
            </div>
            {newer && newer.start > clip.end + 2 && (
              <small>There is a gap before the next clip.</small>
            )}
            {clip.fault && (
              <p role="alert">
                Archive verification needs attention. Local footage has been
                retained.
              </p>
            )}
          </div>
          <div className="cliplist">
            <div className="cliprows">
              {clips.map((c) => (
                <button
                  className={c.id === pick ? "active" : ""}
                  key={c.id}
                  onClick={() => skip(c)}
                >
                  <div>
                    <b>{name(c)}</b>
                    <small>
                      {date(c.start)} · {clock(c.start)}
                    </small>
                    <small>
                      {c.end - c.start}s ·{" "}
                      {c.state === "both"
                        ? "Local + archive"
                        : c.state === "local"
                          ? "Local"
                          : "Archive"}
                      {c.fault ? " · Check archive" : ""}
                    </small>
                  </div>
                  {c.pinned ? <Pin /> : <ArrowRight />}
                </button>
              ))}
            </div>
            <div className="spread">
              <button disabled={!offset} onClick={() => page(offset - 30)}>
                Newer
              </button>
              <small>
                {offset + 1}–{offset + clips.length}
              </small>
              <button disabled={!more} onClick={() => page(offset + 30)}>
                Older
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
