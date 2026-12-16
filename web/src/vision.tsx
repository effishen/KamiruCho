import { useEffect, useRef, useState } from "react";
import {
  Activity,
  Clock,
  Focus,
  ImagePlus,
  ScanSearch,
  Search,
  Trash2,
  X,
} from "lucide-react";
import { api, type Cam } from "./live";
import { type Clip } from "./review";
import {
  Scene,
  thumbnail,
  when,
  type Region,
  type Playback,
  type Observation,
} from "./scene";
import { Floor, type Sight } from "./floor";
import "./vision.css";

type Zone = { camera: string; name: string; box: Region };
type Status = {
  live: Record<string, Observation>;
  engine: string;
  detector: string;
  fault: boolean;
  regions: Zone[];
};
type HitList = {
  coverage: Record<string, [number, number, number]>;
  results: Observation[];
  cursor: [number, number] | null;
  more: boolean;
};
const vision = (op: string, extra: object = {}) =>
  api("vision", { op, ...extra });
const palette = [
  "black",
  "gray",
  "white",
  "red",
  "orange",
  "yellow",
  "green",
  "cyan",
  "blue",
  "purple",
  "pink",
];
export function inputDate(t: number) {
  return new Date(t - new Date(t).getTimezoneOffset() * 60000)
    .toISOString()
    .slice(0, 16);
}
export async function footage(
  id: string,
  from: number,
  to: number,
  archive: boolean,
  limit = 200,
): Promise<{ clips: Clip[]; more: boolean }> {
  const data: { clips: Clip[]; more: boolean } = await api("recordings", {
    op: "timeline",
    camera: id,
    since: Math.floor(from / 1000),
    until: Math.ceil(to / 1000),
    limit,
  });
  if (!archive) data.clips = data.clips.filter((c) => c.state !== "archive");
  return data;
}
export async function locate(row: Observation | Sight, archive: boolean) {
  const data = await footage(
    row.camera,
    row.stamp - 1000,
    row.stamp + 1000,
    archive,
    10,
  );
  const clip = data.clips.find((c) =>
    row.clip
      ? c.id === row.clip
      : c.startMs <= row.stamp && c.endMs > row.stamp,
  );
  if (!clip) throw Error();
  return {
    clip,
    seek: Math.max(0, (row.stamp - clip.startMs) / 1000),
    row: "objects" in row ? row : undefined,
  };
}

