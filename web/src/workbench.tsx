import { KamiruIcon } from "./brand";
import { Activity as Preserve, useState, useEffect, useRef } from "react";
import {
  Archive,
  ChevronRight,
  CircleCheck,
  Film,
  Pause,
  Play,
  RefreshCw,
  ScanSearch,
} from "lucide-react";
import { api, type Cam } from "./live";
import {
  useRegistry,
  SettingsForm,
  type Registry,
  type Item,
} from "./extensions";
import { Workspace, useNav } from "./navigation";
import { Intelligence } from "./intelligence";
import { Models } from "./model";
import { Vision } from "./vision";
import { Automation } from "./automation";

type Scope = "local" | "archive";
type Queue = {
  queued: number;
  detail?: {
    indexed: number;
    total: number;
    failed: number;
    percent: number | null;
  };
  indexed: number;
  total: number;
  failed: number;
  percent: number | null;
  paused: boolean;
};
type Status = {
  ready: boolean;
  detail?: boolean;
  working: Scope | null;
  scanning: boolean;
  scannedAt: number | null;
  local: Queue;
  archive: Queue | null;
  issue: "" | "busy" | "catalogue" | "index" | "noRecording";
};
type Control = (
  op: "pause" | "resume" | "retry" | "scan",
  scope?: Scope,
) => void;
type Inputs = { item: Item; registry: Registry };
const issues = {
  busy: "Recording is busy. Indexing will retry automatically.",
  noRecording:
    "Install Recording to index clips. Live analysis remains available.",
  catalogue:
    "Cannot refresh the recording catalogue. Check Recording and storage.",
  index: "Cannot update the index. Check disk space and system health.",
};

function useProgress(active: boolean, revision?: string) {
  const [data, set] = useState<Status>();
  const [fault, fail] = useState(false);
  const [busy, wait] = useState(false);
  const generation = useRef(0);
  useEffect(() => {
    if (!active || busy) return;
    let timer = 0,
      stopped = false;
    const refresh = async () => {
      const n = ++generation.current;
      if (!document.hidden) {
        try {
          const status = await api("vision", { op: "index" });
          if (generation.current === n) {
            set(status);
            fail(false);
          }
        } catch {
          if (generation.current === n) fail(true);
        }
      }
      if (!stopped) timer = window.setTimeout(refresh, 2500);
    };
    refresh();
    return () => {
      stopped = true;
      generation.current++;
      clearTimeout(timer);
    };
  }, [active, busy, revision]);
  const control: Control = async (op, scope) => {
    if (busy) return;
    wait(true);
    try {
      set(await api("vision", { op, scope }));
      fail(false);
    } catch {
      fail(true);
    } finally {
      wait(false);
    }
  };
  return { data, fault, busy, control };
}
type Progress = ReturnType<typeof useProgress>;

function coverageSummary(status: Status | undefined, includeArchive: boolean) {
  if (!status?.ready) return { text: "Index status", done: false };
  const queues = [status.local];
  if (includeArchive && status.archive) queues.push(status.archive);
  const indexed = queues.every((q) => q.indexed === q.total);
  if (indexed && status.detail) {
    const pending = queues.filter(
      (q) => q.detail && q.detail.indexed < q.detail.total,
    );
    if (pending.length) {
      const q = pending.find((v) => !v.paused) ?? pending[0];
      const title = q.detail?.failed
        ? "Check failed"
        : q.paused
          ? "Check paused"
          : q === status.local
            ? "Motion check"
            : "Archive motion";
      return { text: title + " · " + q.detail?.percent + "%", done: false };
    }
  }
  const text = queues
    .map((q, i) =>
      q.percent == null
        ? ""
        : (q.paused ? "Paused" : i ? "Archive" : "Local") +
          " · " +
          q.percent +
          "%",
    )
    .filter(Boolean)
    .join(" · ");
  return { text: text || "Index status", done: indexed && !!text };
}

function ArchiveChoice({
  item,
  registry,
  setup = false,
}: { setup?: boolean } & Inputs) {
  const [archive, choose] = useState<boolean | undefined>(
    item.selection.archive ?? undefined,
  );
  return (
    <div className="archive-choice">
      <div>
        <Archive />
        <div>
          <h3>Include archived recordings in Intelligence?</h3>
          <p>
            Including archives reads older clips from the configured archive,
            which may use network bandwidth. Analysis stays on this server.
            Original recordings stay in place.
          </p>
        </div>
      </div>
      {setup ? (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (archive !== undefined)
              registry.edit("enable", item, { archive });
          }}
        >
          <fieldset disabled={registry.busy}>
            <legend>Archive access</legend>
            <label>
              <input
                type="radio"
                name="archive"
                checked={archive === false}
                onChange={() => choose(false)}
              />
              Local recordings only
            </label>
            <label>
              <input
                type="radio"
                name="archive"
                checked={archive === true}
                onChange={() => choose(true)}
              />
              Include archives
            </label>
          </fieldset>
          <button
            className="primary"
            disabled={registry.busy || archive === undefined}
          >
            <Play />
            Enable Intelligence
          </button>
        </form>
      ) : (
        <div className="plugactions">
          <button
            className="primary"
            disabled={registry.busy}
            onClick={() => registry.edit("archives", item, { archive: false })}
          >
            Local recordings only
          </button>
          <button
            disabled={registry.busy}
            onClick={() => registry.edit("archives", item, { archive: true })}
          >
            Include archives
          </button>
        </div>
      )}
    </div>
  );
}

