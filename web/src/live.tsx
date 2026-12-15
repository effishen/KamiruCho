import { useRef, useState, useEffect } from "react";
import { Pad, usePTZ } from "./controls";
import {
  Move,
  Maximize,
  Minimize,
  PictureInPicture2,
  Camera,
  Volume2,
  VolumeX,
  Plus,
  GripVertical,
  LoaderCircle,
  ZoomIn,
  ZoomOut,
  RotateCcw,
  VideoOff,
} from "lucide-react";
export type Cam = {
  id: string;
  name: string;
  model: string;
  profiles: string[];
  firmware: string;
  ptz: boolean;
  presetOnly?: boolean;
  extensions?: string[];
  removed?: boolean;
  capabilities?: {
    continuous: boolean;
    relative: boolean;
    absolute: boolean;
    home: boolean;
    feedback: boolean;
    presets: number;
    clockDelta?: number;
    streamDiscovery: boolean;
  };
  listen?: boolean;
  export?: boolean;
  delete?: boolean;
};
export async function api(path: string, body?: unknown) {
  const r = await fetch("/api/" + path, {
    method: body === undefined ? "GET" : "POST",
    headers: { "Content-Type": "application/json", "X-Kamiru": "1" },
    body: JSON.stringify(body),
    keepalive: path.startsWith("move/") || path === "control",
  });
  if (r.status === 401 && path !== "login" && path !== "site")
    location.reload();
  if (!r.ok)
    throw new Error(
      r.status === 408
        ? "Movement expired. Try again."
        : r.status === 409
          ? "Device identity or control conflict"
          : r.status === 429
            ? "Too many attempts. Wait one minute."
            : r.status === 401
              ? "Sign in failed"
              : "Check the connection and credentials",
    );
  return r.json();
}
function useStream(id: string | undefined, profile: number, listen: boolean) {
  const video = useRef<HTMLVideoElement>(null);
  const [status, setStatus] = useState("Connecting");
  useEffect(() => {
    if (!id) return;
    const el = video.current!;
    let alive = true,
      pc: RTCPeerConnection | undefined,
      frame = 0,
      retry = 0,
      watch = 0,
      backoff = 900;
    function dispose() {
      clearTimeout(retry);
      clearInterval(watch);
      el.cancelVideoFrameCallback(frame);
      pc?.close();
      el.srcObject = null;
    }
    async function connect() {
      dispose();
      const peer = (pc = new RTCPeerConnection({
        iceServers: [],
        bundlePolicy: "max-bundle",
      }));
      const valid = () => alive && peer === pc;
      let last = performance.now(),
        seen = false;
      const restart = () => {
        if (!valid()) return;
        pc = undefined;
        peer.close();
        dispose();
        setStatus(backoff >= 3600 ? "Offline · retrying" : "Reconnecting");
        retry = window.setTimeout(connect, backoff);
        backoff = Math.min(8000, backoff * 2);
      };
      peer.onconnectionstatechange = () => {
        if (["failed", "disconnected"].includes(peer.connectionState))
          restart();
      };
      const stream = new MediaStream();
      peer.ontrack = (e) => {
        if (valid()) {
          stream.addTrack(e.track);
          el.srcObject = stream;
          el.play().catch(() => {
            el.muted = true;
            el.play().catch(() => {});
          });
        }
      };
      const received = () => {
        if (!valid()) return;
        last = performance.now();
        seen = true;
        backoff = 900;
        setStatus("Live");
        frame = el.requestVideoFrameCallback(received);
      };
      let pending = false,
        checked = 0;
      watch = window.setInterval(() => {
        const age = performance.now() - last;
        if (seen && age > 2500) setStatus((s) => (s === "Live" ? "Frozen" : s));
        if (age > 2500 && !pending && performance.now() - checked > 2500) {
          pending = true;
          checked = performance.now();
          api("source/" + id + "/" + profile)
            .then((result) => {
              if (result.fault && valid() && performance.now() - last > 2500)
                setStatus(result.fault + " · retrying");
            })
            .catch(() => {})
            .finally(() => {
              pending = false;
            });
        }
        if (age > (seen ? 8000 : 15000)) restart();
      }, 500);
      try {
        const transceiver = peer.addTransceiver("video", {
          direction: "recvonly",
        });
        const codecs = RTCRtpReceiver.getCapabilities("video")?.codecs.filter(
          (c) =>
            c.mimeType === "video/H264" &&
            c.sdpFmtpLine?.includes("packetization-mode=1"),
        );
        if (!codecs?.length) {
          dispose();
          setStatus("H.264 unavailable");
          return;
        }
        transceiver.setCodecPreferences(codecs);
        if (listen) peer.addTransceiver("audio", { direction: "recvonly" });
        await peer.setLocalDescription(await peer.createOffer());
        if (peer.iceGatheringState !== "complete")
          await new Promise<void>((resolve) => {
            peer.onicegatheringstatechange = () => {
              if (peer.iceGatheringState === "complete") resolve();
            };
            setTimeout(resolve, 1200);
          });
        if (!valid()) return;
        const answer = await api(
          "offer/" + id + "/" + profile,
          peer.localDescription,
        );
        if (!valid()) return;
        await peer.setRemoteDescription(answer);
        if (valid()) frame = el.requestVideoFrameCallback(received);
      } catch {
        restart();
      }
    }
    setStatus("Connecting");
    connect();
    return () => {
      alive = false;
      dispose();
    };
  }, [id, profile, listen]);
  return { video, status };
}
const directions = {
  ArrowLeft: "left",
  ArrowRight: "right",
  ArrowDown: "down",
  ArrowUp: "up",
} as const;
export function Tile({
  cam,
  large = false,
  floating = false,
  expand,
  assign,
  options,
  add,
  index = 0,
  drop,
  owner,
  writer,
  admin,
  preview = false,
  onReady,
}: {
  cam?: Cam;
  large?: boolean;
  floating?: boolean;
  expand?: () => void;
  assign?: (id: string) => void;
  options?: Cam[];
  add?: () => void;
  index?: number;
  drop?: (from: number) => void;
  owner?: string;
  writer?: string;
  admin?: boolean;
  preview?: boolean;
  onReady?: (v: boolean) => void;
}) {
  const [quality, setQuality] = useState(0),
    [muted, setMuted] = useState(true),
    [zoom, setZoom] = useState(1),
    [pan, setPan] = useState([0, 0]);
  const [controls, toggle] = useState(false);
  const profile = quality || (large || cam?.profiles.length === 1 ? 1 : 2);
  const { video, status } = useStream(cam?.id, profile, cam?.listen !== false);
  const live = status === "Live";
  useEffect(() => onReady?.(live), [live, onReady]);
  const ptz = usePTZ(cam?.ptz && live && !preview ? cam.id : undefined);
  const bound = (v: number, z: number) =>
    Math.min(50 * (z - 1), Math.max(-50 * (z - 1), v));
  function scale(v: number) {
    const z = Math.max(1, Math.min(5, v));
    setZoom(z);
    setPan(pan.map((x) => bound(x, z)));
  }
  function snapshot() {
    const v = video.current!,
      canvas = document.createElement("canvas");
    canvas.width = v.videoWidth;
    canvas.height = v.videoHeight;
    canvas.getContext("2d")!.drawImage(v, 0, 0);
    canvas.toBlob(
      (blob) => {
        if (blob) {
          const link = document.createElement("a");
          link.href = URL.createObjectURL(blob);
          link.download = "snapshot-" + Date.now() + ".jpg";
          link.click();
          setTimeout(() => URL.revokeObjectURL(link.href), 1000);
        }
      },
      "image/jpeg",
      0.94,
    );
  }
  const select = (
    <select
      aria-label={"Tile " + (index + 1)}
      value={cam?.id || ""}
      onChange={(e) => assign?.(e.target.value)}
    >
      <option value="">Empty tile</option>
      {options?.map((c) => (
        <option key={c.id} value={c.id}>
          {c.name}
        </option>
      ))}
    </select>
  );
  const drag = {
    onDragOver: (e: React.DragEvent) => e.preventDefault(),
    onDrop: (e: React.DragEvent) => {
      const s = e.dataTransfer.getData("application/x-tile");
      if (/^(?:[0-9]|[12][0-9]|3[0-5])$/.test(s)) drop?.(Number(s));
    },
  };
  if (!cam)
    return (
      <article className="empty" {...drag}>
        {add ? (
          <button onClick={add}>
            <Plus />
            Add Kamiru
          </button>
        ) : (
          <span>
            {options?.length ? "Select a Kamiru" : "No cameras assigned"}
          </span>
        )}
        {!!options?.length && select}
      </article>
    );
  return (
    <article
      {...drag}
      data-state={status}
      tabIndex={0}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget)) ptz.stop();
      }}
      onKeyDown={(e) => {
        if (
          e.target instanceof HTMLSelectElement ||
          e.target instanceof HTMLInputElement ||
          cam.presetOnly
        )
          return;
        const d = directions[e.key as keyof typeof directions];
        if (d && live && cam.ptz && !preview) {
          e.preventDefault();
          if (!e.repeat) ptz.start(d);
        }
      }}
      onKeyUp={(e) => {
        if (e.key.startsWith("Arrow")) ptz.stop();
      }}
    >
      <div
        className={
          ptz.aim ? "picture aiming" : zoom > 1 ? "picture zoomed" : "picture"
        }
        onClick={(e) => {
          if (ptz.aim && video.current) ptz.center(video.current, e);
        }}
        onDoubleClick={floating && !large ? undefined : expand}
        onWheel={(e) => scale(zoom + (e.deltaY < 0 ? 0.25 : -0.25))}
        onPointerDown={(e) => {
          if (zoom > 1) e.currentTarget.setPointerCapture(e.pointerId);
        }}
        onPointerMove={(e) => {
          if (zoom > 1 && e.buttons === 1) {
            const box = e.currentTarget;
            setPan(([x, y]) => [
              bound(x + (e.movementX * 100) / box.clientWidth, zoom),
              bound(y + (e.movementY * 100) / box.clientHeight, zoom),
            ]);
          }
        }}
      >
        <video
          playsInline
          autoPlay
          muted={muted}
          ref={video}
          style={{
            transform:
              "translate(" + pan[0] + "%," + pan[1] + "%) scale(" + zoom + ")",
            opacity: live ? 1 : 0,
          }}
        />
        {!live && (
          <div className="notice">
            {status === "Frozen" ? (
              <VideoOff />
            ) : (
              <LoaderCircle className="spin" />
            )}
            {status}
          </div>
        )}
      </div>
      {(ptz.dir || owner) && (
        <span className="controller">Control · {ptz.dir ? "You" : owner}</span>
      )}
      <div className="bar">
        <div className="row">
          {preview ? (
            <b>{cam.name}</b>
          ) : (
            <>
              <span
                draggable={!floating}
                onDragStart={(e) =>
                  e.dataTransfer.setData("application/x-tile", String(index))
                }
              >
                <GripVertical />
              </span>
              {select}
            </>
          )}
          {!!cam.extensions?.length && (
            <span
              className="worker-tag"
              title={cam.extensions.join(", ")}
              aria-label={"Assigned apps " + cam.extensions.join(", ")}
            >
              {cam.extensions.length === 1
                ? cam.extensions[0]
                : "+" + cam.extensions.length + " apps"}
            </span>
          )}
          {writer && (
            <span
              className={"writer " + (writer === "Recording" ? "writing" : "")}
              title={"Recording · " + writer}
            >
              <i />
              {writer === "Recording" ? "REC" : writer}
            </span>
          )}
          <span className={"state " + (live ? "ok" : "")}>
            <i />
            {status}
          </span>
        </div>
        {!preview && expand && (
          <button title={large ? "Restore grid" : "Maximise"} onClick={expand}>
            {large ? <Minimize /> : <Maximize />}
          </button>
        )}
      </div>
      {!preview && (
        <div className="bottom">
          <select
            aria-label="Quality"
            value={quality}
            onChange={(e) => setQuality(Number(e.target.value))}
          >
            <option value={0}>Auto · {profile === 1 ? "HD" : "Low"}</option>
            {cam.profiles.slice(0, 2).map((x, i) => (
              <option key={i} value={i + 1}>
                {x}
              </option>
            ))}
          </select>
          <div className="row">
            {cam.listen !== false && (
              <button
                title={muted ? "Listen" : "Mute"}
                onClick={() => setMuted(!muted)}
              >
                {muted ? <VolumeX /> : <Volume2 />}
              </button>
            )}
            <button title="Snapshot" disabled={!live} onClick={snapshot}>
              <Camera />
            </button>
            {document.pictureInPictureEnabled && large && (
              <button
                title="Picture in picture"
                disabled={!live}
                onClick={() => {
                  const el = video.current;
                  if (el && document.pictureInPictureElement === el)
                    document.exitPictureInPicture().catch(() => {});
                  else el?.requestPictureInPicture().catch(() => {});
                }}
              >
                <PictureInPicture2 />
              </button>
            )}
            {zoom > 1 && (
              <>
                <button title="Zoom out" onClick={() => scale(zoom - 0.5)}>
                  <ZoomOut />
                </button>
                <button title="Reset zoom" onClick={() => scale(1)}>
                  <RotateCcw />
                </button>
              </>
            )}
            <button title="Zoom in" onClick={() => scale(zoom + 0.5)}>
              <ZoomIn />
            </button>
            {cam.ptz && (
              <button
                title="Pan and tilt"
                disabled={!live}
                className={controls ? "active" : ""}
                onClick={() => {
                  ptz.stop();
                  ptz.point(false);
                  toggle(!controls);
                }}
              >
                <Move />
              </button>
            )}
          </div>
        </div>
      )}
      {controls && live && cam.ptz && (
        <Pad cam={cam} ptz={ptz} admin={admin} allowAim={!floating || large} />
      )}
      {ptz.error && (
        <button className="warning" onClick={() => ptz.warn("")}>
          {ptz.error}
        </button>
      )}
    </article>
  );
}
