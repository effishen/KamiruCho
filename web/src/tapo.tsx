import { KamiruIcon } from "./brand";
import {
  AllChecks,
  FirmwareCheck,
  useFirmwareChecks,
  type Release,
} from "./firmware";
import { useNav } from "./navigation";
import { useEffect, useState } from "react";
import {
  ShieldCheck,
  KeyRound,
  Radio,
  SlidersHorizontal,
  Wifi,
} from "lucide-react";
import { api, type Cam } from "./live";

type Field = "indicator" | "night" | "tracking" | "privacy";
type Values = Partial<Record<Field, string>>;
type Reading = { values: Values; editable: Field[] };
const accessNotes = {
  unchecked:
    "Check which settings protocol this camera offers before signing in.",
  type3:
    "The camera offers a compatible settings protocol. Read settings to try the saved Camera Account once.",
  verified: "The last local settings sign-in succeeded.",
  unknown:
    "The camera did not advertise a compatible settings protocol. No settings sign-in was attempted.",
  tpap: "The camera offers TPAP. This driver cannot use the local Camera Account for TPAP settings.",
  unsupported:
    "The camera requested a settings protocol this driver does not support.",
  paused:
    "The camera has paused sign-ins. Wait for it to clear the restriction.",
  challenge:
    "The camera’s sign-in challenge could not be verified with the saved Camera Account. Core stopped before sending a sign-in proof.",
  denied:
    "The camera refused the local settings sign-in. Its streaming account may have different permissions.",
};
type Profile = {
  supported: boolean;
  releases?: boolean;
  lastRelease?: Release;
  variant?: string;
  quality?: string;
  advice?: string;
  dailyGB?: number;
  weeklyGB?: number;
  probed: boolean;
  writable: boolean;
  wifi?: boolean;
  fingerprint?: string;
  automatic: boolean;
  access: keyof typeof accessNotes;
  nextCheck: number;
  checkedAt: number;
  sources: {
    profile: number;
    codec: number;
    ageMs: number | null;
    bitrateKbps: number;
    audio: boolean;
    fresh?: boolean;
  }[];
};
export function TapoGuide({
  releases,
  wifi,
}: {
  releases: boolean;
  wifi: boolean;
}) {
  return (
    <section aria-label="What Tapo adds" className="tapo-guide">
      <div>
        <h3>
          <Radio aria-hidden="true" />
          Stream checks
        </h3>
        <p>
          Compare video format, bitrate and audio on Tapo C-series cameras. Get
          a viewing recommendation and daily and weekly storage estimates. No
          separate settings login is needed.
        </p>
      </div>
      <div>
        <h3>
          <SlidersHorizontal aria-hidden="true" />
          Camera settings
        </h3>
        <p>
          With a compatible local camera login, change the status light,
          infrared mode and automatic tracking. Privacy mode is read-only.
        </p>
      </div>
      {wifi && (
        <div>
          <h3>
            <Wifi aria-hidden />
            Wi-Fi switching
          </h3>
          <p>
            Under Manage camera, choose Switch Wi-Fi. The experimental Tapo
            option needs a working local settings login. Some cameras only
            accept a network during initial setup.
          </p>
        </div>
      )}
      {releases && (
        <div>
          <h3>
            <ShieldCheck aria-hidden="true" />
            Firmware checks
          </h3>
          <p>
            Compare C210, C225, C260 and TC70 cameras with TP-Link’s public
            releases. Only KamiruCho needs internet access. Download a newer ZIP
            when TP-Link provides a matching file.
          </p>
        </div>
      )}
      <p>
        KamiruCho already handles live video, pan and tilt, presets and
        rotation. This driver cannot update firmware or send audio to the
        camera.
      </p>
    </section>
  );
}

const accessSummary: Record<Profile["access"], string> = {
  unchecked: "Settings compatibility unchecked",
  type3: "Compatible protocol · Settings sign-in pending",
  verified: "Last settings sign-in succeeded",
  unknown: "No compatible settings protocol detected",
  tpap: "Camera settings unavailable with TPAP",
  unsupported: "Settings protocol unsupported",
  paused: "Settings sign-in paused",
  challenge: "Settings sign-in could not be verified",
  denied: "Settings sign-in refused",
};

