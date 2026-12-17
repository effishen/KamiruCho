import { KamiruIcon } from "./brand";
import { useEffect, useState } from "react";
import { X, Download, Activity } from "lucide-react";
import { Audit } from "./account";
import { api, type Cam } from "./live";

type Sample = {
  camera: number;
  profile: number;
  viewers: number;
  browserViewers: number;
  codec: number;
  ageMs: number | null;
  retries: number;
  dropped: number;
  inputGaps: number;
  inputIntervals: number;
  videoIntervals: number;
  inputIntervalMaxMs: number;
  videoIntervalMaxMs: number;
  packets: number;
  bitrateKbps: number;
  avDeltaMs: number | null;
  sourceClockSeconds: number | null;
};
type Metrics = {
  mode: string;
  version: string;
  architecture: string;
  uptime: number;
  memoryKiB: number | null;
  freeBytes: number | null;
  sessions: number;
  apps: number;
  appViews: number;
  cameras: number;
  sampledAt: number;
  streams: Sample[];
  extensions: { installed: number; running: number; faults: number };
};
function duration(seconds: number) {
  const minutes = Math.floor(seconds / 60);
  return minutes
    ? Math.floor(minutes / 60) + "h " + (minutes % 60) + "m"
    : seconds + "s";
}
export function Health({ cams, close }: { cams: Cam[]; close: () => void }) {
  const [data, set] = useState<Metrics>();
  const [stale, failed] = useState(false);
  const [release, note] = useState(""),
    [checking, check] = useState(false);
  async function updates() {
    check(true);
    note("");
    try {
      const info = await api("updates", {});
      note(
        info.newer
          ? "Release " +
              info.available +
              " is listed. Run ./kamirucho.sh --update on the host to verify and prepare it."
          : "No newer release listed. Latest on GitHub · " + info.available,
      );
    } catch {
      note("Could not check releases. Local operation continues.");
    } finally {
      check(false);
    }
  }
  useEffect(() => {
    let closed = false,
      timer = 0;
    async function update() {
      try {
        const result = await api("health");
        if (!closed) {
          set(result);
          failed(false);
        }
      } catch {
        if (!closed) failed(true);
      }
      if (!closed) timer = window.setTimeout(update, 2000);
    }
    update();
    return () => {
      closed = true;
      clearTimeout(timer);
    };
  }, []);
  function download() {
    if (!data) return;
    const a = document.createElement("a");
    a.href = URL.createObjectURL(
      new Blob([JSON.stringify(data, null, 2)], { type: "application/json" }),
    );
    a.download = "kamirucho-health-" + data.sampledAt + ".json";
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  }
  return (
    <div className="settings-pane">
      <section className="card health" aria-label="System health">
        <div className="spread">
          <h2 className="row">
            <Activity />
            System health
          </h2>
          <button title="Close" onClick={close}>
            <X />
          </button>
        </div>
        {stale ? (
          <p role="alert">Refresh failed. Last known values shown.</p>
        ) : (
          !data && <p>Checking Core…</p>
        )}
        {data && (
          <>
            <p>
              KamiruCho {data.version} · {data.mode} · {data.architecture}
            </p>
            <div className="numbers">
              <div>
                Uptime<b>{duration(data.uptime)}</b>
              </div>
              <div>
                Signed-in users<b>{data.sessions}</b>
              </div>
              <div>
                Core memory
                <b>
                  {data.memoryKiB
                    ? Math.round(data.memoryKiB / 1024) + " MiB"
                    : "—"}
                </b>
              </div>
              <div>
                Free space
                <b>
                  {data.freeBytes != null
                    ? (data.freeBytes / 1073741824).toFixed(1) + " GiB"
                    : "—"}
                </b>
              </div>
            </div>
            {data.apps > 0 && (
              <p>
                Kamiru API · {data.apps} paired apps · {data.appViews} active
                views
              </p>
            )}
            <p>
              Extension workers · {data.extensions.running} active of{" "}
              {data.extensions.installed} installed · {data.extensions.faults}{" "}
              faults
            </p>
            <h3>Stream activity</h3>
            {cams.length === 0 && <p>No cameras registered</p>}
            {cams.map((cam, i) => {
              const streams = data.streams.filter(
                (s) => s.camera === i && s.viewers > 0,
              );
              return (
                <div className="stream" key={cam.id}>
                  <b>
                    <KamiruIcon /> {cam.name}
                  </b>
                  {!streams.length && <small>Idle</small>}
                  {streams.map((s) => (
                    <div key={s.profile}>
                      <span
                        className={
                          s.ageMs !== null && s.ageMs < 2500 ? "ok" : "waiting"
                        }
                      >
                        <i />
                        {s.profile === 1 ? "Main" : "Low"} ·{" "}
                        {s.ageMs === null
                          ? "Waiting for video"
                          : s.ageMs + " ms since last packet"}
                      </span>
                      <small>
                        {s.codec === 265
                          ? s.browserViewers
                            ? "HEVC · H.264 preview · "
                            : "HEVC · "
                          : s.codec === 264
                            ? "H.264 · "
                            : ""}
                        {s.viewers} subscriptions · {s.retries} retries ·{" "}
                        {s.inputGaps} input gaps · {s.dropped} preview drops ·{" "}
                        {s.bitrateKbps} kbps
                        {s.avDeltaMs != null
                          ? " · A/V offset " + s.avDeltaMs + " ms"
                          : s.packets > 0
                            ? " · No PCMA audio detected"
                            : ""}
                        {s.sourceClockSeconds != null &&
                          " · Camera clock at check " +
                            s.sourceClockSeconds +
                            " s"}
                      </small>
                      {(s.inputIntervals > 0 || s.videoIntervals > 0) && (
                        <small>
                          Video intervals over 500 ms · {s.inputIntervals} at
                          input
                          {s.inputIntervals > 0 &&
                            " (longest " + s.inputIntervalMaxMs + " ms)"}{" "}
                          · {s.videoIntervals} after parsing
                          {s.videoIntervals > 0 &&
                            " (longest " + s.videoIntervalMaxMs + " ms)"}
                        </small>
                      )}
                    </div>
                  ))}
                </div>
              );
            })}
            <details className="finder">
              <summary>Core updates</summary>
              <p>
                This check contacts GitHub for public release information. The
                launcher compares the source archive with the Git commit and
                asks before updating. A Core restart closes active streams.
              </p>
              <button disabled={checking} onClick={updates}>
                {checking ? "Checking…" : "Check Core releases"}
              </button>
              {release && <p role="status">{release}</p>}
            </details>
            <Audit />
            <button className="primary" disabled={stale} onClick={download}>
              <Download />
              Download diagnostics
            </button>
            <p>
              Includes system and stream counters. Camera names, addresses,
              credentials and media stay out of the file.
            </p>
          </>
        )}
      </section>
    </div>
  );
}
