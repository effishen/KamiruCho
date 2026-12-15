import { useState, useEffect } from "react";
import { X, UserPlus, Trash2, Check } from "lucide-react";
import { api, type Cam } from "./live";

type Grant = Record<(typeof actions)[number], boolean>;
type Viewer = { name: string; grants: Record<string, Grant> };
const off = {
  view: false,
  listen: false,
  pan: false,
  speak: false,
  history: false,
  export: false,
  delete: false,
};
const actions = [
  "view",
  "listen",
  "pan",
  "speak",
  "history",
  "export",
  "delete",
] as const;
export function Users({ cams, close }: { cams: Cam[]; close: () => void }) {
  const [users, list] = useState<Viewer[]>([]);
  const [user, edit] = useState<Viewer>();
  const [error, fail] = useState("");
  const [busy, wait] = useState(false);
  function refresh() {
    api("users")
      .then(list)
      .catch(() => fail("Unable to load accounts"));
  }
  useEffect(refresh, []);
  function update(id: string, k: keyof Grant, checked: boolean) {
    if (!user) return;
    const grant = { ...off, ...user.grants[id], [k]: checked };
    if (!grant.view) grant.pan = grant.speak = false;
    if (!grant.history) grant.export = grant.delete = false;
    if (!grant.history && !grant.view) grant.listen = false;
    edit({ ...user, grants: { ...user.grants, [id]: grant } });
  }
  async function submit(data: object) {
    wait(true);
    fail("");
    try {
      await api("users", data);
      edit(undefined);
      refresh();
    } catch {
      fail("Check the account name, password length and permissions.");
    } finally {
      wait(false);
    }
  }
  return (
    <div className="shade">
      <section className="card accounts">
        <div className="spread">
          <h2>{!user ? "Users" : user.name ? "Edit viewer" : "New viewer"}</h2>
          <button title="Close" onClick={close}>
            <X />
          </button>
        </div>
        {error && <p role="alert">{error}</p>}
        {!user ? (
          <>
            <div className="device">
              <b>admin</b>
              <small>Administrator · all cameras</small>
            </div>
            {users.map((v) => (
              <div key={v.name} className="device">
                <b>{v.name}</b>
                <small>
                  {Object.values(v.grants).filter((g) => g.view).length} cameras
                </small>
                <button onClick={() => edit(v)}>Edit</button>
              </div>
            ))}
            <button
              className="primary"
              onClick={() => {
                edit({ name: "", grants: {} });
                fail("");
              }}
            >
              <UserPlus />
              Add viewer
            </button>
          </>
        ) : (
          <form
            onSubmit={(e) => {
              e.preventDefault();
              const data = Object.fromEntries(new FormData(e.currentTarget));
              if (
                !user.name &&
                users.some((v) => v.name === String(data.name).toLowerCase())
              ) {
                fail("This name is already taken.");
                return;
              }
              submit({ ...data, grants: user.grants, create: !user.name });
            }}
          >
            <p>Changes sign this viewer out of active sessions.</p>
            <label>
              Username
              <input
                required
                name="name"
                autoComplete="off"
                maxLength={48}
                defaultValue={user.name}
                readOnly={!!user.name}
                pattern="[A-Za-z0-9_.\-]+"
              />
            </label>
            <label>
              {user.name
                ? "New password (leave blank to keep)"
                : "Password (12 or more characters)"}
              <input
                name="secret"
                minLength={12}
                maxLength={256}
                required={!user.name}
                autoComplete="new-password"
                type="password"
              />
            </label>
            <div className="grant-scroll">
              <table>
                <thead>
                  <tr>
                    <th>Kamiru</th>
                    <th>View</th>
                    <th>Listen</th>
                    <th>Move</th>
                    <th>Speak</th>
                    <th>History</th>
                    <th>Export</th>
                    <th>Delete</th>
                  </tr>
                </thead>
                <tbody>
                  {cams.map((c) => (
                    <tr key={c.id}>
                      <td>{c.name}</td>
                      {actions.map((k) => (
                        <td key={k}>
                          <input
                            type="checkbox"
                            aria-label={c.name + " " + k}
                            checked={!!user.grants[c.id]?.[k]}
                            disabled={
                              (k === "pan" &&
                                (!user.grants[c.id]?.view || !c.ptz)) ||
                              (k === "speak" && !user.grants[c.id]?.view) ||
                              (k === "listen" &&
                                !user.grants[c.id]?.view &&
                                !user.grants[c.id]?.history) ||
                              ((k === "export" || k === "delete") &&
                                !user.grants[c.id]?.history)
                            }
                            onChange={(e) => update(c.id, k, e.target.checked)}
                          />
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <small>
              Viewers can save their own layouts and take snapshots of permitted
              feeds. History grants playback. Export grants file downloads and
              signed evidence. Delete applies only to unprotected local clips.
              Speak also needs a compatible driver.
            </small>
            <button disabled={busy} className="primary">
              <Check />
              Save access
            </button>
            <div className="spread">
              <button
                type="button"
                onClick={() => {
                  edit(undefined);
                  fail("");
                }}
              >
                Cancel
              </button>
              {user.name && (
                <button
                  disabled={busy}
                  type="button"
                  onClick={() => {
                    if (confirm("Remove this viewer and their saved layout?"))
                      submit({ name: user.name, remove: true });
                  }}
                >
                  <Trash2 />
                  Remove viewer
                </button>
              )}
            </div>
          </form>
        )}
      </section>
    </div>
  );
}
