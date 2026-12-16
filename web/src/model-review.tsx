import { useEffect, useRef, useState } from "react";
import { Camera, Cpu, X } from "lucide-react";
import { api, type Cam } from "./live";
import { fileFor, when, type Observation } from "./scene";
import { useNav } from "./navigation";
import {
  connection,
  currentModel,
  requestModels,
  sourceName,
  type Activity,
  type Catalogue,
} from "./model";

type Preview = {
  camera: string;
  stamp: number;
  still?: string;
  jpeg: string;
  local?: Observation;
  engine?: string;
};
function localDescription(sample: Observation, engine?: string) {
  const hits = sample.objects.filter(
    (item) => item.state !== "lost" && item.label !== "change",
  );
  if (engine !== "ready" || !sample.sampled)
    return "This sample has motion data only. Open Visual search to review changes or a different time.";
  if (!hits.length)
    return "No supported object was detected in this sample. Check the image for details the detector may have missed.";
  const names = hits
    .slice(0, 8)
    .map((o) => [o.color, o.label].filter(Boolean).join(" "));
  return (
    "The local detector found " +
    hits.length +
    (hits.length === 1 ? " object. " : " objects. ") +
    names.join(", ") +
    (hits.length > 8 ? " and more." : ".") +
    " Check the image to confirm."
  );
}

