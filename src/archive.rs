//! A location identifies a directory on this host. Core never receives NAS credentials.
use crate::*;
use std::process::Stdio;
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};

const KEY: &str = "plugin.archive.v1";
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Location {
    kind: String,
    path: String,
}
#[derive(Clone, Serialize)]
pub struct Grant {
    path: PathBuf,
    kind: String,
}
pub struct Destinations {
    local: Option<PathBuf>,
    label: Option<String>,
    operator: Option<PathBuf>,
    active: Mutex<Option<Location>>,
    pub slot: tokio::sync::Semaphore,
}

impl Destinations {
    pub fn load(db: &store::Store) -> Self {
        let local = std::env::var_os("KAMIRU_ARCHIVE_ROOT").map(PathBuf::from);
        let label = std::env::var("KAMIRU_ARCHIVE_LABEL")
            .ok()
            .or_else(|| local.as_ref().map(|p| p.to_string_lossy().into_owned()));
        let operator = std::env::var_os("KAMIRU_ARCHIVE").map(PathBuf::from);
        let saved = db.layout(KEY);
        let active = if saved.is_empty() {
            operator.as_ref().map(|_| Location {
                kind: "grant".into(),
                path: String::new(),
            })
        } else {
            serde_json::from_str(&saved).unwrap_or_default()
        };
        Self {
            local,
            label,
            operator,
            active: Mutex::new(active),
            slot: tokio::sync::Semaphore::new(2),
        }
    }
    pub fn info(&self) -> Value {
        let active = self.active.lock().unwrap();
        json!({"local":self.label,"operator":self.operator.is_some(),"active":*active})
    }
    pub fn resolve(&self, loc: &Location) -> Option<Grant> {
        let path = &loc.path;
        if loc.kind == "grant" && path.is_empty() {
            return Some(Grant {
                kind: "grant".into(),
                path: self.operator.clone()?,
            });
        }
        if !matches!(loc.kind.as_str(), "local" | "smb" | "nfs" | "other")
            || path.len() > 1024
            || !path.starts_with('/')
            || path
                .chars()
                .any(|c| c.is_control() || matches!(c, '\\' | ':' | '@'))
            || path
                .split('/')
                .skip(1)
                .any(|q| matches!(q, "" | "." | "..") || q.len() > 255)
        {
            return None;
        }
        let full = PathBuf::from(path);
        let resolved = if let Some(label) = &self.label
            && let Ok(part) = full.strip_prefix(label)
        {
            let mut path = self.local.clone()?;
            if !part.as_os_str().is_empty() {
                path.push(part);
            }
            path
        } else if full.starts_with("/mnt") || full.starts_with("/media") {
            if full.components().count() < 3 {
                return None;
            }
            full
        } else {
            return None;
        };
        Some(Grant {
            kind: loc.kind.clone(),
            path: resolved,
        })
    }
    pub fn current(&self) -> Option<Grant> {
        self.active
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|loc| self.resolve(loc))
    }
    pub fn save(&self, db: &store::Store, location: Option<Location>) -> Result<()> {
        db.save_layout(KEY, &serde_json::to_string(&location)?)?;
        *self.active.lock().unwrap() = location;
        Ok(())
    }
}

impl Grant {
    pub fn command(&self) -> Command {
        let mut cmd = Command::new("/usr/bin/python3");
        cmd.env_clear()
            .args(["-I", "-B", "-c", include_str!("../packaging/archive.py")]);
        cmd
    }
    pub fn line(&self) -> Result<Vec<u8>> {
        let mut input = serde_json::to_vec(self)?;
        input.push(b'\n');
        Ok(input)
    }
    pub async fn read(&self, id: &str, size: u64) -> Result<Vec<u8>> {
        let mut cmd = self.command();
        let mut child = cmd
            .arg("read")
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut data = serde_json::to_vec(
            &json!({"kind":self.kind,"path":self.path,"file":format!("{id}.mp4"),"bytes":size}),
        )?;
        data.push(b'\n');
        child.stdin.take().ok_or("pipe")?.write_all(&data).await?;
        let out = timeout(Duration::from_secs(20), child.wait_with_output()).await??;
        if !out.status.success() || out.stdout.len() != size as usize {
            return err("unavailable");
        }
        Ok(out.stdout)
    }
}