function Sources({ item, registry, cams }: { cams: Cam[] } & Inputs) {
  const { selection } = item;
  const { ask } = useNav();
  const ids = selection.cameras;
  const [pending, pendingSelection] = useState<string[]>();
  async function save(cameras: string[]) {
    const excluded = cams.find(
      (c) => ids.includes(c.id) && !cameras.includes(c.id),
    );
    if (
      excluded &&
      !(await ask(
        "Exclude “" + excluded.name + "” from Intelligence?",
        "This camera will leave live analysis and recording searches. Its active rules will pause. Recordings stay in place.",
        "Exclude camera",
      ))
    )
      return;
    pendingSelection(cameras);
    try {
      await registry.edit("save", item, {
        selection: { ...selection, cameras },
      });
    } finally {
      pendingSelection(undefined);
    }
  }
  return (
    <section className="sources">
      <div className="spread">
        <h3>
          <KamiruIcon />
          Cameras · {ids.length} of {cams.length}
        </h3>
        {ids.length < cams.length && (
          <button
            disabled={registry.busy}
            onClick={() => save(cams.map((c) => c.id))}
          >
            Include all
          </button>
        )}
      </div>
      <p>
        New cameras are included automatically. Turn a camera off here to
        exclude it from live analysis, recording searches and rules. Its active
        rules will pause.
      </p>
      {pending && <small role="status">Saving camera selection…</small>}
      <div className="source-list" aria-busy={!!pending}>
        {cams.map((c) => (
          <label key={c.id}>
            <input
              type="checkbox"
              aria-label={"Include " + c.name}
              checked={(pending || ids).includes(c.id)}
              disabled={registry.busy}
              onChange={(e) =>
                save(
                  e.target.checked
                    ? [...ids, c.id]
                    : ids.filter((id) => id !== c.id),
                )
              }
            />
            <KamiruIcon />
            {c.name}
          </label>
        ))}
      </div>
      {!cams.length && <small>Add a camera to start analysis.</small>}
    </section>
  );
}

function IndexProgress({
  progress,
  scope,
}: {
  progress: Progress;
  scope: Scope;
}) {
  const { data, busy, control } = progress;
  const q = data?.[scope];
  const title = scope === "local" ? "Local recordings" : "Archive";
  const value = q?.percent;
  const detail = data?.detail && q?.detail?.total ? q.detail : undefined;
  const checking = detail && detail.total > detail.indexed + detail.failed;
  const running = data?.working === scope;
  const label = q?.paused
    ? "Paused"
    : !data?.ready
      ? "Checking catalogue"
      : running
        ? "Indexing"
        : q?.queued
          ? "Queued"
          : checking
            ? "Checking movement"
            : q?.failed || detail?.failed
              ? "Needs attention"
              : q?.total
                ? "Up to date"
                : "No clips";
  return (
    <section className="index-status" aria-label={title}>
      <div className="spread">
        <h3>
          {scope === "local" ? <Film /> : <Archive />}
          {title}
        </h3>
        <small>{label}</small>
      </div>
      <div className="meter">
        <b>{value == null ? "—" : value + "%"}</b>
        <progress
          max={100}
          value={value ?? (data?.ready ? 0 : undefined)}
          aria-label={title + " indexed"}
        />
      </div>
      <p>
        {q && data?.ready
          ? q.indexed.toLocaleString() +
            " of " +
            q.total.toLocaleString() +
            " clips indexed" +
            (q.failed ? " · " + q.failed.toLocaleString() + " failed" : "")
          : "Counting eligible recordings…"}
      </p>
      {data?.ready && detail && (
        <div>
          <div className="meter">
            <b>{detail.percent ?? 0}%</b>
            <progress
              max={100}
              value={detail.percent ?? 0}
              aria-label={title + " movement checked"}
            />
          </div>
          <p>
            Checked {detail.indexed.toLocaleString()} of{" "}
            {detail.total.toLocaleString()} clips with movement for brief
            appearances.
            {detail.failed
              ? " " + detail.failed.toLocaleString() + " failed."
              : ""}
          </p>
        </div>
      )}
      {q && (
        <div className="plugactions">
          <button
            disabled={busy}
            onClick={() => control(q.paused ? "resume" : "pause", scope)}
          >
            {q.paused ? <Play /> : <Pause />}
            {q.paused ? "Resume" : "Pause"} {scope} indexing
          </button>
          {(!!q.failed || !!detail?.failed) && (
            <button disabled={busy} onClick={() => control("retry", scope)}>
              Retry failed clips
            </button>
          )}
        </div>
      )}
    </section>
  );
}

