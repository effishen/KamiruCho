import { useState } from "react";
import { SlidersHorizontal } from "lucide-react";
import { api, type Cam } from "./live";

type Control = { name: string; min: number; max: number; value: number };
const label = (key: string) => (key === "ColorSaturation" ? "Saturation" : key);

export function Imaging({
  camera,
  changed,
}: {
  camera: Cam;
  changed?: () => void;
}) {
  const [fields, show] = useState<Control[]>([]);
  const [draft, edit] = useState<{ name: string; value: number }>();
  const [message, tell] = useState("");
  const [busy, wait] = useState(false);
  const [bad, warn] = useState(false);
  const selected = fields.find((f) => f.name === draft?.name);
  async function request(apply = false) {
    wait(true);
    warn(false);
    tell("");
    try {
      const v = await api(
        "imaging/" + camera.id,
        apply && draft && selected
          ? {
              action: "set",
              previous: selected.value,
              name: selected.name,
              value: draft.value,
              confirm: true,
            }
          : { action: "read" },
      );
      show(v.fields);
      edit(undefined);
      tell(
        apply
          ? "The camera confirmed the new value."
          : "Only controls reported by this camera are shown.",
      );
    } catch {
      show([]);
      edit(undefined);
      warn(true);
      tell(
        apply
          ? "Change unconfirmed. Read the camera again before retrying."
          : "Image controls are unavailable. Check ONVIF support and the camera connection.",
      );
    } finally {
      changed?.();
      wait(false);
    }
  }
  return (
    <details className="finder image-controls">
      <summary>Image settings</summary>
      <p>
        KamiruCho saves your choices. The camera applies them to its image for
        all viewers and new recordings.
      </p>
      <div className="device-actions">
        <button disabled={busy} onClick={() => request()}>
          <SlidersHorizontal />
          Read settings
        </button>
      </div>
      {fields.map((f) => {
        const changed = draft?.name === f.name;
        const value = changed ? draft.value : f.value;
        return (
          <label key={f.name}>
            {label(f.name)}
            <input
              type="range"
              aria-label={label(f.name)}
              min={Math.ceil(f.min)}
              max={Math.floor(f.max)}
              step={1}
              value={value}
              disabled={
                busy ||
                (!!draft && !changed) ||
                Math.ceil(f.min) >= Math.floor(f.max)
              }
              onChange={(e) => {
                const v = Number(e.target.value);
                edit(v === f.value ? undefined : { name: f.name, value: v });
                tell("");
              }}
            />
            <output>{value}</output>
          </label>
        );
      })}
      {draft && selected && (
        <>
          <p>
            Save {label(draft.name).toLowerCase()} in KamiruCho and update{" "}
            {camera.name} from {selected.value} to {draft.value}?
          </p>
          <div className="device-actions">
            <button disabled={busy} onClick={() => request(true)}>
              Apply to camera
            </button>
            <button disabled={busy} onClick={() => edit(undefined)}>
              Cancel adjustment
            </button>
          </div>
        </>
      )}
      {busy ? (
        <p role="status">Checking camera…</p>
      ) : (
        message && <p role={bad ? "alert" : "status"}>{message}</p>
      )}
    </details>
  );
}
