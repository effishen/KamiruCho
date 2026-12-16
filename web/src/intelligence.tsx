import { useEffect, useRef, useState } from "react";
import { Clock3, ImagePlus, MessageCircle, Search, X } from "lucide-react";
import { api, type Cam } from "./live";
import {
  Scene,
  thumbnail,
  when,
  type Playback,
  type Observation,
} from "./scene";
import { useNav, type Target } from "./navigation";
import { Period } from "./period";
import { locate, inputDate } from "./vision";
import { ModelReview } from "./model-review";
import { RuleEditor, type RulePlan, type Area } from "./rule";
import "./intelligence.css";

type Options = { indexed: string[]; zones: Area[] };
type Anchor = {
  camera: string;
  stamp: number;
  label?: string;
  color?: string;
  signature?: string;
};
type Query = {
  label: string;
  color: string;
  state: string;
  zone?: string;
  camera?: string;
  since: number;
  until: number;
  reference?: string;
  similarity?: number;
  oldestFirst?: boolean;
  recordedOnly?: boolean;
  likelyOnly?: boolean;
  lighting?: "brighter" | "darker" | "either";
};
type Reply = {
  intent: "clarify" | "search" | "proposal" | "time";
  note: string;
  point?: Anchor;
  draft?: RulePlan;
  query?: Query;
  scope?: string[];
  zone?: string;
  samples?: {
    results: Observation[];
    coverage: Record<string, [number, number, number]>;
    cursor: [number, number] | null;
    more: boolean;
  };
};
type Turn = {
  question: string;
  page?: string;
  answer: string;
  match?: { stamp: number; camera: string };
};
// Several cameras can record the same change at slightly different times.
// Keep the individual samples selectable and group only the links above them.
function lightGroups(rows: Observation[]) {
  const groups: { first: Observation; cameras: Set<string> }[] = [];
  for (const row of rows) {
    const prev = groups.at(-1);
    if (
      prev &&
      prev.first.lighting?.direction === row.lighting?.direction &&
      Math.abs(row.stamp - prev.first.stamp) <= 12000 &&
      !prev.cameras.has(row.camera)
    ) {
      prev.cameras.add(row.camera);
    } else groups.push({ first: row, cameras: new Set([row.camera]) });
  }
  return groups;
}