function Coverage({
  item,
  registry,
  cams,
  progress,
}: Inputs & { cams: Cam[]; progress: Progress }) {
  const nav = useNav();
  const { data, busy, control } = progress;
  const archive = item.selection.archive;
  return (
    <div className="coverage">
      <section>
        <div className="spread">
          <h2>Recording coverage</h2>
          <button
            disabled={busy || data?.scanning}
            onClick={() => control("scan")}
          >
            <RefreshCw />
            Scan for clips
          </button>
        </div>
        <p>
          Intelligence samples existing and new recordings in the background.
          Progress shows how many clips have been sampled. Use Visual search to
          inspect an area or analyse a clip in more detail.
        </p>
        {data?.issue && <p role="status">{issues[data.issue]}</p>}
        <div className="index-grid">
          <IndexProgress scope="local" progress={progress} />
          {archive === true && (
            <IndexProgress scope="archive" progress={progress} />
          )}
        </div>
        <small>
          {data?.scanning
            ? "Checking catalogue…"
            : data?.scannedAt
              ? "Last checked " + new Date(data.scannedAt).toLocaleString()
              : "Waiting for the recording catalogue"}
        </small>
      </section>
      {archive != null && (
        <section className="archive-state">
          <h3>
            <Archive />
            Archive access
          </h3>
          {archive ? (
            <>
              <p>
                Archive indexing is on. Stopping it removes archive-only results
                from Intelligence. Your files stay in the archive.
              </p>
              <button
                disabled={registry.busy}
                onClick={() =>
                  registry.edit("archives", item, { archive: false })
                }
              >
                Stop including archives
              </button>
            </>
          ) : (
            <>
              <p>
                Local recordings only. Include archives to search older footage.
                Reading a network archive uses bandwidth.
              </p>
              <button
                disabled={registry.busy}
                onClick={() =>
                  registry.edit("archives", item, { archive: true })
                }
              >
                Include archives
              </button>
            </>
          )}
        </section>
      )}
      <Sources item={item} cams={cams} registry={registry} />
      <SettingsForm key={item.revision} item={item} registry={registry} />
      <div className="plugactions">
        <button
          disabled={registry.busy}
          onClick={() =>
            nav.go("plugins", { extension: item.pack.manifest.id })
          }
        >
          Manage plugin
        </button>
      </div>
    </div>
  );
}

