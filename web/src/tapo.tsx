import { useEffect, useState } from "react";
import { ShieldCheck, KeyRound, Radio } from "lucide-react";
import type { Cam } from "./live";

type Field = "indicator" | "night" | "tracking" | "privacy";
type Values = Partial<Record<Field, string>>;
type Reading = { values: Values; editable: Field[] };
type Profile = {
  supported: boolean;
  variant?: string;
  quality?: string;
  advice?: string;
  dailyGB?: number;
  probed: boolean;
  writable: boolean;
  fingerprint?: string;
  automatic: boolean;
  sources: {
    profile: number;
    codec: number;
    ageMs: number | null;
    bitrateKbps: number;
    audio: boolean;
  }[];
};
const labels = {
  indicator: "Status light",
  night: "Infrared mode",
  tracking: "Automatic tracking",
  privacy: "Privacy mode",
};
function valueLabel(field: Field, value: string) {
  return field === "night"
    ? value === "auto"
      ? "Automatic"
      : value === "on"
        ? "Night"
        : "Day"
    : value === "on"
      ? "On"
      : "Off";
}
const fields = Object.keys(labels) as Field[];
const reasons: Record<number, string> = {
  403: "Access denied. Check your role, assigned camera and driver settings.",
  409: "The camera is moving, its settings changed or the driver was updated. Check again.",
  412: "Certificate mismatch. Verify the camera and its certificate before trusting a replacement.",
  422: "This camera did not accept a secure local Camera Account session. Live view and standard controls remain available.",
  429: "Local checks are paused. After a failed sign-in, wait 15 minutes before trying again.",
  501: "This firmware did not accept the requested local command.",
  502: "Could not verify the camera or the result. Read the current settings before trying again.",
  503: "The Tapo driver is unavailable. Check the driver and camera assignment.",
  504: "The camera took too long to respond. Check its settings again.",
};

