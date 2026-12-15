import { useState, useRef, useEffect } from "react";
import { Camera, ShieldCheck } from "lucide-react";
import { api, type Cam } from "./live";
import { fileFor, when } from "./scene";
export type Provider = {
  id: string;
  revision: string;
  name: string;
  endpoint: string;
  model: string;
  pin: string;
  credential: boolean;
  allowFrame: boolean;
};
type Preview = { camera: string; still: string; jpeg: string; stamp: number };
const empty: Provider = {
  id: "",
  revision: "",
  name: "",
  model: "",
  pin: "",
  endpoint: "",
  credential: false,
  allowFrame: false,
};
export function Models({
  cams,
  providers,
  update,
  suggestion,
}: {
  cams: Cam[];
  providers: Provider[];
  update: (p: Provider[]) => void;
  suggestion: string;
}) {
  const [id, select] = useState("");
  const [fields, set] = useState(empty);
  const [secret, credential] = useState("");
  const [clear, wipe] = useState(false);
  const [text, write] = useState("");
  const [camera, choose] = useState(cams[0]?.id || "");
  const [preview, show] = useState<Preview>();
  const [photo, image] = useState("");
  const [busy, wait] = useState("");
  const [reply, answer] = useState("");
  const [message, tell] = useState("");
  const [bad, fail] = useState(false);
  const editor = useRef<HTMLDetailsElement>(null);
  const chosen = providers.find((v) => v.id === id);
  const profile = { provider: id, revision: chosen?.revision };
  const changed =
    chosen &&
    (chosen.endpoint !== fields.endpoint || chosen.pin !== fields.pin);
  useEffect(() => {
    if (!preview) {
      image("");
      return;
    }
    const url = fileFor(preview.jpeg);
    image(url);
    const t = setTimeout(() => {
      show(undefined);
      tell("Still expired. Preview a new one to continue.");
    }, 44000);
    return () => {
      URL.revokeObjectURL(url);
      api("intelligence", { op: "discard", still: preview.still }).catch(
        () => {},
      );
      clearTimeout(t);
    };
  }, [preview]);
  function reset(p?: Provider) {
    select(p?.id || "");
    set(p || empty);
    credential("");
    wipe(false);
    answer("");
    tell("");
    fail(false);
    show(undefined);
  }
  async function run(op: string, kind: string, payload: object = {}) {
    wait(kind);
    fail(false);
    tell("");
    answer("");
    try {
      const data = await api("intelligence", { op, ...payload });
      if (op === "save" || op === "forget") {
        const profiles = data as Provider[];
        update(profiles);
        reset(
          op === "save"
            ? profiles.find((v) => v.name === fields.name)
            : undefined,
        );
        if (editor.current) editor.current.open = false;
        tell(
          op === "save"
            ? "Server saved. No connection made."
            : "Server and saved access key removed.",
        );
      } else if (op === "preview") {
        show(data);
        tell("Review this still. It expires in 45 seconds.");
      } else if (op === "test") tell("Model replied to the test prompt.");
      else answer(data.reply);
    } catch {
      fail(true);
      tell(
        op === "save"
          ? "Check the server name, endpoint and key pin. Use a private IPv4 address and explicit port."
          : "Request failed or access changed. Check the server settings and model. Local search remains available.",
      );
    } finally {
      wait("");
      credential("");
      if (op === "explain") show(undefined);
    }
  }
  return (
    <details className="model-settings">
      <summary>Optional model servers · {providers.length}</summary>
      <p>
        Local search works without a model server. Add up to four servers you
        control. Only a test or an explicit send contacts a server. Its own
        logging policy applies.
      </p>
      <select
        aria-label="Model server"
        value={id}
        disabled={!!busy}
        onChange={(e) => reset(providers.find((p) => p.id === e.target.value))}
      >
        <option value="">Choose or add a server</option>
        {providers.map((p) => (
          <option value={p.id} key={p.id}>
            {p.name} · {p.model}
          </option>
        ))}
      </select>
      <details ref={editor}>
        <summary>{chosen ? "Edit model server" : "Add model server"}</summary>
        <fieldset disabled={!!busy}>
          <div className="rule-fields">
            <label>
              Server name
              <input
                value={fields.name}
                maxLength={64}
                onChange={(e) => set({ ...fields, name: e.target.value })}
              />
            </label>
            <label>
              Model ID
              <input
                value={fields.model}
                maxLength={160}
                onChange={(e) => set({ ...fields, model: e.target.value })}
              />
            </label>
            <label>
              API base URL
              <input
                placeholder="https://host:port/v1"
                value={fields.endpoint}
                autoComplete="off"
                onChange={(e) =>
                  set({ ...fields, endpoint: e.target.value.trim() })
                }
              />
            </label>
            <label>
              Public key pin (optional)
              <input
                placeholder="Base64 SHA-256 of SPKI"
                value={fields.pin}
                onChange={(e) => set({ ...fields, pin: e.target.value.trim() })}
              />
            </label>
            <label>
              API key (optional)
              <input
                type="password"
                placeholder={
                  chosen?.credential && !changed ? "Key saved" : "No key"
                }
                autoComplete="new-password"
                maxLength={2048}
                value={secret}
                disabled={clear}
                onChange={(e) => credential(e.target.value)}
              />
            </label>
            {chosen?.credential && (
              <label className="plugline">
                <input
                  type="checkbox"
                  checked={clear}
                  onChange={(e) => {
                    wipe(e.target.checked);
                    credential("");
                  }}
                />
                Erase saved key
              </label>
            )}
          </div>
          <p>
            Use HTTPS on a private IPv4 address, port 443 or 1024–65535, ending
            in /v1. Plain HTTP is limited to loopback. A pin from a trusted
            channel replaces certificate checks. A change of address or pin
            clears the saved key.
          </p>
          <label className="plugline">
            <input
              type="checkbox"
              checked={fields.allowFrame}
              onChange={(e) => set({ ...fields, allowFrame: e.target.checked })}
            />
            Allow a single previewed still when I explicitly send it
          </label>
          <div className="vision-tools">
            <button
              className="primary"
              disabled={!fields.endpoint || !fields.model || !fields.name}
              onClick={() => {
                const { credential: _, ...value } = fields;
                run("save", "Saving server…", {
                  profile: {
                    ...value,
                    secret: clear ? "" : secret || undefined,
                  },
                });
              }}
            >
              Save server
            </button>
            {chosen && (
              <button
                onClick={() => run("forget", "Removing server…", profile)}
              >
                Remove server
              </button>
            )}
          </div>
        </fieldset>
      </details>
      {chosen && (
        <>
          <div className="vision-tools">
            <strong>
              <ShieldCheck />
              {chosen.name} · {chosen.model}
            </strong>
            <button
              disabled={!!busy}
              onClick={() => run("test", "Checking model…", profile)}
            >
              Send test greeting
            </button>
          </div>
          <p>
            The server receives the prompt below. You can edit it before
            sending.
          </p>
          <input
            value={text}
            disabled={!!busy}
            aria-label="Model prompt"
            placeholder="Ask for an interpretation"
            maxLength={1100}
            onChange={(e) => write(e.target.value)}
          />
          <div className="vision-tools">
            {suggestion && (
              <button disabled={!!busy} onClick={() => write(suggestion)}>
                Insert last result
              </button>
            )}
            <button
              disabled={!!busy || !text.trim()}
              onClick={() =>
                run("explain", "Waiting for model…", { ...profile, text })
              }
            >
              Send text only
            </button>
            {chosen.allowFrame && cams.length > 0 && (
              <>
                <select
                  aria-label="Still camera"
                  disabled={!!busy}
                  value={camera}
                  onChange={(e) => {
                    choose(e.target.value);
                    show(undefined);
                  }}
                >
                  {cams.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.name}
                    </option>
                  ))}
                </select>
                <button
                  disabled={!!busy}
                  onClick={() =>
                    run("preview", "Getting a fresh still…", { camera })
                  }
                >
                  <Camera />
                  Preview still
                </button>
              </>
            )}
          </div>
          {photo && preview && (
            <>
              <div className="model-image">
                <img alt="Selected frame" src={photo} />
              </div>
              <p>
                {when(preview.stamp)} · Only this image and your prompt will go
                to {chosen.name}.
              </p>
              <div className="vision-tools">
                <button
                  className="primary"
                  disabled={!!busy || !text.trim()}
                  onClick={() =>
                    run("explain", "Waiting for model…", {
                      ...profile,
                      text,
                      camera,
                      still: preview.still,
                    })
                  }
                >
                  Send this still
                </button>
                <button disabled={!!busy} onClick={() => show(undefined)}>
                  Discard still
                </button>
              </div>
            </>
          )}
          {reply && (
            <div className="model-reply">
              <strong>Model interpretation · {chosen.name}</strong>
              <p>{reply}</p>
              <small>
                Check this response against the source. No action was taken.
              </small>
            </div>
          )}
        </>
      )}
      {busy && <p role="status">{busy}</p>}
      {message && <p role={bad ? "alert" : "status"}>{message}</p>}
    </details>
  );
}
