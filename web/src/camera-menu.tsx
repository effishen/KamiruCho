import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type PointerEvent as Pointer,
  type RefObject,
} from "react";
import { useNav } from "./navigation";
import { createPortal } from "react-dom";
import {
  ArrowLeft,
  Bookmark,
  Camera,
  Film,
  ScanSearch,
  Workflow,
  ChevronRight,
  Maximize,
  Minimize,
  Move,
  Settings2,
} from "lucide-react";
import { api, type Cam } from "./live";
import type { Position } from "./controls";

type Anchor = { x: number; y: number };
export function useCameraMenu(
  tile: RefObject<HTMLElement | null>,
  enabled: boolean,
  stop: () => void,
) {
  const [at, anchor] = useState<Anchor>();
  const clear = useRef<() => void>(() => {});
  useEffect(() => () => clear.current(), []);
  const close = useCallback(() => anchor(undefined), []);
  function open(x: number, y: number) {
    if (!enabled) return;
    clear.current();
    stop();
    anchor({ x, y });
  }
  function press(e: Pointer) {
    clear.current();
    if (!enabled || e.pointerType !== "touch" || !e.isPrimary) return;
    const { clientX: x, clientY: y, pointerId } = e;
    const timer = window.setTimeout(() => open(x, y), 550);
    const cancel = () => {
      clearTimeout(timer);
      window.removeEventListener("pointermove", move, true);
      window.removeEventListener("pointerdown", cancel, true);
      window.removeEventListener("pointerup", cancel, true);
      window.removeEventListener("pointercancel", cancel, true);
      window.removeEventListener("blur", cancel);
      clear.current = () => {};
    };
    function move(ev: PointerEvent) {
      if (
        ev.pointerId === pointerId &&
        Math.hypot(ev.clientX - x, ev.clientY - y) > 5
      )
        cancel();
    }
    clear.current = cancel;
    window.addEventListener("pointermove", move, true);
    window.addEventListener("pointerdown", cancel, true);
    window.addEventListener("pointerup", cancel, true);
    window.addEventListener("pointercancel", cancel, true);
    window.addEventListener("blur", cancel);
  }
  function key(e: React.KeyboardEvent) {
    if (
      !enabled ||
      e.target !== tile.current ||
      !(e.key === "ContextMenu" || (e.shiftKey && e.key === "F10"))
    )
      return false;
    const box = e.currentTarget.getBoundingClientRect();
    e.preventDefault();
    open(box.x + box.width / 2, box.y + box.height / 2);
    return true;
  }
  function context(e: React.MouseEvent) {
    if (!enabled) return;
    e.preventDefault();
    e.stopPropagation();
    open(e.clientX, e.clientY);
  }
  return { at, close, key, press, context };
}

