import { useNav } from "./navigation";
import { useState, useEffect, useRef } from "react";
import {
  Check,
  FileCheck,
  Plus,
  Trash2,
  FolderOpen,
  Download,
  X,
} from "lucide-react";
import { api } from "./live";

export type HistoryCam = {
  removed?: boolean;
  id: string;
  name: string;
  listen?: boolean;
  export?: boolean;
  delete?: boolean;
};
export type Clip = {
  id: string;
  camera: string;
  start: number;
  end: number;
  startMs: number;
  endMs: number;
  fps: number;
  held: number;
  state: "local" | "both" | "archive";
  pinned: number;
  bytes: number;
  fault: string | null;
};
export type Incident = {
  id: string;
  title: string;
  note: string;
  clips: number;
  bytes: number;
  start: number;
  end: number;
  updated: number;
};
export const matchCamera = (c: HistoryCam, clip: Clip) =>
  c.id.replaceAll("-", "") === clip.camera;

// A verified read occupies one of Core's three slots. Queue locally while
// other tiles load, and drop obsolete requests when scrubbing or switching.
let availableReads = 3;
const waitingReads = new Set<() => void>();
function acquireRead(signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    signal.throwIfAborted();
    if (availableReads > 0) {
      availableReads--;
      resolve();
      return;
    }
    const start = () => {
      signal.removeEventListener("abort", cancel);
      waitingReads.delete(start);
      resolve();
    };
    const cancel = () => {
      waitingReads.delete(start);
      reject(signal.reason);
    };
    waitingReads.add(start);
    signal.addEventListener("abort", cancel, { once: true });
  });
}
function releaseRead() {
  const next = waitingReads.values().next();
  if (next.done) availableReads++;
  else next.value();
}

export type PlaybackProfile =
  "compatible" | "timeline-fast" | "timeline-native";

export async function playbackBlob(
  id: string,
  signal: AbortSignal,
  profile: PlaybackProfile = "compatible",
) {
  // Stagger retries when concurrent verification or decoding fills the
  // bounded slots. Permission and integrity failures remain immediate.
  for (let n = 0; ; n++) {
    await acquireRead(signal);
    try {
      const r = await fetch("/api/recordings/" + id, {
        headers: { "X-Kamiru": "1", "X-Kamiru-Playback": profile },
        signal,
      });
      if (r.status === 401) location.reload();
      if (r.ok) return await r.blob();
      if (r.status !== 429 || n >= 8 || signal.aborted) throw Error();
    } finally {
      releaseRead();
    }
    await new Promise((resolve) => setTimeout(resolve, 250 * (n + 1)));
  }
}

// A fragmented MP4 can fire loadeddata halfway through an append.
// A seek at that point is silently clamped to the end of the available
// range. We end the stream after the last append to set the duration.
export const playbackReady = (video: HTMLVideoElement) =>
  video.readyState >= 2 && Number.isFinite(video.duration);

// A decoder may report ready before the first video surface is available.
// Check opacity locally, once at handoff. True black video is still opaque.
export function hasPlaybackFrame(video: HTMLVideoElement) {
  if (
    video.readyState < 2 ||
    video.seeking ||
    !video.videoWidth ||
    !video.videoHeight
  )
    return false;
  const test = document.createElement("canvas");
  test.width = test.height = 1;
  const ctx = test.getContext("2d", { willReadFrequently: true });
  if (!ctx) return true;
  try {
    ctx.drawImage(video, 0, 0, 1, 1, 0, 0, 1, 1);
    return ctx.getImageData(0, 0, 1, 1).data[3] !== 0;
  } catch {
    // Some browsers disallow canvas reads even for local media.
    return true;
  } finally {
    test.width = 0;
  }
}