export function Tapo({ cams }: { cams: Cam[] }) {
  const [selected, choose] = useState(cams[0]?.id);
  const cam = cams.find((c) => c.id === selected) || cams[0];
  if (!cam)
    return (
      <p>
        Assign a Tapo camera to view its profiles and check local device
        settings.
      </p>
    );
  return (
    <section className="tapo">
      <label>
        Camera
        <select
          aria-label="Camera"
          value={cam.id}
          onChange={(e) => choose(e.target.value)}
        >
          {cams.map((c) => (
            <option key={c.id} value={c.id}>
              {c.name}
            </option>
          ))}
        </select>
      </label>
      <Device key={cam.id} cam={cam} />
    </section>
  );
}
function Device({ cam }: { cam: Cam }) {
  const [profile, update] = useState<Profile>();
  const [cert, show] = useState<{ fingerprint: string; protocol: string }>();
  const [reading, display] = useState<Reading>();
  const [proposal, stage] = useState<{
    field: Field;
    previous: string;
    value: string;
  }>();
  const [forget, ask] = useState(false);
  const [busy, work] = useState("");
  const [message, say] = useState("");
  const [error, fail] = useState("");
  async function request<T>(action: string, args: object = {}): Promise<T> {
    const reply = await fetch("/api/tapo/" + cam.id, {
      method: "POST",
      headers: { "X-Kamiru": "1", "Content-Type": "application/json" },
      body: JSON.stringify({ action, ...args }),
    });
    if (reply.status === 401) location.reload();
    if (!reply.ok)
      throw Error(reasons[reply.status] || "Camera settings unavailable.");
    return reply.json();
  }
  async function run(action: string) {
    if (busy) return;
    work(action);
    say("");
    fail("");
    ask(false);
    stage(undefined);
    try {
      if (action === "inspect") {
        show(await request("inspect"));
      } else if (action === "trust" && cert) {
        await request("trust", { fingerprint: cert.fingerprint });
        show(undefined);
        say("Camera certificate saved.");
      } else if (action === "forget") {
        await request("forget", { fingerprint: profile?.fingerprint });
        display(undefined);
        say("Certificate removed.");
      } else if (action === "read" || action === "write") {
        display(undefined);
        const data = await request<Reading>(
          action,
          action === "write" ? { ...proposal, confirm: true } : {},
        );
        display(data);
        say(
          action === "write"
            ? "Change verified on the camera."
            : fields.some((k) => data.values[k])
              ? "Local settings read."
              : "The camera did not report compatible settings.",
        );
      }
      if (action !== "inspect")
        update(await request<Profile>(action === "probe" ? "probe" : "status"));
    } catch (e) {
      fail(e instanceof Error ? e.message : "Camera unavailable.");
      show(undefined);
    } finally {
      work("");
    }
  }
  useEffect(() => {
    void run("status");
  }, []);
  return (
    <>
      <div className="tapo-spec">
        <div>
          <strong>{cam.model}</strong>
          <small>Firmware {cam.firmware || "Unknown"}</small>
        </div>
        {profile?.supported && (
          <button disabled={!!busy} onClick={() => run("probe")}>
            <Radio />
            Check streams
          </button>
        )}
      </div>
      {cam.profiles.map((p, i) => {
        const input = profile?.sources.find((s) => s.profile === i + 1);
        return (
          <div className="tapo-stream" key={i}>
            <span>
              {i === 0 ? "Main" : "Low"} · {p}
            </span>
            <small>
              {input && input.ageMs != null && input.ageMs < 3000
                ? (input.codec === 265
                    ? "HEVC"
                    : input.codec === 264
                      ? "H.264"
                      : "Checking") +
                  " · " +
                  input.bitrateKbps +
                  " kbps" +
                  (input.audio ? " · PCMA" : "")
                : "No recent samples"}
            </small>
          </div>
        );
      })}
      {profile?.supported && (
        <small>
          Check streams samples the camera for up to eight seconds. Nothing is
          recorded.
        </small>
      )}
      {profile?.probed && (
        <div className="tapo-confirm" role="status">
          <strong>Stream check</strong>
          <p>
            {profile.advice === "low-direct"
              ? "Use Low for direct H.264. The main HEVC preview needs local conversion."
              : profile.advice === "convert"
                ? "The HEVC preview needs local conversion."
                : profile.advice === "low"
                  ? "No fresh main stream. Use Low and check camera settings."
                  : profile.advice === "auto"
                    ? "H.264 is available for direct viewing. Use Auto."
                    : "No fresh video. Check the device connection."}
          </p>
          {profile.dailyGB != null && (
            <small>
              About {profile.dailyGB} GB per day of continuous recording at the
              sampled main bitrate. Actual storage varies.
            </small>
          )}
        </div>
      )}
      {profile?.quality === "check-codec" && !profile.probed && (
        <p>
          The main stream can send HEVC. Core converts the browser view locally.
          Recording keeps the source resolution.
        </p>
      )}
      <p>
        Use the picture menu for local presets and orientation. Speaker and
        firmware updates are unavailable.
      </p>
      {profile && !profile.supported && (
        <p>This model is outside the supported Tapo family.</p>
      )}
      {profile?.supported && (
        <fieldset disabled={!!busy}>
          <legend>Local device settings</legend>
          {!profile.fingerprint ? (
            <>
              <p>
                Check the camera certificate before using its saved Camera
                Account. No TP-Link cloud sign-in is used.
              </p>
              {!cert ? (
                <button onClick={() => run("inspect")}>
                  <KeyRound />
                  Check certificate
                </button>
              ) : (
                <>
                  <strong>{cert.protocol} · SHA-256</strong>
                  <code>{cert.fingerprint}</code>
                  <p>
                    Confirm the device identity on a trusted network before
                    accepting this certificate.
                  </p>
                  <div className="plugactions">
                    <button className="primary" onClick={() => run("trust")}>
                      <ShieldCheck />
                      Trust certificate
                    </button>
                    <button onClick={() => show(undefined)}>Cancel</button>
                  </div>
                </>
              )}
            </>
          ) : (
            <>
              <div className="plugactions">
                <button className="primary" onClick={() => run("read")}>
                  Read camera settings
                </button>
                <button onClick={() => ask(true)}>Forget certificate</button>
              </div>
              {forget && (
                <div className="tapo-confirm">
                  <p>
                    Remove this trusted certificate? Verify the device again
                    before the next read.
                  </p>
                  <code>{profile.fingerprint}</code>
                  <div className="plugactions">
                    <button onClick={() => run("forget")}>Remove trust</button>
                    <button onClick={() => ask(false)}>Cancel</button>
                  </div>
                </div>
              )}
              {!profile.writable && (
                <p>
                  Read only. To allow edits, enable confirmed changes under
                  Settings and save.
                </p>
              )}
              {profile.automatic && (
                <p role="alert">
                  Tracking or privacy mode is active. Manual movement is paused.
                  Read settings again after a change.
                </p>
              )}
              {reading &&
                fields.map((k) => {
                  const old = reading.values[k];
                  if (!old) return null;
                  const editable =
                    profile.writable &&
                    reading.editable.includes(k) &&
                    k !== "privacy";
                  return (
                    <label key={k} className="tapo-field">
                      {labels[k]}
                      {editable ? (
                        <select
                          aria-label={labels[k]}
                          value={proposal?.field === k ? proposal.value : old}
                          onChange={(e) => {
                            say("");
                            stage(
                              e.target.value === old
                                ? undefined
                                : {
                                    field: k,
                                    previous: old,
                                    value: e.target.value,
                                  },
                            );
                          }}
                        >
                          {(k === "night"
                            ? ["auto", "on", "off"]
                            : ["on", "off"]
                          ).map((v) => (
                            <option key={v} value={v}>
                              {valueLabel(k, v)}
                            </option>
                          ))}
                        </select>
                      ) : (
                        <strong>{valueLabel(k, old)}</strong>
                      )}
                    </label>
                  );
                })}
              {proposal && (
                <div className="tapo-confirm">
                  <p>
                    Change {labels[proposal.field].toLowerCase()} on{" "}
                    <strong>{cam.name}</strong> from{" "}
                    {valueLabel(proposal.field, proposal.previous)} to{" "}
                    {valueLabel(proposal.field, proposal.value)}?
                  </p>
                  {proposal.field === "tracking" && proposal.value === "on" && (
                    <p>
                      This can move the physical camera and change what gets
                      recorded. It pauses manual movement.
                    </p>
                  )}
                  <div className="plugactions">
                    <button className="primary" onClick={() => run("write")}>
                      Apply to camera
                    </button>
                    <button onClick={() => stage(undefined)}>Cancel</button>
                  </div>
                </div>
              )}
            </>
          )}
        </fieldset>
      )}
      {busy && <p role="status">Checking {cam.name}…</p>}
      {message && <p role="status">{message}</p>}
      {error && <p role="alert">{error}</p>}
    </>
  );
}