import { type Target, useNav } from "./navigation";
import { Period } from "./period";
export function Vision({
  cams,
  days,
  target,
  archive,
}: {
  cams: Cam[];
  days: number;
  target?: Target;
  archive: boolean;
}) {
  const nav = useNav();
  const initial =
    target?.clip?.state === "archive" && !archive ? undefined : target?.clip;
  const [period, changePeriod] = useState(initial ? 0 : days);
  const [choices, choose] = useState<Sight[]>([]);
  const [id, select] = useState(target?.camera || cams[0]?.id || "");
  const [info, setInfo] = useState<Status>();
  const [now, stamp] = useState(Date.now());
  const [updated, seen] = useState(0);
  const [area, mark] = useState<Region>();
  const [name, setName] = useState("");
  const [from, setFrom] = useState(initial ? inputDate(initial.startMs) : "");
  const [to, setTo] = useState(initial ? inputDate(initial.endMs + 59999) : "");
  const [label, describe] = useState("");
  const [color, tint] = useState("");
  const [state, status] = useState("");
  const [all, across] = useState(false);
  const [reference, compare] = useState<{ signature: string; color: string }>();
  const [similarity, threshold] = useState(68);
  const [result, show] = useState<HitList>();
  const [task, doing] = useState("");
  const [notice, tell] = useState("");
  const [error, fail] = useState("");
  const [list, clips] = useState<Clip[]>(initial ? [initial] : []);
  const [selected, pick] = useState(initial?.id || "");
  const [recording, open] = useState<Playback | undefined>(
    initial
      ? {
          clip: initial,
          seek: Math.max(
            0,
            ((target?.stamp || initial.startMs) - initial.startMs) / 1000,
          ),
        }
      : undefined,
  );
  const [track, follow] = useState("");
  const media = useRef<HTMLImageElement | HTMLVideoElement | null>(null);
  const cancel = useRef(false);
  const request = useRef<object>({});
  const top = useRef<HTMLDivElement>(null);
  const busy = !!task;
  const since = period
    ? Date.now() - period * 86400000
    : from
      ? new Date(from).getTime()
      : 0;
  const until = to ? new Date(to).getTime() : Date.now() + 1000;
  const recent = info?.live[id];
  const current =
    recent && (recent.ageMs || 0) + now - updated < 4000 ? recent : undefined;
  const zones = info?.regions.filter((r) => r.camera === id) || [];
  const clip = list.find((c) => c.id === selected);
  const caption = (camera: string) =>
    cams.find((c) => c.id === camera)?.name || "Camera";
  useEffect(() => {
    let stop = false,
      timer = 0;
    const refresh = async () => {
      if (!document.hidden)
        try {
          const data = await vision("status", id ? { camera: id } : {});
          if (!stop) {
            setInfo(data);
            seen(Date.now());
          }
        } catch {
          if (!stop) setInfo(undefined);
        }
      if (!stop) timer = window.setTimeout(refresh, 1100);
    };
    refresh();
    const tick = setInterval(() => stamp(Date.now()), 650);
    return () => {
      stop = true;
      clearTimeout(timer);
      clearInterval(tick);
    };
  }, [id]);
  useEffect(
    () => () => {
      cancel.current = true;
    },
    [],
  );
  function changeCam(next: string) {
    select(next);
    mark(undefined);
    setName("");
    open(undefined);
    clips([]);
    pick("");
    show(undefined);
    tell("");
    fail("");
    follow("");
  }
  function resetClips() {
    clips([]);
    pick("");
    show(undefined);
  }
  async function run(title: string, job: () => Promise<void>, failure: string) {
    cancel.current = false;
    doing(title);
    tell("");
    fail("");
    try {
      await job();
    } catch {
      fail(failure);
    } finally {
      doing("");
    }
  }
  async function region(remove = false) {
    if (!area || !name.trim()) return;
    if (
      remove &&
      !(await nav.ask(
        "Remove “" + name.trim() + "”?",
        "This deletes the saved search area from KamiruCho. Existing recordings stay in place.",
        "Remove area",
      ))
    )
      return;
    run(
      "Saving area…",
      async () => {
        await vision("region", {
          camera: id,
          name: name.trim(),
          region: remove ? null : area,
        });
        if (remove) {
          mark(undefined);
          setName("");
        }
        setInfo(await vision("status", { camera: id }));
        seen(Date.now());
        tell(remove ? "Area removed" : "Area saved");
      },
      "Could not save the area. Use a short name and draw a rectangle.",
    );
  }
  function example(file?: File) {
    run(
      "Preparing local reference…",
      async () => {
        if (
          file &&
          (file.size > 8 * 1024 * 1024 ||
            !["image/png", "image/jpeg"].includes(file.type))
        )
          throw Error();
        const bitmap = file ? await createImageBitmap(file) : undefined;
        try {
          const source = bitmap || media.current;
          if (!source) throw Error();
          const jpeg = await thumbnail(source, file ? undefined : area);
          compare(await vision("reference", { camera: id, jpeg }));
          show(undefined);
          tell("Reference ready. Matches are suggestions for review.");
        } finally {
          bitmap?.close();
        }
      },
      "Select a JPEG or PNG up to 8 MB, or draw a larger area in a visible frame.",
    );
  }
  function load() {
    run(
      "Finding recordings…",
      async () => {
        resetClips();
        open(undefined);
        const data = await footage(id, since, until, archive);
        clips(data.clips);
        pick(data.clips[0]?.id || "");
        if (data.clips.length) open({ clip: data.clips[0] });
        tell(
          !data.clips.length
            ? "No coverage in this interval."
            : data.more
              ? "Showing the latest 200 clips. Shorten the interval to see earlier clips."
              : "Choose a clip or reanalyse this interval.",
        );
      },
      "Cannot open the library. Check Recording and the selected interval.",
    );
  }
  function replay(targets: Clip[]) {
    run(
      "Starting local analysis…",
      async () => {
        let count = 0,
          partial = 0,
          done = 0;
        for (const c of [...targets].reverse()) {
          if (cancel.current) break;
          doing("Analysing clip " + (done + 1) + " of " + targets.length + "…");
          const row = await vision("replay", { camera: id, clip: c.id });
          count += row.count;
          partial += Number(row.partial);
          done++;
        }
        const filter = {
          camera: id,
          since,
          until,
          clip: targets.length === 1 ? targets[0].id : undefined,
          observations: true,
        };
        request.current = filter;
        show(await vision("search", { filter }));
        tell(
          (cancel.current ? "Stopped. " : "") +
            count +
            " samples indexed from " +
            done +
            " clips." +
            (partial
              ? " The first minute of each long clip was analysed."
              : ""),
        );
      },
      "Stopped at an unavailable clip. Finished samples remain searchable.",
    );
  }
  function search(more = false, trace?: string) {
    run(
      "Searching the local index…",
      async () => {
        const filter = more
          ? { ...request.current, cursor: result?.cursor }
          : {
              camera: all ? undefined : id,
              since,
              until,
              label: trace ? "" : label.trim().toLowerCase(),
              region: all ? undefined : area,
              state: trace ? "" : state,
              color: trace ? "" : color,
              track: trace || "",
              reference: trace ? undefined : reference?.signature,
              similarity,
            };
        if (!more) {
          request.current = filter;
          follow(trace || "");
        }
        const data: HitList = await vision("search", { filter });
        show(data);
        if (!data.results.length)
          tell(
            Object.keys(data.coverage).length
              ? "No matches in these samples."
              : "No indexed coverage in this interval.",
          );
      },
      "Could not search. Check the time range and assignments.",
    );
  }
  function review(row: Observation | Sight) {
    run(
      "Opening recorded evidence…",
      async () => {
        const v = await locate(row, archive);
        if (row.camera !== id) {
          select(row.camera);
          mark(undefined);
          setName("");
          clips([]);
          pick("");
        }
        open(v);
        top.current?.scrollIntoView({ behavior: "smooth" });
      },
      "No playable recording covers that sample. Observations can exist without a recording.",
    );
  }
  if (!id) return <p>Assign a camera to start local analysis.</p>;
  const mode =
    info?.engine === "ready"
      ? info.detector
      : info?.engine === "off"
        ? "Changes only"
        : info
          ? "Object detector unavailable · Changes only"
          : "Checking local detector…";
  return (
    <section className="vision-panel" aria-label="Visual search and areas">
      <div className="vision-head">
        <select
          aria-label="Visual search camera"
          value={id}
          disabled={busy}
          onChange={(e) => changeCam(e.target.value)}
        >
          {cams.map((c) => (
            <option value={c.id} key={c.id}>
              {c.name}
            </option>
          ))}
        </select>
        <small>
          <Activity />
          {mode}
        </small>
      </div>
      {info?.fault && (
        <p role="alert">
          The index needs attention. Some samples may be missing.
        </p>
      )}
      <div className="vision-layout">
        <div ref={top}>
          <Scene
            row={current}
            playback={recording}
            area={area}
            media={media}
            mark={(b) => {
              mark(b);
              setName("");
              across(false);
            }}
          />
          <div className="vision-caption">
            {recording ? (
              <>
                <Clock />
                {when(recording.clip.startMs)}
                <button
                  onClick={() =>
                    nav.go("clips", {
                      clip: recording.clip,
                      stamp:
                        recording.clip.startMs + (recording.seek || 0) * 1000,
                    })
                  }
                >
                  Open recording
                </button>
                <button onClick={() => open(undefined)}>Back to live</button>
              </>
            ) : current ? (
              <>
                <Activity />
                Sample · {new Date(current.stamp).toLocaleTimeString()} ·{" "}
                {current.latencyMs} ms processing ·{" "}
                {Math.round(current.motion * 100)}% change
              </>
            ) : (
              <>No fresh sample</>
            )}
          </div>
          <p>
            Drag on the image to select an area. Green boxes show detections.
            Dashed boxes show changes.
          </p>
          <div className="vision-tools">
            <select
              aria-label="Saved area"
              value={zones.some((z) => z.name === name) ? name : ""}
              onChange={(e) => {
                const z = zones.find((z) => z.name === e.target.value);
                setName(z?.name || "");
                mark(z?.box);
                across(false);
              }}
            >
              <option value="">
                {area ? "Selected area" : "Entire frame"}
              </option>
              {zones.map((z) => (
                <option key={z.name}>{z.name}</option>
              ))}
            </select>
            {area && (
              <>
                <input
                  aria-label="Area name"
                  value={name}
                  placeholder="Area name"
                  maxLength={60}
                  onChange={(e) => setName(e.target.value)}
                />
                <button
                  disabled={busy || !name.trim()}
                  onClick={() => region()}
                >
                  Save area
                </button>
                {zones.some((z) => z.name === name) && (
                  <button title="Remove area" onClick={() => region(true)}>
                    <Trash2 />
                  </button>
                )}
                <button
                  title="Clear area"
                  onClick={() => {
                    mark(undefined);
                    setName("");
                  }}
                >
                  <X />
                </button>
                <button disabled={busy} onClick={() => example()}>
                  <Focus />
                  Use as reference
                </button>
              </>
            )}
          </div>
        </div>
        <div className="vision-side">
          <Period
            label="Visual search period"
            value={period}
            inherit="Custom range"
            change={(v) => {
              changePeriod(v);
              setFrom(v ? "" : inputDate(Date.now() - days * 86400000));
              setTo("");
              resetClips();
            }}
          />
          <div className="vision-dates">
            <label>
              From
              <input
                aria-label="Visual search start"
                type="datetime-local"
                value={from}
                onChange={(e) => {
                  changePeriod(0);
                  setFrom(e.target.value);
                  resetClips();
                }}
              />
            </label>
            <label>
              Until
              <input
                aria-label="Visual search end"
                type="datetime-local"
                value={to}
                onChange={(e) => {
                  changePeriod(0);
                  setTo(e.target.value);
                  resetClips();
                }}
              />
            </label>
          </div>
          <details open={!!initial}>
            <summary>Reanalyse recordings</summary>
            {!archive && (
              <p>Archive analysis is off. Change this in Coverage.</p>
            )}
            <p>
              Sample each second, up to one minute per clip. Source files stay
              unchanged.
            </p>
            <button onClick={load} disabled={busy || since >= until}>
              Find recordings
            </button>
            {list.length > 0 && (
              <>
                <select
                  aria-label="Review clip"
                  value={selected}
                  onChange={(e) => {
                    pick(e.target.value);
                    const c = list.find((c) => c.id === e.target.value);
                    if (c) open({ clip: c });
                  }}
                >
                  {list.map((c) => (
                    <option value={c.id} key={c.id}>
                      {when(c.startMs)} · {c.state}
                    </option>
                  ))}
                </select>
                <div className="vision-tools">
                  <button
                    disabled={busy || !clip}
                    onClick={() => replay([clip!])}
                  >
                    Analyse clip
                  </button>
                  {list.length > 1 && (
                    <button disabled={busy} onClick={() => replay(list)}>
                      Analyse {list.length} clips
                    </button>
                  )}
                </div>
              </>
            )}
          </details>
          <h3>Search observations</h3>
          <div className="vision-tools">
            <input
              aria-label="Object label"
              placeholder="Object or change"
              value={label}
              maxLength={80}
              onChange={(e) => describe(e.target.value)}
            />
            <select
              aria-label="Colour"
              value={color}
              onChange={(e) => tint(e.target.value)}
            >
              <option value="">Any colour</option>
              {palette.map((c) => (
                <option key={c}>{c}</option>
              ))}
            </select>
            <select
              aria-label="Object state"
              value={state}
              onChange={(e) => status(e.target.value)}
            >
              <option value="">Any state</option>
              {["appeared", "present", "moved", "lost", "changed"].map((c) => (
                <option key={c}>{c}</option>
              ))}
            </select>
          </div>
          <label className="plugline">
            <input
              type="checkbox"
              checked={all}
              onChange={(e) => across(e.target.checked)}
            />
            All assigned cameras, ignoring the area
          </label>
          <div className="vision-tools">
            <label className="reference-file">
              <ImagePlus />
              Reference image
              <input
                type="file"
                accept="image/png,image/jpeg"
                disabled={busy}
                onChange={(e) => {
                  if (e.target.files?.[0]) example(e.target.files[0]);
                  e.target.value = "";
                }}
              />
            </label>
            {reference && (
              <>
                <label>
                  Min. similarity{" "}
                  <input
                    aria-label="Minimum similarity"
                    type="number"
                    min={0}
                    max={100}
                    value={similarity}
                    onChange={(e) => threshold(Number(e.target.value))}
                  />
                  %
                </label>
                <button onClick={() => compare(undefined)}>
                  <X />
                  {reference.color} reference
                </button>
              </>
            )}
            <button
              className="primary"
              disabled={busy || since >= until}
              onClick={() => search()}
            >
              <Search />
              Search index
            </button>
          </div>
        </div>
      </div>
      <Floor cams={cams} choices={choices} choose={choose} review={review} />
      {task && (
        <div className="vision-tools" role="status">
          {task}
          {task.startsWith("Analysing") && (
            <button
              onClick={() => {
                cancel.current = true;
              }}
            >
              Stop after clip
            </button>
          )}
        </div>
      )}
      {error && <p role="alert">{error}</p>}
      {notice && <p role="status">{notice}</p>}
      {result && (
        <>
          <h3>
            <ScanSearch /> {track ? "Track " + track : "Results"} ·{" "}
            {result.results.length}
          </h3>
          <p>
            Check the source before drawing a conclusion. Similarity is
            approximate. Lost tracks can indicate missed detections. Coverage is
            sampled.
          </p>
          {Object.entries(result.coverage).map(([who, [first, last, n]]) => (
            <small className="coverage" key={who}>
              {caption(who)} · {n} samples · {when(first)} – {when(last)}
            </small>
          ))}
          <div className="vision-results">
            {result.results.map((row, i) => (
              <div className="sample-row" key={i}>
                <button
                  className="sample-when"
                  disabled={busy}
                  onClick={() => review(row)}
                >
                  {when(row.stamp)}
                  <small>{caption(row.camera)}</small>
                </button>
                <div>
                  {row.objects.length === 0 && (
                    <span>No match in this sample</span>
                  )}
                  {row.objects.slice(0, 12).map((o, j) => (
                    <button
                      key={j}
                      title={
                        o.track ? "Follow this track" : "Review this change"
                      }
                      disabled={busy}
                      onClick={() =>
                        o.track ? search(false, o.track) : review(row)
                      }
                    >
                      {o.color} {o.label} · {o.state}
                      {o.score ? " " + Math.round(o.score * 100) + "%" : ""}
                      {o.similarity !== undefined
                        ? " · " + o.similarity + "% similar"
                        : ""}
                    </button>
                  ))}
                </div>
                <div>
                  {cams.length > 1 && (
                    <button
                      disabled={
                        busy ||
                        choices.length === 2 ||
                        choices[0]?.camera === row.camera
                      }
                      onClick={() =>
                        choose([
                          ...choices,
                          {
                            camera: row.camera,
                            clip: row.clip,
                            stamp: row.stamp,
                          },
                        ])
                      }
                    >
                      {choices.some(
                        (s) =>
                          s.camera === row.camera &&
                          s.clip === row.clip &&
                          s.stamp === row.stamp,
                      )
                        ? "Selected"
                        : "Compare"}
                    </button>
                  )}
                  {row.objects.length > 0 && (
                    <select
                      value=""
                      aria-label="Use detection as reference"
                      onChange={(e) => {
                        const o = row.objects[Number(e.target.value)];
                        if (!o) return;
                        compare({ color: o.color, signature: o.signature });
                        across(true);
                        tint("");
                        status("");
                        describe("");
                        tell(
                          "Reference ready. Use Search index to look across cameras.",
                        );
                      }}
                    >
                      <option disabled value="">
                        Use as reference…
                      </option>
                      {row.objects.map((o, j) => (
                        <option key={j} value={j}>
                          {j + 1} · {o.color} {o.label}
                        </option>
                      ))}
                    </select>
                  )}
                  <small>
                    {row.model} · {row.version}
                    {row.gap ? " · New sequence" : ""}
                  </small>
                </div>
              </div>
            ))}
          </div>
          {result.more && (
            <button disabled={busy} onClick={() => search(true)}>
              Earlier results
            </button>
          )}
        </>
      )}
    </section>
  );
}
