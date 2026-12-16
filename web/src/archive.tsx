import { useNav } from "./navigation";
import { useState } from "react";
import {
  Check,
  FolderPlus,
  HardDrive,
  Network,
  Settings2,
  X,
} from "lucide-react";
import { api } from "./live";

const labels = {
  local: "Local folder",
  smb: "SMB / Samba",
  nfs: "NFS",
  other: "SSHFS or other mounted share",
  grant: "Operator-provided folder",
};
type Kind = keyof typeof labels;
type Destination = { kind: Kind; path: string };
export type ArchiveInfo = {
  active: Destination | null;
  local: string | null;
  operator: boolean;
};
type Test = { sameDevice: boolean; freeBytes: number };
export function ArchiveEditor({
  info,
  paired,
  copying,
  onChange,
}: {
  info: ArchiveInfo;
  paired: boolean;
  copying: boolean;
  onChange: (removed: boolean) => Promise<void>;
}) {
  const { ask } = useNav();
  const [open, show] = useState(false);
  const [kind, setKind] = useState<Kind>("local");
  const [path, setPath] = useState("");
  const [busy, work] = useState(false);
  const [checked, result] = useState<Test>();
  const [error, fail] = useState("");
  const [notice, tell] = useState("");
  const active = info.active;
  const reset = () => {
    result(undefined);
    fail("");
    tell("");
  };
  const change = (v: Kind, p?: string) => {
    setKind(v);
    setPath(p ?? (v === "local" ? info.local || "" : ""));
    reset();
  };
  const value = path.trim().replace(/\/+$/, "");
  const valid =
    kind === "grant" ||
    (!!value &&
      value.startsWith("/") &&
      !value.includes("://") &&
      !value.includes("@"));
  async function run(op: "probe" | "locate" | "forget") {
    if (
      op === "forget" &&
      !(await ask(
        "Remove archive location?",
        "Disconnect this folder from KamiruCho. Existing files stay in place. To copy new recordings, select a location again.",
        "Remove location",
      ))
    )
      return;
    work(true);
    reset();
    try {
      const data = await api("recordings", {
        op,
        location: { kind, path: value },
      });
      if (op === "probe") {
        result(data);
      } else {
        await onChange(op === "forget");
        show(false);
        tell(
          op === "forget"
            ? "Location removed. Files are unchanged."
            : "Location saved. Select Copy to archive and apply the recording settings to start copying.",
        );
      }
    } catch {
      fail(
        op === "forget"
          ? "Stop copying first. A paired folder must stay connected to its catalogue."
          : "Could not verify the folder. Check the mount type, write access and free space. Use an empty folder, or reconnect the original paired archive.",
      );
    } finally {
      work(false);
    }
  }
  return (
    <section className="archive-editor" aria-label="Archive location">
      <div className="plugline">
        {active && active.kind !== "local" ? <Network /> : <HardDrive />}
        <div className="foldername">
          <b>{active ? labels[active.kind] : "No archive location"}</b>
          {active && (
            <small>
              {active.path || "Granted by the launcher"} ·{" "}
              {paired ? "Paired" : "Ready to pair"}
            </small>
          )}
        </div>
        <button
          disabled={busy}
          onClick={() => {
            if (!open) change(active?.kind || "local", active?.path);
            show(!open);
          }}
        >
          {open ? (
            <>
              <X />
              Close
            </>
          ) : active ? (
            <>
              <Settings2 />
              Manage
            </>
          ) : (
            <>
              <FolderPlus />
              Add archive location
            </>
          )}
        </button>
      </div>
      {notice && (
        <p className="trust" role="status">
          <Check />
          {notice}
        </p>
      )}
      {open && (
        <div className="location-form">
          <label>
            Storage type
            <select
              disabled={busy || copying}
              value={kind}
              onChange={(e) => change(e.target.value as Kind)}
            >
              {(Object.keys(labels) as Kind[])
                .filter((v) => v !== "grant" || info.operator)
                .map((v) => (
                  <option key={v} value={v}>
                    {labels[v]}
                  </option>
                ))}
            </select>
          </label>
          {kind !== "grant" && (
            <label>
              Folder on the KamiruCho server
              <input
                autoComplete="off"
                type="text"
                spellCheck={false}
                placeholder={
                  kind === "local"
                    ? info.local || "/mnt/disk/archive"
                    : "/mnt/share/archive"
                }
                maxLength={1024}
                value={path}
                disabled={busy || copying}
                onChange={(e) => {
                  setPath(e.target.value);
                  reset();
                }}
              />
            </label>
          )}
          {kind === "local" ? (
            <small>
              Use the suggested folder or an existing directory on a mounted
              disk under /mnt or /media.
            </small>
          ) : (
            kind !== "grant" && (
              <small>
                Mount the share on Ubuntu first, under /mnt or /media. Give the
                KamiruCho service user read and write access. Enter the Linux
                path here. Keep NAS credentials on the host.
              </small>
            )
          )}
          {paired ? (
            <small>
              To move an archive, stop copying and transfer the complete folder,
              including hidden files. Select the new path to reconnect it.
            </small>
          ) : (
            <small>
              Use a dedicated empty folder. Testing writes and removes a small
              random file. No recordings are copied.
            </small>
          )}
          {copying && (
            <small>Stop archive copying before changing the folder.</small>
          )}
          {busy && <small role="status">Checking storage…</small>}
          {checked && (
            <div role="status">
              <p className="trust">
                <Check />
                Verified · {(checked.freeBytes / 1e9).toFixed(1)} GB free
              </p>
              {checked.sameDevice && (
                <p>
                  This folder shares disk space with recent clips. Moving a clip
                  here won’t free space on this disk.
                </p>
              )}
            </div>
          )}
          {error && <p role="alert">{error}</p>}
          <div className="plugactions">
            <button disabled={!valid || busy} onClick={() => run("probe")}>
              Test location
            </button>
            {!copying && (
              <button
                className="primary"
                disabled={busy || !checked}
                onClick={() => run("locate")}
              >
                Save location
              </button>
            )}
            {active && !paired && !copying && (
              <button disabled={busy} onClick={() => run("forget")}>
                Remove location
              </button>
            )}
          </div>
        </div>
      )}
    </section>
  );
}
