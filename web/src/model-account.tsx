import { useNav } from "./navigation";
import { useEffect, useRef, useState } from "react";
import { ExternalLink, LogIn, LogOut, RefreshCw } from "lucide-react";
import { api } from "./live";

type AccountSource = "claude" | "codex";
type State = {
  installed: boolean;
  version?: string;
  signedIn?: boolean;
  models?: string[];
};
type Challenge = {
  url: string;
  ticket: string;
  code?: string;
  seconds: number;
};
type Props = {
  source: AccountSource;
  name: string;
  model?: string;
  choose?: (id: string) => void;
  ready?: (connected: boolean) => void;
  disconnected?: () => void;
};

function label(id: string) {
  if (id === "default") return "Account default";
  return id.startsWith("gpt-") ? id : id[0].toUpperCase() + id.slice(1);
}

export function ModelAccount({
  source,
  name,
  model,
  choose,
  ready,
  disconnected,
}: Props) {
  const [state, update] = useState<State>();
  const [flow, challenge] = useState<Challenge>();
  const [busy, wait] = useState("");
  const [message, tell] = useState("");
  const [error, fail] = useState("");
  const [code, write] = useState("");
  const [submitted, sent] = useState(false);
  const { ask } = useNav();
  const [remaining, left] = useState(0);
  const current = useRef(0);
  const ticket = useRef("");
  const service = source === "claude" ? "Claude" : "ChatGPT";
  const call = (op: string, extra: Record<string, string> = {}) =>
    api("intelligence", { op, source, ...extra });

  function abandon() {
    const previous = ticket.current;
    ticket.current = "";
    if (previous)
      void call("cancelLogin", { ticket: previous }).catch(() => {});
  }
  function reset() {
    write("");
    sent(false);
    challenge(undefined);
    wait("");
    tell("");
    fail("");
  }
  async function check(note = "") {
    const epoch = ++current.current;
    reset();
    ready?.(false);
    wait("Checking this installation…");
    try {
      const status: State = await call("account");
      if (epoch !== current.current) return;
      update(status);
      ready?.(!!status.signedIn);
      tell(status.signedIn ? note : "");
    } catch {
      if (epoch !== current.current) return;
      update(undefined);
      fail(
        "The account is busy or unavailable. Wait a moment and check again.",
      );
    } finally {
      if (epoch === current.current) wait("");
    }
  }
  useEffect(() => {
    void check();
    return () => {
      current.current++;
      abandon();
    };
  }, [source]);

  useEffect(() => {
    if (!flow) return;
    let finished = false;
    let timer: ReturnType<typeof setTimeout>;
    const until = Date.now() + flow.seconds * 1000;
    async function poll() {
      if (finished || !flow || flow.ticket !== ticket.current) return;
      const seconds = Math.ceil((until - Date.now()) / 1000);
      left(Math.max(seconds, 0));
      try {
        if (seconds <= 0) throw Error();
        const { status } = await call("loginState", { ticket: flow.ticket });
        if (finished || flow.ticket !== ticket.current) return;
        if (status === "pending") {
          timer = setTimeout(poll, 1200);
          return;
        }
        if (status === "complete") {
          ticket.current = "";
          await check("Sign-in complete.");
          return;
        }
        throw Error();
      } catch {
        if (finished || flow.ticket !== ticket.current) return;
        current.current++;
        abandon();
        reset();
        fail(
          "Sign-in ended or the code expired. Check the account before trying again.",
        );
      }
    }
    timer = setTimeout(poll, 1200);
    return () => {
      finished = true;
      clearTimeout(timer);
    };
  }, [flow]);

  async function start() {
    const epoch = ++current.current;
    reset();
    wait("Requesting a sign-in link…");
    try {
      const result: Challenge = await call("signIn");
      if (epoch !== current.current) {
        void call("cancelLogin", { ticket: result.ticket }).catch(() => {});
        return;
      }
      const link = new URL(result.url);
      if (
        source === "codex"
          ? result.url !== "https://auth.openai.com/codex/device" ||
            !result.code
          : link.origin !== "https://claude.ai" ||
            link.pathname !== "/oauth/authorize" ||
            link.username ||
            link.password
      )
        throw Error();
      ticket.current = result.ticket;
      left(result.seconds);
      challenge(result);
    } catch {
      if (epoch === current.current)
        fail(
          "Could not start sign-in. Check internet access and the account status, then try again.",
        );
    } finally {
      if (epoch === current.current) wait("");
    }
  }

  async function submit() {
    if (!flow || !code.trim() || busy || submitted) return;
    const epoch = current.current;
    write("");
    wait("Verifying…");
    fail("");
    try {
      await call("submitLogin", { ticket: flow.ticket, text: code.trim() });
      if (epoch === current.current) sent(true);
    } catch {
      if (epoch === current.current)
        fail(
          "The code was not accepted. Check that you copied the whole code.",
        );
    } finally {
      if (epoch === current.current) wait("");
    }
  }

  async function disconnect() {
    if (
      !(await ask(
        "Sign out of " + name + "?",
        "This signs out the account here and removes its saved models for all administrators. Affected activities will use the built-in engine.",
        "Sign out and remove models",
      ))
    )
      return;
    const epoch = ++current.current;
    reset();
    wait("Signing out…");
    try {
      await call("signOut");
      if (epoch === current.current) disconnected?.();
    } catch {
      if (epoch === current.current)
        fail("Sign-out could not be verified. Check the account again.");
    } finally {
      if (epoch === current.current) wait("");
    }
  }

  return (
    <section aria-label={name + " account"} className="model-account">
      <div className="spread">
        <h3>{name}</h3>
        {state?.installed && (
          <small>
            {state.version} · {state.signedIn ? "Signed in" : "Signed out"}
          </small>
        )}
      </div>
      <p>
        This installation uses a separate {service} sign-in. No API key is
        needed. Administrators can send text they review. Images, clips and
        audio stay out of this connection. Your plan and usage limits apply.
      </p>
      {state && !state.installed && (
        <p role="alert">
          Run <code>./kamirucho.sh --prepare {source}</code> on the host to
          install or verify the supported CLI, then check again.
        </p>
      )}
      {state?.installed && model && choose && (
        <label>
          Model
          <select
            aria-label="Model"
            value={model}
            disabled={!!busy || !!flow}
            onChange={(e) => choose(e.target.value)}
          >
            {!state.models?.includes(model) && (
              <option value={model} disabled>
                {model} · Unavailable
              </option>
            )}
            {state.models?.map((id) => (
              <option key={id} value={id}>
                {label(id)}
              </option>
            ))}
          </select>
          <small>
            {source === "codex"
              ? "Model names come from the installed Codex catalog."
              : "Claude Code chooses the current version of each model family."}{" "}
            Availability depends on your account.
          </small>
        </label>
      )}
      {flow ? (
        <div className="model-auth">
          <p>
            Open {service} in a new tab and sign in there.
            {flow.code
              ? " Enter this one-time code only on the OpenAI page."
              : " Copy the authorization code back here."}
          </p>
          <div className="model-controls">
            <a
              href={flow.url}
              target="_blank"
              rel="noopener noreferrer"
              referrerPolicy="no-referrer"
            >
              Open {service} <ExternalLink />
            </a>
            {flow.code && <code>{flow.code}</code>}
          </div>
          {!flow.code && !submitted && (
            <div className="model-picker">
              <label>
                Authorization code
                <input
                  type="password"
                  autoComplete="off"
                  spellCheck={false}
                  maxLength={2048}
                  value={code}
                  onChange={(e) => write(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      void submit();
                    }
                  }}
                />
              </label>
              <button
                type="button"
                disabled={!code.trim() || !!busy}
                onClick={submit}
              >
                Finish sign-in
              </button>
            </div>
          )}
          <div className="model-controls">
            <small>
              {submitted ? "Checking code" : "Waiting for approval"} ·{" "}
              {Math.floor(remaining / 60)}:
              {String(remaining % 60).padStart(2, "0")} left
            </small>
            <button
              type="button"
              onClick={() => {
                current.current++;
                abandon();
                reset();
                tell("Sign-in cancelled.");
              }}
            >
              Cancel sign-in
            </button>
          </div>
        </div>
      ) : (
        <>
          {source === "codex" && state?.installed && !state.signedIn && (
            <small>
              Device code sign-in may need to be enabled in ChatGPT security
              settings first.
            </small>
          )}
          <div className="model-controls">
            {state?.installed && !state.signedIn && (
              <button type="button" disabled={!!busy} onClick={start}>
                <LogIn /> Sign in with {service}
              </button>
            )}
            {state?.signedIn && disconnected && (
              <button type="button" disabled={!!busy} onClick={disconnect}>
                <LogOut /> Sign out
              </button>
            )}
            <button type="button" disabled={!!busy} onClick={() => check()}>
              <RefreshCw /> Check again
            </button>
          </div>
        </>
      )}
      {(busy || message) && <small role="status">{busy || message}</small>}
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