// Some media backends read a large blob from the wrong offset on a seek.
// Append a verified fragmented MP4 in order, in bounded pieces.
// Keep direct playback for ordinary MP4s and unsupported codecs or devices.
export function attachPlayback(
  clip: Blob,
  signal: AbortSignal,
  show: (url: string) => void,
) {
  if (signal.aborted) return;
  let url = "";
  const release = () => {
    if (url) URL.revokeObjectURL(url);
    url = "";
  };
  signal.addEventListener("abort", release, { once: true });
  function attach(source: Blob | MediaSource) {
    if (signal.aborted) return;
    release();
    url = URL.createObjectURL(source);
    show(url);
  }
  const direct = () => attach(clip);
  if (
    clip.size < 1024 * 1024 ||
    clip.size > 64 * 1024 * 1024 ||
    typeof MediaSource === "undefined"
  ) {
    direct();
    return;
  }
  async function prepare() {
    const head = new Uint8Array(await clip.slice(0, 65536).arrayBuffer());
    if (signal.aborted) return;
    const mp4 = new TextDecoder("iso-8859-1").decode(head);
    const movie = mp4.indexOf("moov");
    const fragment = mp4.indexOf("moof");
    if (movie < 0 || fragment <= movie) return direct();
    const header = mp4.slice(movie, fragment);
    const avc = header.indexOf("avcC"),
      hevc = header.indexOf("hvcC");
    let video;
    if (avc >= 0 && avc + 8 <= header.length && head[movie + avc + 4] === 1) {
      const bytes = head.subarray(movie + avc + 5, movie + avc + 8);
      video =
        "avc1." +
        Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
    } else if (
      hevc >= 0 &&
      hevc + 17 <= header.length &&
      header.includes("hvc1") &&
      head[movie + hevc + 4] === 1 &&
      head[movie + hevc + 5] === 1
    ) {
      video = "hvc1.1.6.L" + head[movie + hevc + 16] + ".B0";
    } else return direct();
    const audio = header.includes("mp4a") ? ", mp4a.40.2" : "";
    const type = 'video/mp4; codecs="' + video + audio + '"';
    if (!MediaSource.isTypeSupported(type)) return direct();
    const source = new MediaSource();
    source.addEventListener(
      "sourceopen",
      () => {
        let failed = false;
        const fallback = () => {
          if (failed || signal.aborted) return;
          failed = true;
          direct();
        };
        try {
          const buffer = source.addSourceBuffer(type);
          buffer.addEventListener("error", fallback, { once: true, signal });
          // A single large append can exceed the decoder's initial quota.
          // Do not allocate a second full copy of the recording.
          let offset = 0;
          async function append() {
            if (failed || signal.aborted || source.readyState !== "open")
              return;
            try {
              if (offset === clip.size) {
                source.endOfStream();
                return;
              }
              const end = Math.min(offset + 4 * 1024 * 1024, clip.size);
              const data = await clip.slice(offset, end).arrayBuffer();
              if (failed || signal.aborted || source.readyState !== "open")
                return;
              offset = end;
              buffer.addEventListener("updateend", append, {
                once: true,
                signal,
              });
              buffer.appendBuffer(data);
            } catch {
              fallback();
            }
          }
          void append();
        } catch {
          fallback();
        }
      },
      { once: true, signal },
    );
    attach(source);
  }
  prepare().catch(direct);
}

export async function download(
  ids: string[],
  evidence = false,
  mute = false,
  note = "",
  redact?: Area,
) {
  const r = await fetch("/api/export", {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-Kamiru": "1" },
    body: JSON.stringify({ ids, evidence, mute, note, redact }),
  });
  if (r.status === 401) location.reload();
  if (!r.ok) throw Error();
  const url = URL.createObjectURL(await r.blob());
  const a = document.createElement("a");
  a.href = url;
  a.download =
    "KamiruCho-" + ids[0].slice(0, 10) + (evidence ? "-evidence.zip" : ".mp4");
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 30000);
}
type Area = { x: number; y: number; w: number; h: number };

