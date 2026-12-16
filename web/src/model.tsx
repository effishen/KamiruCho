import { useNav } from "./navigation";
import { useEffect, useRef, useState } from "react";
import {
  Bell,
  Camera,
  Check,
  Cpu,
  Pencil,
  Plus,
  RefreshCw,
  Search,
  Server,
  ShieldCheck,
  Trash2,
  X,
} from "lucide-react";
import { api } from "./live";
import { ModelAccount } from "./model-account";
import "./models.css";

export type Source = "local" | "claude" | "codex";
export type Provider = {
  id: string;
  revision: string;
  name: string;
  source: Source;
  endpoint: string;
  model: string;
  pin: string;
  credential: boolean;
  allowFrame: boolean;
  allowHttp: boolean;
};
export type Activity = "search" | "alerts" | "still";
export type Catalogue = {
  providers: Provider[];
  defaults: Record<Activity, string> & { revision: string };
};
type Choice = { id: string; vision: boolean };
const empty: Provider = {
  id: "",
  revision: "",
  name: "",
  source: "local",
  model: "",
  pin: "",
  endpoint: "",
  credential: false,
  allowFrame: false,
  allowHttp: false,
};
const activities = [
  {
    key: "search",
    label: "Search results",
    description: "Explain a result and highlight any uncertainty.",
    icon: Search,
  },
  {
    key: "alerts",
    label: "Alert explanations",
    description: "Explain what triggered an alert and what to check next.",
    icon: Bell,
  },
  {
    key: "still",
    label: "Camera stills",
    description:
      "Describe one image you preview. Only local image models can receive it.",
    icon: Camera,
  },
] as const;
export function requestModels(): Promise<Catalogue> {
  return api("intelligence", { op: "models" });
}
export const connection = (p: Provider) => ({
  provider: p.id,
  revision: p.revision,
});
export function sourceName(source: Source) {
  return source === "codex"
    ? "ChatGPT via Codex"
    : source === "claude"
      ? "Claude Code"
      : "Local server";
}
export function currentModel(c: Catalogue, activity: Activity) {
  return c.providers.find((p) => p.id === c.defaults[activity]);
}
function address(s: string) {
  const value = s
    .trim()
    .replace(/\/+$/, "")
    .replace(/\/v1(?:\/models|\/chat\/completions)?$/, "");
  const parts =
    /^(?:(https?):\/\/)?(\d{1,3}(?:\.\d{1,3}){3})(?::(\d{1,5}))?$/i.exec(value);
  if (!parts) return "";
  const [a, b, c, d] = parts[2].split(".").map(Number);
  if (
    [a, b, c, d].some((n) => n > 255) ||
    !(
      a === 127 ||
      a === 10 ||
      (a === 192 && b === 168) ||
      (a === 172 && b >= 16 && b <= 31)
    )
  )
    return "";
  if (parts[2] !== [a, b, c, d].join(".")) return "";
  const port = Number(parts[3] || 443);
  if ((port < 1024 && port !== 443) || port > 65535) return "";
  const scheme = parts[1]?.toLowerCase() || "https";
  if (scheme === "http" && port < 1024) return "";
  return scheme + "://" + parts[2] + ":" + port + "/v1";
}

