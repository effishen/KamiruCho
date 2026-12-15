import { useState, useEffect } from "react";
import { X, UserPlus, Trash2, Check } from "lucide-react";
import { api, type Cam } from "./live";

type Grant = { view: boolean; listen: boolean; pan: boolean };
type Viewer = { name: string; grants: Record<string, Grant> };
const off = { view: false, listen: false, pan: false };
const actions = ["view", "listen", "pan"] as const;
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
    const grant =
      k === "view" && !checked
        ? off
        : { ...(user.grants[id] || off), [k]: checked };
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
            <table>
              <thead>
                <tr>
                  <th>Kamiru</th>
                  <th>View</th>
                  <th>Listen</th>
                  <th>Move</th>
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
                            k !== "view" &&
                            (!user.grants[c.id]?.view ||
                              (k === "pan" && !c.ptz))
                          }
                          onChange={(e) => update(c.id, k, e.target.checked)}
                        />
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
            <small>
              Viewers can save their own layouts and take snapshots of permitted
              feeds.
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
