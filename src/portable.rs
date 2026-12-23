//! Only an administrator can request a move. Only the local operator can
//! change a service registration. Never pass a browser path to a shell.
use crate::*;
use std::fs;

const KEY: &str = "storage.pending.v1";
const DEFAULT: &str = "~/KamiruChoData";

pub fn pending() -> bool {
    std::env::var_os("KAMIRU_PORTABLE").is_none()
        && (std::env::var_os("KAMIRU_SETUP").is_some()
            || std::env::var_os("KAMIRU_SERVICE").is_some())
}

fn operator() -> bool {
    std::env::var_os("KAMIRU_SERVICE").is_some()
        || std::env::var_os("KAMIRU_SETUP_LAUNCHER").is_none()
}

fn inventory() -> Result<(u64, u64)> {
    let (mut count, mut bytes) = (0, 0);
    let previous = PathBuf::from(std::env::var("KAMIRU_STATE")?).join("recordings");
    for root in [
        PathBuf::from(std::env::var("KAMIRU_RECORDINGS")?),
        PathBuf::from(std::env::var("KAMIRU_ARCHIVE_ROOT")?),
        previous,
    ] {
        if !root.try_exists()? {
            continue;
        }
        if !root.symlink_metadata()?.is_dir() {
            return err("recording folder");
        }
        let mut dirs = vec![root];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    dirs.push(entry.path());
                } else if kind.is_file() && entry.file_name() != ".kamirucho-volume" {
                    let size = match entry.metadata() {
                        Ok(meta) => meta.len(),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                        Err(e) => return Err(e.into()),
                    };
                    count += 1;
                    bytes += size;
                }
            }
        }
    }
    Ok((count, bytes))
}

pub async fn info(State(a): State<Shared>, h: HeaderMap) -> Reply {
    session(&a, &h)?.require_admin()?;
    if !pending() {
        return Ok(Json(json!({"complete":true})));
    }
    let (files, bytes) = tokio::task::spawn_blocking(inventory)
        .await
        .map_err(|_| ERROR)?
        .map_err(|_| ERROR)?;
    let saved = a.db.lock().unwrap().layout(KEY);
    let choice = serde_json::from_str::<Choice>(&saved).ok();
    Ok(Json(json!({
        "path":choice.as_ref().map_or(DEFAULT, |v| &v.path),
        "files":files,"bytes":bytes,"requested":choice.is_some(),"operator":operator()
    })))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    path: String,
    media: bool,
}

pub async fn request(
    State(a): State<Shared>,
    h: HeaderMap,
    Json(mut choice): Json<Choice>,
) -> Reply {
    session(&a, &h)?.require_admin()?;
    if !pending() {
        return Err(StatusCode::CONFLICT);
    }
    choice.path = choice.path.trim().trim_end_matches('/').to_owned();
    let path = choice
        .path
        .strip_prefix("~/")
        .or_else(|| choice.path.strip_prefix('/'))
        .ok_or(BAD)?;
    if path.len() > 700
        || path.split('/').any(|s| {
            s.is_empty()
                || s.starts_with('.')
                || s.len() > 255
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
    {
        return Err(BAD);
    }
    if !choice.media
        && tokio::task::spawn_blocking(inventory)
            .await
            .map_err(|_| ERROR)?
            .map_err(|_| ERROR)?
            .0
            != 0
    {
        return Err(StatusCode::CONFLICT);
    }
    let value = serde_json::to_string(&choice).map_err(|_| ERROR)?;
    a.db.lock()
        .unwrap()
        .save_layout(KEY, &value)
        .map_err(|_| ERROR)?;
    log("storage.requested", "administrator");
    let mut local = operator() || !choice.path.starts_with("~/");
    if !local {
        // The launcher runs as the current unprivileged user after the HTTP
        // response. It independently checks the path, PID and database lock.
        let launcher = std::env::var_os("KAMIRU_SETUP_LAUNCHER").ok_or(ERROR)?;
        let owner = std::process::id().to_string();
        let mut child = std::process::Command::new(launcher);
        use std::os::unix::process::CommandExt;
        use std::process::Stdio;
        child
            .arg("--apply-data")
            .env("KAMIRU_AUTO_MOVE", owner)
            .env_remove("KAMIRU_STATE")
            .env_remove("KAMIRU_CONFIG")
            .env_remove("KAMIRU_SETUP_LAUNCHER")
            .env_remove("KAMIRU_SETUP")
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .process_group(0);
        match child.spawn() {
            Ok(mut job) => {
                std::thread::spawn(move || job.wait());
            }
            Err(_) => local = true,
        }
    }
    Ok(Json(json!({"operator":local})))
}
