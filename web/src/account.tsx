import { useNav } from "./navigation";
import { useState, useEffect } from "react";
import { KeyRound, LogOut, X, Monitor } from "lucide-react";
import { api } from "./live";

type Login = { id: string; remaining: number; current: boolean };
export function Account({ close, name }: { close: () => void; name: string }) {
  const { ask } = useNav();
  const [sessions, update] = useState<Login[]>([]),
    [error, fail] = useState(""),
    [busy, work] = useState(false);
  async function check() {
    try {
      update((await api("account")).sessions);
    } catch {
      fail("Could not read active sessions.");
    }
  }
  useEffect(() => {
    void check();
  }, []);
  async function revoke(id: string) {
    if (
      !(await ask(
        "Sign out this session?",
        "That browser will lose camera access until it signs in again. This session stays open.",
        "Sign out session",
      ))
    )
      return;
    fail("");
    work(true);
    try {
      await api("account", { revoke: id });
      await check();
    } catch {
      fail("Could not close the session. Refresh and try again.");
    } finally {
      work(false);
    }
  }
  async function change(e: React.FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const data = new FormData(e.currentTarget),
      current = data.get("current"),
      next = data.get("next");
    if (current === next) {
      fail("Choose a different passphrase.");
      return;
    }
    if (next !== data.get("repeat")) {
      fail("The new entries do not match.");
      return;
    }
    if (
      !(await ask(
        "Change your passphrase?",
        "This signs you out on every device, including this one. Use your new passphrase to sign back in.",
        "Change and sign out",
      ))
    )
      return;
    fail("");
    work(true);
    try {
      await api("account", { current, next });
      location.reload();
    } catch {
      fail("Could not save. Check your current passphrase and try again.");
      work(false);
    }
  }
  return (
    <section className="plugins account-pane" aria-label="My account">
      <section className="plugbody">
        <div className="spread">
          <h2>My account · {name}</h2>
          <button title="Close account" onClick={close}>
            <X />
          </button>
        </div>
        <h3>Signed-in sessions</h3>
        {sessions.map((v) => (
          <div key={v.id} className="plugline">
            <Monitor />
            <b>{v.current ? "This session" : "Other session"}</b>
            <small>Expires in {Math.ceil(v.remaining / 60)} minutes</small>
            {!v.current && (
              <button disabled={busy} onClick={() => revoke(v.id)}>
                <LogOut />
                Sign out session
              </button>
            )}
          </div>
        ))}
        <form onSubmit={change}>
          <fieldset disabled={busy}>
            <legend>Change passphrase</legend>
            <input autoComplete="username" readOnly hidden value={name} />
            <label>
              Current passphrase
              <input
                name="current"
                type="password"
                required
                maxLength={256}
                autoComplete="current-password"
              />
            </label>
            <label>
              New passphrase · 12 characters or more
              <input
                name="next"
                type="password"
                required
                minLength={12}
                maxLength={256}
                autoComplete="new-password"
              />
            </label>
            <label>
              Confirm new passphrase
              <input
                name="repeat"
                type="password"
                required
                minLength={12}
                maxLength={256}
                autoComplete="new-password"
              />
            </label>
            <p>Saving signs you out on every device.</p>
            <button disabled={busy} className="primary">
              <KeyRound />
              Save and sign out
            </button>
          </fieldset>
        </form>
        {error && <p role="alert">{error}</p>}
      </section>
    </section>
  );
}

type Event = { id: number; at: number; action: string; detail: string };
export function Audit() {
  const [entries, list] = useState<Event[]>([]),
    [filter, search] = useState(""),
    [missed, set] = useState(0),
    [error, fail] = useState("");
  async function load() {
    try {
      const result = await api("audit");
      list(result.entries);
      set(result.missed);
      fail("");
    } catch {
      fail("Could not read the local audit.");
    }
  }
  return (
    <details
      className="audit"
      onToggle={(e) => {
        if (e.currentTarget.open) load();
      }}
    >
      <summary>Recent activity</summary>
      <p>
        Latest 200 local events. These entries stay out of the diagnostics
        download.
      </p>
      <div className="filters">
        <input
          type="search"
          aria-label="Filter activity"
          value={filter}
          placeholder="Filter actions"
          onChange={(e) => search(e.target.value)}
        />
        <button onClick={load}>Refresh activity</button>
      </div>
      {error && <p role="alert">{error}</p>}
      {missed > 0 && (
        <p role="alert">{missed} audit entries could not be stored.</p>
      )}
      <div className="audit-rows">
        {entries
          .filter((item) =>
            (item.action + " " + item.detail)
              .toLowerCase()
              .includes(filter.trim().toLowerCase()),
          )
          .map((item) => (
            <div key={item.id}>
              <time>{new Date(item.at * 1000).toLocaleString()}</time>
              <b>{item.action}</b>
              <small>{item.detail}</small>
            </div>
          ))}
      </div>
    </details>
  );
}
