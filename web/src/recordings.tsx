import { KamiruIcon } from "./brand";
import {
  Activity as Preserve,
  useState,
  useEffect,
  useLayoutEffect,
  useRef,
  type ReactNode,
} from "react";
import { Workspace, useNav, type Tab, type Target } from "./navigation";
import { Period, defaultDays } from "./period";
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
import { api } from "./live";
import { Timeline } from "./timeline";
import {
  ExportEditor,
  Incidents,
  download,
  matchCamera,
  playbackBlob,
  attachPlayback,
  hasPlaybackFrame,
  playbackReady,
  type HistoryCam,
  type Clip,
  type Incident,
} from "./review";
import {
  CalendarClock,
  Check,
  FileCheck,
  FolderPlus,
  Trash2,
  ScanSearch,
} from "lucide-react";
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
export function LibraryView({
  cams,
  installed,
  admin,
  settings,
}: {
  cams: HistoryCam[];
  admin: boolean;
  settings: ReactNode;
  installed?: boolean;
}) {
  const { page, go, seen, targets } = useNav();
  const tabs: Tab[] = [
    ["clips", "Clips"],
    ["timeline", "Timeline"],
  ];
  if (admin) tabs.push(["incidents", "Incidents"], ["recording", "Settings"]);
  const [chosen, set] = useState<Clip[]>([]);
  const [incident, pick] = useState<Incident>();
  const [current, show] = useState<Clip>();
  const [exports, prepare] = useState<Clip[]>();
  const [version, reload] = useState(0);
  const refresh = () => reload((i) => i + 1);
  const select = (clip: Clip) =>
    set((old) =>
      old.some((c) => c.id === clip.id)
        ? old.filter((c) => c.id !== clip.id)
        : [...old, clip],
    );
  const [error, fail] = useState("");
  const clipTarget = targets.clips;
  const incidentToken = useRef(0);
  const activeIncident =
    incidentToken.current === (clipTarget?.token || 0) ? incident : undefined;
  const editing = !!exports && page === "clips";
  useEffect(() => {
    if (page !== "clips") prepare(undefined);
  }, [page]);
  useEffect(() => {
    pick(undefined);
    prepare(undefined);
  }, [clipTarget?.token]);
  const reset = () => {
    pick(undefined);
    set([]);
    show(undefined);
    refresh();
  };
  async function incidentExport() {
    if (!incident) return;
    fail("");
    try {
      const r = await api("recordings", {
        op: "timeline",
        incident: incident.id,
        limit: 256,
      });
      if (r.clips.length) prepare(r.clips);
    } catch {
      fail("Could not load the incident.");
    }
  }
  if (!installed)
    return (
      <Workspace title="Recordings" tabs={tabs}>
        <section className="plugins">
          {installed === undefined ? (
            <p>Checking Recording…</p>
          ) : (
            <div className="blank">
              <Film />
              <h2>Recording is not installed</h2>
              <p>Install Recording to save and review clips.</p>
              <button className="primary" onClick={() => go("plugins")}>
                Open Plugins
              </button>
            </div>
          )}
        </section>
      </Workspace>
    );
  return (
    <Workspace title="Recordings" tabs={tabs}>
      <div
        className={
          "plugins library-page" + (page === "timeline" ? " timeline-page" : "")
        }
      >
        <Preserve mode={editing ? "hidden" : "visible"}>
          {error && <p role="alert">{error}</p>}
          {activeIncident && page === "clips" && (
            <div className="filters">
              <b>{activeIncident.title}</b>
              <button onClick={incidentExport}>
                <FileCheck />
                Export incident
              </button>
              <button onClick={reset}>Show all clips</button>
            </div>
          )}
          {page !== "recording" && chosen.length > 0 && (
            <div className="filters">
              <small>{chosen.length} selected</small>
              {admin && (
                <button onClick={() => go("incidents")}>
                  <FolderPlus />
                  Group incident
                </button>
              )}
              {(admin ||
                chosen.every(
                  (c) => cams.find((v) => matchCamera(v, c))?.export,
                )) && (
                <button
                  onClick={() => {
                    go("clips");
                    prepare(chosen);
                  }}
                >
                  <Download />
                  Export selection
                </button>
              )}
              <button onClick={() => set([])}>Clear selection</button>
            </div>
          )}
          {seen.has("timeline") && (
            <Preserve mode={page === "timeline" ? "visible" : "hidden"}>
              <Timeline
                key={targets.timeline?.token}
                cams={cams}
                anchor={targets.timeline?.clip || current}
                stamp={targets.timeline?.stamp}
                admin={admin}
                selected={chosen}
                select={select}
                openClip={(clip, stamp) => go("clips", { clip, stamp })}
              />
            </Preserve>
          )}
          {page === "incidents" && admin && (
            <Incidents
              pick={(v) => {
                incidentToken.current = clipTarget?.token || 0;
                pick(v);
                go("clips");
              }}
              selected={chosen}
              clear={() => set([])}
              refresh={() => {
                pick(undefined);
                refresh();
              }}
            />
          )}
          {seen.has("clips") && (
            <Preserve mode={page === "clips" ? "visible" : "hidden"}>
              <Clips
                key={[version, activeIncident?.id, clipTarget?.token].join("/")}
                cams={cams}
                admin={admin}
                incident={activeIncident}
                target={activeIncident ? undefined : clipTarget}
                select={select}
                selected={chosen}
                report={show}
                prepare={(c) => prepare([c])}
              />
            </Preserve>
          )}
          {page === "recording" && settings}
        </Preserve>
        {editing && exports && (
          <ExportEditor
            clips={exports}
            close={() => prepare(undefined)}
            save={() => {}}
            note={incident?.note}
          />
        )}
      </div>
    </Workspace>
  );
}
function loadClip(id: string) {
  const controller = new AbortController();
  return {
    id,
    controller,
    bytes: playbackBlob(id, controller.signal).catch(() => undefined),
  };
}