export function CameraMenu({
  cam,
  at,
  close,
  large,
  manage,
  expand,
  live,
  controls,
  go,
  snapshot,
}: {
  cam: Cam;
  at: Anchor;
  close: () => void;
  large: boolean;
  manage?: () => void;
  expand?: () => void;
  live: boolean;
  controls: () => void;
  go: (preset: Position) => void;
  snapshot: () => void;
}) {
  const nav = useNav();
  const ref = useRef<HTMLDivElement>(null);
  const [list, show] = useState(false);
  const [positions, set] = useState<Position[]>();
  const [failed, fail] = useState(false);
  useEffect(() => {
    function outside(e: Event) {
      if (!(e.target instanceof Node) || !ref.current?.contains(e.target))
        close();
    }
    function key(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        if (list) show(false);
        else close();
      }
    }
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("keydown", key, true);
    document.addEventListener("focusin", outside, true);
    window.addEventListener("blur", close);
    window.addEventListener("resize", close);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("keydown", key, true);
      document.removeEventListener("focusin", outside, true);
      window.removeEventListener("blur", close);
      window.removeEventListener("resize", close);
    };
  }, [close, list]);
  useLayoutEffect(() => {
    const menu = ref.current!;
    const bound = () => {
      const gap = 8;
      menu.style.left =
        Math.max(
          gap,
          Math.min(at.x, window.innerWidth - menu.offsetWidth - gap),
        ) + "px";
      menu.style.top =
        Math.max(
          gap,
          Math.min(at.y, window.innerHeight - menu.offsetHeight - gap),
        ) + "px";
    };
    bound();
    const resize = new ResizeObserver(bound);
    resize.observe(menu);
    menu
      .querySelector<HTMLButtonElement>("button:enabled")
      ?.focus({ preventScroll: true });
    return () => resize.disconnect();
  }, [at, list]);
  useEffect(() => {
    if (!list || !cam.ptz) return;
    let active = true;
    set(undefined);
    fail(false);
    api("positions/" + cam.id)
      .then((r) => {
        if (active) set(r.presets);
      })
      .catch(() => {
        if (active) fail(true);
      });
    return () => {
      active = false;
    };
  }, [list, cam.id, cam.ptz, cam.capabilities?.presets]);
  function run(action: () => void) {
    close();
    action();
  }
  return createPortal(
    <div
      className="camera-menu"
      ref={ref}
      role="menu"
      aria-label={"Camera menu for " + cam.name}
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
      onPointerDown={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "ArrowLeft" && list) {
          show(false);
          return;
        }
        if (!["ArrowDown", "ArrowUp", "End", "Home"].includes(e.key)) return;
        e.preventDefault();
        const items = Array.from(
          e.currentTarget.querySelectorAll<HTMLButtonElement>("button:enabled"),
        );
        const i = items.indexOf(document.activeElement as HTMLButtonElement);
        const j =
          e.key === "End"
            ? items.length - 1
            : e.key === "Home"
              ? 0
              : i + (e.key === "ArrowUp" ? -1 : 1);
        items[(j + items.length) % items.length]?.focus();
      }}
    >
      <strong>{cam.name}</strong>
      {list && cam.ptz ? (
        <>
          <button role="menuitem" onClick={() => show(false)}>
            <ArrowLeft />
            Back
          </button>
          {failed ? (
            <small>Presets unavailable</small>
          ) : !positions ? (
            <small>Loading positions…</small>
          ) : positions.length ? (
            positions.map((p) => (
              <button
                key={p.id}
                role="menuitem"
                disabled={!live}
                onClick={() => run(() => go(p))}
              >
                <Bookmark />
                <span>{p.name}</span>
              </button>
            ))
          ) : (
            <small>No saved positions available</small>
          )}
          {!cam.presetOnly && (
            <button
              role="menuitem"
              disabled={!live}
              onClick={() => run(controls)}
            >
              <Move />
              Movement options
            </button>
          )}
        </>
      ) : (
        <>
          {manage && (
            <button role="menuitem" onClick={() => run(manage)}>
              <Settings2 />
              Manage camera
            </button>
          )}
          {cam.ptz && (
            <button
              role="menuitem"
              aria-haspopup="menu"
              disabled={!live}
              onClick={() => show(true)}
              onKeyDown={(e) => {
                if (e.key === "ArrowRight") show(true);
              }}
            >
              <Bookmark />
              Go to preset
              <ChevronRight className="trailing" />
            </button>
          )}
          {cam.ptz && !cam.presetOnly && (
            <button
              role="menuitem"
              disabled={!live}
              onClick={() => run(controls)}
            >
              <Move />
              Pan and tilt
            </button>
          )}
          {nav.library(cam.id) && (
            <button
              role="menuitem"
              onClick={() => run(() => nav.go("clips", { camera: cam.id }))}
            >
              <Film />
              View recordings
            </button>
          )}
          {nav.admin && (
            <>
              <button
                role="menuitem"
                onClick={() => run(() => nav.go("search", { camera: cam.id }))}
              >
                <ScanSearch />
                Investigate
              </button>
              <button
                role="menuitem"
                onClick={() => run(() => nav.go("rules", { camera: cam.id }))}
              >
                <Workflow />
                Create rule
              </button>
            </>
          )}
          <button
            role="menuitem"
            disabled={!live}
            onClick={() => run(snapshot)}
          >
            <Camera />
            Snapshot
          </button>
          {expand && (
            <button role="menuitem" onClick={() => run(expand)}>
              {large ? <Minimize /> : <Maximize />}
              {large ? "Restore" : "Maximise"}
            </button>
          )}
        </>
      )}
    </div>,
    document.querySelector("main.app") || document.body,
  );
}
