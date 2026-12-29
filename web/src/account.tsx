import { InfoTip, useNav } from "./navigation";
import { useState, useEffect } from "react";
import { KeyRound, LogOut, X, Monitor } from "lucide-react";
import { api } from "./live";

export type SessionPolicy = { hours: number; trustedDays: number };
export function hoursLabel(hours: number) {
  return hours === 1 ? "1 hour" : hours + " hours";
}

function SignInDuration({ trusted, reload }: { trusted: boolean; reload: () => Promise<void> }) {
  const { ask } = useNav();
  const [saved, save] = useState<SessionPolicy>();
  const [value, edit] = useState<SessionPolicy>();
  const [busy, work] = useState(false);
  const [error, fail] = useState("");
  const [notice, show] = useState("");
  useEffect(() => {
    api("session-policy").then(result => {
      save(result);
      edit(result);
    }).catch(() => fail("Could not load sign-in durations. Reopen My account to try again."));
  }, []);
  if (!value || !saved) return error ? <p role="alert">{error}</p> : null;
  const changed = saved.hours !== value.hours || saved.trustedDays !== value.trustedDays;
  const disabling = saved.trustedDays > 0 && !value.trustedDays;
  const select = (next: SessionPolicy) => {
    fail("");
    show("");
    edit(next);
  };
  return (
    <form onSubmit={async event => {
      event.preventDefault();
      if (busy || !changed) return;
      if (disabling && !await ask(
        "Sign out all trusted browsers?",
        "This removes saved sign-ins for every account on this server." +
          (trusted ? " You’ll also need to sign in again on this browser." : " Your current sign-in will stay active."),
        "Turn off and sign out",
      )) return;
      work(true);
      fail("");
      try {
        await api("session-policy", value);
        if (disabling && trusted) return location.reload();
        save(value);
        if (disabling) await reload();
        show(disabling ? "Saved. All trusted browsers are signed out." : "Saved. New durations apply at the next sign-in.");
      } catch {
        fail("Could not save sign-in durations. Check the connection and try again.");
      } finally {
        work(false);
      }
    }}>
      <fieldset className="session-policy">
        <legend>Sign-in duration</legend>
        <p>For all accounts on this server. Changes apply at the next sign-in.</p>
        <div className="duration-fields" data-help-group="below">
          <div>
            <div className="row">
              <label htmlFor="standard-hours">Standard sign-in</label>
              <InfoTip label="Standard sign-in">The clock starts when you sign in. Watching live video does not extend the time. A KamiruCho restart ends this sign-in.</InfoTip>
            </div>
            <select id="standard-hours" value={value.hours} disabled={busy}
              onChange={e => select({ ...value, hours: Number(e.target.value) })}>
              {[1, 4, 8, 12, 24, 48, 72].map(hours => <option value={hours} key={hours}>{hoursLabel(hours)}</option>)}
            </select>
          </div>
          <div>
            <div className="row">
              <label htmlFor="trusted-days">Trusted browsers</label>
              <InfoTip label="Trusted browsers">Sets how long “Keep me signed in” lasts, even after a restart. Turning it off signs out all trusted browsers as soon as you save.</InfoTip>
            </div>
            <select id="trusted-days" value={value.trustedDays} disabled={busy}
              onChange={e => select({ ...value, trustedDays: Number(e.target.value) })}>
              {[0, 7, 30, 90].map(days => <option value={days} key={days}>{days ? days + " days" : "Off"}</option>)}
            </select>
          </div>
        </div>
        {disabling && <p role="alert">Saving signs out every trusted browser immediately{trusted ? ", including this one" : ""}.</p>}
        <div className="duration-save">
          <button className="primary" type="submit" disabled={busy || !changed}>Save durations</button>
          {notice && <small role="status">{notice}</small>}
          {error && <small role="alert">{error}</small>}
        </div>
      </fieldset>
    </form>
  );
}

function localTime(seconds: number) {
  return new Date(seconds * 1000).toLocaleString(undefined, {dateStyle:"medium", timeStyle:"short"});
}

type Login = { id: string; remaining: number; current: boolean; trusted: boolean; issued: number; expires: number };

export function Account({ close, name, admin }: { close: () => void; name: string; admin: boolean }) {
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
        {admin && sessions.length > 0 && <SignInDuration trusted={sessions.some(s => s.current && s.trusted)} reload={check} />}
        <h3>Signed-in sessions</h3>
        {sessions.map((v) => (
          <div key={v.id} className="session-row">
            <Monitor aria-hidden />
            <div>
              <b>{v.current ? "This session" : "Other session"}</b>
              <span>{v.trusted ? "Trusted browser" : "Standard sign-in"}</span>
              <small>Signed in {localTime(v.issued)} · Expires {localTime(v.expires)}</small>
            </div>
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