function Clips({
  cams,
  admin,
  incident,
  target,
  select: toggle,
  selected,
  report,
  prepare,
}: {
  cams: HistoryCam[];
  admin: boolean;
  incident?: Incident;
  target?: Target;
  select: (c: Clip) => void;
  selected: Clip[];
  report: (c: Clip) => void;
  prepare: (c: Clip) => void;
}) {
  const nav = useNav();
  const [focus, limit] = useState(target?.clip);
  const [days, windowDays] = useState(
    incident || target?.clip ? 0 : defaultDays,
  );
  const resume = useRef<{ clip: string; seconds: number } | undefined>(
    undefined,
  );
  const at = () =>
    clip.startMs + Math.round((video.current?.currentTime || 0) * 1000);
  const [busy, work] = useState(false);
  const [cam, filter] = useState(
      () =>
        cams.find((c) =>
          target?.clip ? matchCamera(c, target.clip) : c.id === target?.camera,
        )?.id || "",
    ),
    [day, onDay] = useState(""),
    [pinned, onlyPins] = useState(false);
  const [offset, page] = useState(0),
    [more, next] = useState(false),
    [clips, list] = useState<Clip[]>([]);
  const [pick, select] = useState(""),
    [file, setFile] = useState<{
      id: string;
      url: string;
      signal: AbortSignal;
    }>();
  const [error, fail] = useState(""),
    [loading, setLoading] = useState(true),
    [refresh, change] = useState(0);
  const video = useRef<HTMLVideoElement>(null);
  const [speed, setSpeed] = useState(1);
  const [auto, advance] = useState(false);
  const pending = useRef<ReturnType<typeof loadClip> | undefined>(undefined);
  const lastFrame = useRef<HTMLCanvasElement>(null);
  const [holding, hold] = useState("");
  const audio = useRef({ muted: false, volume: 1 });
  const name = (c: Clip) =>
    cams.find((v) => v.id.replaceAll("-", "") === c.camera)?.name ||
    "Removed camera";
  const update = () => change((x) => x + 1);
  useEffect(() => {
    let alive = true;
    async function load() {
      const range: Record<string, number> = {};
      if (days && !day && !focus && !incident)
        range.since = Math.floor(Date.now() / 1000) - days * 86400;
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
          incident: incident?.id,
          offset,
          ...(focus ? { since: focus.start, until: focus.end } : {}),
          ...range,
        });
        if (alive) {
          list(r.clips);
          next(r.more);
          select((current) =>
            r.clips.some((c: Clip) => c.id === current)
              ? current
              : focus && r.clips.some((c: Clip) => c.id === focus.id)
                ? focus.id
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
  }, [cam, days, day, pinned, offset, refresh, focus, incident]);
  const index = clips.findIndex((c) => c.id === pick);
  const clip = clips[index];
  const camera = cams.find((c) => clip && matchCamera(c, clip));
  const canExport = admin || !!camera?.export;
  const canDelete = admin || !!camera?.delete;
  const marked = selected.some((c) => c.id === pick);
  useEffect(() => {
    if (clip) report(clip);
  }, [clip]);
  async function direct() {
    work(true);
    try {
      await download([clip.id]);
    } catch {
      fail("Could not export this clip. Check your access or try again.");
    } finally {
      work(false);
    }
  }
  async function remove() {
    if (
      !(await nav.ask(
        "Delete local clip?",
        "Permanently delete this unprotected video from local storage. This cannot be undone.",
        "Delete clip",
      ))
    )
      return;
    try {
      await api("recordings", { op: "delete", id: pick, confirm: true });
      if (marked) toggle(clip);
      reset();
      update();
    } catch {
      fail(
        "The clip could not be deleted. Check access, protection and archive status.",
      );
    }
  }
  const opened = useRef<HTMLVideoElement | null>(null);
  function initialise(player: HTMLVideoElement) {
    if (
      player !== video.current ||
      opened.current === player ||
      !playbackReady(player)
    )
      return;
    opened.current = player;
    const seek =
      resume.current?.clip === pick
        ? resume.current.seconds
        : target?.stamp && target.clip?.id === pick
          ? (target.stamp - clip.startMs) / 1000
          : 0;
    if (seek > 0 && seek < player.duration) player.currentTime = seek;
    if (player.playbackRate !== speed) player.playbackRate = speed;
    if (player.volume !== audio.current.volume)
      player.volume = audio.current.volume;
    player.muted = audio.current.muted;
    if (auto) {
      const start = player.play();
      // Some media backends reset mute as playback starts.
      if (audio.current.muted) player.muted = true;
      start
        .then(() => {
          if (video.current === player && audio.current.muted)
            player.muted = true;
        })
        .catch(() => {
          if (video.current === player) advance(false);
        });
    }
  }
  const url = file?.id === pick && !file.signal.aborted ? file.url : undefined;
  useLayoutEffect(() => {
    const player = video.current;
    if (!player || !url) return;
    player.src = url;
    return () => {
      if (opened.current === player && player.readyState >= 2)
        resume.current = { clip: pick, seconds: player.currentTime };
      opened.current = null;
      player.pause();
      player.removeAttribute("src");
      player.load();
    };
  }, [url]);
  // Leaving the workspace stops playback and cancels any speculative read.
  useLayoutEffect(
    () => () => {
      advance(false);
      hold("");
      pending.current?.controller.abort();
      pending.current = undefined;
    },
    [],
  );
  useLayoutEffect(() => {
    setFile(undefined);
    const prepared = pending.current;
    pending.current = undefined;
    if (prepared?.id !== pick) prepared?.controller.abort();
    if (!pick) return;
    const request = prepared?.id === pick ? prepared : loadClip(pick);
    fail("");
    request.bytes.then((blob) => {
      if (request.controller.signal.aborted) return;
      if (!blob) {
        hold("");
        advance(false);
        fail("Clip unavailable. Check the disk, archive and file integrity.");
        return;
      }
      attachPlayback(blob, request.controller.signal, (url) =>
        setFile({ id: pick, url, signal: request.controller.signal }),
      );
    });
    return () => request.controller.abort();
  }, [pick, refresh]);
  async function pin() {
    if (
      clip.pinned &&
      !(await nav.ask(
        "Unprotect this clip?",
        "The normal retention policy will apply again. An expired clip can be deleted automatically unless another hold protects it.",
        "Unprotect",
      ))
    )
      return;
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
    limit(undefined);
    page(0);
    advance(false);
    hold("");
    select("");
    list([]);
  }
  const older = clips.slice(index + 1).find((r) => r.camera === clip?.camera);
  const newer = clips
    .slice(0, Math.max(0, index))
    .reverse()
    .find((r) => r.camera === clip?.camera);
  function prepareNext(player: HTMLVideoElement) {
    if (
      !newer ||
      newer.startMs !== clip.endMs ||
      player.paused ||
      player.duration - player.currentTime > speed * 5 ||
      pending.current?.id === newer.id
    )
      return;
    pending.current?.controller.abort();
    pending.current = loadClip(newer.id);
  }
  const waiting = !!holding && holding === pick;
  // Some decoders release their final picture before the ended event.
  // Keep a recent presented frame only for a contiguous same-camera handoff.
  const drawn = useRef("");
  const [finishing, finish] = useState("");
  const [starting, begin] = useState("");
  useLayoutEffect(() => {
    const player = video.current,
      canvas = lastFrame.current;
    if (!canvas || waiting) return;
    canvas.width = canvas.height = 0;
    drawn.current = "";
    finish("");
    begin("");
    if (!player || !url || !clip || newer?.startMs !== clip.endMs) return;
    const remember = () => {
      // A rate change at Play can briefly release a paused frame. Keep
      // that picture until the decoder delivers the first advancing frame.
      if (!player.paused && player.currentTime > 0.05) begin("");
      if (
        player.readyState < 2 ||
        player.seeking ||
        player.ended ||
        !player.videoWidth ||
        !player.videoHeight ||
        (drawn.current &&
          !player.paused &&
          player.duration - player.currentTime >
            Math.max(0.5, player.playbackRate * 0.4))
      )
        return;
      const ctx = canvas.getContext("2d", { alpha: false });
      if (!ctx) return;
      if (
        canvas.width !== player.videoWidth ||
        canvas.height !== player.videoHeight
      ) {
        canvas.width = player.videoWidth;
        canvas.height = player.videoHeight;
      }
      ctx.drawImage(player, 0, 0);
      drawn.current = url;
      // Cover the native surface before the decoder tears it down. Keep
      // updating the overlay with the final presented frames.
      if (
        !player.paused &&
        player.duration - player.currentTime <=
          Math.max(0.25, player.playbackRate * 0.25)
      )
        finish(url);
    };
    if (typeof player.requestVideoFrameCallback === "function") {
      const tick = () => {
        remember();
        frame = player.requestVideoFrameCallback(tick);
      };
      let frame = player.requestVideoFrameCallback(tick);
      return () => player.cancelVideoFrameCallback(frame);
    }
    player.addEventListener("timeupdate", remember);
    player.addEventListener("loadeddata", remember);
    return () => {
      player.removeEventListener("timeupdate", remember);
      player.removeEventListener("loadeddata", remember);
    };
  }, [url, waiting, newer?.startMs, clip?.endMs]);
  function skip(c: Clip, follow = false) {
    const player = video.current;
    hold("");
    if (player) {
      audio.current = { muted: player.muted, volume: player.volume };
      if (
        follow &&
        url &&
        drawn.current === url &&
        c.camera === clip.camera &&
        c.startMs === clip.endMs
      )
        hold(c.id);
    }
    const playing = !!player && !player.paused && !player.ended;
    advance(follow || (playing && c.camera === clip.camera));
    select(c.id);
  }
  const [presentedUrl, present] = useState("");
  const retried = useRef("");
  // A decoder can reject the first load or stall after reading metadata.
  // Allow one fresh, reauthorised read before surfacing a persistent fault.
  function mediaFailure(message: string) {
    if (url && url !== presentedUrl && retried.current !== pick) {
      retried.current = pick;
      update();
      return;
    }
    retried.current = "";
    setFile(undefined);
    hold("");
    advance(false);
    fail(message);
  }
  useEffect(() => {
    if (!url) return;
    if (url === presentedUrl) {
      retried.current = "";
      return;
    }
    const timer = setTimeout(
      () => mediaFailure("Playback stalled. Retry to reopen the recording."),
      5500,
    );
    return () => clearTimeout(timer);
  }, [url, presentedUrl, pick]);
  useLayoutEffect(() => {
    if (!url) return;
    const player = video.current;
    if (!player) return;
    // Loaded metadata and canplay can both precede presentation. Wait for
    // the decoder to submit a frame before retiring the held picture.
    let presented = !player.requestVideoFrameCallback;
    const callback = player.requestVideoFrameCallback?.(() => {
      presented = true;
    });
    let readySince = 0;
    let tick = requestAnimationFrame(reveal);
    function reveal(now: number) {
      if (
        opened.current === player &&
        player!.readyState >= 2 &&
        !player!.seeking
      ) {
        readySince ||= now;
        // Some browsers suppress callbacks while the video is covered or
        // autoplay is blocked. Let a decoded surface settle in that case.
        if (
          ((presented && now > readySince) || now - readySince > 450) &&
          hasPlaybackFrame(player!)
        ) {
          present(url!);
          hold("");
          return;
        }
      } else readySince = 0;
      tick = requestAnimationFrame(reveal);
    }
    return () => {
      cancelAnimationFrame(tick);
      if (callback !== undefined) player.cancelVideoFrameCallback(callback);
    };
  }, [url]);
  return (
    <>
      <div className="filters clip-filters">
        <button title="Refresh recordings" disabled={loading} onClick={update}>
          <RefreshCw />
        </button>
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
        {!incident && (
          <Period
            label="Recording period"
            inherit="All dates"
            value={days}
            change={(v) => {
              reset();
              windowDays(v);
              onDay("");
            }}
          />
        )}
        <input
          type="date"
          aria-label="Recording date"
          value={day}
          onChange={(e) => {
            reset();
            onDay(e.target.value);
            windowDays(e.target.value ? 0 : defaultDays);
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
        {(day ||
          cam ||
          pinned ||
          focus ||
          (!incident && days !== defaultDays)) && (
          <button
            onClick={() => {
              reset();
              onDay("");
              windowDays(incident ? 0 : defaultDays);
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
              Check the selected camera and dates. New clips appear after each
              segment closes.
            </p>
          )}
          {!loading && admin && (
            <button onClick={() => nav.go("recording")}>
              Recording settings
            </button>
          )}
        </div>
      ) : (
        <div className="library">
          <div>
            <div className="screen">
              {url ? (
                <video
                  key={url}
                  style={{
                    visibility: presentedUrl === url ? "visible" : "hidden",
                  }}
                  controls
                  controlsList={canExport ? "" : "nodownload"}
                  playsInline
                  ref={video}
                  preload="auto"
                  onLoadedData={(e) => initialise(e.currentTarget)}
                  onDurationChange={(e) => initialise(e.currentTarget)}
                  onSeeking={() => {
                    finish("");
                    begin("");
                    drawn.current = "";
                  }}
                  onTimeUpdate={(e) => prepareNext(e.currentTarget)}
                  onVolumeChange={(e) => {
                    const player = e.currentTarget;
                    if (
                      player.paused &&
                      !player.ended &&
                      player.readyState >= 1
                    )
                      audio.current = {
                        muted: player.muted,
                        volume: player.volume,
                      };
                  }}
                  onPlay={(e) => {
                    if (audio.current.muted) e.currentTarget.muted = true;
                    if (
                      url &&
                      drawn.current === url &&
                      e.currentTarget.currentTime < 0.05
                    )
                      begin(url);
                    advance(true);
                    prepareNext(e.currentTarget);
                  }}
                  onPause={(e) => {
                    const player = e.currentTarget;
                    if (player === video.current && !player.ended) {
                      audio.current = {
                        muted: player.muted,
                        volume: player.volume,
                      };
                      advance(false);
                    }
                  }}
                  onEnded={() => {
                    if (auto && newer && newer.start <= clip.end + 2)
                      skip(newer, true);
                  }}
                  onError={(e) => {
                    if (e.currentTarget === video.current)
                      mediaFailure(
                        "This browser could not decode the clip. Try exporting the MP4.",
                      );
                  }}
                />
              ) : !waiting ? (
                <small>
                  {error ? (
                    <>
                      Unavailable <button onClick={update}>Retry</button>
                    </>
                  ) : (
                    "Verifying clip…"
                  )}
                </small>
              ) : null}
              {url && presentedUrl !== url && !waiting && (
                <small style={{ position: "absolute" }}>Opening clip…</small>
              )}
              <canvas
                ref={lastFrame}
                aria-hidden="true"
                hidden={
                  !waiting &&
                  !(auto && url && (finishing === url || starting === url))
                }
              />
              {waiting && (
                <small className="clip-buffer">Buffering next frame…</small>
              )}
            </div>
            <div className="clipmeta">
              <b>
                <KamiruIcon /> {name(clip)}
              </b>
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
              {admin && (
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
              )}
              {admin && camera && !camera.removed && (
                <button
                  onClick={() =>
                    nav.go("search", { camera: camera.id, clip, stamp: at() })
                  }
                >
                  <ScanSearch />
                  Investigate
                </button>
              )}
              <button onClick={() => nav.go("timeline", { clip, stamp: at() })}>
                <CalendarClock />
                View on timeline
              </button>
              {(admin || canExport) && (
                <button aria-pressed={marked} onClick={() => toggle(clip)}>
                  {marked ? (
                    <>
                      <Check />
                      Selected
                    </>
                  ) : (
                    "Select clip"
                  )}
                </button>
              )}
              {url && canExport && (
                <>
                  <button className="primary" disabled={busy} onClick={direct}>
                    <Download />
                    Export MP4
                  </button>
                  <button disabled={busy} onClick={() => prepare(clip)}>
                    <FileCheck />
                    Evidence & redaction
                  </button>
                </>
              )}
              {canDelete && (
                <button
                  title="Delete local clip"
                  disabled={
                    !!clip.held || !!clip.pinned || clip.state !== "local"
                  }
                  onClick={remove}
                >
                  <Trash2 />
                </button>
              )}
            </div>
            {newer && newer.start > clip.end + 2 && (
              <small>There is a gap before the next clip.</small>
            )}
            {clip.held ? <small>Protected by an incident.</small> : null}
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
                    <b>
                      <KamiruIcon /> {name(c)}
                    </b>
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
                  {selected.some((s) => s.id === c.id) ? (
                    <Check />
                  ) : c.pinned || c.held ? (
                    <Pin />
                  ) : (
                    <ArrowRight />
                  )}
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
