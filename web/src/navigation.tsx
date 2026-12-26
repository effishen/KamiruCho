import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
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
