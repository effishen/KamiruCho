import { useLayoutEffect, useRef, useState } from "react";
import {
  ArrowLeft,
  ArrowDown,
  ArrowUp,
  RefreshCw,
  X,
  Bookmark,
} from "lucide-react";
import { type Cam } from "./live";
import { PresetForm, usePresetEdits, type Position } from "./controls";

// The manager never recalls a position. Selecting a name or changing the
// order must leave the camera where it is, even on a touch screen.
export function PresetManager({
  cam,
  positions,
  failed,
  live,
  saved,
  refresh,
  back,
  close,
}: {
  cam: Cam;
  positions?: Position[];
  failed: boolean;
  live: boolean;
  saved: (rows: Position[]) => void;
  refresh: () => void;
  back: () => void;
  close: () => void;
}) {
  const [rename, edit] = useState<Position>();
  const [message, note] = useState("");
  const list = useRef<HTMLOListElement>(null);
  const backButton = useRef<HTMLButtonElement>(null);
  const focus = useRef<{ index: number; action: string } | null>(null);
  const supported = cam.capabilities?.absolute && cam.capabilities?.feedback;
  const capture = !!supported && live;
  const actions = usePresetEdits(
    cam,
    true,
    (result, change) => {
      const action = change.action;
      const rows = result.presets;
      const index = rows.findIndex((row) => row.id === result.selected);
      const current = rows[index];
      if (change.action === "remove") {
        const removed =
          positions?.findIndex((p) => p.id === change.target.id) ?? 0;
        note("Deleted “" + change.target.name + "”.");
        focus.current = {
          index: Math.min(rows.length - 1, removed),
          action: "name",
        };
      } else if (current) {
        note(
          action === "reorder"
            ? "Moved “" + current.name + "” to position " + (index + 1) + "."
            : (action === "rename" ? "Renamed to “" : "Updated “") +
                current.name +
                "”.",
        );
        const old = positions?.findIndex((p) => p.id === current.id) ?? index;
        focus.current = {
          index,
          action: action === "reorder" ? (old > index ? "up" : "down") : action,
        };
      }
      edit(undefined);
      saved(rows);
    },
    capture,
  );

  // Return the keyboard to the same row after it moves, or to a neutral
  // label after deletion. Never leave Delete focused on a neighbouring row.
  useLayoutEffect(() => {
    if (!focus.current || actions.busy) return;
    const { index, action } = focus.current;
    focus.current = null;
    const row = list.current?.children[index];
    const target =
      row?.querySelector<HTMLElement>(
        '[data-action="' + action + '"]:not(:disabled)',
      ) ??
      row?.querySelector<HTMLElement>('[data-action="name"]') ??
      backButton.current;
    target?.focus({ preventScroll: true });
    (row ?? target)?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [positions, rename, actions.busy]);

  const blocked = actions.busy || !!rename;
  function clear() {
    actions.clear();
    note("");
  }
  function cancelRename() {
    if (actions.busy) return;
    if (rename)
      focus.current = {
        index: positions?.findIndex((p) => p.id === rename.id) ?? 0,
        action: "rename",
      };
    edit(undefined);
    actions.clear();
  }
  function move(p: Position, index: number) {
    if (!positions || blocked || index < 0 || index >= positions.length) return;
    clear();
    void actions.apply({
      action: "reorder",
      id: p.id,
      name: p.name,
      order: positions.map((row) => row.id),
      index,
    });
  }
  return (
    <div
      className="preset-workspace"
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          if (rename) cancelRename();
          else back();
        }
      }}
    >
      <div className="preset-heading">
        <button
          ref={backButton}
          type="button"
          title="Back to presets"
          aria-label="Back to presets"
          onClick={back}
        >
          <ArrowLeft />
        </button>
        <div>
          <h2>Manage presets</h2>
          <p>{cam.name}</p>
        </div>
        <button
          type="button"
          title="Refresh presets"
          aria-label="Refresh presets"
          disabled={blocked || (!failed && !positions)}
          onClick={() => {
            clear();
            refresh();
          }}
        >
          <RefreshCw />
        </button>
        <button type="button" title="Close" aria-label="Close" onClick={close}>
          <X />
        </button>
      </div>
      <div className="preset-notice">
        {failed ? (
          <span role="alert">
            Couldn't load presets. Choose Refresh presets to retry.
          </span>
        ) : !positions ? (
          <span role="status">Loading presets…</span>
        ) : actions.error && !rename ? (
          <span role="alert">{actions.error}</span>
        ) : (
          <span role="status">
            {actions.busy
              ? "Saving…"
              : message || "Changes save immediately in KamiruCho."}
          </span>
        )}
      </div>
      {!failed &&
        positions &&
        (positions.length ? (
          <ol ref={list} aria-label="Saved presets" aria-busy={actions.busy}>
            {positions.map((p, i) => (
              <li key={p.id} aria-label={p.name}>
                {rename?.id === p.id ? (
                  <PresetForm
                    actions={actions}
                    positions={positions}
                    rename={rename}
                    cancel={cancelRename}
                  />
                ) : (
                  <>
                    <div className="preset-rank">
                      <span aria-hidden="true">{i + 1}</span>
                      <button
                        type="button"
                        data-action="up"
                        title="Move up"
                        aria-label={"Move " + p.name + " up"}
                        disabled={blocked || !i}
                        onClick={() => move(p, i - 1)}
                      >
                        <ArrowUp />
                      </button>
                      <button
                        type="button"
                        data-action="down"
                        title="Move down"
                        aria-label={"Move " + p.name + " down"}
                        disabled={blocked || i === positions.length - 1}
                        onClick={() => move(p, i + 1)}
                      >
                        <ArrowDown />
                      </button>
                    </div>
                    <b data-action="name" tabIndex={-1}>
                      {p.name}
                    </b>
                    <div className="preset-tools">
                      <button
                        type="button"
                        data-action="rename"
                        disabled={blocked}
                        onClick={() => {
                          clear();
                          edit(p);
                        }}
                      >
                        Rename
                      </button>
                      <button
                        type="button"
                        data-action="overwrite"
                        disabled={blocked || !capture}
                        onClick={() => {
                          clear();
                          void actions.apply({
                            action: "overwrite",
                            target: p,
                          });
                        }}
                      >
                        Overwrite
                      </button>
                      <button
                        type="button"
                        data-action="remove"
                        disabled={blocked}
                        onClick={() => {
                          clear();
                          void actions.apply({ action: "remove", target: p });
                        }}
                      >
                        Delete
                      </button>
                    </div>
                  </>
                )}
              </li>
            ))}
          </ol>
        ) : (
          <div className="preset-empty">
            <Bookmark />
            <b>No saved presets</b>
            <p>
              Adjust the camera, then choose Save current as preset in the
              Presets menu.
            </p>
            <button type="button" className="primary" onClick={back}>
              Return to presets
            </button>
          </div>
        ))}
      {!!positions?.length && (
        <p className="preset-hint">
          {!live
            ? "Reconnect the live picture to overwrite a direction."
            : !supported
              ? "Check preset support before overwriting a direction."
              : "Use the arrows to change the order. Overwrite saves the current camera angle."}
        </p>
      )}
    </div>
  );
}
