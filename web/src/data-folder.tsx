import { useEffect, useState } from "react";
import { ArrowRight, FolderOpen, Film } from "lucide-react";
import { Logo } from "./brand";
import { api } from "./live";

type Inventory = {
  path: string;
  files: number;
  bytes: number;
  operator: boolean;
  complete: boolean;
};

function size(bytes: number) {
  const unit = Math.min(4, Math.floor(Math.log(Math.max(bytes, 1)) / Math.log(1024)));
  return (bytes / 1024 ** unit).toLocaleString(undefined, { maximumFractionDigits: 1 }) +
    " " + ["B", "KB", "MB", "GB", "TB"][unit];
}

export function DataFolder({ later }: { later: () => void }) {
  const [info, setInfo] = useState<Inventory>();
  const [path, setPath] = useState("~/KamiruChoData");
  const [stage, setStage] = useState<"edit" | "moving" | "operator">("edit");
  const [error, setError] = useState("");
  useEffect(() => {
    api("data-folder").then((result: Inventory) => {
      if (result.complete) return later();
      setPath(result.path);
      setInfo(result);
    }).catch(() => setError("Could not check your recordings. Reload this page to try again."));
  }, []);
  useEffect(() => {
    if (stage === "edit") return;
    const since = Date.now();
    const timer = setInterval(async () => {
      try {
        const response = await fetch("/api/data-folder", { headers: { "X-Kamiru": "1" } });
        if (response.status === 401 || (response.ok && (await response.json()).complete)) {
          location.reload();
        } else if (stage === "moving" && Date.now() - since > 20000) {
          setStage("operator");
          setError("The server has not switched folders yet. Check the move on the server.");
        }
      } catch { /* Core is offline during the handover. */ }
    }, 1800);
    return () => clearInterval(timer);
  }, [stage]);
  const submit = async () => {
    setError("");
    try {
      const result = await api("data-folder", { path: path.trim(), media: !!info?.files });
      setStage(result.operator ? "operator" : "moving");
    } catch {
      setError("Check the folder name and reload to check for new recordings.");
    }
  };
  return (
    <main className="signin">
      <form className="card data-folder" onSubmit={e => { e.preventDefault(); if (info && stage === "edit") void submit(); }}>
        <Logo page="Data folder" />
        {stage === "edit" ? <>
          <h1>Where should KamiruCho save your data?</h1>
          <p>Keep cameras, accounts, settings and plugins together so you can reinstall KamiruCho or move to another server.</p>
          <label>Folder on the Ubuntu server
            <span className="folder-path"><FolderOpen size={18} />
              <input value={path} autoComplete="off" required maxLength={700}
                pattern="(?:~)?/(?:[A-Za-z0-9_\-][A-Za-z0-9._\-]*/)*[A-Za-z0-9_\-][A-Za-z0-9._\-]*/?"
                title="Use ~/folder or an absolute server path with letters, numbers, periods, underscores or dashes."
                onChange={e => setPath(e.target.value)} />
            </span>
          </label>
          <p className="folder-hint">Choose a new or empty folder outside the app. ~ means your Ubuntu home folder.</p>
          {info && info.files > 0 && <section className="folder-media">
            <Film size={21} />
            <div><strong>Move existing recordings too?</strong>
              <p>{info.files.toLocaleString()} local {info.files === 1 ? "file" : "files"} · {size(info.bytes)}</p>
              <p>Move local recordings and archives with your settings. External archives stay on their disks.</p>
            </div>
          </section>}
          <p>{info?.operator || path.startsWith("/") ? "Finish the move in the server terminal. " : ""}Recording pauses during the move. Sign in again after restart.</p>
          <p className="folder-hint">If you choose Later, keep the current folder until setup is complete.</p>
          {error && <p role="alert">{error}</p>}
          <div className="folder-actions">
            <button type="button" onClick={later}>Later</button>
            <button className="primary" disabled={!info || !path.trim()}>
              {!info ? "Checking files…" : info.files ? "Move data and recordings" : "Set up data folder"} <ArrowRight size={18} />
            </button>
          </div>
        </> : <>
          <h1>{stage === "operator" ? "Finish on your server" : "Moving your data"}</h1>
          <p className="folder-destination">{path}</p>
          {error && <p role="alert">{error}</p>}
          {stage === "operator" && <>
            <p>In the KamiruCho checkout, run this command as the usual Ubuntu user. Check the destination before you confirm.</p>
            <code>./kamirucho.sh --apply-data</code>
            <button type="button" onClick={() => { setStage("edit"); setError(""); }}>Change folder</button>
          </>}
          <p role="status">Keep the server on. This page will reconnect after the move.</p>
        </>}
      </form>
    </main>
  );
}