export function ExportEditor({
  clips,
  save,
  close,
  note = "",
}: {
  clips: Clip[];
  save: (note: string) => void;
  close: () => void;
  note?: string;
}) {
  const [redact, mask] = useState(false),
    [area, setArea] = useState<Area>(),
    [mute, silence] = useState(true);
  const [text, write] = useState(note),
    [signed, sign] = useState(true);
  const [src, link] = useState(""),
    [error, fail] = useState(""),
    [busy, work] = useState(false);
  const [index, view] = useState(0);
  const pos = useRef<number[]>([]);
  const tooLarge =
    clips.length > 32 ||
    clips.reduce((n, c) => n + c.bytes, 0) > 192 * 1024 ** 2;
  useEffect(() => {
    const panel = document.querySelector<HTMLElement>(".export-editor");
    panel?.focus();
  }, []);
  useEffect(() => {
    if (!redact) return;
    const controller = new AbortController();
    link("");
    playbackBlob(clips[index].id, controller.signal)
      .then((blob) => attachPlayback(blob, controller.signal, link))
      .catch(() => {
        if (!controller.signal.aborted)
          fail("Preview unavailable. Check the clip and storage.");
      });
    return () => controller.abort();
  }, [redact, index]);
  const point = (e: React.PointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    const unit = (n: number) =>
      Math.max(0, Math.min(1000, Math.round(n * 1000)));
    return [
      unit((e.clientX - r.left) / r.width),
      unit((e.clientY - r.top) / r.height),
    ];
  };
  const active = area && area.w > 0 && area.h > 0;
  async function deliver() {
    fail("");
    work(true);
    try {
      await download(
        clips.map((c) => c.id),
        signed,
        mute,
        text,
        redact ? area : undefined,
      );
      save(text);
      close();
    } catch {
      fail(
        "Export failed. Check access, clip integrity and size. Try a smaller selection.",
      );
    } finally {
      work(false);
    }
  }
  return (
    <section
      tabIndex={-1}
      className="plugins export-editor"
      aria-label="Export selected clips"
      onKeyDown={(e) => {
        if (e.key === "Escape" && !busy) close();
      }}
    >
      <section className="plugbody">
        <div className="spread">
          <h2>
            Export {clips.length} {clips.length === 1 ? "clip" : "clips"}
          </h2>
          <button title="Cancel export" disabled={busy} onClick={close}>
            <X />
          </button>
        </div>
        <fieldset disabled={busy}>
          <legend>Evidence</legend>
          <label className="plugline">
            <input
              type="checkbox"
              checked={signed}
              disabled={clips.length > 1}
              onChange={(e) => sign(e.target.checked)}
            />
            Include signed manifest in a ZIP
          </label>
          {signed && (
            <>
              <small>
                Includes Ed25519 and ML-DSA-65 signatures, verification keys,
                time, camera IDs and hashes.
              </small>
              <label className="export-note">
                Evidence note
                <textarea
                  value={text}
                  maxLength={4000}
                  onChange={(e) => write(e.target.value)}
                />
              </label>
            </>
          )}
          <label className="plugline">
            <input
              type="checkbox"
              checked={mute}
              onChange={(e) => silence(e.target.checked)}
            />
            Remove audio
          </label>
          <label className="plugline">
            <input
              type="checkbox"
              checked={redact}
              onChange={(e) => mask(e.target.checked)}
            />
            Black out an area
          </label>
          {redact && (
            <>
              <p>
                Draw a rectangle on the frame. It will cover the same area in
                every frame of every selected clip. Check the selection on each
                camera.
              </p>
              {clips.length > 1 && (
                <select
                  aria-label="Redaction preview clip"
                  value={index}
                  onChange={(e) => view(Number(e.target.value))}
                >
                  {clips.map((c, i) => (
                    <option key={c.id} value={i}>
                      Clip {i + 1} · {new Date(c.start * 1000).toLocaleString()}
                    </option>
                  ))}
                </select>
              )}
              {src ? (
                <div
                  className="mask-preview"
                  onPointerDown={(e) => {
                    pos.current = point(e);
                    e.currentTarget.setPointerCapture(e.pointerId);
                    setArea(undefined);
                  }}
                  onPointerMove={(e) => {
                    if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
                    const [x, y] = point(e),
                      [a, b] = pos.current;
                    setArea({
                      x: Math.min(a, x),
                      y: Math.min(b, y),
                      w: Math.abs(x - a),
                      h: Math.abs(y - b),
                    });
                  }}
                >
                  <video src={src} playsInline muted autoPlay loop />
                  {area && (
                    <div
                      style={{
                        left: area.x / 10 + "%",
                        top: area.y / 10 + "%",
                        width: area.w / 10 + "%",
                        height: area.h / 10 + "%",
                      }}
                    />
                  )}
                </div>
              ) : (
                <small>Loading preview…</small>
              )}
            </>
          )}
        </fieldset>
        {error && <p role="alert">{error}</p>}
        {tooLarge && (
          <p role="alert">Choose at most 32 clips and 192 MiB per export.</p>
        )}
        <button
          className="primary"
          disabled={busy || tooLarge || (redact && (!src || !active))}
          onClick={deliver}
        >
          <Download />
          {busy
            ? "Preparing download…"
            : signed
              ? "Download evidence"
              : "Download MP4"}
        </button>
      </section>
    </section>
  );
}

