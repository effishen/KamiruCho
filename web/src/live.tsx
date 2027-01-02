import { KamiruIcon } from "./brand";
import { useRef, useState, useEffect } from "react";
import { Pad, usePTZ, type Position } from "./controls";
import { CameraMenu, useCameraMenu } from "./camera-menu";
import {
  paint,
  transform,
  usePictureInPicture,
  type Orientation,
} from "./orientation";
import {
  Move,
  Maximize,
  Minimize,
  PictureInPicture2,
  Camera,
  Volume2,
  VolumeX,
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
  preferLow?: boolean;
  firmware: string;
  ptz: boolean;
  presetOnly?: boolean;
  orientation?: Orientation;
  extensions?: string[];
  removed?: boolean;
  recognized?: boolean;
  managed?: number;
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
  const send = () =>
    fetch("/api/" + path, {
      method: body === undefined ? "GET" : "POST",
      headers: { "Content-Type": "application/json", "X-Kamiru": "1" },
      body: JSON.stringify(body),
      keepalive: path.startsWith("move/") || path === "control",
    });
  let r = await send();
  // A simultaneous batch of clip reads can briefly fill the media slots.
  // Retry only catalogue reads, never a command that mutates recordings.
  const operation =
    path === "recordings" && body && typeof body === "object" && "op" in body
      ? body.op
      : undefined;
  if (operation === "list" || operation === "timeline") {
    for (const delay of [125, 250, 500, 1000]) {
      if (r.status !== 429) break;
      await new Promise((resolve) => setTimeout(resolve, delay));
      r = await send();
    }
  }
  if (r.status === 401 && path !== "login" && path !== "site")
    location.reload();
  if (r.status === 409 && path === "login")
    throw new Error("The sign-in duration changed. Check your choice and sign in again.");
  if (!r.ok && path === "discover") {
    if (r.status === 429)
      throw new Error(
        "Another camera search is in progress. Try again in a few seconds.",
      );
    if (r.status === 403)
      throw new Error("Sign in as an administrator to discover cameras.");
    if (body && typeof body === "object" && "multicast" in body)
      throw new Error(
        "Local discovery needs a private IPv4 address on the server. Try Known IPs or Other subnet.",
      );
    throw new Error(
      "Could not send discovery requests. Check the addresses and the server’s route to the camera network.",
    );
  }
  if (r.status === 412 && (path === "plugins" || path.startsWith("device/")))
    throw new Error(
      "Update Recording to support this camera orientation, or remove the camera from Recording.",
    );
  if (!r.ok && path.startsWith("positions/")) {
    const action =
      body && typeof body === "object" && "action" in body
        ? body.action
        : undefined;
    if (r.status === 412)
      throw new Error(
        action === "reorder"
          ? "The preset list changed. Refresh presets before reordering."
          : "This preset changed. Refresh or reopen Presets and choose it again.",
      );
    switch (r.headers.get("X-Kamiru-Preset")) {
      case "duplicate":
        throw new Error(
          "That name is already in use on this camera. Choose another name or cancel and reopen Presets.",
        );
      case "invalid-name":
        throw new Error("Enter a preset name with 1 to 48 characters.");
      case "full":
        throw new Error("This camera has 128 presets. Delete one before adding another.");
      case "camera-busy":
        throw new Error("Camera settings are busy. Try again in a moment.");
      case "control-busy":
        throw new Error("This camera’s controls are busy. Try again in a moment.");
      case "unstable":
        throw new Error("The camera position changed. Wait for it to stop and try again.");
      case "firmware-changed":
        throw new Error("The camera firmware changed. Open Manage camera and select Refresh capabilities.");
      case "identity-changed":
        throw new Error("A different camera answered. Check the address in Manage camera.");
      case "credentials":
        throw new Error("The camera rejected its sign-in. Open Manage camera and select Change address or credentials.");
      case "unavailable":
        throw new Error("KamiruCho could not reach this camera. Check its connection and try again.");
      case "unsupported":
        throw new Error("Open Presets and select Check preset support for this camera.");
      case "feedback-unavailable":
        throw new Error("Could not read the camera position. Open Manage camera and select Check local connection.");
    }
    throw new Error(
      r.status === 409
        ? "Could not complete this action. Refresh presets and try again."
        : r.status === 404
          ? "This preset is no longer available."
          : "Position unavailable. Check the camera and try again.",
    );
  }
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
// A profile switch can close a peer before the offer response arrives.
// A late response must retire that peer without touching its replacement.
function release(viewer?: string) {
  if (!viewer) return;
  void fetch("/api/release", {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-Kamiru": "1" },
    body: JSON.stringify({ viewer }),
    keepalive: true,
  }).catch(() => {});
}
function useStream(
  id: string | undefined,
  requested: number,
  listen: boolean,
  automatic: boolean,
) {
  const [fallback, setFallback] = useState<string>();
  const useSmaller = automatic && !!id && fallback === id;
  const profile = useSmaller ? 2 : requested;
  useEffect(() => {
    if (!useSmaller) {
      setFallback(undefined);
      return;
    }
    // Observe an existing HD source. Status checks never open a new
    // connection or compete with the recorder's recovery trial.
    let successes = 0,
      cancelled = false,
      pending = false;
    const check = window.setInterval(async () => {
      if (pending || document.hidden) return;
      pending = true;
      try {
        const info = await api("source/" + id + "/1");
        successes = info.ready ? successes + 1 : 0;
        if (!cancelled && successes >= 3) setFallback(undefined);
      } catch {
        successes = 0;
      } finally {
        pending = false;
      }
    }, 10000);
    return () => {
      cancelled = true;
      clearInterval(check);
    };
  }, [useSmaller, id]);
  const video = useRef<HTMLVideoElement>(null);
  const [status, setStatus] = useState("Connecting");
  useEffect(() => {
    if (!id) return;
    const el = video.current!;
    let alive = true,
      pc: RTCPeerConnection | undefined,
      viewer: string | undefined,
      frame = 0,
      retry = 0,
      watch = 0,
      backoff = 900;
    function dispose() {
      clearTimeout(retry);
      clearInterval(watch);
      el.cancelVideoFrameCallback(frame);
      const peer = pc;
      pc = undefined;
      peer?.close();
      release(viewer);
      viewer = undefined;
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
        dispose();
        setStatus(backoff >= 3600 ? "Offline · retrying" : "Reconnecting");
        retry = window.setTimeout(connect, backoff);
        backoff = Math.min(8000, backoff * 2);
      };
      peer.onconnectionstatechange = () => {
        if (["failed", "disconnected"].includes(peer.connectionState))
          restart();
      };
      let stream = new MediaStream();
      let negotiated = false,
        presented = 0,
        checking = false,
        rebinds = 0;
      function attach() {
        // Share one media element binding across both tracks.
        if (
          !negotiated ||
          !valid() ||
          el.srcObject === stream ||
          !stream.getVideoTracks().length
        )
          return;
        const source = stream;
        el.srcObject = source;
        last = performance.now();
        frame = el.requestVideoFrameCallback(received);
        el.play().catch(() => {
          if (!valid() || el.srcObject !== source) return;
          el.muted = true;
          el.play().catch(() => {});
        });
      }
      peer.ontrack = (e) => {
        if (!valid()) return;
        stream.addTrack(e.track);
        attach();
      };
      const received = () => {
        if (!valid()) return;
        last = performance.now();
        // A single poster frame can appear even if the renderer is stuck.
        presented++;
        if (presented >= 2) {
          seen = true;
          backoff = 900;
          setStatus("Live");
        }
        frame = el.requestVideoFrameCallback(received);
      };
      // A WebKit renderer can decode without painting even after a rebind.
      // Retry the same tracks and reset the media element on the second try.
      async function checkPresentation() {
        if (checking || document.hidden || el.srcObject !== stream) return;
        checking = true;
        const before = presented;
        try {
          const stats = await peer.getStats();
          if (!valid() || before !== presented || document.hidden) return;
          let decoded = 0;
          stats.forEach((r) => {
            if (
              r.type === "inbound-rtp" &&
              (r.kind === "video" || r.mediaType === "video")
            )
              decoded = Math.max(decoded, r.framesDecoded ?? 0);
          });
          if (decoded < 6) return;
          if (rebinds >= 2) {
            if (performance.now() - last > 2500) restart();
            return;
          }
          el.cancelVideoFrameCallback(frame);
          if (++rebinds === 2) {
            el.srcObject = null;
            el.load();
          }
          presented = 0;
          stream = new MediaStream(stream.getTracks());
          attach();
        } catch {
          // Keep the ordinary connection watchdog when stats are unavailable.
        } finally {
          checking = false;
        }
      }
      let pending = false,
        checked = 0,
        waitingUntil = 0;
      watch = window.setInterval(() => {
        const age = performance.now() - last;
        if (!seen && age > 600) void checkPresentation();
        if (seen && age > 2500) setStatus((s) => (s === "Live" ? "Frozen" : s));
        if (age > 2500 && !pending && performance.now() - checked > 2500) {
          pending = true;
          checked = performance.now();
          api("source/" + id + "/" + profile)
            .then((result) => {
              if (!valid() || performance.now() - last <= 2500) return;
              // Keep a connected peer while Core is still acquiring video.
              // A failed status request cannot suppress retries indefinitely.
              if (result.waiting) waitingUntil = performance.now() + 6000;
              if (
                automatic &&
                profile === 1 &&
                result.waiting &&
                result.lowReady &&
                performance.now() - last > 6000
              ) {
                setFallback(id);
                return;
              }
              if (result.fault) setStatus(result.fault + " · retrying");
              else if (result.waiting) setStatus("Waiting for camera");
            })
            .catch(() => {})
            .finally(() => {
              pending = false;
            });
        }
        if (
          age > (seen ? 8000 : 15000) &&
          (peer.connectionState !== "connected" ||
            performance.now() >= waitingUntil)
        )
          restart();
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
        if (!valid()) return release(answer.viewer);
        viewer = answer.viewer;
        await peer.setRemoteDescription(answer);
        negotiated = true;
        attach();
      } catch {
        restart();
      }
    }
    const start = () => {
      setStatus("Connecting");
      void connect();
    };
    const shown = (event: PageTransitionEvent) => {
      if (event.persisted) start();
    };
    window.addEventListener("pagehide", dispose);
    window.addEventListener("pageshow", shown);
    start();
    return () => {
      alive = false;
      window.removeEventListener("pagehide", dispose);
      window.removeEventListener("pageshow", shown);
      dispose();
    };
  }, [id, profile, listen, automatic]);
  return { video, status, profile };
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
  manage,
  options,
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
  manage?: () => void;
  options?: Cam[];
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
  const requested =
    quality ||
    (cam?.profiles.length === 1 || (large && !cam?.preferLow) ? 1 : 2);
  const { video, status, profile } = useStream(
    cam?.id,
    requested,
    cam?.listen !== false,
    !!cam && !preview && !quality && requested === 1 && cam.profiles.length > 1,
  );
  const live = status === "Live";
  const pictureInPicture = usePictureInPicture(
    video,
    cam?.id,
    live,
    cam?.orientation,
  );
  useEffect(() => onReady?.(live), [live, onReady]);
  const ptz = usePTZ(cam?.ptz && live && !preview ? cam.id : undefined);
  const tile = useRef<HTMLElement>(null);
  const [quick, showOptions] = useState<string>();
  const menu = useCameraMenu(tile, !!cam && !preview, () => {
    ptz.stop();
    ptz.point(false);
    toggle(false);
  });
  function movement(p?: Position, selected = "") {
    if (!live || !cam?.ptz) return;
    tile.current?.focus({ preventScroll: true });
    // Restoring the dropdown after a preset edit must never recall it.
    showOptions(p?.id ?? selected);
    toggle(true);
    if (p) ptz.start("preset", { action: "preset", preset: p.id });
  }
  useEffect(() => {
    if (!controls) return;
    function dismiss() {
      ptz.stop();
      ptz.point(false);
      toggle(false);
    }
    if (!cam?.ptz || !live) {
      dismiss();
      return;
    }
    function outside(e: Event) {
      const node = e.target;
      if (node instanceof Element && node.closest("dialog.confirmation"))
        return;
      if (node instanceof Element && tile.current?.contains(node)) {
        if (node.closest(".pad, .move-panel, [data-ptz-trigger]")) return;
        if (ptz.aim && node.closest(".picture")) return;
      }
      dismiss();
    }
    function escape(e: KeyboardEvent) {
      if (
        e.target instanceof Element &&
        e.target.closest("dialog.confirmation")
      )
        return;
      if (e.key === "Escape") {
        e.stopPropagation();
        dismiss();
      }
    }
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("click", outside, true);
    document.addEventListener("keydown", escape, true);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("click", outside, true);
      document.removeEventListener("keydown", escape, true);
    };
  }, [controls, live, cam?.ptz, ptz.aim, ptz.stop, ptz.point]);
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
    paint(v, canvas, cam?.orientation);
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
      <option value="" disabled={!cam}>
        {cam ? "Empty tile" : "Select a Kamiru"}
      </option>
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
        {options?.length ? select : <span>No cameras assigned</span>}
      </article>
    );
  return (
    <article
      {...drag}
      ref={tile}
      data-state={status}
      tabIndex={0}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget)) ptz.stop();
      }}
      onKeyDown={(e) => {
        if (menu.key(e)) return;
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
          if (ptz.aim && video.current) {
            ptz.center(video.current, e);
            toggle(false);
          }
        }}
        onContextMenu={menu.context}
        onTouchEnd={(e) => {
          // Lifting after a long press can click the menu item under the finger.
          if (menu.at && e.cancelable) e.preventDefault();
        }}
        onDoubleClick={floating ? undefined : expand}
        onWheel={(e) => scale(zoom + (e.deltaY < 0 ? 0.25 : -0.25))}
        onPointerDown={(e) => {
          menu.press(e);
          if (zoom > 1 && e.button === 0)
            e.currentTarget.setPointerCapture(e.pointerId);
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
              "translate(" +
              pan[0] +
              "%," +
              pan[1] +
              "%) scale(" +
              zoom +
              ")" +
              transform(cam.orientation),
          }}
        />
        {!live && (
          <div className="feed-notice">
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
            <b>
              <KamiruIcon /> {cam.name}
            </b>
          ) : (
            <>
              <span
                draggable={!floating}
                title={floating ? undefined : "Drag to swap cameras"}
                onDragStart={(e) =>
                  e.dataTransfer.setData("application/x-tile", String(index))
                }
              >
                <GripVertical />
                <KamiruIcon />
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
        {!preview && !floating && expand && (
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
                onClick={pictureInPicture}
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
                data-ptz-trigger
                aria-expanded={controls}
                disabled={!live}
                className={controls ? "active" : ""}
                onClick={() => {
                  ptz.stop();
                  ptz.point(false);
                  showOptions(undefined);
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
        <Pad
          cam={cam}
          ptz={ptz}
          admin={admin}
          initial={quick}
          openPresets={menu.openPresets}
          allowAim={!floating || large}
        />
      )}
      {menu.at && !preview && (
        <CameraMenu
          key={cam.id}
          cam={cam}
          at={menu.at}
          close={menu.close}
          large={large}
          live={live}
          expand={expand}
          manage={manage}
          snapshot={snapshot}
          controls={(selected) => movement(undefined, selected)}
          go={movement}
        />
      )}

      {ptz.error && (
        <button className="warning" onClick={() => ptz.warn("")}>
          {ptz.error}
        </button>
      )}
    </article>
  );
}
