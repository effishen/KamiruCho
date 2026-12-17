import { useEffect, useRef, useState } from "react";
import { RefreshCw } from "lucide-react";
import { api, type Cam } from "./live";
import { Device } from "./tapo";
import { Imaging } from "./imaging";
import { useNav } from "./navigation";

type Value = string | number;
type Entry = {
  desired: Value;
  observed: Value | null;
  checked: number | null;
  state: string;
  revision: string;
};
type Fields = Record<string, Entry>;
const names: Record<string, string> = {
  "tapo.indicator": "Status light",
  "tapo.night": "Infrared",
  "tapo.tracking": "Tracking",
  "image.ColorSaturation": "Saturation",
};
const reason: Record<string, string> = {
  synced: "Verified",
  pending: "Awaiting confirmation",
  access: "Sign in to KamiruCho again",
  deferred: "Check the previous setting before retrying",
  different: "Values differ",
  unavailable: "Camera did not report this setting",
  unsupported: "No longer supported by the camera",
  trust: "Verify certificate and settings access",
  permission: "Check driver assignment and permission to edit",
  changed: "Check camera state, privacy or firmware",
  unconfirmed: "No confirmation from camera",
  busy: "Camera busy. Try again later.",
};
export function CameraSettings({
  camera,
  revision,
  changed,
  drivers,
}: {
  camera: Cam;
  revision: number;
  changed: () => void;
  drivers?: () => void;
}) {
  const [fields, show] = useState<Fields>({});
  const [busy, wait] = useState(false),
    [failure, fail] = useState(false);
  const [tapo, assign] = useState(false);
  const [driverRevision, reload] = useState(0);
  const { ask, targets } = useNav();
  const target = targets.cameras;
  const driver = useRef<HTMLDetailsElement>(null);
  const reveal =
    target?.camera === camera.id && target?.driver === "effishen.tapo";
  useEffect(() => {
    if (reveal && tapo && driver.current) {
      driver.current.open = true;
      driver.current.scrollIntoView({ block: "start" });
    }
  }, [reveal, tapo]);
  const path = "device/" + camera.id + "/preferences";
  useEffect(() => {
    let active = true;
    api("extensions")
      .then((v) => {
        if (active)
          assign(
            v.installed.some(
              (s: {
                enabled: boolean;
                selection: { cameras: string[] };
                pack: { manifest: { id: string } };
                worker: unknown;
              }) =>
                s.enabled &&
                s.worker &&
                s.pack.manifest.id === "effishen.tapo" &&
                s.selection.cameras.includes(camera.id),
            ),
          );
      })
      .catch(() => {
        if (active) assign(false);
      });
    return () => {
      active = false;
    };
  }, [camera.id, revision]);
  useEffect(() => {
    if (busy) return;
    let active = true,
      timer = 0,
      attempts = 0;
    async function read() {
      try {
        const data: { fields: Fields } = await api(path, { action: "status" });
        if (!active) return;
        show(data.fields);
        fail(false);
        if (
          Object.values(data.fields).some((e) => e.state === "pending") &&
          attempts++ < 30
        )
          timer = window.setTimeout(read, 2000);
      } catch {
        if (active) fail(true);
      }
    }
    void read();
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [path, revision, busy]);
  async function edit(field?: string) {
    const message = field
      ? "The camera will keep its current value. KamiruCho will forget the saved preference."
      : "Compare the saved values with this camera and restore any differences?" +
        (fields["tapo.tracking"]?.desired === "on"
          ? " Restoring tracking can move the camera."
          : "");
    if (
      !(await ask(
        field ? "Stop restoring this setting?" : "Restore camera settings?",
        message,
        field ? "Forget preference" : "Restore settings",
      ))
    )
      return;
    wait(true);
    fail(false);
    try {
      const data = await api(
        path,
        field
          ? { action: "forget", field, revision: fields[field].revision }
          : { action: "restore" },
      );
      show(data.fields);
      if (!field) {
        changed();
        reload((v) => v + 1);
      }
    } catch {
      fail(true);
    } finally {
      wait(false);
    }
  }
  const rows = Object.entries(fields);
  return (
    <section className="device-prefs">
      <h3>Applied on the camera</h3>
      <p>
        KamiruCho saves the values you choose here and restores them when you
        add the same camera again. A read only updates the last camera value. If
        the camera needs a new login, driver assignment or certificate check,
        complete that first, then select Restore now.
      </p>
      {rows.length === 0 && !failure && !busy && (
        <small>
          No device settings saved yet. Choose a value below to have KamiruCho
          restore it.
        </small>
      )}
      {rows.length > 0 && (
        <div className="mirror">
          <div className="mirror-head">
            <strong>Saved device settings</strong>
            <button onClick={() => edit()} disabled={busy}>
              <RefreshCw />
              {busy ? "Checking…" : "Restore now"}
            </button>
          </div>
          {rows.map(([key, e]) => (
            <div key={key} className="mirror-field">
              <div>
                <strong>{names[key] || key.split(".")[1]}</strong>
                <small
                  className={e.state === "synced" ? "verified" : "awaiting"}
                >
                  {reason[e.state] || "Check needed"}
                </small>
                {e.checked && (
                  <small>
                    Last read {new Date(e.checked).toLocaleString()}
                  </small>
                )}
              </div>
              <div>
                <small>KamiruCho</small>
                <strong>{e.desired}</strong>
              </div>
              <div>
                <small>Last camera value</small>
                <strong>{e.observed ?? "Unknown"}</strong>
              </div>
              <button disabled={busy} onClick={() => edit(key)}>
                Stop restoring
              </button>
            </div>
          ))}
        </div>
      )}
      {failure && (
        <p role="alert">
          Could not check saved settings. Reopen this camera to retry.
        </p>
      )}
      <Imaging key={driverRevision} camera={camera} changed={changed} />
      {(tapo || /^tapo\s/i.test(camera.model.trim())) && (
        <details ref={driver} className="finder tapo">
          <summary>Tapo driver</summary>
          {tapo ? (
            <Device key={driverRevision} cam={camera} changed={changed} />
          ) : (
            <>
              <p>
                Enable Tapo and assign this camera for supported firmware
                checks, stream checks and storage estimates. A compatible local
                login can also unlock the status light, infrared mode and
                automatic tracking.
              </p>
              {drivers && <button onClick={drivers}>Manage drivers</button>}
            </>
          )}
        </details>
      )}
    </section>
  );
}