export function ModelReview({
  activity,
  close,
  cams = [],
  initialCamera,
  summary = "",
  suggestion = "",
}: {
  activity: Activity;
  close: () => void;
  cams?: Cam[];
  initialCamera?: string;
  summary?: string;
  suggestion?: string;
}) {
  const nav = useNav();
  const panel = useRef<HTMLElement>(null);
  const [camera, choose] = useState(initialCamera || cams[0]?.id || "");
  const [preview, show] = useState<Preview>();
  const [url, image] = useState("");
  const [catalogue, loaded] = useState<Catalogue>();
  const [text, write] = useState(
    activity === "still"
      ? "What can you see in this image?"
      : suggestion.slice(0, 970),
  );
  const [reply, answer] = useState("");
  const [message, tell] = useState("");
  const [busy, wait] = useState("");
  const generation = useRef(0);
  const selected = catalogue && currentModel(catalogue, activity);
  const still = activity === "still";
  const title = still
    ? "Camera still"
    : activity === "alerts"
      ? "Explain alert"
      : "Explain search result";
  useEffect(() => {
    const epoch = ++generation.current;
    panel.current?.scrollIntoView({ block: "nearest" });
    requestModels()
      .then((c) => {
        if (epoch !== generation.current) return;
        loaded(c);
      })
      .catch(() => {
        if (epoch === generation.current)
          tell(
            "Could not read the model choice. Close this panel and try again.",
          );
      });
    return () => {
      generation.current++;
    };
  }, [activity]);
  useEffect(() => {
    if (!preview) {
      image("");
      return;
    }
    const src = fileFor(preview.jpeg);
    image(src);
    const timer = setTimeout(() => {
      show(undefined);
      tell("Preview expired. Check a fresh picture to continue.");
    }, 44000);
    return () => {
      clearTimeout(timer);
      URL.revokeObjectURL(src);
      if (preview.still)
        void api("intelligence", { op: "discard", still: preview.still }).catch(
          () => {},
        );
    };
  }, [preview]);
  async function capture() {
    const epoch = ++generation.current;
    wait("Getting a fresh still…");
    tell("");
    answer("");
    show(undefined);
    try {
      if (selected) {
        const shot: Preview = await api("intelligence", {
          op: "preview",
          camera,
        });
        if (generation.current === epoch) show(shot);
        else
          void api("intelligence", { op: "discard", still: shot.still }).catch(
            () => {},
          );
      } else {
        const state = await api("vision", { op: "status", camera });
        const row: Observation | undefined = state.live[camera];
        if (!row?.jpeg) throw Error();
        if (generation.current === epoch)
          show({
            camera,
            stamp: row.stamp,
            local: row,
            engine: state.engine,
            jpeg: row.jpeg,
          });
      }
    } catch {
      if (generation.current === epoch)
        tell("There is no fresh picture yet. Check the camera and try again.");
    } finally {
      if (generation.current === epoch) wait("");
    }
  }
  async function send() {
    if (
      !catalogue ||
      !selected ||
      !text.trim() ||
      (still && (!preview?.still || camera !== preview.camera))
    )
      return;
    const epoch = ++generation.current;
    wait("Waiting for " + selected.name + "…");
    tell("");
    answer("");
    const shot = preview;
    try {
      const result = await api("intelligence", {
        op: "explain",
        ...connection(selected),
        activity,
        modelRevision: catalogue.defaults.revision,
        text: text.trim(),
        camera: shot?.camera,
        still: shot?.still,
      });
      if (epoch === generation.current) {
        answer(result.reply);
        tell("");
      }
    } catch {
      if (epoch === generation.current)
        tell(
          "No reply. Check the model, account or activity selection. Close and reopen this panel after a change.",
        );
    } finally {
      if (epoch === generation.current) {
        show(undefined);
        wait("");
      }
    }
  }
  return (
    <section ref={panel} className="model-review" aria-label={title}>
      <div className="spread">
        <h3>{title}</h3>
        <button aria-label="Close explanation" onClick={close}>
          <X />
        </button>
      </div>
      {!catalogue && !message && (
        <p role="status">Checking the activity preference…</p>
      )}
      {catalogue && (
        <>
          <div className="model-controls">
            <strong>
              {selected ? (
                selected.name + " · " + sourceName(selected.source)
              ) : (
                <>
                  <Cpu />
                  Built-in engine
                </>
              )}
            </strong>
            <button
              disabled={!!busy}
              onClick={() => {
                close();
                nav.go("models");
              }}
            >
              Choose in AI Models
            </button>
          </div>
          {selected?.allowHttp && (
            <p role="alert">
              This model uses unencrypted HTTP. Anyone with network access could
              read your request.
            </p>
          )}
          {still ? (
            <div className="model-controls">
              <select
                disabled={!!busy}
                aria-label="Still camera"
                value={camera}
                onChange={(e) => {
                  choose(e.target.value);
                  show(undefined);
                  answer("");
                  tell("");
                }}
              >
                {cams.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </select>
              <button disabled={!!busy || !camera} onClick={capture}>
                <Camera />
                Preview still
              </button>
            </div>
          ) : (
            <p>{summary}</p>
          )}
          {preview && url && (
            <div className="model-preview">
              <div className="model-image">
                <img alt="Selected frame" src={url} />
              </div>
              <div>
                <small>{when(preview.stamp)} · Expires in 45 seconds</small>
                {preview.local ? (
                  <p>{localDescription(preview.local, preview.engine)}</p>
                ) : (
                  <p>
                    Check this image before sending it with your question to{" "}
                    {selected?.name}. No clip or audio will be sent.
                  </p>
                )}
                <button disabled={!!busy} onClick={() => show(undefined)}>
                  Discard still
                </button>
              </div>
            </div>
          )}
          {selected ? (
            <>
              <p>
                {still
                  ? "A local image model can answer a question about the preview."
                  : (selected.source === "local"
                      ? "Only the text below goes to the selected server."
                      : "This sends the text below to a cloud service using your CLI sign-in. Account limits and charges may apply.") +
                    " Review it before sending."}
              </p>
              <label>
                Question and details
                <textarea
                  rows={4}
                  aria-label="Model prompt"
                  maxLength={1000}
                  value={text}
                  disabled={!!busy}
                  onChange={(e) => {
                    write(e.target.value.replace(/[\r\n\t]+/g, " "));
                    answer("");
                  }}
                />
              </label>
              <div className="model-controls">
                <button
                  className="primary"
                  disabled={
                    !!busy || !text.trim() || (still && !preview?.still)
                  }
                  onClick={send}
                >
                  {still ? "Send this still" : "Send text only"}
                </button>
                <small>
                  To {selected.name} · {selected.model}
                </small>
              </div>
            </>
          ) : (
            <small>
              {still
                ? "Preview the latest local sample to see the detector’s findings."
                : "This explanation uses local data."}{" "}
              Choose an extra model for a more detailed interpretation.
            </small>
          )}
        </>
      )}
      {busy && <p role="status">{busy}</p>}
      {message && <p role="alert">{message}</p>}
      {reply && (
        <div className="model-reply" role="status">
          <strong>Interpretation · {selected?.name}</strong>
          <p>{reply}</p>
          <small>
            Check against the original observations. No action was taken.
          </small>
        </div>
      )}
    </section>
  );
}