function Editor({
  original,
  revision,
  saved,
  cancel,
}: {
  original: Provider;
  revision: string;
  saved: (message: string) => void;
  cancel: () => void;
}) {
  const { ask } = useNav();
  const [form, edit] = useState(original);
  const [key, secret] = useState("");
  const [clear, wipe] = useState(false);
  const [pending, wait] = useState(false);
  const [busy, load] = useState(false);
  const [notice, report] = useState("");
  const [failed, fail] = useState("");
  const [manual, type] = useState(!!original.id);
  const [list, options] = useState<Choice[]>([]);
  const [attempt, retry] = useState(0);
  const [typingKey, hold] = useState(false);
  const [connected, ready] = useState(false);
  const manualEntry = useRef(false);
  const panel = useRef<HTMLFormElement>(null);
  const url = address(form.endpoint);
  const local = form.source === "local";
  const same =
    local &&
    !!original.id &&
    original.endpoint === url &&
    original.pin === form.pin;
  const hasKey = same && original.credential && !clear;
  const insecureLan =
    url.startsWith("http://") && !url.startsWith("http://127.");
  const canList =
    !!url &&
    local &&
    (!insecureLan || form.allowHttp) &&
    (!form.pin || form.pin.trim().length === 44);
  function patch(fields: Partial<Provider>) {
    fail("");
    edit((p) => ({ ...p, ...fields }));
  }
  useEffect(() => {
    panel.current?.scrollIntoView({ block: "nearest" });
    panel.current
      ?.querySelector<HTMLElement>("input:not([type=hidden]),select")
      ?.focus({ preventScroll: true });
  }, []);
  useEffect(() => {
    // A list request sends only the server credential and no camera or search data.
    // Hold while typing a key so partial credentials never go over the network.
    if (
      !canList ||
      typingKey ||
      (original.id && same && !attempt && !key && !clear)
    ) {
      load(false);
      return;
    }
    let abandoned = false;
    const timer = setTimeout(async () => {
      load(true);
      report("Looking up available models…");
      try {
        const result = await api("intelligence", {
          op: "discover",
          profile: {
            id: original.id,
            revision: original.revision,
            endpoint: url,
            pin: form.pin,
            model: "",
            name: "",
            secret: clear ? "" : key || undefined,
            allowFrame: false,
            allowHttp: form.allowHttp,
          },
        });
        if (abandoned) return;
        const choices: Choice[] = result.models;
        options(choices);
        if (choices.length) {
          report(
            choices.length === 1
              ? "1 model available."
              : choices.length + " models available.",
          );
          if (manualEntry.current) return;
          type(false);
          edit((p) => ({
            ...p,
            model: choices.some((x) => x.id === p.model)
              ? p.model
              : choices.length === 1
                ? choices[0].id
                : "",
          }));
        } else {
          type(true);
          report(
            "The server returned an empty list. Enter a model ID to continue.",
          );
        }
      } catch {
        if (!abandoned) {
          options([]);
          type(true);
          report(
            "Could not load the list. Check the address, API key and certificate, or enter a model ID.",
          );
        }
      } finally {
        if (!abandoned) load(false);
      }
    }, 650);
    return () => {
      abandoned = true;
      clearTimeout(timer);
    };
  }, [url, form.pin, key, clear, attempt, typingKey, canList, original, same]);

  async function save() {
    if (
      clear &&
      original.credential &&
      !(await ask(
        "Remove the saved model key?",
        "This server may refuse model requests without a key. Enter a new key later to restore access.",
        "Remove key",
      ))
    )
      return;
    const { credential: _, ...profile } = form;
    const name = modelName;
    wait(true);
    fail("");
    try {
      await api("intelligence", {
        op: "save",
        modelRevision: revision,
        profile: {
          ...profile,
          name,
          model: form.model.trim(),
          endpoint: local ? url : "",
          secret: local ? (clear ? "" : key || undefined) : undefined,
        },
      });
      secret("");
      saved(
        original.id
          ? "Changes saved. Review the activity choices below."
          : "Model added. Choose where to use it below.",
      );
    } catch {
      fail(
        "Could not save this model. Check the address, model ID and unique name. If another administrator made a change, reload the list.",
      );
    } finally {
      wait(false);
    }
  }
  const automatic = local
    ? form.model.trim()
    : sourceName(form.source) +
      (form.model === "default" ? "" : " · " + form.model);
  const modelName = form.name.trim() || automatic;
  const valid =
    !!modelName &&
    new TextEncoder().encode(modelName).length <= 64 &&
    !!form.model.trim() &&
    (local ? canList : connected);
  return (
    <form
      className="model-editor"
      ref={panel}
      onSubmit={(e) => {
        e.preventDefault();
        if (valid && !pending) void save();
      }}
    >
      <div className="spread">
        <h3>{original.id ? "Edit model" : "Add model"}</h3>
        <button
          type="button"
          aria-label="Close model editor"
          disabled={pending}
          onClick={cancel}
        >
          <X />
        </button>
      </div>
      <fieldset disabled={pending}>
        {!original.id && (
          <div className="model-sources" role="group" aria-label="Model source">
            {(["local", "claude", "codex"] as const).map((s) => (
              <button
                type="button"
                key={s}
                aria-pressed={form.source === s}
                onClick={() => {
                  if (s === form.source) return;
                  wait(false);
                  ready(false);
                  secret("");
                  wipe(false);
                  options([]);
                  load(false);
                  type(false);
                  manualEntry.current = false;
                  report("");
                  retry(0);
                  hold(false);
                  fail("");
                  edit({
                    ...empty,
                    source: s,
                    model: s === "local" ? "" : "default",
                  });
                }}
              >
                {sourceName(s)}
              </button>
            ))}
          </div>
        )}
        {form.source !== "local" && (
          <ModelAccount
            key={form.source}
            source={form.source}
            name={sourceName(form.source)}
            model={form.model}
            choose={(model) => patch({ model })}
            ready={ready}
          />
        )}

        {local && (
          <>
            <div className="model-fields">
              <label>
                Server address
                <input
                  autoComplete="off"
                  aria-label="Server address"
                  value={form.endpoint}
                  maxLength={128}
                  placeholder="Private IP and port, or API base URL"
                  onChange={(e) => {
                    options([]);
                    manualEntry.current = false;
                    report("");
                    secret("");
                    wipe(false);
                    type(false);
                    patch({
                      endpoint: e.target.value,
                      pin: "",
                      model: "",
                      allowFrame: false,
                      allowHttp: false,
                    });
                  }}
                />
              </label>
              <label>
                API key (optional)
                <input
                  type="password"
                  autoComplete="new-password"
                  aria-label="API key (optional)"
                  maxLength={2048}
                  value={key}
                  placeholder={
                    hasKey
                      ? "Saved · leave blank to keep"
                      : "Only if the server requires one"
                  }
                  onFocus={() => hold(true)}
                  onBlur={() => hold(false)}
                  disabled={clear}
                  onChange={(e) => secret(e.target.value)}
                />
              </label>
            </div>
            {original.credential && same && (
              <label className="model-tick">
                <input
                  type="checkbox"
                  checked={clear}
                  onChange={(e) => {
                    secret("");
                    wipe(e.target.checked);
                  }}
                />
                Remove saved key
              </label>
            )}
            {original.credential && !same && (
              <small>
                The saved key stays with its original address and certificate.
                Enter a new key if needed.
              </small>
            )}
            <p>
              For an OpenAI-compatible server, enter its private IP and port or
              API address. KamiruCho uses HTTPS by default and looks up model
              names automatically. No prompt or image goes with the request.
            </p>
            {form.endpoint && !url && (
              <p role="alert">
                Use a private IPv4 address. HTTPS defaults to port 443. For
                HTTP, specify a port from 1024 to 65535. The /v1 path is
                optional.
              </p>
            )}
            {insecureLan && (
              <div className="model-warning">
                <p role="alert">
                  This LAN connection is unencrypted. People with access to the
                  network may see the API key, questions and any images you
                  choose to send. Use HTTPS when possible.
                </p>
                <label className="model-tick">
                  <input
                    type="checkbox"
                    checked={form.allowHttp}
                    onChange={(e) => patch({ allowHttp: e.target.checked })}
                  />
                  Allow unencrypted HTTP for this address
                </label>
              </div>
            )}
            {url.startsWith("https://") && (
              <details open={!!original.pin || undefined}>
                <summary>Certificate options</summary>
                <label>
                  Public key pin (optional)
                  <input
                    autoComplete="off"
                    value={form.pin}
                    maxLength={44}
                    placeholder="Base64 SHA-256 public key pin"
                    onChange={(e) => {
                      secret("");
                      options([]);
                      report("");
                      patch({ pin: e.target.value.trim(), allowFrame: false });
                    }}
                  />
                </label>
                <small>
                  A verified pin replaces normal certificate validation. Check
                  it separately with the server owner.
                </small>
              </details>
            )}
            <div className="model-picker">
              {list.length > 0 && !manual ? (
                <label>
                  Model
                  <select
                    aria-label="Model"
                    value={form.model}
                    onChange={(e) =>
                      patch({ model: e.target.value, allowFrame: false })
                    }
                  >
                    <option value="">Select a model</option>
                    {list.map((m) => (
                      <option key={m.id} value={m.id}>
                        {m.id}
                        {m.vision ? " · Image support" : ""}
                      </option>
                    ))}
                  </select>
                </label>
              ) : (
                <label>
                  Model ID
                  <input
                    aria-label="Model ID"
                    maxLength={160}
                    autoComplete="off"
                    value={form.model}
                    placeholder="Select from the list or enter an ID"
                    onChange={(e) => {
                      manualEntry.current = true;
                      type(true);
                      patch({ model: e.target.value, allowFrame: false });
                    }}
                  />
                </label>
              )}
              <button
                type="button"
                onClick={() => retry((n) => n + 1)}
                disabled={!canList || busy}
              >
                <RefreshCw />
                Refresh list
              </button>
              {!!list.length && (
                <button
                  type="button"
                  onClick={() => {
                    manualEntry.current = !manual;
                    type(!manual);
                    patch({ model: "", allowFrame: false });
                  }}
                >
                  {manual ? "Use list" : "Enter manually"}
                </button>
              )}
            </div>
            {notice && <small role="status">{notice}</small>}
            <label className="model-tick">
              <input
                type="checkbox"
                checked={form.allowFrame}
                onChange={(e) => patch({ allowFrame: e.target.checked })}
              />
              Allow selected still images
            </label>
            <small>
              Enable only for a model that understands images. You review each
              still before sending it. Paired apps need separate permission.
            </small>
          </>
        )}
        <label>
          Display name
          <input
            aria-label="Display name"
            autoComplete="off"
            maxLength={64}
            value={form.name}
            placeholder={automatic || "Defaults to the model ID"}
            onChange={(e) => patch({ name: e.target.value })}
          />
        </label>
        {new TextEncoder().encode(modelName).length > 64 && (
          <p role="alert">Choose a shorter display name.</p>
        )}
        {failed && <p role="alert">{failed}</p>}
        <div className="model-controls">
          <button
            type="submit"
            disabled={!valid || pending}
            className="primary"
          >
            <Check />
            Save model
          </button>
          <button type="button" onClick={cancel}>
            Cancel
          </button>
        </div>
      </fieldset>
    </form>
  );
}

