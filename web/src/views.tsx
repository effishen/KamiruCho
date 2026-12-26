import { useNav } from "./navigation";
import { useState, useEffect, useRef } from "react";
import { X, Trash2, Save, Grid3x3, FolderOpen } from "lucide-react";
import { type Layout } from "./windows";
import { api } from "./live";
const choices = [
  [1, false, "Single"],
  [2, false, "Two up"],
  [4, false, "2 × 2"],
  [6, true, "1 + 5"],
  [9, true, "1 + 8"],
  [9, false, "3 × 3"],
  [16, false, "4 × 4"],
  [25, false, "5 × 5"],
  [36, false, "6 × 6"],
] as const;
export function resize(view: Layout, count: number, featured = false): Layout {
  const slots = Array.from(
    { length: Math.max(view.slots.length, count, 4) },
    (_, i) => view.slots[i] || "",
  );
  const windows = view.windows && [...view.windows];
  if (windows) {
    for (let i = windows.length; i < slots.length; i++) {
      windows.push({
        x: 500 + (i % 6) * 800,
        y: 500 + (i % 5) * 800,
        w: 4700,
        h: 4700,
        z: i,
      });
    }
  }
  return { count, slots, windows, featured, floating: false };
}
type Saved = { name: string; view: Layout };
export function Views({
  view,
  cameras,
  use,
  close,
  notify,
}: {
  view: Layout;
  cameras: string[];
  use: (v: Layout) => void;
  close: () => void;
  notify: (msg: string) => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const [views, list] = useState<Saved[]>([]),
    [name, edit] = useState(""),
    [busy, work] = useState(false),
    [error, fail] = useState("");
  const [draft, change] = useState(view);
  async function refresh() {
    try {
      list(await api("views"));
    } catch {
      fail("Could not load saved views.");
    }
  }
  useEffect(() => {
    const el = ref.current!;
    el.showModal();
    refresh();
    return () => el.close();
  }, []);
  const key = name.trim();
  const exists = views.some((v) => v.name === key);
  const apply = (v: Layout) => {
    use(v);
    close();
  };
  // Use the smallest supported grid. Keep existing cameras in order, include
  // each permitted camera once, and leave saved views alone.
  const count = choices.find(([size]) => size >= cameras.length)?.[0];
  function showAll() {
    if (!count) return;
    const ids = [
      ...new Set([
        ...view.slots.filter((id) => cameras.includes(id)),
        ...cameras,
      ]),
    ];
    const layout = resize(view, count);
    apply({ ...layout, slots: layout.slots.map((_, i) => ids[i] ?? "") });
  }
  const { ask } = useNav();
  async function save(remove?: string) {
    if (
      remove &&
      !(await ask(
        "Delete “" + remove + "”?",
        "Remove this saved layout. Your cameras and recordings will stay in place.",
        "Delete view",
      ))
    )
      return;
    if (
      !remove &&
      exists &&
      !(await ask(
        "Replace “" + key + "”?",
        "This overwrites the saved layout with the current view.",
        "Replace view",
      ))
    )
      return;
    work(true);
    fail("");
    try {
      await api(
        "views",
        remove
          ? { name: remove, remove: true }
          : { name: key, view: draft, replace: exists },
      );
      if (remove) {
        await refresh();
        if (key === remove) edit("");
      } else {
        apply(draft);
        notify("Named view saved");
      }
    } catch {
      fail("Could not save. Check camera access and the limit of 64 views.");
    } finally {
      work(false);
    }
  }
  return (
    <dialog
      ref={ref}
      className="plugins views"
      onCancel={close}
      aria-label="Layouts and saved views"
    >
      <section className="plugbody">
        <div className="spread">
          <h2>Layouts and saved views</h2>
          <button title="Close layouts" onClick={close}>
            <X />
          </button>
        </div>
        <div className="presets">
          {choices.map(([count, featured, label]) => {
            const columns = featured
              ? count === 6
                ? 3
                : 4
              : Math.ceil(Math.sqrt(count));
            const rows = featured ? 3 : Math.ceil(count / columns);
            const active =
              draft.count === count &&
              !!draft.featured === featured &&
              !draft.floating;
            return (
              <button
                key={label}
                className={active ? "active" : ""}
                aria-pressed={active}
                onClick={() => change(resize(draft, count, featured))}
              >
                <div
                  style={{
                    gridTemplateColumns: "repeat(" + columns + ",1fr)",
                    gridTemplateRows: "repeat(" + rows + ",1fr)",
                  }}
                >
                  {Array.from({ length: count }, (_, i) => (
                    <i
                      key={i}
                      style={
                        i === 0 && featured
                          ? { gridArea: "1 / 1 / span 2 / span 2" }
                          : {}
                      }
                    />
                  ))}
                </div>
                {label}
              </button>
            );
          })}
        </div>
        <div className="plugactions">
          <button className="primary" onClick={() => apply(draft)}>
            <Grid3x3 />
            Apply layout
          </button>
          {!!cameras.length && count && (
            <button onClick={showAll}>All cameras</button>
          )}
          <small>
            {count
              ? "Use Save view to make it your startup layout."
              : "Choose up to 36 cameras per live view."}
          </small>
        </div>
        <label>
          View name
          <input
            maxLength={60}
            value={name}
            onChange={(e) => edit(e.target.value)}
            placeholder="Name this arrangement"
          />
        </label>
        <button disabled={busy || !key} onClick={() => save()}>
          <Save />
          {exists ? "Replace view" : "Save named view"}
        </button>
        {error && <p role="alert">{error}</p>}
        <h3>My views</h3>
        {!views.length && (
          <small>
            Save a named arrangement to switch between camera groups.
          </small>
        )}
        {views.map((v) => (
          <div className="plugline" key={v.name}>
            <button className="saved-view" onClick={() => apply(v.view)}>
              <FolderOpen />
              {v.name}
            </button>
            <small>
              {v.view.floating ? "Windows" : v.view.count + " tiles"}
            </small>
            <button
              title="Delete view"
              onClick={() => save(v.name)}
              disabled={busy}
            >
              <Trash2 />
            </button>
          </div>
        ))}
      </section>
    </dialog>
  );
}
