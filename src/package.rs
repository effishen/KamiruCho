//! Verify before installation and at every boot. Only reviewed adapters have grants.
use crate::{Result, Value, err, json};
use base64::{Engine, engine::general_purpose::STANDARD};
use openssl::{pkey::PKey, sign::Verifier};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    process::{Child, Command},
    time::timeout,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    ed25519: String,
    mldsa65: String,
}

#[derive(Clone)]
pub struct Package {
    pub raw: String,
    pub version: String,
    pub digest: String,
    pub library: bool,
    pub orientation: bool,
    pub hevc: bool,
    sources: Vec<u8>,
}

const LAUNCH: &str = r#"import sys,json,os
from pathlib import Path
os.umask(0o077)
for name,text in json.loads(sys.stdin.buffer.readline()).items():
    Path(name).write_text(text)
sys.path.insert(0, '/package')
import runpy
runpy.run_path(sys.argv.pop(1),run_name='__main__')
"#;

impl Package {
    pub fn verify(raw: String) -> Result<Self> {
        if raw.len() > 262144 {
            return err("size");
        }
        let env: Envelope = serde_json::from_str(&raw)?;
        let data = STANDARD.decode(env.payload)?;
        for (key, sig) in [
            (
                include_str!("../packaging/publisher-ed25519.pub"),
                env.ed25519,
            ),
            (
                include_str!("../packaging/publisher-mldsa65.pub"),
                env.mldsa65,
            ),
        ] {
            let key = PKey::public_key_from_der(&STANDARD.decode(key.trim())?)?;
            if !Verifier::new_without_digest(&key)?.verify_oneshot(&STANDARD.decode(sig)?, &data)? {
                return err("signature");
            }
        }
        let files: std::collections::BTreeMap<String, String> = serde_json::from_slice(&data)?;
        let library = files.contains_key("library.py");
        if files.len() != 4 + usize::from(library)
            || !["worker.py", "storage.py", "capture.py", "kamirucho.json"]
                .iter()
                .all(|s| files.contains_key(*s))
        {
            return err("files");
        }
        let (version, orientation, hevc) = crate::extensions::recording(&files["kamirucho.json"])?;
        let digest = openssl::sha::sha256(&data)
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect();
        let mut sources = serde_json::to_vec(&files)?;
        sources.push(b'\n');
        Ok(Self {
            raw,
            version,
            digest,
            sources,
            library,
            orientation,
            hevc,
        })
    }
    pub fn info(&self) -> Value {
        json!({"version":self.version,"digest":self.digest,"id":"effishen.recording","library":self.library,"orientation":self.orientation,"hevc":self.hevc})
    }
    pub async fn launch(
        &self,
        media: &Path,
        archive: Option<&crate::archive::Grant>,
        stream: Option<(&str, bool, crate::Orientation)>,
    ) -> Result<Child> {
        let mut cmd = archive.map_or_else(|| Command::new("/usr/bin/bwrap"), |dest| dest.command());
        cmd.env_clear()
            .args([
                "--unshare-all",
                "--die-with-parent",
                "--new-session",
                "--clearenv",
                "--ro-bind",
                "/usr",
                "/usr",
                "--symlink",
                "usr/lib",
                "/lib",
                "--symlink",
                "usr/lib64",
                "/lib64",
                "--dev",
                "/dev",
                "--tmpfs",
                "/tmp",
                "--dir",
                "/package",
                "--setenv",
                "HOME",
                "/tmp",
                "--setenv",
                "PATH",
                "/usr/bin",
                "--setenv",
                "OPENBLAS_NUM_THREADS",
                "1",
                "--setenv",
                "GST_DEBUG",
                "0",
                "--bind",
            ])
            .arg(media)
            .arg("/media");

        cmd.args([
            "--chdir",
            "/package",
            "/usr/bin/prlimit",
            "--core=0",
            "--nofile=256",
            "--as=1610612736",
            "/usr/bin/python3",
            "-I",
            "-B",
            "-c",
            LAUNCH,
        ]);
        if let Some((camera, audio, orientation)) = stream {
            cmd.args([
                "/package/capture.py",
                camera,
                if audio { "audio" } else { "silent" },
            ]);
            if orientation != crate::Orientation::Normal {
                if !self.orientation {
                    return err("recording orientation");
                }
                cmd.arg(json!(orientation).as_str().ok_or("orientation")?);
            }
        } else {
            cmd.arg("/package/worker.py");
        }
        let mut child = cmd
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        if let Some(grant) = archive {
            child
                .stdin
                .as_mut()
                .ok_or("stdin")?
                .write_all(&grant.line()?)
                .await?;
        }
        timeout(
            Duration::from_secs(8),
            child
                .stdin
                .as_mut()
                .ok_or("stdin")?
                .write_all(&self.sources),
        )
        .await??;
        Ok(child)
    }
    pub async fn call(
        &self,
        media: &Path,
        archive: Option<&crate::archive::Grant>,
        mut request: Value,
    ) -> Result<Value> {
        request["api"] = json!(1);
        let mut child = self.launch(media, archive, None).await?;
        let mut stdin = child.stdin.take().ok_or("stdin")?;
        stdin.write_all(&serde_json::to_vec(&request)?).await?;
        drop(stdin);
        let result = timeout(
            Duration::from_secs(if archive.is_some() { 24 } else { 10 }),
            child.wait_with_output(),
        )
        .await??;
        let reply: Value = serde_json::from_slice(&result.stdout).inspect_err(|_| {
            crate::log("plugin.no_reply", "check sandbox and dependencies");
        })?;
        if !result.status.success() || reply["api"] != 1 || reply["ok"] != true {
            let code = reply["error"].as_str().unwrap_or("worker");
            crate::log(
                "plugin.failed",
                if code.bytes().all(|v| v.is_ascii_lowercase() || v == b'_') {
                    code
                } else {
                    "worker"
                },
            );
            return err("worker");
        }
        Ok(reply)
    }
}