export function Models() {
  const [catalogue, set] = useState<Catalogue>();
  const [original, open] = useState<Provider>();
  const [account, view] = useState<Exclude<Source, "local">>();
  const { ask } = useNav();
  const [busy, wait] = useState("");
  const [notice, note] = useState("");
  const [error, fail] = useState("");
  const [engine, detector] = useState("");
  useEffect(() => {
    let active = true;
    requestModels()
      .then((c) => {
        if (active) set(c);
      })
      .catch(() => {
        if (active) fail("Could not load AI Models. Try again.");
      });
    api("vision", { op: "status" })
      .then((s) => {
        if (active) detector(s.engine);
      })
      .catch(() => {
        if (active) detector("unknown");
      });
    return () => {
      active = false;
    };
  }, []);
  async function reload(message = "") {
    open(undefined);
    view(undefined);
    wait("loading");
    note("");
    fail("");
    try {
      set(await requestModels());
      note(message);
    } catch {
      fail("Could not load saved models. Reload the list.");
    } finally {
      wait("");
    }
  }
  async function assign(key: Activity, id: string) {
    const p = catalogue?.providers.find((x) => x.id === id);
    note("");
    fail("");
    wait(key);
    try {
      const data = await api("intelligence", {
        op: "choose",
        activity: key,
        provider: id,
        revision: p?.revision,
        modelRevision: catalogue?.defaults.revision,
      });
      set(data);
      note(
        (activities.find((task) => task.key === key)?.label || "Activity") +
          " · " +
          (p?.name || "Built-in engine") +
          " saved.",
      );
    } catch {
      fail(
        "This choice could not be saved. Reload the list and check the model’s permissions.",
      );
    } finally {
      wait("");
    }
  }
  async function manage(op: "forget" | "test", p: Provider) {
    if (
      op === "forget" &&
      !(await ask(
        "Remove “" + p.name + "”?",
        "Its activities will use the built-in engine. " +
          (p.source === "local"
            ? "The saved connection and any key for this model will be deleted."
            : "Your account will stay signed in."),
        "Remove model",
      ))
    )
      return;
    note("");
    fail("");
    wait(p.id);
    try {
      await api("intelligence", {
        op,
        ...connection(p),
        modelRevision: catalogue?.defaults.revision,
      });
      if (op === "forget")
        await reload(
          p.source === "local"
            ? "Model and saved key removed. Its activities now use the built-in engine."
            : "Model removed. Its activities now use the built-in engine. Manage your sign-in below.",
        );
      else note(p.name + " replied to the test greeting.");
    } catch {
      fail(
        op === "forget"
          ? "The saved model changed. Reload the list and try again."
          : "The model did not respond. Check its connection, sign-in and model ID. Local analysis continues.",
      );
    } finally {
      wait("");
    }
  }
  const providers = catalogue?.providers || [];
  const working = !!busy || !!original || !!account;
  const builtin = activities.filter(
    ({ key }) => !catalogue?.defaults[key],
  ).length;
  const add = () => {
    open(empty);
    note("");
    fail("");
  };
  return (
    <section className="ai-models" aria-label="AI Models">
      <div className="model-intro">
        <span className="model-icon">
          <Cpu />
        </span>
        <div>
          <h2>Built-in engine</h2>
          <p>
            Intelligence works without an extra AI model. KamiruCho detects
            activity, indexes recordings, searches past events and runs rules
            locally.
          </p>
          <p>
            An optional model can explain a search result or alert in more
            detail, or answer a question about a single image.
          </p>
          <div className="model-local">
            <span>
              <ShieldCheck />
              Local processing
            </span>
            {engine === "ready" ? (
              <span>Object detection ready</span>
            ) : (
              engine && <span>Check detector in Visual search</span>
            )}
            {catalogue && (
              <span>
                {builtin} of {activities.length} activities use the built-in
                engine
              </span>
            )}
          </div>
        </div>
        <button
          className="primary"
          disabled={!catalogue || working || providers.length >= 4}
          onClick={add}
        >
          <Plus />
          Add model
        </button>
      </div>
      {error && (
        <div className="model-controls">
          <p role="alert">{error}</p>
          <button disabled={!!busy} onClick={() => reload()}>
            Reload models
          </button>
        </div>
      )}
      {notice && (
        <p role="status" className="result-note">
          {notice}
        </p>
      )}
      {!catalogue && !error && <p role="status">Loading model choices…</p>}
      {catalogue && (
        <>
          {original && (
            <Editor
              original={original}
              revision={catalogue.defaults.revision}
              saved={(message) => void reload(message)}
              cancel={() => open(undefined)}
            />
          )}
          <div className="model-section">
            <h2>Model by activity</h2>
            <p>
              These choices apply to the dashboard. You review what to send
              first. Detection, indexing and rule checks always stay local.
            </p>
            {activities.map(({ key, label, description, icon: Icon }) => {
              const selected = currentModel(catalogue, key);
              const compatible = providers.filter(
                (p) => key !== "still" || p.allowFrame,
              );
              return (
                <div className="model-activity" key={key}>
                  <Icon aria-hidden="true" />
                  <div>
                    <label htmlFor={"use-" + key}>{label}</label>
                    <small>{description}</small>
                  </div>
                  <select
                    id={"use-" + key}
                    disabled={working}
                    value={selected?.id || ""}
                    onChange={(e) => assign(key, e.target.value)}
                  >
                    <option value="">Built-in engine</option>
                    {compatible.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name} · {sourceName(p.source)}
                      </option>
                    ))}
                  </select>
                </div>
              );
            })}
          </div>
          <div className="model-section">
            <div className="spread">
              <h2>
                Your models <small>{providers.length} of 4</small>
              </h2>
              <button
                disabled={working}
                onClick={() => reload("Model list refreshed.")}
              >
                <RefreshCw />
                Reload models
              </button>
            </div>
            {!providers.length ? (
              <p>
                No extra models connected. Add one above whenever you need it.
              </p>
            ) : (
              providers.map((p) => {
                const uses = activities
                  .filter((a) => catalogue.defaults[a.key] === p.id)
                  .map((a) => a.label);
                return (
                  <article key={p.id} className="saved-model">
                    <Server aria-hidden="true" />
                    <div>
                      <h3>{p.name}</h3>
                      <small>
                        {sourceName(p.source)}
                        {p.allowHttp ? " · Unencrypted HTTP" : ""} · {p.model} ·{" "}
                        {p.allowFrame ? "Text and stills" : "Text only"}
                      </small>
                      <small>
                        {uses.length
                          ? "Used for " + uses.join(", ")
                          : "Not assigned"}
                      </small>
                    </div>
                    <div className="model-controls">
                      <button
                        disabled={working}
                        onClick={() => manage("test", p)}
                      >
                        {busy === p.id ? "Waiting…" : "Send test greeting"}
                      </button>
                      <button
                        disabled={working}
                        onClick={() => {
                          open(p);
                          note("");
                          fail("");
                        }}
                      >
                        <Pencil />
                        Edit
                      </button>
                      <button
                        disabled={working}
                        onClick={() => manage("forget", p)}
                      >
                        <Trash2 />
                        Remove
                      </button>
                    </div>
                  </article>
                );
              })
            )}
            <small>
              Paired apps have separate permissions under Settings → Kamiru API.
              A dashboard choice never grants an app access.
            </small>
          </div>
          <div className="model-section">
            <h2>Cloud sign-ins</h2>
            <p>
              Optional for text explanations. Add a model above to sign in and
              choose a model in one step. Removing a model keeps its account
              connected. Manage sign-ins here.
            </p>
            {account ? (
              <>
                <ModelAccount
                  key={account}
                  source={account}
                  name={sourceName(account)}
                  disconnected={() =>
                    void reload(
                      sourceName(account) +
                        " signed out. Its saved models have been removed.",
                    )
                  }
                />
                <button
                  type="button"
                  disabled={!!busy}
                  onClick={() => view(undefined)}
                >
                  Close account
                </button>
              </>
            ) : (
              <div className="model-controls">
                {(["claude", "codex"] as const).map((s) => (
                  <button
                    key={s}
                    disabled={working}
                    onClick={() => {
                      view(s);
                      note("");
                      fail("");
                    }}
                  >
                    Manage {sourceName(s)}
                  </button>
                ))}
              </div>
            )}
          </div>
        </>
      )}
    </section>
  );
}
