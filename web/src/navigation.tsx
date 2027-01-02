import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { Info } from "lucide-react";
import { useConfirmation } from "./confirmation";
import type { Clip } from "./review";
import type { RulePlan } from "./rule";

const paths = {
  live: "live",
  clips: "recordings",
  timeline: "recordings/timeline",
  incidents: "recordings/incidents",
  recording: "recordings/settings",
  search: "intelligence",
  visual: "intelligence/visual",
  rules: "intelligence/rules",
  alerts: "intelligence/alerts",
  coverage: "intelligence/coverage",
  models: "intelligence/models",
  cameras: "settings/cameras",
  add: "settings/cameras/add",
  plugins: "settings/plugins",
  drivers: "settings/drivers",
  health: "settings/health",
  updates: "settings/updates",
  terminal: "settings/terminal",
  users: "settings/users",
  api: "settings/api",
  account: "settings/account",
} as const;
export type Page = keyof typeof paths;
type Area = "live" | "recordings" | "intelligence" | "settings";
export type Target = {
  camera?: string;
  driver?: string;
  extension?: string;
  stamp?: number;
  clip?: Clip;
  plan?: RulePlan;
  token: number;
};
export type Tab = [Page, string, number?];
const group = (page: Page) => paths[page].split("/")[0] as Area;
function destination(admin: boolean, library: boolean): Page {
  const page = (Object.keys(paths) as Page[]).find(
    (key) => location.hash === "#/" + paths[key],
  );
  if (!page) return "live";
  if (
    !admin &&
    !(
      page === "live" ||
      page === "account" ||
      (library && ["clips", "timeline"].includes(page))
    )
  )
    return "live";
  return page;
}

export function useRoutes(admin: boolean, history: string[]) {
  const allowed = admin || history.length > 0;
  const initial = destination(admin, allowed);
  const [page, setPage] = useState<Page>(initial);
  const confirmation = useConfirmation(page);
  const [intelligenceRevision, refreshIntelligence] = useState(0);
  const [seen, visit] = useState(() => new Set<Page>(["live", initial]));
  const [targets, setTargets] = useState<Partial<Record<Page, Target>>>({});
  const memory = useRef<Record<Area, Page>>({
    live: "live",
    recordings: "clips",
    intelligence: "search",
    settings: admin ? "cameras" : "account",
  });
  const sequence = useRef(0);
  const go = useCallback(
    (key: Page, target?: Omit<Target, "token">, back = false) => {
      if (
        !admin &&
        !(
          key === "live" ||
          key === "account" ||
          (allowed && ["clips", "timeline"].includes(key))
        )
      )
        return;
      const hash = "#/" + paths[key];
      if (!back && hash !== location.hash)
        window.history.pushState(null, "", hash);
      if (key !== "add") memory.current[group(key)] = key;
      if (target || key === "cameras" || key === "plugins") {
        const value = { ...target, token: ++sequence.current };
        setTargets((old) => ({ ...old, [key]: value }));
      }
      setPage(key);
      visit((old) => (old.has(key) ? old : new Set([...old, key])));
    },
    [admin, allowed],
  );
  useEffect(() => {
    const pop = () => {
      const key = destination(admin, allowed);
      if (location.hash !== "#/" + paths[key])
        window.history.replaceState(null, "", "#/" + paths[key]);
      go(key, undefined, true);
    };
    pop();
    window.addEventListener("popstate", pop);
    return () => window.removeEventListener("popstate", pop);
  }, [admin, allowed, go]);
  const area = group(page);
  return {
    admin,
    page,
    area,
    targets,
    go,
    seen,
    enter: (next: Area) => go(memory.current[next]),
    ...confirmation,
    intelligenceRevision,
    resetIntelligence: () => {
      memory.current.intelligence = "search";
      setTargets((old) =>
        Object.fromEntries(
          Object.entries(old).filter(
            ([p]) => group(p as Page) !== "intelligence",
          ),
        ),
      );
      refreshIntelligence((n) => n + 1);
    },
    library: (id: string) => admin || history.includes(id),
  };
}
export const Routes = createContext<ReturnType<typeof useRoutes> | null>(null);
export function useNav() {
  const routes = useContext(Routes);
  if (!routes) throw Error("Missing navigation");
  return routes;
}

