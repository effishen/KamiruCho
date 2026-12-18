import { useEffect, useRef, useState } from "react";
import { Wifi, Radar, ShieldCheck, RefreshCw } from "lucide-react";
import type { Cam } from "./live";
import { useNav } from "./navigation";

type Reply = {
  state:
    | "certificate"
    | "ready"
    | "review"
    | "sent"
    | "unknown"
    | "reboot"
    | "verified"
    | "pending"
    | "blocked";
  tapo?: string;
  reason?: string;
  fingerprint?: string;
  ticket?: string;
  camera?: string;
  review?: string;
  ssid?: string;
  current?: string;
  canScan?: boolean;
  networks?: string[] | null;
  manual?: boolean;
  last?: { name: string; at: number } | null;
};

const problems: Record<string, string> = {
  unsupported: "The camera reports that ONVIF Wi-Fi management is unavailable.",
  unlisted: "The camera does not advertise Wi-Fi management through ONVIF.",
  noTls:
    "The camera has no usable ONVIF HTTPS endpoint. KamiruCho won’t send Wi-Fi credentials over an unencrypted connection.",
  interfaces:
    "KamiruCho could not identify a single active wireless interface.",
  profiles:
    "This camera’s network profiles cannot be changed safely. Updating them might erase another saved network.",
  name: "The camera’s current network name cannot be displayed safely.",
  account:
    "The camera rejected the local Camera Account. Check its permissions before trying again.",
  identity:
    "A different device answered. Check the camera address before reconnecting.",
  firmware: "The camera firmware changed. Refresh capabilities first.",
  certificate:
    "The camera certificate changed. Verify the device before trusting a new fingerprint.",
  unavailable:
    "The camera did not respond. Check power and local connectivity.",
  invalid: "The camera returned an unexpected response.",
  changed:
    "The connection or wireless profile changed during setup. Check it again.",
  tapoAccess:
    "The Tapo driver or its permissions changed. Check the camera assignment and Wi-Fi permission.",
  tapoAccount:
    "The camera didn’t accept the saved Tapo settings login. Check compatibility before trying again.",
  tapoPrivacy:
    "Tapo must report that privacy mode is off before switching Wi-Fi.",
  tapoNetwork:
    "Tapo could not confirm the current wireless connection. No switch is available.",
  tapoKey:
    "This camera’s Wi-Fi key format is unsupported. No passphrase was sent.",
  tapoScan:
    "Tapo did not offer a usable list of networks. Some cameras allow this only during initial setup.",
  tapoRefused:
    "Tapo refused the request. This firmware may restrict Wi-Fi changes to initial setup.",
  rejected:
    "The camera refused the request. Check the network and camera permissions.",
  stale:
    "This check expired, another operation is in progress or the camera changed. Check again when the camera is idle.",
  busy: "There are too many checks in progress. Wait before trying again.",
  failed: "KamiruCho could not finish the check. Check the camera connection.",
};

const tapoNotes: Record<string, string> = {
  setup:
    "Tapo needs a trusted certificate and a verified local settings login. Check compatibility in the Tapo driver first. Streaming access alone may be insufficient.",
  compatibility:
    "Check compatibility in the Tapo driver to find out whether this camera accepts local settings requests.",
  read: "Read camera settings in the Tapo driver to verify the local account first.",
  disabled:
    "To try Tapo, open Settings → Drivers → Tapo and enable “Allow individually confirmed Wi-Fi switches”.",
  paused:
    "The camera has paused Tapo settings sign-ins. Let the restriction expire before checking again.",
  denied:
    "Tapo settings access was refused. This camera’s streaming account may lack permission to change Wi-Fi.",
  tpap: "The camera uses TPAP. This driver cannot switch Wi-Fi using that protocol.",
  unsupported:
    "The camera did not offer a compatible local Tapo settings protocol.",
  available:
    "Try a scan using the verified local Tapo connection. Some cameras allow joining a network only during initial setup.",
};
const message: Record<string, string> = {
  tapoScan: "Asking Tapo for nearby networks…",
  check: "Checking local Wi-Fi support…",
  trust: "Reading the camera’s current network…",
  scan: "Looking for networks near the camera…",
  review: "Preparing your selection…",
  switch: "Sending one change to the camera…",
  verify: "Verifying the camera and its network…",
};