function accessLabel(profile: Profile) {
  if (!profile.supported)
    return profile.releases
      ? "Firmware checks only"
      : "Model unsupported by this driver";
  if (!profile.fingerprint)
    return "Stream checks available · Certificate approval needed for settings";
  return (
    "Stream checks available · " +
    (accessSummary[profile.access] || "Settings status unavailable")
  );
}

export function TapoCameras({ cams }: { cams: Cam[] }) {
  const nav = useNav();
  const [results, set] = useState<Record<string, Profile | null>>({});
  const checks = useFirmwareChecks();
  const eligible = cams.filter((cam) => results[cam.id]?.releases);
  const loading = cams.some((cam) => !(cam.id in results));
  const ids = cams.map((cam) => cam.id).join(",");
  useEffect(() => {
    // Read local profiles in sequence, once per assignment list. Only the
    // camera page can initiate a stream probe or a settings handshake.
    let active = true;
    async function status() {
      for (const id of ids.split(",")) {
        if (!active || !id) break;
        let profile: Profile | null;
        try {
          profile = await api("tapo/" + id, { action: "status" });
        } catch {
          profile = null;
        }
        if (active) set((prior) => ({ ...prior, [id]: profile }));
      }
    }
    void status();
    return () => {
      active = false;
    };
  }, [ids]);
  return (
    <>
      {!!eligible.length && (
        <AllChecks cameras={eligible} checks={checks} loading={loading} />
      )}
      <ul className="tapo-assigned" aria-label="Assigned Tapo cameras">
        {cams.map((cam) => (
          <li key={cam.id}>
            <div>
              <b>
                <KamiruIcon /> {cam.name}
              </b>{" "}
              <small className="model-name">{cam.model}</small>
              <small>
                {results[cam.id]
                  ? accessLabel(results[cam.id]!)
                  : results[cam.id] === null
                    ? "Driver status unavailable. Open the camera to try again."
                    : "Checking saved driver status…"}
              </small>
            </div>
            <button
              aria-label={"Manage " + cam.name}
              onClick={() =>
                nav.go("cameras", { camera: cam.id, driver: "effishen.tapo" })
              }
            >
              Manage
            </button>
            {results[cam.id]?.releases && (
              <FirmwareCheck
                compact
                cam={cam}
                checks={checks}
                saved={results[cam.id]?.lastRelease}
              />
            )}
          </li>
        ))}
      </ul>
    </>
  );
}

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
  422: "The settings session could not be established. No retry was made.",
  426: "Camera firmware changed. Open Manage camera and refresh capabilities before checking local settings again.",
  428: "Check settings compatibility and read the settings before making a change.",
  429: "Local checks are paused. Wait before trying again.",
  501: "This firmware did not accept the requested local command.",
  502: "Could not verify the camera or the result. Read the current settings before trying again.",
  503: "The Tapo driver is unavailable. Check the driver and camera assignment.",
  504: "The camera took too long to respond. Check its settings again.",
};
function Compatibility({
  profile,
  run,
}: {
  profile: Profile;
  run: (action: string) => void;
}) {
  const permitted = profile.access === "type3" || profile.access === "verified";
  const [left, remain] = useState(profile.nextCheck);
  useEffect(() => {
    remain(profile.nextCheck);
    if (!profile.nextCheck) return;
    const until = Date.now() + profile.nextCheck * 1000;
    const tick = window.setInterval(() => {
      const seconds = Math.ceil((until - Date.now()) / 1000);
      remain(Math.max(0, seconds));
      if (seconds <= 0) clearInterval(tick);
    }, 1000);
    return () => clearInterval(tick);
  }, [profile]);
  return (
    <>
      <p role="status">{accessNotes[profile.access]}</p>
      {!!profile.checkedAt && (
        <small>
          Last check · {new Date(profile.checkedAt * 1000).toLocaleString()}
        </small>
      )}
      {!permitted && profile.access !== "unchecked" && (
        <p>
          Use <strong>Manage camera</strong> for standard image controls, local
          presets and orientation. Some firmware limits third-party access.
          KamiruCho does not use your TP-Link account.
        </p>
      )}
      <div className="plugactions">
        {permitted && (
          <button className="primary" onClick={() => run("read")}>
            Read camera settings
          </button>
        )}
        <button disabled={left > 0} onClick={() => run("compatibility")}>
          Check compatibility
        </button>
      </div>
      <small>
        {left > 0
          ? "Another compatibility check is available in " +
            Math.ceil(left / 60) +
            " min."
          : "This checks the settings protocol without sending a Tapo login or changing the device. Some cameras count this towards their sign-in limit."}
      </small>
    </>
  );
}