export function Workspace({
  title,
  tabs,
  children,
  tools,
}: {
  title: string;
  tabs: Tab[];
  children: ReactNode;
  tools?: ReactNode;
}) {
  const { page, area, go, targets } = useNav();
  const section = useRef<HTMLElement>(null);
  const scroll = useRef<Partial<Record<Page, number>>>({});
  const token = targets[page]?.token;
  const prior = useRef<Partial<Record<Page, number>>>({});
  useLayoutEffect(() => {
    const body = section.current;
    if (!body || body.closest('[style*="display: none"]')) return;
    body.scrollTop =
      token === prior.current[page] ? scroll.current[page] || 0 : 0;
    prior.current[page] = token;
    body.focus({ preventScroll: true });
    return () => {
      scroll.current[page] = body.scrollTop;
    };
  }, [page, token]);
  return (
    <section className={"workspace " + area + "-page"} aria-label={title}>
      <div className="workspace-title">
        <h1>{title}</h1>
        <nav aria-label={title}>
          {tabs.map(([key, name, count]) => (
            <button
              key={key}
              aria-current={
                page === key || (page === "add" && key === "cameras")
                  ? "page"
                  : undefined
              }
              onClick={() => go(key)}
            >
              {name}
              {!!count && <b className="notification-count">{count}</b>}
            </button>
          ))}
        </nav>
        {tools}
      </div>
      <section ref={section} className="workspace-content" tabIndex={-1}>
        <div className="workspace-inner">{children}</div>
      </section>
    </section>
  );
}

// A separate button keeps opening help independent of the action it describes.
export function InfoTip({ label, children }: { label: string; children: string }) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLSpanElement>(null);
  const note = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    if (!open) return;
    const wrapper = anchor.current!, panel = note.current!;
    function position() {
      const rect = wrapper.getBoundingClientRect();
      if (rect.bottom <= 0 || rect.top >= innerHeight) {
        setOpen(false);
        return;
      }
      // Leave the other info buttons in the group accessible when rows stack.
      const group = wrapper.closest("[data-help-group]");
      const bounds = group?.getBoundingClientRect() ?? rect;
      const height = panel.scrollHeight + 2;
      const room = (box: DOMRect) => Math.max(box.top, innerHeight - box.bottom) - 16;
      const box = room(bounds) >= height ? bounds : rect;
      const above = box.top - 16, below = innerHeight - box.bottom - 16;
      const up = above >= height ? group?.getAttribute("data-help-group") === "above" || below < height : above > below;
      panel.style.maxHeight = (up ? above : below) + "px";
      const left = rect.left + (rect.width - panel.offsetWidth) / 2;
      panel.style.left = Math.max(10, Math.min(left, innerWidth - panel.offsetWidth - 10)) + "px";
      panel.style.top = (up ? box.top - panel.offsetHeight - 6 : box.bottom + 6) + "px";
    }
    function outside(event: Event) {
      if (!wrapper.contains(event.target as Node)) setOpen(false);
    }
    function escape(event: KeyboardEvent) {
      if (event.key === "Escape") setOpen(false);
    }
    position();
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("focusin", outside);
    document.addEventListener("keydown", escape);
    document.addEventListener("scroll", position, true);
    window.addEventListener("resize", position);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("focusin", outside);
      document.removeEventListener("keydown", escape);
      document.removeEventListener("scroll", position, true);
      window.removeEventListener("resize", position);
    };
  }, [open]);
  return (
    <span className="info-tip" ref={anchor}>
      <button type="button" aria-label={"About " + label} aria-expanded={open} aria-controls={id}
        onKeyDown={(event) => {
          if (open && event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            setOpen(false);
          }
        }}
        aria-describedby={open ? id : undefined} onClick={() => setOpen(value => !value)}>
        <Info aria-hidden />
      </button>
      <span id={id} role="note" ref={note} hidden={!open}>{children}</span>
    </span>
  );
}
