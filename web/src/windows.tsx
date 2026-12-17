import { KamiruIcon } from "./brand";
import {
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type PointerEvent as Pointer,
} from "react";
import {
  GripHorizontal,
  Plus,
  RotateCcw,
  Minus,
  Square,
  X,
  Copy,
  PanelTopOpen,
} from "lucide-react";
import type { Cam } from "./live";

type Rect = { x: number; y: number; w: number; h: number };
type Box = Rect & { z: number; open?: boolean; minimised?: boolean };
export type Layout = {
  count: number;
  slots: string[];
  floating?: boolean;
  featured?: boolean;
  windows?: Box[];
};
const unit = 10000,
  half = unit / 2;
const positions = {
  "Top left": { x: 0, y: 0, w: half, h: half },
  "Top half": { x: 0, y: 0, w: unit, h: half },
  "Top right": { x: half, y: 0, w: half, h: half },
  "Left half": { x: 0, y: 0, w: half, h: unit },
  Centre: { x: 2000, y: 2000, w: 6000, h: 6000 },
  "Right half": { x: half, y: 0, w: half, h: unit },
  "Bottom left": { x: 0, y: half, w: half, h: half },
  "Bottom half": { x: 0, y: half, w: unit, h: half },
  "Bottom right": { x: half, y: half, w: half, h: half },
};
type Zone = keyof typeof positions;
const edges = ["n", "e", "s", "w", "ne", "se", "sw", "nw"];
const clamp = (x: number, min: number, max: number) =>
  Math.max(min, Math.min(max, x));
const percent = (v: number) => v / 100 + "%";
function style(r: Rect): CSSProperties {
  return {
    left: percent(r.x),
    top: percent(r.y),
    width: percent(r.w),
    height: percent(r.h),
  };
}
export function arrange(slots: string[]): Box[] {
  const assigned = slots.flatMap((id, i) => (id ? [i] : []));
  if (assigned.length > 4) {
    const columns = Math.ceil(Math.sqrt(assigned.length)),
      rows = Math.ceil(assigned.length / columns);
    return slots.map((_, i) => {
      const k = Math.max(0, assigned.indexOf(i));
      return {
        x: Math.floor(((k % columns) * unit) / columns),
        y: Math.floor((Math.floor(k / columns) * unit) / rows),
        w: Math.floor(unit / columns),
        h: Math.floor(unit / rows),
        z: i,
      };
    });
  }
  const zones: Zone[] =
    assigned.length === 1
      ? ["Centre"]
      : assigned.length === 2
        ? ["Left half", "Right half"]
        : assigned.length === 3
          ? ["Left half", "Top right", "Bottom right"]
          : ["Top left", "Top right", "Bottom left", "Bottom right"];
  return slots.map((_, i) => ({
    ...positions[zones[assigned.indexOf(i)] ?? "Centre"],
    z: i,
  }));
}
function front(boxes: Box[], index: number) {
  const old = boxes[index].z;
  return boxes.map((b, i) => ({
    ...b,
    z: i === index ? boxes.length - 1 : b.z > old ? b.z - 1 : b.z,
  }));
}
function snap(
  x: number,
  y: number,
  width: number,
  height: number,
): Zone | undefined {
  const dx = Math.min(width * 0.065, 32),
    dy = Math.min(height * 0.09, 32);
  const left = x < dx,
    right = x > width - dx,
    top = y < dy,
    bottom = y > height - dy;
  if (left || right || top || bottom) {
    const nearX = Math.min(90, width * 0.18),
      nearY = Math.min(90, height * 0.2);
    if (y < nearY && x < nearX) return "Top left";
    if (y < nearY && x > width - nearX) return "Top right";
    if (y > height - nearY && x < nearX) return "Bottom left";
    if (y > height - nearY && x > width - nearX) return "Bottom right";
    if (left) return "Left half";
    if (right) return "Right half";
    return top ? "Top half" : "Bottom half";
  }
}
type Gesture = {
  index: number;
  edge: string;
  pointer: number;
  startX: number;
  startY: number;
  bounds: DOMRect;
  box: Box;
  before: Box[];
  zone?: Zone;
};
function transform(g: Gesture, x: number, y: number) {
  const { bounds, edge, box } = g;
  const dx = Math.round(((x - g.startX) * unit) / bounds.width);
  const dy = Math.round(((y - g.startY) * unit) / bounds.height);
  if (!edge) {
    g.zone = snap(x - bounds.left, y - bounds.top, bounds.width, bounds.height);
    return {
      ...box,
      x: clamp(box.x + dx, 0, unit - box.w),
      y: clamp(box.y + dy, 0, unit - box.h),
    };
  }
  const minW = clamp(Math.round((272 * unit) / bounds.width), 500, half);
  const minH = clamp(Math.round((174 * unit) / bounds.height), 500, half);
  let left = box.x,
    top = box.y,
    right = left + box.w,
    bottom = top + box.h;
  if (edge.includes("w")) left = clamp(left + dx, 0, right - minW);
  if (edge.includes("e")) right = clamp(right + dx, left + minW, unit);
  if (edge.includes("n")) top = clamp(top + dy, 0, bottom - minH);
  if (edge.includes("s")) bottom = clamp(bottom + dy, top + minH, unit);
  return { ...box, x: left, y: top, w: right - left, h: bottom - top };
}

