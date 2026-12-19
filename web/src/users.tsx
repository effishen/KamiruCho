import { KamiruIcon } from "./brand";
import { useNav } from "./navigation";
import { useState, useEffect } from "react";
import { X, UserPlus, Trash2, Check } from "lucide-react";
import { api, type Cam } from "./live";

type Grant = Record<(typeof actions)[number], boolean> & {
  pan_until?: number | null;
  preset_ids?: string[];
};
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
  const { ask } = useNav();
  const [users, list] = useState<Viewer[]>([]);
  const [user, edit] = useState<Viewer>();
  const [error, fail] = useState("");
  const [busy, wait] = useState(false);
  function countViews(viewer: Viewer) {
    const n = Object.values(viewer.grants).filter((g) => g.view).length;
    return n + (n === 1 ? " camera" : " cameras");
  }
  function refresh() {
    api("users")
      .then(list)
      .catch(() => fail("Unable to load accounts"));
  }
  useEffect(refresh, []);
  function update(id: string, k: (typeof actions)[number], checked: boolean) {
    if (!user) return;
    const grant = { ...off, ...user.grants[id], [k]: checked };
    if (!grant.view) grant.pan = grant.speak = false;
    if (!grant.pan) {
      grant.pan_until = null;
      grant.preset_ids = [];
    }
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
    <div className="settings-pane">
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
                <small>{countViews(v)}</small>
                <button onClick={() => edit(v)}>Edit</button>
              </div>
            ))}
            <div className="api-user-actions">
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
            </div>
          </>
        ) : (
          <form
            onSubmit={async (e) => {
              e.preventDefault();
              const data = Object.fromEntries(new FormData(e.currentTarget));
              if (
                !user.name &&
                users.some((v) => v.name === String(data.name).toLowerCase())
              ) {
                fail("This name is already taken.");
                return;
              }
              if (
                user.name &&
                !(await ask(
                  "Change access for “" + user.name + "”?",
                  "This signs the viewer out on all devices. When they sign back in, only the selected camera permissions will apply." +
                    (data.secret ? " They will need the new passphrase." : ""),
                  "Change access",
                ))
              )
                return;
              await submit({
                ...data,
                grants: user.grants,
                create: !user.name,
              });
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
                      <td>
                        <KamiruIcon /> {c.name}
                      </td>
                      {actions.map((k) => (
                        <td key={k}>
                          <input
                            type="checkbox"
                            aria-label={c.name + " " + k}
                            checked={!!user.grants[c.id]?.[k]}
                            disabled={
                              (k === "view" && !!c.removed) ||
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
            {cams
              .filter((c) => user.grants[c.id]?.pan && c.ptz)
              .map((c) => (
                <MovementLimits
                  key={c.id}
                  cam={c}
                  grant={user.grants[c.id]}
                  update={(g) =>
                    edit({ ...user, grants: { ...user.grants, [c.id]: g } })
                  }
                />
              ))}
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
                  onClick={async () => {
                    if (
                      await ask(
                        "Remove “" + user.name + "”?",
                        "This signs the viewer out, removes their camera access and deletes their saved layouts.",
                        "Remove viewer",
                      )
                    )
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

function MovementLimits({
  cam,
  grant,
  update,
}: {
  cam: Cam;
  grant: Grant;
  update: (grant: Grant) => void;
}) {
  const [presets, set] = useState<{ name: string; id: string }[]>(),
    [error, warn] = useState(false);
  const allowed = grant.preset_ids || [];
  // Keep a restricted grant restricted even if every old direction is gone.
  // Discard retired IDs only when an administrator chooses current positions.
  const available = presets
    ? allowed.filter((id) => presets.some((p) => p.id === id))
    : allowed;
  const expiry = grant.pan_until ? new Date(grant.pan_until * 1000) : null;
  return (
    <details
      className="finder"
      onToggle={async (e) => {
        if (e.currentTarget.open && !presets) {
          try {
            const res = await api("positions/" + cam.id + "?saved=true");
            set(res.presets);
            warn(false);
          } catch {
            warn(true);
          }
        }
      }}
    >
      <summary>
        Move · {cam.name} ·{" "}
        {!allowed.length
          ? "Free movement"
          : !available.length
            ? "No available presets"
            : available.length === 1
              ? "1 allowed preset"
              : available.length + " allowed presets"}
        {expiry ? " · until " + expiry.toLocaleString() : ""}
      </summary>
      <p>
        Clear the expiry to allow movement at any time. Times use this browser’s
        time zone.
      </p>
      <label>
        Move until
        <input
          type="datetime-local"
          max="9999-12-31T23:59"
          value={
            expiry
              ? new Date(expiry.getTime() - expiry.getTimezoneOffset() * 60000)
                  .toISOString()
                  .slice(0, 16)
              : ""
          }
          onChange={(e) =>
            update({
              ...grant,
              pan_until: e.target.value
                ? Math.floor(new Date(e.target.value).getTime() / 1000)
                : null,
            })
          }
        />
      </label>
      {error && (
        <p role="alert">
          Could not load camera positions. Existing limits still apply.
        </p>
      )}
      {(!!presets?.length || allowed.length > 0) && (
        <>
          <p>
            Select a saved position to restrict this viewer to KamiruCho
            presets. Changing a preset’s direction requires fresh approval.
          </p>
          <label className="row">
            <input
              type="radio"
              name={"unlimited-" + cam.id}
              checked={!allowed.length}
              onChange={() => update({ ...grant, preset_ids: [] })}
            />{" "}
            Free movement
          </label>
          {presets?.map((p) => (
            <label className="row" key={p.id}>
              <input
                type="checkbox"
                checked={allowed.includes(p.id)}
                disabled={available.length === 1 && available.includes(p.id)}
                onChange={(e) =>
                  update({
                    ...grant,
                    preset_ids: e.target.checked
                      ? [...available, p.id]
                      : available.filter((k) => k !== p.id),
                  })
                }
              />
              {p.name}
            </label>
          ))}
          {available.length !== allowed.length && (
            <small>
              A previously allowed preset was removed or overwritten. Select a
              current preset to grant access to it.
            </small>
          )}
        </>
      )}
    </details>
  );
}