function quoted(value: string) {
  return "“\u2068" + value.replaceAll(" ", "\u00a0") + "\u2069”";
}

function problem(name: string, current?: string) {
  if (!name) return "Choose a network or enter its name.";
  if (
    !name.trim() ||
    new TextEncoder().encode(name).length > 32 ||
    /[\p{Cc}\u061c\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]/u.test(name)
  )
    return "Use a network name of 1 to 32 UTF-8 bytes without control characters.";
  return current === name ? "This camera is already on that network." : "";
}

async function request(
  id: string,
  body: { action: string; [k: string]: unknown },
): Promise<Reply> {
  const response = await fetch("/api/device/" + id + "/wifi", {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-Kamiru": "1" },
    body: JSON.stringify(body),
    redirect: "error",
    cache: "no-store",
  });
  if (response.status === 401) location.reload();
  if (!response.ok)
    throw new Error(
      response.status === 409
        ? "stale"
        : response.status === 429
          ? "busy"
          : "failed",
    );
  return response.json();
}

export function CameraWifi({
  cam,
  disabled,
  reconnect,
}: {
  cam: Cam;
  disabled: boolean;
  reconnect: () => void;
}) {
  const { ask, go } = useNav();
  const [status, setStatus] = useState<Reply>();
  const [working, setWorking] = useState("");
  const [ssid, setSsid] = useState("");
  const [hint, setHint] = useState("");
  const phrase = useRef<HTMLInputElement>(null);
  const alive = useRef(true);
  const busy = disabled || !!working;
  const checked = status?.state === "ready";
  const pending =
    status && ["sent", "reboot", "unknown", "pending"].includes(status.state);
  const last = status?.last;
  const tapo = status?.tapo;
  const isTapo = /^(?:tapo\s+|tc70\b)/i.test(cam.model);
  const showDriver =
    status?.state === "blocked" &&
    !tapo &&
    isTapo &&
    ["unsupported", "unlisted", "noTls"].includes(status.reason ?? "");
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  function clear() {
    if (phrase.current) phrase.current.value = "";
    setHint("");
  }
  function choose(value: string) {
    clear();
    setSsid(value);
  }
  function close() {
    choose("");
    if (status?.ticket)
      void request(cam.id, { action: "cancel", ticket: status.ticket }).catch(
        () => {},
      );
    setStatus(undefined);
  }
  async function run(action: string) {
    if (busy) return;
    const ticket = status?.ticket;
    if (action === "switch") {
      const reason = problem(ssid, status?.current);
      if (reason) {
        setHint(reason);
        return;
      }
      if (!/^[\x20-\x7e]{8,63}$/.test(phrase.current?.value || "")) {
        setHint(
          "Enter a Wi-Fi passphrase of 8 to 63 printable ASCII characters.",
        );
        phrase.current?.focus();
        return;
      }
    } else {
      choose("");
    }
    setWorking(action === "switch" ? "review" : action);
    setHint("");
    let sent = false;
    try {
      let next: Reply;
      if (action === "switch") {
        const review = await request(cam.id, {
          action: "review",
          ticket,
          ssid,
        });
        if (!alive.current) return;
        if (
          review.state !== "review" ||
          !review.review ||
          !review.ticket ||
          review.ssid !== ssid ||
          review.current !== status?.current ||
          review.camera !== cam.name
        )
          throw new Error("stale");
        setStatus({ ...status!, ticket: review.ticket });
        const yes = await ask(
          "Switch Wi-Fi for " + review.camera + "?",
          "From " +
            quoted(review.current!) +
            "\nTo " +
            quoted(ssid) +
            (tapo === "survey"
              ? "\n\nThis Tapo command is experimental. The camera may reject it after setup."
              : "") +
            "\n\nLive video and recording may stop on this camera. A wrong passphrase or unreachable network can require physical access. Keep the old network available until you verify the new one.",
          "Switch Wi-Fi",
        );
        if (!alive.current || !yes) {
          clear();
          return;
        }
        setWorking("switch");
        const passphrase = phrase.current?.value;
        clear();
        sent = true;
        next = await request(cam.id, {
          action: "switch",
          ticket: review.ticket,
          review: review.review,
          ssid,
          passphrase,
          confirm: true,
        });
      } else if (action === "tapoScan") {
        if (
          !(await ask(
            "Scan nearby networks with " + cam.name + "?",
            "Use this camera’s verified local Tapo settings connection. Only KamiruCho and this page will see the network names. This will not switch Wi-Fi.",
            "Scan networks",
          )) ||
          !alive.current
        )
          return;
        next = await request(cam.id, { action, confirm: true });
      } else if (action === "trust") {
        if (
          !(await ask(
            "Trust this camera for this switch?",
            "Compare this SHA-256 fingerprint with the camera on a trusted network.\n\n" +
              status?.fingerprint +
              "\n\nKamiruCho will use it for this Wi-Fi check and change only.",
            "Trust once",
          )) ||
          !alive.current
        )
          return;
        next = await request(cam.id, {
          action,
          ticket,
          fingerprint: status?.fingerprint,
          confirm: true,
        });
      } else {
        next = await request(cam.id, {
          action,
          ticket: action === "check" ? undefined : ticket,
        });
      }
      setStatus(next);
      choose("");
    } catch (e) {
      choose("");
      const key =
        e instanceof Error && Object.hasOwn(problems, e.message)
          ? e.message
          : "failed";
      setStatus(
        sent && key === "failed"
          ? { state: "unknown", ssid }
          : { state: "blocked", reason: key },
      );
    } finally {
      setWorking("");
    }
  }
  if (!status && !working)
    return (
      <div className="local-check wifi-entry">
        <button disabled={busy} onClick={() => run("check")}>
          <Wifi />
          Switch Wi-Fi
        </button>
        <small>
          Check support on this camera first. No change until you confirm.
        </small>
      </div>
    );
  return (
    <section className="wifi-card" aria-label="Camera Wi-Fi">
      <div className="spread">
        <h3>
          <Wifi />
          Wi-Fi · {cam.name}
        </h3>
        <button disabled={busy} onClick={close}>
          Done
        </button>
      </div>
      <small>Stored on the camera · Only this camera will change.</small>
      <div role="status">
        {working && <p>{message[working]}</p>}
        {!working && status?.state === "blocked" && (
          <p>{problems[status.reason || "failed"] || problems.failed}</p>
        )}
        {status?.state === "certificate" && (
          <>
            <p>
              The camera offers Wi-Fi management. Confirm its HTTPS certificate
              before reading any network names.
            </p>
            <small>SHA-256 fingerprint</small>
            <code>{status.fingerprint}</code>
          </>
        )}
        {status?.current && (
          <p>
            Current network <bdi>{quoted(status.current)}</bdi>
          </p>
        )}
        {last && (
          <p>
            {status?.state === "verified"
              ? "Connected to "
              : "Last verified by KamiruCho · "}
            <bdi>{quoted(last.name)}</bdi>
            <small> · {new Date(last.at).toLocaleString()}</small>
          </p>
        )}
        {pending && (
          <p>
            {status.state === "reboot"
              ? "The camera requested a restart. KamiruCho has not restarted it."
              : status.state === "sent"
                ? "The camera accepted the request. Allow it time to reconnect."
                : status.state === "pending"
                  ? "The requested connection has not been verified yet."
                  : "The connection was interrupted. The change may have reached the camera. Check before trying again."}
            {status.ssid && (
              <>
                {" "}
                Target <bdi>{quoted(status.ssid)}</bdi>.
              </>
            )}
          </p>
        )}
      </div>
      {status?.state === "certificate" && (
        <button disabled={busy} onClick={() => run("trust")}>
          <ShieldCheck />
          Check fingerprint
        </button>
      )}
      {status?.state === "blocked" && tapo && tapoNotes[tapo] && (
        <>
          <b>Wi-Fi via Tapo · Experimental</b>
          <p>{tapoNotes[tapo]}</p>
          {tapo === "available" ? (
            <button
              className="primary"
              disabled={busy}
              onClick={() => run("tapoScan")}
            >
              <Radar />
              Scan using Tapo
            </button>
          ) : tapo === "disabled" ? (
            <button disabled={busy} onClick={() => go("drivers")}>
              Open driver settings
            </button>
          ) : (
            ["setup", "read", "compatibility", "denied", "paused"].includes(
              tapo,
            ) && (
              <button
                disabled={busy}
                onClick={() =>
                  go("cameras", { camera: cam.id, driver: "effishen.tapo" })
                }
              >
                Open Tapo controls
              </button>
            )
          )}
        </>
      )}
      {showDriver && (
        <>
          <p>
            For a second local option, check that Tapo is up to date, enabled
            and assigned to this camera in Drivers.
          </p>
          <button disabled={busy} onClick={() => go("drivers")}>
            Open driver settings
          </button>
        </>
      )}
      {checked && (
        <>
          <p>
            Choose a WPA2-Personal network with AES that this server can reach.
            Check the spelling and frequency band.
          </p>
          {tapo === "survey" && (
            <>
              <small>
                Experimental Tapo switch · The camera may refuse a change after
                initial setup.
              </small>
              <button disabled={busy} onClick={() => run("tapoScan")}>
                <Radar />
                Scan again
              </button>
            </>
          )}
          {status?.canScan && (
            <button disabled={busy} onClick={() => run("scan")}>
              <Radar />
              {status.networks ? "Scan again" : "Scan from camera"}
            </button>
          )}
          {status?.networks &&
            (status.networks.length ? (
              <label>
                Nearby networks
                <select
                  value={status.networks.includes(ssid) ? ssid : ""}
                  disabled={busy}
                  onChange={(e) => choose(e.target.value)}
                >
                  <option value="">Select a network</option>
                  {status.networks.map((n) => (
                    <option key={n} value={n}>
                      {quoted(n)}
                    </option>
                  ))}
                </select>
              </label>
            ) : (
              <p>No other compatible networks were found.</p>
            ))}
          {status?.manual && (
            <label>
              Network name (SSID)
              <input
                autoComplete="off"
                spellCheck={false}
                autoCapitalize="none"
                maxLength={32}
                value={ssid}
                disabled={busy}
                onChange={(e) => choose(e.target.value)}
              />
            </label>
          )}
          {(status?.manual || !!status?.networks?.length) && (
            <>
              <label>
                Wi-Fi passphrase
                <input
                  ref={phrase}
                  type="password"
                  autoComplete="new-password"
                  disabled={busy || !ssid}
                  onChange={() => setHint("")}
                />
              </label>
              <small>
                KamiruCho saves only the verified network name, encrypted
                locally. It never saves the passphrase or switches Wi-Fi
                automatically.
              </small>
              {hint && <p role="alert">{hint}</p>}
              <button
                disabled={busy || !ssid}
                className="primary"
                onClick={() => run("switch")}
              >
                Review change
              </button>
            </>
          )}
        </>
      )}
      {pending && status?.ticket && (
        <button
          disabled={busy}
          className="primary"
          onClick={() => run("verify")}
        >
          <RefreshCw />
          Verify connection
        </button>
      )}
      {(pending ||
        status?.state === "blocked" ||
        status?.state === "verified") && (
        <>
          {status.state === "blocked" && (
            <button disabled={busy} onClick={() => run("check")}>
              Check again
            </button>
          )}
          <p>
            If this camera gets a different IP address, update it here to keep
            its history, layout and assignments.
          </p>
          <button
            disabled={busy}
            onClick={() => {
              close();
              reconnect();
            }}
          >
            Reconnect at a new address
          </button>
        </>
      )}
    </section>
  );
}