export function Device({ cam, changed }: { cam: Cam; changed?: () => void }) {
  const [profile, update] = useState<Profile>();
  const checks = useFirmwareChecks();
  const [cert, show] = useState<{ fingerprint: string; protocol: string }>();
  const [reading, display] = useState<Reading>();
  const [proposal, stage] = useState<{
    field: Field;
    previous: string;
    value: string;
  }>();
  const { ask, go } = useNav();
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
    stage(undefined);
    try {
      if (action === "inspect") {
        show(await request("inspect"));
      } else if (action === "trust" && cert) {
        await request("trust", { fingerprint: cert.fingerprint });
        show(undefined);
        say("Camera certificate saved in KamiruCho.");
      } else if (action === "forget") {
        await request("forget", { fingerprint: profile?.fingerprint });
        display(undefined);
        say("Certificate removed.");
      } else if (action === "compatibility") {
        display(undefined);
        await request("compatibility");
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
      if (["compatibility", "read", "write"].includes(action)) {
        // Retrieve cached state only. Do not contact a camera to retry.
        try {
          update(await request<Profile>("status"));
        } catch {
          update(undefined);
        }
      }
    } finally {
      if (action === "read" || action === "write") changed?.();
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
          <small>Registered firmware · {cam.firmware || "Unknown"}</small>
        </div>
        {profile?.supported && (
          <button
            disabled={!!busy || !!checks.active}
            onClick={() => run("probe")}
          >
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
              {input &&
              input.fresh !== false &&
              input.ageMs != null &&
              input.ageMs < 3000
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
          Check streams samples up to eight seconds to compare video, audio and
          bitrate and estimate storage. It creates no recordings and needs no
          separate settings sign-in.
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
              About {profile.dailyGB} GB per day
              {profile.weeklyGB != null &&
                " · " + profile.weeklyGB + " GB per week"}{" "}
              at the sampled main bitrate. Actual storage varies.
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
      {profile?.releases && (
        <FirmwareCheck
          cam={cam}
          checks={checks}
          saved={profile.lastRelease}
          busy={!!busy}
        />
      )}
      <p>
        Use the picture menu for local presets and orientation. This driver
        cannot install firmware or send your voice to the speaker.
      </p>
      {profile && !profile.supported && (
        <p>
          {profile.releases
            ? "This model supports firmware checks only."
            : "This model is outside the supported Tapo family."}
        </p>
      )}
      {profile?.supported && (
        <fieldset disabled={!!busy || !!checks.active}>
          <legend>Tapo device controls</legend>
          <p>
            {profile.variant === "TC70"
              ? "On TC70, settings access checks privacy mode for Wi-Fi switching. Privacy is read-only."
              : "Compatible cameras can report the status light, infrared mode, automatic tracking and privacy mode. Privacy is read-only. KamiruCho saves your confirmed choices, applies them on the camera and verifies the result."}
          </p>
          {!profile.fingerprint ? (
            <>
              <p>
                Check the certificate before using the local Camera Account.
                KamiruCho stores your certificate approval here. No TP-Link
                cloud sign-in is used.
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
              <Compatibility profile={profile} run={run} />
              {profile.wifi && profile.access === "verified" && (
                <div className="plugactions">
                  <button onClick={() => go("cameras", { camera: cam.id })}>
                    <Wifi />
                    Return to Wi-Fi setup
                  </button>
                </div>
              )}
              <div className="plugactions">
                <button
                  onClick={async () => {
                    if (
                      await ask(
                        "Forget this certificate?",
                        "Remove trust in this camera certificate. Verify the camera again before the next read.\n\nSHA-256 " +
                          profile.fingerprint,
                        "Remove trust",
                      )
                    )
                      run("forget");
                  }}
                >
                  Forget certificate
                </button>
              </div>
              {!profile.writable && profile.variant !== "TC70" && (
                <p>
                  Read only. To allow edits on compatible cameras, open Settings
                  → Drivers → Tapo, select “Allow confirmed camera setting
                  changes” and save.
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
                    KamiruCho will save this value and reapply it on this camera
                    after verified reconnection.
                  </p>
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