export function Workbench({
  cams,
  onUnread,
  unread,
}: {
  cams: Cam[];
  onUnread: (n: number) => void;
  unread: number;
}) {
  const nav = useNav();
  const { page, go, targets, seen } = nav;
  const registry = useRegistry(true);
  const item = registry.items.find(
    (i) => i.pack.manifest.id === "effishen.intelligence",
  );
  const active = !!item?.enabled && !!item?.worker?.online;
  const progress = useProgress(active, item?.revision);
  const summary = coverageSummary(progress.data, !!item?.selection.archive);
  const assigned = cams.filter((c) => item?.selection.cameras.includes(c.id));
  const target = targets[page];
  const excluded =
    target?.camera &&
    cams.find((c) => c.id === target.camera && !assigned.includes(c));
  const searchDays = Number(item?.selection.config.hours || 168) / 24;
  const inputs = item && { item, registry };
  return (
    <Workspace
      title="Intelligence"
      tabs={[
        ["search", "Search"],
        ["visual", "Visual search"],
        ["rules", "Rules"],
        ["alerts", "Alerts", unread],
        ["coverage", "Coverage"],
        ["models", "AI Models"],
      ]}
      tools={
        active &&
        page !== "coverage" && (
          <button className="coverage-link" onClick={() => go("coverage")}>
            {summary.done ? <CircleCheck /> : <Film />}
            {summary.text}
            <ChevronRight />
          </button>
        )
      }
    >
      <div className="plugins workbench">
        {registry.fault && <p role="alert">{registry.fault}</p>}
        {page === "coverage" && registry.notice && (
          <p role="status" className="result-note">
            {registry.notice}
          </p>
        )}
        {active && progress.fault && (
          <p role="alert">Could not read index progress. Retrying…</p>
        )}
        {!registry.loaded && !registry.fault && <p>Checking Intelligence…</p>}
        {registry.loaded && !item && (
          <div className="intro">
            <ScanSearch />
            <h2>Install Intelligence</h2>
            <p>
              Search local video, test a rule against past activity and review
              alerts.
            </p>
            <button className="primary" onClick={() => go("plugins")}>
              Open Plugins
            </button>
          </div>
        )}
        {item && !item.enabled && page === "models" && (
          <div className="intro">
            <h2>AI Models</h2>
            <p>
              Intelligence is off. When you enable it, the built-in engine
              handles detection, search and alerts locally. No extra model or
              account is required.
            </p>
            <p>
              You can then add a local server, Claude Code or ChatGPT via Codex
              for optional explanations. Only local image models can review a
              still.
            </p>
            <button className="primary" onClick={() => go("coverage")}>
              Review coverage
            </button>
          </div>
        )}
        {item && !item.enabled && page !== "coverage" && page !== "models" && (
          <div className="intro">
            <h2>Intelligence is off</h2>
            <p>
              Live analysis, indexing and rules are off. Your recording settings
              stay the same. Review camera coverage and archive access before
              enabling Intelligence.
            </p>
            <div className="plugactions">
              <button className="primary" onClick={() => go("coverage")}>
                Review coverage
              </button>
              <button onClick={() => go("live")}>Back to Live</button>
            </div>
          </div>
        )}
        {item && inputs && !item.enabled && page === "coverage" && (
          <div className="intro">
            <div className="spread">
              <h2>Set up Intelligence</h2>
              <button
                onClick={() => {
                  nav.resetIntelligence();
                  go("live");
                }}
              >
                Back to Live
              </button>
            </div>
            <p>
              One switch covers live analysis, existing and new local
              recordings, search, rules and alerts. Creating or enabling a rule
              takes a separate action.
            </p>
            <Sources {...inputs} cams={cams} />
            <ArchiveChoice key={item.revision} {...inputs} setup />
          </div>
        )}
        {item?.enabled && !active && (
          <div className="intro">
            <h2>
              {item.worker
                ? "Starting Intelligence"
                : "Intelligence is stopped"}
            </h2>
            <p>
              {item.worker
                ? "Waiting for the local workers to be ready."
                : "Resume analysis to use search, rules and alerts."}
            </p>
            <div className="plugactions">
              {!item.worker && (
                <button
                  className="primary"
                  disabled={registry.busy}
                  onClick={() => registry.edit("start", item)}
                >
                  Start Intelligence
                </button>
              )}
              <button onClick={() => go("plugins")}>Open Plugins</button>
            </div>
          </div>
        )}
        {item && inputs && active && (
          <>
            {page !== "models" && item.selection.archive == null && (
              <ArchiveChoice {...inputs} />
            )}
            {page !== "coverage" && page !== "models" && !assigned.length && (
              <p>No cameras included. Select cameras in Coverage.</p>
            )}
            {excluded && (
              <div className="notice">
                <p>{excluded.name} is excluded from Intelligence.</p>
                <button onClick={() => go("coverage")}>Review coverage</button>
              </div>
            )}
            <div
              key={
                item.selection.cameras.join(",") +
                String(item.selection.archive)
              }
              className="analysis-body"
            >
              {page === "coverage" && (
                <Coverage {...inputs} cams={cams} progress={progress} />
              )}
              {page === "models" && <Models />}
              {seen.has("search") && (
                <Preserve
                  mode={page === "search" && !excluded ? "visible" : "hidden"}
                >
                  <Intelligence
                    key={targets.search?.token}
                    target={targets.search}
                    archive={!!item.selection.archive}
                    cams={assigned}
                    days={searchDays}
                    onDraft={(plan) => go("rules", { plan })}
                  />
                </Preserve>
              )}
              {seen.has("visual") && (
                <Preserve
                  mode={page === "visual" && !excluded ? "visible" : "hidden"}
                >
                  <Vision
                    key={targets.visual?.token}
                    target={targets.visual}
                    cams={assigned}
                    days={searchDays}
                    archive={!!item.selection.archive}
                  />
                </Preserve>
              )}
              {(seen.has("rules") || seen.has("alerts")) && (
                <Preserve
                  mode={
                    (page === "rules" || page === "alerts") && !excluded
                      ? "visible"
                      : "hidden"
                  }
                >
                  <Automation
                    cams={assigned}
                    target={targets.rules}
                    archive={!!item.selection.archive}
                    alerts={page === "alerts"}
                    onUnread={onUnread}
                  />
                </Preserve>
              )}
            </div>
          </>
        )}
      </div>
    </Workspace>
  );
}
