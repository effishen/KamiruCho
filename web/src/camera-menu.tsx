import { KamiruIcon } from "./brand";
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
import { PresetManager } from "./preset-manager";
import { createPortal } from "react-dom";
import {
  ArrowLeft,
  Bookmark,
  BookmarkPlus,
  ListOrdered,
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
import {
  CheckPresets,
  PresetForm,
  usePresetEdits,
  type Position,
} from "./controls";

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
  const [organizing, organize] = useState(false);
  const [reload, retry] = useState(0);
  const [saved, note] = useState("");
  const saveButton = useRef<HTMLButtonElement>(null);
  const returning = useRef(false);
  const revision = useRef(0);
  const canEdit = nav.admin && !cam.presetOnly;
  const manager = organizing && list && canEdit && cam.ptz;
  const supported = cam.capabilities?.absolute && cam.capabilities?.feedback;
  const full = (positions?.length ?? cam.capabilities?.presets ?? 0) >= 128;
  function updatePositions(rows: Position[]) {
    revision.current++;
    set(rows);
    fail(false);
  }
  const actions = usePresetEdits(
    cam,
    canEdit && !!supported && list && live && !manager,
    (data, { action }) => {
      updatePositions(data.presets);
      const name = data.presets.find((p) => p.id === data.selected)?.name;
      note(
        name
          ? (action === "overwrite" ? "Updated" : "Saved") +
              " “" +
              name +
              "” in KamiruCho."
          : "",
      );
    },
  );
  useLayoutEffect(() => {
    if (!editing && (saved || actions.error)) {
      // A long list can put the result several screens above the clicked row.
      ref.current
        ?.querySelector<HTMLElement>('[role="status"],[role="alert"]')
        ?.focus();
    }
  }, [saved, actions.error, editing]);
  function finish() {
    actions.clear();
    edit(false);
    window.requestAnimationFrame(() =>
      saveButton.current?.focus({ preventScroll: true }),
    );
  }
  function leaveManager() {
    returning.current = true;
    organize(false);
  }
  function dismiss() {
    close();
    at.trigger?.focus({ preventScroll: true });
  }
  function back() {
    returning.current = true;
    actions.clear();
    note("");
    edit(false);
    show(false);
  }
  useEffect(() => {
    function outside(e: Event) {
      if (
        e.target instanceof Element &&
        e.target.closest("dialog.confirmation")
      )
        return;
      if (!(e.target instanceof Node) || !ref.current?.contains(e.target))
        close();
    }
    function key(e: KeyboardEvent) {
      if (
        e.target instanceof Element &&
        e.target.closest("dialog.confirmation")
      )
        return;
      if (e.key === "Escape") {
        if (
          manager &&
          e.target instanceof Node &&
          ref.current?.contains(e.target)
        )
          return;
        e.preventDefault();
        e.stopPropagation();
        if (manager) leaveManager();
        else if (editing) finish();
        else if (list) back();
        else dismiss();
      }
    }
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("keydown", key, true);
    document.addEventListener("focusin", outside, true);
    window.addEventListener("blur", close);
    if (!editing && !manager) window.addEventListener("resize", close);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("keydown", key, true);
      document.removeEventListener("focusin", outside, true);
      window.removeEventListener("blur", close);
      window.removeEventListener("resize", close);
    };
  }, [at, close, list, editing, manager]);
  useLayoutEffect(() => {
    const menu = ref.current!;
    const bound = () => {
      const gap = 8;
      const viewport = window.visualViewport;
      const height = viewport?.height ?? window.innerHeight;
      const top = viewport?.offsetTop ?? 0;
      // CSS clamps the panel immediately on rotation, even before the
      // next visual viewport event updates the on-screen keyboard bounds.
      menu.style.setProperty("--view-height", height + "px");
      menu.style.setProperty("--view-top", top + "px");
      menu.style.setProperty(
        "--menu-left",
        Math.max(
          gap,
          Math.min(at.x, window.innerWidth - menu.offsetWidth - gap),
        ) + "px",
      );
      menu.style.setProperty(
        "--menu-top",
        Math.max(gap, Math.min(at.y - top, height - menu.offsetHeight - gap)) +
          top +
          "px",
      );
    };
    // Clamp the newly populated menu before paint. Waiting for the size
    // observer alone can briefly put a row beyond the mobile viewport.
    bound();
    const resize = new ResizeObserver(bound);
    resize.observe(menu);
    window.addEventListener("resize", bound);
    window.visualViewport?.addEventListener("resize", bound);
    window.visualViewport?.addEventListener("scroll", bound);
    return () => {
      resize.disconnect();
      window.removeEventListener("resize", bound);
      window.visualViewport?.removeEventListener("resize", bound);
      window.visualViewport?.removeEventListener("scroll", bound);
    };
  }, [at, list, positions, editing, supported, canEdit, manager]);
  useLayoutEffect(() => {
    const menu = ref.current!;
    const previous =
      returning.current &&
      menu.querySelector<HTMLButtonElement>(
        list
          ? 'button[aria-haspopup="dialog"]:enabled'
          : 'button[aria-haspopup="menu"]:enabled',
      );
    returning.current = false;
    menu.scrollTop = 0;
    (
      previous || menu.querySelector<HTMLButtonElement>("button:enabled")
    )?.focus({ preventScroll: true });
  }, [at, list, manager]);
  // A manager edit returns the authoritative list. Reading again on every
  // count change would reset an in-progress rename or a scrolled list.
  const count = manager ? undefined : cam.capabilities?.presets;
  useEffect(() => {
    if (!list || !cam.ptz) {
      set(undefined);
      return;
    }
    const current = ++revision.current;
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
  }, [list, cam.id, cam.ptz, count, reload]);
  function run(action: () => void) {
    close();
    action();
  }
  return createPortal(
    <div
      className={
        manager
          ? "preset-manager"
          : "camera-menu" +
            (list && canEdit && supported ? " preset-actions" : "")
      }
      ref={ref}
      role={manager ? "dialog" : "menu"}
      aria-label={
        (manager ? "Manage presets for " : "Camera menu for ") + cam.name
      }
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
      onPointerDown={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (editing || manager) return;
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
      {manager ? (
        <PresetManager
          cam={cam}
          live={live}
          positions={positions}
          failed={failed}
          saved={updatePositions}
          refresh={() => {
            set(undefined);
            retry((n) => n + 1);
          }}
          back={leaveManager}
          close={dismiss}
        />
      ) : (
        <>
          <strong>
            <KamiruIcon /> {cam.name}
          </strong>
          {list && cam.ptz ? (
            <>
              <button role="menuitem" onClick={back}>
                <ArrowLeft />
                Back
              </button>
              {canEdit &&
                (editing ? (
                  <PresetForm
                    actions={actions}
                    positions={positions ?? []}
                    disabled={!live || !supported || full}
                    cancel={finish}
                  />
                ) : (
                  <>
                    <button
                      ref={saveButton}
                      role="menuitem"
                      disabled={!live || !supported || full || actions.busy}
                      onClick={() => {
                        actions.clear();
                        note("");
                        edit(true);
                      }}
                    >
                      <BookmarkPlus />
                      <span>Save current as preset</span>
                    </button>
                    <button
                      role="menuitem"
                      aria-haspopup="dialog"
                      disabled={actions.busy}
                      onClick={() => {
                        note("");
                        actions.clear();
                        organize(true);
                      }}
                    >
                      <ListOrdered />
                      <span>Manage presets</span>
                    </button>
                    {!supported ? (
                      <CheckPresets cam={cam} menu />
                    ) : (
                      full && (
                        <small>
                          All 128 slots are in use. You can still overwrite a
                          preset.
                        </small>
                      )
                    )}
                    {actions.error ? (
                      <small role="alert" tabIndex={-1}>
                        {actions.error}
                      </small>
                    ) : (
                      saved && (
                        <small
                          className="preset-saved"
                          role="status"
                          tabIndex={-1}
                        >
                          {saved}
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
                  <div key={p.id} className="preset-entry" role="none">
                    <button
                      role="menuitem"
                      disabled={!live || editing || actions.busy}
                      onClick={() => run(() => go(p))}
                    >
                      <Bookmark />
                      <span>{p.name}</span>
                    </button>
                    {canEdit && supported && !editing && (
                      <button
                        role="menuitem"
                        className="overwrite"
                        aria-label={"Overwrite " + p.name}
                        title={
                          "Save the current direction over “" + p.name + "”"
                        }
                        disabled={!live || actions.busy}
                        onClick={() => {
                          note("");
                          void actions.apply({
                            action: "overwrite",
                            target: p,
                          });
                        }}
                      >
                        Overwrite
                      </button>
                    )}
                  </div>
                ))
              ) : (
                <small>No saved positions available</small>
              )}
              {!cam.presetOnly && (
                <button
                  role="menuitem"
                  disabled={!live || editing || actions.busy}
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
                  disabled={!live && !canEdit}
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
                    onClick={() =>
                      run(() => nav.go("search", { camera: cam.id }))
                    }
                  >
                    <ScanSearch />
                    Investigate
                  </button>
                  <button
                    role="menuitem"
                    onClick={() =>
                      run(() => nav.go("rules", { camera: cam.id }))
                    }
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
        </>
      )}
    </div>,
    document.querySelector("main.app") || document.body,
  );
}