export function Incidents({
  pick,
  selected,
  clear,
  refresh,
}: {
  pick: (v: Incident) => void;
  selected: Clip[];
  clear: () => void;
  refresh: () => void;
}) {
  const [items, list] = useState<Incident[]>([]),
    [current, edit] = useState<Incident>();
  const [title, name] = useState(""),
    [note, write] = useState(""),
    [error, fail] = useState(""),
    [busy, work] = useState(false);
  const [link, append] = useState(false);
  async function load() {
    try {
      list((await api("recordings", { op: "incidents" })).incidents);
    } catch {
      fail("Could not load incidents.");
    }
  }
  useEffect(() => {
    load();
  }, []);
  function choose(v?: Incident) {
    edit(v);
    name(v?.title || "");
    write(v?.note || "");
    append(false);
    fail("");
  }
  const { ask } = useNav();
  async function save(remove = false) {
    if (
      remove &&
      !(await ask(
        "Release this incident?",
        "Its clips will return to the normal retention policy. Other holds and pins remain.",
        "Release incident",
      ))
    )
      return;
    work(true);
    fail("");
    try {
      if (remove)
        await api("recordings", {
          op: "release",
          id: current?.id,
          confirm: true,
        });
      else {
        let ids: string[] | undefined;
        if (!current || link) {
          ids = selected.map((c) => c.id);
          if (current) {
            const history = await api("recordings", {
              op: "timeline",
              incident: current.id,
              limit: 256,
            });
            ids = Array.from(
              new Set([...history.clips.map((c: Clip) => c.id), ...ids]),
            );
          }
        }
        await api("recordings", {
          op: "incident",
          id: current?.id,
          title,
          note,
          clips: ids,
        });
        if (ids) clear();
      }
      choose();
      await load();
      refresh();
    } catch {
      fail(
        "Could not save. Confirm the selected clips still exist and limit the incident to 256 clips.",
      );
    } finally {
      work(false);
    }
  }
  return (
    <div className="case-grid">
      <div>
        <div className="spread">
          <h3>{current ? "Edit incident" : "New incident"}</h3>
          {current && (
            <button onClick={() => choose()}>
              <Plus />
              New
            </button>
          )}
        </div>
        <p>
          Incident clips are protected from local expiry. Select clips in the
          list or timeline to group them here.
        </p>
        <label>
          Incident title
          <input
            value={title}
            maxLength={120}
            onChange={(e) => name(e.target.value)}
          />
        </label>
        <label>
          Notes
          <textarea
            maxLength={4000}
            value={note}
            onChange={(e) => write(e.target.value)}
          />
        </label>
        {current && selected.length > 0 && (
          <label className="plugline">
            <input
              type="checkbox"
              checked={link}
              onChange={(e) => append(e.target.checked)}
            />
            Add {selected.length} selected clips
          </label>
        )}
        {error && <p role="alert">{error}</p>}
        <div className="plugactions">
          <button
            className="primary"
            disabled={busy || !title.trim() || (!current && !selected.length)}
            onClick={() => save()}
          >
            <Check />
            {current
              ? "Save incident"
              : "Protect " + selected.length + " clips"}
          </button>
          {current && (
            <button disabled={busy} onClick={() => save(true)}>
              <Trash2 />
              Release incident
            </button>
          )}
        </div>
      </div>
      <div>
        <h3>
          <FileCheck /> Incidents
        </h3>
        {!items.length && <small>No incidents yet.</small>}
        {items.map((v) => (
          <div className="case-entry" key={v.id}>
            <b>{v.title}</b>
            <small>
              {new Date(v.start * 1000).toLocaleString()} · {v.clips} clips ·{" "}
              {(v.bytes / 1e6).toFixed(1)} MB
            </small>
            <p>{v.note}</p>
            <div className="plugactions">
              <button onClick={() => pick(v)}>
                <FolderOpen />
                Review clips
              </button>
              <button onClick={() => choose(v)}>Edit incident</button>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
