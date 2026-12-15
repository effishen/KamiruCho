import { useEffect, useRef, type RefObject } from "react";

export type Orientation = "normal" | "rotate180" | "mirror" | "vertical";
function axes(o: Orientation): [number, number] {
  switch (o) {
    case "rotate180":
      return [-1, -1];
    case "mirror":
      return [-1, 1];
    case "vertical":
      return [1, -1];
    default:
      return [1, 1];
  }
}
export function transform(o: Orientation = "normal") {
  return o === "normal" ? "" : " scale(" + axes(o).join(",") + ")";
}

export function paint(
  src: HTMLVideoElement,
  canvas: HTMLCanvasElement,
  o: Orientation = "normal",
) {
  const [x, y] = axes(o);
  const ctx = canvas.getContext("2d")!;
  ctx.setTransform(
    x,
    0,
    0,
    y,
    x < 0 ? canvas.width : 0,
    y < 0 ? canvas.height : 0,
  );
  ctx.drawImage(src, 0, 0, canvas.width, canvas.height);
}

// Native picture-in-picture ignores CSS transforms. Draw only while the
// floating player is open, and never add another network subscription.
export function usePictureInPicture(
  video: RefObject<HTMLVideoElement | null>,
  id: string | undefined,
  live: boolean,
  o: Orientation = "normal",
) {
  const close = useRef<(() => void) | undefined>(undefined);
  useEffect(
    () => () => {
      close.current?.();
    },
    [id, o, live],
  );
  return async () => {
    if (close.current) {
      close.current();
      return;
    }
    const el = video.current;
    if (!el || !live) return;
    const player = o === "normal" ? el : document.createElement("video");
    let finished = false,
      callback = 0;
    let stream: MediaStream | undefined;
    function stop() {
      if (finished) return;
      finished = true;
      player.removeEventListener("leavepictureinpicture", stop);
      if (document.pictureInPictureElement === player)
        void document.exitPictureInPicture().catch(() => {});
      if (callback) el?.cancelVideoFrameCallback(callback);
      stream?.getTracks().forEach((t) => t.stop());
      if (player !== el) {
        player.pause();
        player.srcObject = null;
      }
      if (close.current === stop) close.current = undefined;
    }
    close.current = stop;
    player.addEventListener("leavepictureinpicture", stop);
    try {
      if (player !== el) {
        const canvas = document.createElement("canvas");
        const ratio = Math.min(1, 1280 / Math.max(el.videoWidth, 1));
        canvas.width = Math.round(el.videoWidth * ratio);
        canvas.height = Math.round(el.videoHeight * ratio);
        function update() {
          if (finished || !el) return;
          paint(el, canvas, o);
          callback = el.requestVideoFrameCallback(update);
        }
        player.playsInline = true;
        player.muted = true;
        stream = canvas.captureStream(30);
        player.srcObject = stream;
        update();
        await player.play();
      }
      if (!finished) await player.requestPictureInPicture();
    } catch {
      stop();
    }
  };
}
