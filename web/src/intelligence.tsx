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
import { locate } from "./vision";
import { Models, type Provider } from "./model";
import { RuleEditor, type RulePlan, type Area } from "./rule";
import "./intelligence.css";

type Options = { indexed: string[]; providers: Provider[]; zones: Area[] };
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
type Turn = { question: string; answer: string };
export function Intelligence({
  cams,
  onDraft,
}: {
  cams: Cam[];
  onDraft?: (plan: RulePlan) => void;
}) {
  const [options, settings] = useState<Options>({
    indexed: [],
    providers: [],
    zones: [],
  });
  const [text, write] = useState("");
  const [camera, choose] = useState("");
  const [area, region] = useState("");
  const [from, since] = useState("");
  const [to, until] = useState("");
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
  const [count, reset] = useState(0);
  const media = useRef<HTMLVideoElement | HTMLImageElement | null>(null);
  const job = useRef(0);
  const field = useRef<HTMLInputElement>(null);
  const caption = (id: string) =>
    cams.find((c) => c.id === id)?.name || "Camera";
  const index = options.indexed;
  const zones = options.zones.filter((z) => !camera || z.camera === camera);
  const last = history.at(-1);
  const query = reply?.query;
  const samples = reply?.samples;
  const result = samples?.results[0];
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
    reset((n) => n + 1);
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
    update((v) => v + 1);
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
      const playback = await locate(row);
      if (job.current === current) {
        show(playback);
        gap("");
      }
    } catch {
      if (job.current === current)
        gap(
          "No playable recording covers this time. An observation can exist without footage.",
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
      tell(
        "Select a JPEG or PNG up to 8 MB. Check Vision and shared camera assignments.",
      );
    } finally {
      wait("");
    }
  }
  async function send(propose = false, more = false) {
    if (busy || (!more && !text.trim())) return;
    wait(more ? "Searching earlier samples…" : "Checking local observations…");
    fail(false);
    tell("");
    job.current++;
    try {
      const body = more
        ? { op: "earlier", query: { ...query, cursor: samples?.cursor } }
        : {
            op: "ask",
            text: text.trim(),
            camera: camera || undefined,
            zone: area || undefined,
            context: { anchor, draft: plan },
            since: from ? new Date(from).getTime() : undefined,
            until: to ? new Date(to).getTime() : undefined,
            offset: -new Date().getTimezoneOffset(),
            propose,
            reference: example?.signature,
          };
      const data: Reply = await api("intelligence", body);
      answer(data);
      if (data.intent !== "clarify") draft(data.draft);
      const question = more ? "Earlier samples" : text.trim();
      add((p) => [...p.slice(-11), { question, answer: data.note }]);
      if (!more) write("");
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
          Local questions
        </strong>
        <small>
          {index.length} of {cams.length} cameras indexed by Vision
        </small>
        <button disabled={!!busy} onClick={clear}>
          Clear conversation
        </button>
      </div>
      <p>
        Search local observations or draft a rule. Questions stay in this panel
        until you clear or close it. Times use the browser clock.
      </p>
      {index.length < cams.length && (
        <p>
          To search a camera, enable Vision and assign it to both plugins. Rule
          drafting works independently.
        </p>
      )}
      {!cams.length && <p>Assign at least one camera to start.</p>}
      <div className="question-tools">
        <select
          aria-label="Question camera"
          value={camera}
          onChange={(e) => {
            choose(e.target.value);
            region("");
          }}
        >
          <option value="">All assigned cameras</option>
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
        <details>
          <summary>{from || to ? "Time filter on" : "Time range"}</summary>
          <div className="vision-dates">
            <label>
              From
              <input
                type="datetime-local"
                aria-label="Question start"
                value={from}
                onChange={(e) => since(e.target.value)}
              />
            </label>
            <label>
              Until
              <input
                type="datetime-local"
                aria-label="Question end"
                value={to}
                onChange={(e) => until(e.target.value)}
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
                <button onClick={() => write(t.question)}>{t.question}</button>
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
          placeholder="When was a person last seen?"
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
        <div className="reply" aria-live="polite">
          <strong>{last.question}</strong>
          <p>{last.answer}</p>
          {query && (
            <small>
              {[
                query.camera ? caption(query.camera) : "Shared cameras",
                reply?.zone,
                query.color,
                query.label,
                query.state,
                query.reference ? "Similarity ≥ " + query.similarity + "%" : "",
                when(query.since) + " – " + when(query.until),
              ]
                .filter(Boolean)
                .join(" · ")}
            </small>
          )}
        </div>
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
            Ask a follow-up to adjust the draft. Automation is required to test
            and activate it.
          </p>
          <div className="vision-tools">
            {onDraft && (
              <button className="primary" onClick={() => onDraft(plan)}>
                Review in Automation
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
        <details open>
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
            <div className="hit-list">
              {samples?.results.map((r, i) => (
                <div className="hit" key={i}>
                  <button
                    className="result-time"
                    aria-pressed={
                      r.stamp === anchor?.stamp && r.camera === anchor.camera
                    }
                    disabled={!!busy}
                    onClick={() => select(r)}
                  >
                    <Clock3 />
                    {when(r.stamp)} · {caption(r.camera)}
                  </button>
                  <div className="vision-tools">
                    {r.objects.slice(0, 8).map((o, j) => (
                      <button
                        key={j}
                        onClick={() => select(r, j)}
                        title="Use this detection for follow-ups"
                      >
                        {o.color} {o.label} · {o.state}
                        {o.similarity !== undefined
                          ? " · " + o.similarity + "% similar"
                          : ""}
                        {o.score ? " · " + Math.round(o.score * 100) + "%" : ""}
                      </button>
                    ))}
                  </div>
                  <small>
                    {r.model} · {r.version}
                    {r.gap ? " · New sequence" : ""}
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
                Earlier samples
              </button>
            )}
          </div>
          {anchor && (
            <div>
              <div className="vision-caption">
                Selected · {when(anchor.stamp)} · {caption(anchor.camera)}
              </div>
              <Scene
                playback={playback}
                media={media}
                waiting={missing || "Opening…"}
              />
              <div className="vision-tools prompts">
                {anchor.signature && (
                  <button
                    disabled={!!busy}
                    onClick={() => {
                      write("Where did it go?");
                      field.current?.focus();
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
                    write("Show me five minutes before that");
                    field.current?.focus();
                  }}
                >
                  Five minutes before
                </button>
              </div>
            </div>
          )}
        </div>
      )}
      <Models
        key={count}
        cams={cams}
        providers={options.providers}
        update={(p) => settings({ ...options, providers: p })}
        suggestion={suggestion}
      />
    </section>
  );
}