pub fn discover(root: Option<&PathBuf>) -> Vec<Package> {
    let mut packs = vec![];
    if let Some(files) = root.and_then(|root| std::fs::read_dir(root).ok()) {
        for entry in files.flatten().take(128) {
            if entry.path().extension().is_some_and(|ext| ext == "kcp")
                && entry.file_type().is_ok_and(|t| t.is_file())
                && entry.metadata().is_ok_and(|m| m.len() <= 262144)
                && let Ok(raw) = std::fs::read_to_string(entry.path())
                && let Ok(pkg) = Package::verify(raw)
            {
                packs.push(pkg);
            }
        }
    }
    packs
}

// Interactive discovery uses anonymous GETs only. No camera or local file data
// enters the request. Never use a repository name as publisher authentication.
pub(crate) async fn public_get(url: &str, limit: usize) -> Result<Vec<u8>> {
    let result = Command::new("/usr/bin/curl")
        .env_clear()
        .kill_on_drop(true)
        .args([
            "-q",
            "--silent",
            "--fail",
            "--location",
            "--max-redirs",
            "3",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "18",
            "--max-filesize",
            &limit.to_string(),
            "--user-agent",
            "KamiruCho-Extension-Manager",
            url,
        ])
        .stdin(Stdio::null())
        .output()
        .await?;
    if !result.status.success() || result.stdout.len() > limit {
        return err("download");
    }
    Ok(result.stdout)
}

pub async fn github(source: &str) -> Result<Value> {
    const REPO: &str = "effishen/KamiruCho-Plugin-Recording";
    if source == "discover" {
        let data = public_get(
            "https://api.github.com/search/repositories?q=topic%3Akamirucho-plugin&per_page=20",
            524288,
        )
        .await?;
        let list: Value = serde_json::from_slice(&data)?;
        let names = list["items"]
            .as_array()
            .ok_or("items")?
            .iter()
            .filter_map(|r| r["full_name"].as_str())
            .filter(|s| {
                s.len() <= 160
                    && s.split('/').count() == 2
                    && s.bytes()
                        .all(|v| v.is_ascii_alphanumeric() || b"/-._".contains(&v))
            })
            .collect::<Vec<_>>();
        return Ok(json!({"repositories":names}));
    }
    if source != format!("https://github.com/{REPO}") {
        return err("unsupported publisher");
    }
    let data = public_get(
        &format!("https://api.github.com/repos/{REPO}/releases?per_page=10"),
        1048576,
    )
    .await?;
    let list: Value = serde_json::from_slice(&data)?;
    for release in list.as_array().ok_or("releases")? {
        if release["draft"] != false {
            continue;
        }
        if let Some(tag) = release["tag_name"].as_str()
            && tag.starts_with('v')
            && tag.len() <= 64
            && tag
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
            && release["assets"].as_array().is_some_and(|arr| {
                arr.iter()
                    .any(|item| item["name"] == "KamiruCho-Plugin-Recording.kcp")
            })
        {
            let raw=public_get(&format!("https://github.com/{REPO}/releases/download/{tag}/KamiruCho-Plugin-Recording.kcp"),262144).await?;
            let pkg = Package::verify(String::from_utf8(raw)?)?;
            if format!("v{}", pkg.version) != tag {
                return err("tag");
            }
            return Ok(json!({"pack":pkg.info(),"raw":pkg.raw}));
        }
    }
    err("no signed release")
}