export function Intelligence({
  cams,
  days,
  target,
  archive,
  onDraft,
}: {
  cams: Cam[];
  days: number;
  target?: Target;
  archive: boolean;
  onDraft?: (plan: RulePlan) => void;
}) {
  const [options, settings] = useState<Options>({
    indexed: [],
    zones: [],
  });
  const [text, write] = useState("");
  const nav = useNav();
  const clip = target?.clip;
  const point = target?.stamp;
  const [camera, choose] = useState(target?.camera || "");
  const [period, setPeriod] = useState(clip || point ? 0 : days);
  const [area, region] = useState("");
  const [from, since] = useState(
    clip ? inputDate(clip.startMs) : point ? inputDate(point - 300000) : "",
  );
  const [to, until] = useState(
    clip
      ? inputDate(clip.endMs + 59999)
      : point
        ? inputDate(point + 300000)
        : "",
  );
  const [example, reference] = useState<{ signature: string; color: string }>();
  const [history, add] = useState<Turn[]>([]);
  const [reply, answer] = useState<Reply>();
  const [anchor, place] = useState<Anchor>();
  const [plan, draft] = useState<RulePlan>();
  const [busy, wait] = useState("");
  const [notice, tell] = useState("");
  const [failed, fail] = useState(false);
  const [playback, show] = useState<Playback>();
  const [missing, gap] = useState("");
  const [refresh, update] = useState(0);
  const [review, explain] = useState<"search" | "still">();
  const media = useRef<HTMLVideoElement | HTMLImageElement | null>(null);
  const job = useRef(0);
  const field = useRef<HTMLInputElement>(null);
  const answerBox = useRef<HTMLDivElement>(null);
  const preview = useRef<HTMLDivElement>(null);
  function editQuestion(value: string) {
    write(value);
    field.current?.focus({ preventScroll: true });
    field.current?.scrollIntoView({ block: "center" });
  }
  useEffect(() => {
    if (reply?.samples?.results.length || reply?.point)
      answerBox.current?.scrollIntoView({ block: "start" });
  }, [reply]);
  const caption = (id: string) =>
    cams.find((c) => c.id === id)?.name || "Camera";
  const index = options.indexed;
  const zones = options.zones.filter((z) => !camera || z.camera === camera);
  const last = history.at(-1);
  const query = reply?.query;
  const samples = reply?.samples;
  const oldest = !!query?.oldestFirst;
  const nextPage = oldest ? "Later samples" : "Earlier samples";
  const result =
    samples?.results.find(
      (r) => r.camera === anchor?.camera && r.stamp === anchor.stamp,
    ) || samples?.results[0];
  const suggestion = last
    ? [
        last.question,
        last.answer,
        result ? when(result.stamp) : "",
        result?.objects
          .slice(0, 5)
          .map((o) => [o.color, o.label, o.state].join(" "))
          .join(", ") || "",
      ]
        .filter(Boolean)
        .join(" · ")
        .slice(0, 920)
    : "";
  useEffect(() => {
    let cancel = false;
    api("intelligence", { op: "options" })
      .then((v) => {
        if (!cancel) settings(v);
      })
      .catch(() => {
        if (!cancel) {
          tell("Could not read camera assignments.");
          fail(true);
        }
      });
    return () => {
      cancel = true;
    };
  }, [refresh]);
  useEffect(
    () => () => {
      job.current++;
    },
    [],
  );
  function clear() {
    job.current++;
    explain(undefined);
    write("");
    add([]);
    answer(undefined);
    place(undefined);
    draft(undefined);
    show(undefined);
    gap("");
    reference(undefined);
    tell("");
    choose("");
    region("");
    since("");
    until("");
    setPeriod(days);
    update((v) => v + 1);
  }
  function inspect(row: Observation | Anchor, i = 0) {
    void select(row, i);
    if (window.matchMedia("(max-width: 740px)").matches)
      preview.current?.scrollIntoView({ block: "start" });
  }
  async function select(row: Observation | Anchor, i = 0) {
    const current = ++job.current;
    const o = "objects" in row ? row.objects[i] : undefined;
    place({
      camera: row.camera,
      stamp: row.stamp,
      label: o?.label,
      color: o?.color,
      signature: o?.signature,
    });
    show(undefined);
    gap("Checking recorded coverage…");
    try {
      const playback = await locate(row, archive);
      if (job.current === current) {
        show(playback);
        gap("");
      }
    } catch {
      if (job.current === current)
        gap(
          archive
            ? "No playable recording covers this time. An observation can exist without footage."
            : "No playable local recording at this time. Archive access is off in Coverage.",
        );
    }
  }
  async function image(file: File) {
    wait("Preparing the local reference…");
    tell("");
    fail(false);
    try {
      if (
        file.size > 8388608 ||
        !["image/jpeg", "image/png"].includes(file.type)
      )
        throw Error();
      const bitmap = await createImageBitmap(file);
      try {
        const value = await api("intelligence", {
          op: "reference",
          camera: camera || undefined,
          jpeg: await thumbnail(bitmap),
        });
        reference(value);
        write("Find this reference");
      } finally {
        bitmap.close();
      }
    } catch {
      fail(true);
      tell("Select a JPEG or PNG up to 8 MB. Check camera coverage.");
    } finally {
      wait("");
    }
  }
  async function send(propose = false, more = false, toggleEvidence = false) {
    const repeat = more || toggleEvidence;
    if (busy || (repeat ? !query || !last : !text.trim())) return;
    explain(undefined);
    wait(
      more
        ? oldest
          ? "Searching later samples…"
          : "Searching earlier samples…"
        : "Checking local observations…",
    );
    fail(false);
    tell("");
    job.current++;
    try {
      const body = repeat
        ? {
            op: oldest ? "later" : "earlier",
            query: toggleEvidence
              ? { ...query, likelyOnly: !query?.likelyOnly, cursor: undefined }
              : { ...query, cursor: samples?.cursor },
          }
        : {
            op: "ask",
            text: text.trim(),
            camera: camera || undefined,
            zone: area || undefined,
            context: { anchor, draft: plan },
            since: from
              ? new Date(from).getTime()
              : period && period !== days
                ? Date.now() - period * 86400000
                : undefined,
            until: to ? new Date(to).getTime() : undefined,
            offset: -new Date().getTimezoneOffset(),
            propose,
            reference: example?.signature,
          };
      const data: Reply = await api("intelligence", body);
      answer(data);
      if (data.intent !== "clarify") draft(data.draft);
      const question = repeat && last ? last.question : text.trim();
      const match = data.samples?.results[0];
      add((p) => [
        ...p.slice(-11),
        {
          question,
          page: more
            ? nextPage
            : toggleEvidence
              ? data.query?.likelyOnly
                ? "Likely sightings"
                : "All detections"
              : undefined,
          answer: data.note,
          match: match && { camera: match.camera, stamp: match.stamp },
        },
      ]);
      if (!repeat) write("");
      const first = data.point || data.samples?.results[0];
      if (first) select(first);
      else if (data.intent !== "clarify") {
        place(undefined);
        show(undefined);
        gap("");
      }
      update((v) => v + 1);
    } catch {
      fail(true);
      tell(
        "Could not complete the request. Check access and dates, or clear the conversation if assignments changed.",
      );
    } finally {
      wait("");
    }
  }
  const invalid = !!from && !!to && new Date(from) >= new Date(to);
  return (
    <section
      className="intelligence vision-panel"
      aria-label="Intelligence workspace"
    >
      <div className="vision-head">
        <strong>
          <MessageCircle />
          Search recordings and live activity
        </strong>
        <small>
          {index.length} of {cams.length} cameras included
        </small>
        <button
          disabled={!!busy || !cams.length}
          aria-expanded={review === "still"}
          onClick={() => explain(review === "still" ? undefined : "still")}
        >
          Review a still
        </button>
        <button disabled={!!busy} onClick={clear}>
          Clear conversation
        </button>
      </div>
      <p>
        The built-in engine searches local observations and drafts rules. Times
        use your browser clock. Review a result before sharing any text with an
        extra model.
      </p>
      {review === "still" && (
        <ModelReview
          activity="still"
          cams={cams}
          initialCamera={camera || undefined}
          close={() => explain(undefined)}
        />
      )}
      {index.length < cams.length && (
        <p>Check Coverage to include the cameras you want to search.</p>
      )}
      {!cams.length && <p>Assign at least one camera to start.</p>}
      {clip &&
        !period &&
        from === inputDate(clip.startMs) &&
        to === inputDate(clip.endMs + 59999) && (
          <div className="notice">
            <p>
              {caption(target?.camera || "")} · Searching the minutes around{" "}
              {when(target?.stamp || clip.startMs)}.
            </p>
            {clip.state === "archive" && !archive ? (
              <button onClick={() => nav.go("coverage")}>
                Review archive access
              </button>
            ) : (
              <button
                onClick={() =>
                  nav.go("visual", {
                    camera: target?.camera,
                    clip,
                    stamp: target?.stamp,
                  })
                }
              >
                Inspect this clip
              </button>
            )}
          </div>
        )}
      <div className="question-tools">
        <select
          aria-label="Question camera"
          value={camera}
          onChange={(e) => {
            choose(e.target.value);
            region("");
          }}
        >
          <option value="">All cameras</option>
          {cams.map((c) => (
            <option key={c.id} value={c.id}>
              {c.name}
            </option>
          ))}
        </select>
        <select
          aria-label="Question area"
          value={area}
          onChange={(e) => region(e.target.value)}
        >
          <option value="">Any area</option>
          {Array.from(new Set(zones.map((z) => z.name))).map((n) => (
            <option key={n}>{n}</option>
          ))}
        </select>
        <Period
          label="Search period"
          value={period}
          inherit="Custom range"
          change={(v) => {
            setPeriod(v);
            since("");
            until("");
            if (!v) since(inputDate(Date.now() - days * 86400000));
          }}
        />
        <details key={period} open={!period}>
          <summary>{from || to ? "Time filter on" : "Time range"}</summary>
          <div className="vision-dates">
            <label>
              From
              <input
                type="datetime-local"
                aria-label="Question start"
                value={from}
                onChange={(e) => {
                  setPeriod(0);
                  since(e.target.value);
                }}
              />
            </label>
            <label>
              Until
              <input
                type="datetime-local"
                aria-label="Question end"
                value={to}
                onChange={(e) => {
                  setPeriod(0);
                  until(e.target.value);
                }}
              />
            </label>
          </div>
        </details>
        <label className="reference-file">
          <ImagePlus />
          Reference image
          <input
            aria-label="Question reference"
            type="file"
            accept="image/jpeg,image/png"
            disabled={!!busy || !index.length}
            onChange={(e) => {
              if (e.target.files?.[0]) image(e.target.files[0]);
              e.target.value = "";
            }}
          />
        </label>
        {example && (
          <button onClick={() => reference(undefined)}>
            <X />
            {example.color} reference
          </button>
        )}
      </div>
      {history.length > 1 && (
        <details>
          <summary>Previous questions · {history.length - 1}</summary>
          <div className="past">
            {history.slice(0, -1).map((t, i) => (
              <div key={i}>
                <button onClick={() => editQuestion(t.question)}>
                  {t.question}
                </button>
                {t.page && <small>{t.page}</small>}
                {t.match && (
                  <small>
                    {caption(t.match.camera)} · {when(t.match.stamp)}
                  </small>
                )}
                <p>{t.answer}</p>
              </div>
            ))}
          </div>
        </details>
      )}
      <form
        className="question"
        onSubmit={(e) => {
          e.preventDefault();
          send();
        }}
      >
        <input
          aria-label="Ask a question"
          disabled={!!busy}
          placeholder={
            last
              ? "Ask a follow-up or start another search"
              : "When was a person first seen?"
          }
          ref={field}
          maxLength={512}
          value={text}
          onChange={(e) => write(e.target.value)}
        />
        <button
          className="primary"
          disabled={!!busy || !text.trim() || invalid || !cams.length}
        >
          <Search />
          Ask locally
        </button>
        <button
          type="button"
          disabled={!!busy || !text.trim() || !cams.length}
          onClick={() => send(true)}
        >
          Draft rule
        </button>
      </form>
      {!last && (
        <div className="vision-tools prompts">
          {[
            "When was a person first seen?",
            "When did the lights turn on?",
            "What changed today?",
            "How many people were seen?",
            "Notify me if a dog stays for 2 minutes",
          ].map((s) => (
            <button
              key={s}
              onClick={() => {
                write(s);
                field.current?.focus();
              }}
            >
              {s}
            </button>
          ))}
        </div>
      )}
      {invalid && <p role="alert">The end must be after the start.</p>}
      {busy && <p role="status">{busy}</p>}
      {notice && <p role={failed ? "alert" : "status"}>{notice}</p>}
      {last && (
        <div className="reply" aria-live="polite" ref={answerBox}>
          <strong>{last.question}</strong>
          {last.page && <small> · {last.page}</small>}
          {last.match && (
            <p className="answer-when">
              <Clock3 size={16} aria-hidden />
              <span>
                {caption(last.match.camera)} · {when(last.match.stamp)}
              </span>
            </p>
          )}
          <p>{last.answer}</p>
          {query?.lighting && samples?.results.length ? (
            <div className="vision-tools light-groups">
              {lightGroups(samples.results).map(({ first, cameras }) => (
                <button
                  key={first.camera + first.stamp}
                  disabled={!!busy}
                  onClick={() => inspect(first)}
                >
                  {first.lighting?.direction === "brighter"
                    ? "Brighter"
                    : "Darker"}{" "}
                  · {when(first.stamp)} ·{" "}
                  {cameras.size === 1
                    ? caption(first.camera)
                    : cameras.size + " cameras"}
                </button>
              ))}
            </div>
          ) : null}
          {query && (
            <small>
              {[
                query.camera ? caption(query.camera) : "All included cameras",
                query.recordedOnly
                  ? "Indexed recordings"
                  : "Live and recorded samples",
                oldest ? "Oldest first" : "Newest first",
                reply?.zone,
                query.color,
                query.label === "person"
                  ? query.likelyOnly
                    ? "Likely person sightings"
                    : "All person detections"
                  : query.label,
                query.lighting === "brighter"
                  ? "Lights on"
                  : query.lighting === "darker"
                    ? "Lights off"
                    : query.lighting
                      ? "Lighting changes"
                      : "",
                query.state,
                query.reference ? "Similarity ≥ " + query.similarity + "%" : "",
                when(query.since) + " – " + when(query.until),
              ]
                .filter(Boolean)
                .join(" · ")}
            </small>
          )}
          <div className="model-controls">
            <small>Built-in engine</small>
            {query?.label === "person" && (
              <button
                disabled={!!busy}
                onClick={() => send(false, false, true)}
              >
                {query.likelyOnly
                  ? "Include uncertain detections"
                  : "Show likely sightings"}
              </button>
            )}
            <button
              disabled={!!busy}
              onClick={() => editQuestion(last.question)}
            >
              Edit question
            </button>
            <button
              onClick={() =>
                explain(review === "search" ? undefined : "search")
              }
              aria-expanded={review === "search"}
            >
              Explain result
            </button>
          </div>
        </div>
      )}
      {last && review === "search" && (
        <ModelReview
          key={suggestion}
          activity="search"
          close={() => explain(undefined)}
          summary={
            samples
              ? "The built-in engine found " +
                samples.results.length +
                " matching samples on this page. " +
                (result
                  ? "The selected match is from " + when(result.stamp) + ". "
                  : "") +
                "A sample is a moment in time. Several samples can show the same event. Review the recording to confirm."
              : last.answer
          }
          suggestion={
            "Explain this local result and flag any uncertainty. " + suggestion
          }
        />
      )}
      {plan && (
        <fieldset disabled={!!busy}>
          <legend>Rule draft · inactive</legend>
          <RuleEditor
            value={plan}
            cams={cams}
            zones={options.zones}
            onChange={draft}
          />
          <p>
            Adjust the draft here or ask a follow-up. Test it in Rules before
            activation.
          </p>
          <div className="vision-tools">
            {onDraft && (
              <button className="primary" onClick={() => onDraft(plan)}>
                Review in Rules
              </button>
            )}
            <button
              onClick={async () => {
                try {
                  await navigator.clipboard.writeText(JSON.stringify(plan));
                  fail(false);
                  tell("Rule draft copied.");
                } catch {
                  fail(true);
                  tell(
                    "Clipboard access denied. Open the draft below to copy it manually.",
                  );
                }
              }}
            >
              Copy draft
            </button>
            <button onClick={() => draft(undefined)}>Discard draft</button>
          </div>
          <details>
            <summary>Draft data</summary>
            <code>{JSON.stringify(plan)}</code>
          </details>
        </fieldset>
      )}
      {samples && (
        <details
          key={history.length + "-" + (samples.cursor?.[0] ?? 0)}
          open={!samples.results.length}
        >
          <summary>Sampled coverage</summary>
          {reply?.scope?.map((id) => {
            const span = samples.coverage[id];
            return (
              <small key={id} className="coverage">
                {caption(id)} ·{" "}
                {span
                  ? span[2] +
                    " samples · " +
                    when(span[0]) +
                    " – " +
                    when(span[1])
                  : "No samples on this page"}
              </small>
            );
          })}
          <p>
            Sampling can miss events. Coverage here includes the scanned part of
            the index only. Check the clip before drawing conclusions.
          </p>
        </details>
      )}
      {(samples || reply?.point) && (
        <div className="question-answer">
          <div>
            <div
              className="hit-list"
              key={
                samples?.results[0]?.stamp +
                "-" +
                (samples?.cursor?.join("-") ?? "")
              }
            >
              {samples?.results.map((r, i) => (
                <div className="hit" key={i}>
                  <button
                    className="result-time"
                    aria-pressed={
                      r.stamp === anchor?.stamp && r.camera === anchor.camera
                    }
                    disabled={!!busy}
                    onClick={() => inspect(r)}
                  >
                    <Clock3 />
                    {when(r.stamp)} · {caption(r.camera)}
                  </button>
                  <div className="vision-tools">
                    {r.lighting && (
                      <small>
                        {r.lighting.direction === "brighter"
                          ? "Brighter"
                          : "Darker"}{" "}
                        · Estimated brightness{" "}
                        {Math.round((r.lighting.before * 100) / 255)}% →{" "}
                        {Math.round((r.lighting.after * 100) / 255)}%
                      </small>
                    )}
                    {r.objects.slice(0, 8).map((o, j) => (
                      <button
                        key={j}
                        onClick={() => inspect(r, j)}
                        title="Use this detection for follow-ups"
                      >
                        {o.label}
                        {o.color ? " · " + o.color : ""} · {o.state}
                        {o.similarity !== undefined
                          ? " · " + o.similarity + "% similar"
                          : ""}
                        {o.score ? " · " + Math.round(o.score * 100) + "%" : ""}
                      </button>
                    ))}
                  </div>
                  <small>
                    {r.lighting ? "Scene comparison" : r.model} · {r.version}
                    {r.detail
                      ? " · Closer motion check"
                      : r.gap
                        ? " · New sequence"
                        : ""}
                  </small>
                </div>
              ))}
              {reply?.point && (
                <button
                  className="result-time"
                  onClick={() => select(reply.point!)}
                >
                  {when(reply.point.stamp)} · {caption(reply.point.camera)}
                </button>
              )}
            </div>
            {samples?.more && (
              <button disabled={!!busy} onClick={() => send(false, true)}>
                {nextPage}
              </button>
            )}
          </div>
          {anchor && (
            <div className="question-preview" ref={preview}>
              <div className="vision-caption">
                <span>
                  Selected · {when(anchor.stamp)} · {caption(anchor.camera)}
                </span>
                {playback && (
                  <button
                    className="primary"
                    onClick={() =>
                      nav.go("clips", {
                        clip: playback.clip,
                        stamp: anchor.stamp,
                      })
                    }
                  >
                    Open recording
                  </button>
                )}
              </div>
              <Scene
                playback={playback}
                media={media}
                waiting={missing || "Opening…"}
              />
              <div className="vision-tools prompts">
                {playback && (
                  <button
                    onClick={() =>
                      nav.go("timeline", {
                        clip: playback.clip,
                        stamp: Math.max(0, anchor.stamp - 10000),
                      })
                    }
                  >
                    Review 10 seconds earlier
                  </button>
                )}
                <button
                  onClick={() =>
                    nav.go("visual", {
                      camera: anchor.camera,
                      stamp: anchor.stamp,
                      clip: playback?.clip,
                    })
                  }
                >
                  Inspect area
                </button>
                {anchor.signature && (
                  <button
                    disabled={!!busy}
                    onClick={() => {
                      editQuestion("Where did it go?");
                    }}
                  >
                    Where did it go?
                  </button>
                )}
                <button
                  disabled={!!busy}
                  onClick={() => {
                    choose("");
                    region("");
                    editQuestion("Show me five minutes before that");
                  }}
                >
                  Five minutes before
                </button>
              </div>
            </div>
          )}
        </div>
      )}
    </section>
  );
}