export function useWindows(
  view: Layout,
  change: (layout: Layout) => void,
  focus: number,
  setFocus: (i: number) => void,
) {
  const area = useRef<HTMLDivElement>(null);
  const gesture = useRef<Gesture | null>(null);
  const [zone, preview] = useState<Zone>();
  const [menu, setMenu] = useState(-1);
  const [dragging, drag] = useState(-1);
  const boxes = view.windows ?? arrange(view.slots);
  const present = (i: number) => !!view.slots[i] || !!boxes[i].open;
  const visible = (i: number) => present(i) && !boxes[i].minimised;
  function minimise(i: number) {
    setFocus(-1);
    setMenu(-1);
    change({
      ...view,
      windows: boxes.map((b, j) => (j === i ? { ...b, minimised: true } : b)),
    });
  }
  function close(i: number) {
    setFocus(-1);
    setMenu(-1);
    change({
      ...view,
      slots: view.slots.map((id, j) => (i === j ? "" : id)),
      windows: boxes.map((b, j) =>
        j === i ? { ...b, minimised: false, open: false } : b,
      ),
    });
  }
  function restore(i: number) {
    setFocus(-1);
    setMenu(-1);
    const windows = front(boxes, i);
    windows[i].minimised = false;
    change({ ...view, windows });
  }
  function open() {
    setFocus(-1);
    setMenu(-1);
    const windows = boxes.map((b, i) =>
      !view.windows && i === 0 && !view.slots.some(Boolean)
        ? { ...b, open: true }
        : b,
    );
    change({ ...view, floating: true, windows });
  }
  function move(index: number, where: Zone) {
    const windows = front(boxes, index);
    Object.assign(windows[index], positions[where]);
    change({ ...view, windows });
    setMenu(-1);
  }
  function raise(i: number) {
    if (boxes[i].z !== boxes.length - 1)
      change({ ...view, windows: front(boxes, i) });
  }
  function cancel() {
    const g = gesture.current;
    if (g) change({ ...view, windows: g.before });
    gesture.current = null;
    drag(-1);
    preview(undefined);
    setMenu(-1);
  }
  useEffect(() => {
    if (!view.floating) return;
    function key(e: KeyboardEvent) {
      if (e.key === "Escape" && (gesture.current || menu >= 0)) {
        e.stopPropagation();
        cancel();
      }
    }
    window.addEventListener("keydown", key, true);
    window.addEventListener("blur", cancel);
    window.addEventListener("resize", cancel);
    return () => {
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("blur", cancel);
      window.removeEventListener("resize", cancel);
    };
  });
  function begin(e: Pointer<HTMLDivElement>, index: number) {
    if (
      !view.floating ||
      focus >= 0 ||
      gesture.current ||
      !e.isPrimary ||
      e.button !== 0
    )
      return;
    setMenu(-1);
    const el = e.target as HTMLElement;
    if (
      el.closest(
        "button,input,label,select,.pad,.move-panel,.zoomed,.controller",
      )
    ) {
      raise(index);
      return;
    }
    const bounds = area.current!.getBoundingClientRect();
    const edge = el.dataset.edge ?? "";
    gesture.current = {
      index,
      edge,
      pointer: e.pointerId,
      startX: e.clientX,
      startY: e.clientY,
      bounds,
      box: boxes[index],
      before: boxes,
    };
    e.currentTarget.setPointerCapture(e.pointerId);
    raise(index);
  }
  function update(e: Pointer<HTMLDivElement>, finish = false) {
    const g = gesture.current;
    if (!g || e.pointerId !== g.pointer) return;
    if (
      dragging === g.index ||
      Math.hypot(e.clientX - g.startX, e.clientY - g.startY) > 4
    ) {
      const windows = front(g.before, g.index);
      const r = transform(g, e.clientX, e.clientY);
      windows[g.index] = {
        ...r,
        ...(finish && g.zone ? positions[g.zone] : {}),
        z: windows.length - 1,
      };
      change({ ...view, windows });
      preview(g.zone);
      drag(g.index);
    }
    if (finish) {
      gesture.current = null;
      drag(-1);
      preview(undefined);
    }
  }
  function props(i: number) {
    if (!view.floating) return {};
    const active = focus < 0;
    return {
      style: active
        ? { ...style(boxes[i]), zIndex: boxes[i].z + 1 }
        : style({ x: 0, y: 0, w: unit, h: unit }),
      "data-window": i,
      "data-dragging": dragging === i,
      onDoubleClick: (e: React.MouseEvent) => {
        if (
          !(e.target as HTMLElement).closest(
            "button,select,input,.move-panel,.pad,.resize",
          )
        )
          setFocus(active ? i : -1);
      },
      onPointerDown: (e: Pointer<HTMLDivElement>) => begin(e, i),
      onPointerMove: (e: Pointer<HTMLDivElement>) => update(e),
      onPointerUp: (e: Pointer<HTMLDivElement>) => update(e, true),
      onLostPointerCapture: () => {
        if (gesture.current?.index === i) cancel();
      },
      onKeyDownCapture: (e: React.KeyboardEvent) => {
        if (
          !active ||
          !e.shiftKey ||
          e.target instanceof HTMLSelectElement ||
          e.target instanceof HTMLInputElement
        )
          return;
        const direction = (
          {
            ArrowLeft: "Left half",
            ArrowRight: "Right half",
            ArrowUp: "Top half",
            ArrowDown: "Bottom half",
          } as Record<string, Zone>
        )[e.key];
        if (direction) {
          e.stopPropagation();
          e.preventDefault();
          move(i, direction);
        }
      },
    };
  }
  function handles(i: number) {
    if (!view.floating) return null;
    const enlarged = focus === i;
    return (
      <>
        {!enlarged && (
          <>
            <div
              className="window-grip"
              title="Drag to move or snap to an edge"
            >
              <GripHorizontal />
            </div>
            {edges.map((edge) => (
              <div key={edge} className="resize" data-edge={edge} />
            ))}
          </>
        )}
        <div
          className="window-actions"
          role="group"
          aria-label={"Window " + (i + 1)}
        >
          <button title="Minimise" onClick={() => minimise(i)}>
            <Minus />
          </button>
          <button
            title={enlarged ? "Restore window" : "Maximise"}
            onClick={() => setFocus(enlarged ? -1 : i)}
          >
            {enlarged ? <Copy /> : <Square />}
          </button>
          <button title="Close window" onClick={() => close(i)}>
            <X />
          </button>
        </div>
      </>
    );
  }
  const overlay = zone && (
    <div className="snap-preview" style={style(positions[zone])}>
      <span>{zone}</span>
    </div>
  );
  function dock(cams: Cam[]) {
    const free = view.slots.findIndex((_, i) => !present(i));
    return (
      <div className="dock">
        {menu >= 0 && (
          <>
            <div className="dismiss" onPointerDown={() => setMenu(-1)} />
            <div className="snap-menu" role="group" aria-label="Snap window">
              {(Object.keys(positions) as Zone[]).map((name) => (
                <button
                  title={name}
                  key={name}
                  onClick={() => move(menu, name)}
                >
                  <span>
                    <i style={style(positions[name])} />
                  </span>
                </button>
              ))}
            </div>
          </>
        )}
        {view.slots.map(
          (id, i) =>
            present(i) && (
              <button
                key={i}
                className={
                  visible(i) &&
                  boxes[i].z ===
                    Math.max(...boxes.map((b, j) => (visible(j) ? b.z : -1)))
                    ? "active"
                    : ""
                }
                title={
                  (boxes[i].minimised
                    ? "Restore window "
                    : "Bring forward and arrange window ") +
                  (i + 1)
                }
                data-minimised={!!boxes[i].minimised}
                aria-expanded={boxes[i].minimised ? undefined : menu === i}
                onClick={() => {
                  if (boxes[i].minimised) return restore(i);
                  setFocus(-1);
                  raise(i);
                  setMenu(menu === i ? -1 : i);
                }}
              >
                {boxes[i].minimised && <PanelTopOpen aria-hidden />}
                {id && <KamiruIcon />}
                <span>
                  {cams.find((c) => c.id === id)?.name || "Empty " + (i + 1)}
                </span>
              </button>
            ),
        )}
        {(free >= 0 || view.slots.length < 36) && (
          <button
            title="New window"
            onClick={() => {
              setFocus(-1);
              setMenu(-1);
              const n = view.slots.length;
              const offset = (boxes.filter((b) => b.open).length % 5) * 300;
              const box = {
                ...positions.Centre,
                x: 1800 + offset,
                y: 1800 + offset,
                open: true,
                z: n - 1,
              };
              if (free < 0) {
                change({
                  ...view,
                  slots: [...view.slots, ""],
                  windows: [...boxes, { ...box, z: n }],
                });
              } else {
                const windows = front(boxes, free);
                windows[free] = box;
                change({ ...view, windows });
              }
            }}
          >
            <Plus />
            {!view.slots.some((_, i) => present(i)) && <span>New window</span>}
          </button>
        )}
        <button
          title="Arrange windows"
          onClick={() => {
            setFocus(-1);
            setMenu(-1);
            const layout = arrange(
              view.slots.map((_, i) => (visible(i) ? "window" : "")),
            );
            change({
              ...view,
              windows: boxes.map((box, i) =>
                visible(i) ? { ...box, ...layout[i], z: box.z } : box,
              ),
            });
          }}
        >
          <RotateCcw />
        </button>
      </div>
    );
  }
  return { area, open, visible, props, handles, overlay, dock };
}
