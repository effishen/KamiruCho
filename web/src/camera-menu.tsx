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
  BookmarkPlus,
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
import { PresetForm, type Position } from "./controls";

type Anchor = { x: number; y: number; trigger: HTMLElement | null };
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
    anchor({ x, y, trigger: tile.current });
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
  const [editing, edit] = useState(false);
  const [saved, note] = useState("");
  const saveButton = useRef<HTMLButtonElement>(null);
  const returning = useRef(false);
  const revision = useRef(0);
  const canEdit = nav.admin && !cam.presetOnly;
  const supported = cam.capabilities?.absolute && cam.capabilities?.feedback;
  const full = (positions?.length ?? cam.capabilities?.presets ?? 0) >= 128;
  function finish() {
    edit(false);
    window.requestAnimationFrame(() =>
      saveButton.current?.focus({ preventScroll: true }),
    );
  }
  function back() {
    returning.current = true;
    note("");
    edit(false);
    show(false);
  }
  useEffect(() => {
    function outside(e: Event) {
      if (!(e.target instanceof Node) || !ref.current?.contains(e.target))
        close();
    }
    function key(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        if (editing) finish();
        else if (list) back();
        else {
          close();
          at.trigger?.focus({ preventScroll: true });
        }
      }
    }
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("keydown", key, true);
    document.addEventListener("focusin", outside, true);
    window.addEventListener("blur", close);
    if (!editing) window.addEventListener("resize", close);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("keydown", key, true);
      document.removeEventListener("focusin", outside, true);
      window.removeEventListener("blur", close);
      window.removeEventListener("resize", close);
    };
  }, [at, close, list, editing]);
  useLayoutEffect(() => {
    const menu = ref.current!;
    const bound = () => {
      const gap = 8;
      const viewport = window.visualViewport;
      const height = viewport?.height ?? window.innerHeight;
      const top = viewport?.offsetTop ?? 0;
      menu.style.maxHeight =
        Math.max(1, Math.min(420, height - gap * 2)) + "px";
      menu.style.left =
        Math.max(
          gap,
          Math.min(at.x, window.innerWidth - menu.offsetWidth - gap),
        ) + "px";
      menu.style.top =
        Math.max(gap, Math.min(at.y - top, height - menu.offsetHeight - gap)) +
        top +
        "px";
    };
    bound();
    const resize = new ResizeObserver(bound);
    resize.observe(menu);
    window.visualViewport?.addEventListener("resize", bound);
    window.visualViewport?.addEventListener("scroll", bound);
    const previous =
      returning.current &&
      menu.querySelector<HTMLButtonElement>(
        'button[aria-haspopup="menu"]:enabled',
      );
    returning.current = false;
    (
      previous || menu.querySelector<HTMLButtonElement>("button:enabled")
    )?.focus({ preventScroll: true });
    return () => {
      resize.disconnect();
      window.visualViewport?.removeEventListener("resize", bound);
      window.visualViewport?.removeEventListener("scroll", bound);
    };
  }, [at, list]);
  useEffect(() => {
    if (!list || !cam.ptz) return;
    const current = ++revision.current;
    set(undefined);
    fail(false);
    api("positions/" + cam.id + "?saved=true")
      .then((r) => {
        if (current === revision.current) set(r.presets);
      })
      .catch(() => {
        if (current === revision.current) fail(true);
      });
    return () => {
      revision.current++;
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
        if (editing) return;
        if (e.key === "ArrowLeft" && list) {
          back();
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
          <button role="menuitem" onClick={back}>
            <ArrowLeft />
            Back
          </button>
          {canEdit &&
            (editing ? (
              <PresetForm
                cam={cam}
                mode="save"
                disabled={!live || !supported || full}
                saved={(data) => {
                  revision.current++;
                  set(data.presets);
                  fail(false);
                  note(
                    data.presets.find((p) => p.id === data.selected)?.name ||
                      "",
                  );
                  finish();
                }}
                cancel={finish}
              />
            ) : (
              <>
                <button
                  ref={saveButton}
                  role="menuitem"
                  disabled={!live || !supported || full}
                  onClick={() => {
                    note("");
                    edit(true);
                  }}
                >
                  <BookmarkPlus />
                  <span>Save current as preset</span>
                </button>
                {!supported ? (
                  <small>
                    This camera needs absolute movement and position feedback to
                    save presets.
                  </small>
                ) : full ? (
                  <small>
                    All 128 slots are in use. Remove a position in Movement
                    options first.
                  </small>
                ) : (
                  saved && (
                    <small className="preset-saved" role="status">
                      Saved “{saved}” in KamiruCho.
                    </small>
                  )
                )}
              </>
            ))}
          <div role="separator" className="preset-divider" />
          {failed ? (
            <small>Presets unavailable</small>
          ) : !positions ? (
            <small>Loading positions…</small>
          ) : positions.length ? (
            positions.map((p) => (
              <button
                key={p.id}
                role="menuitem"
                disabled={!live || editing}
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
              disabled={!live || editing}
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
              Presets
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
