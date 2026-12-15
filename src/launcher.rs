//! Launcher checks run against the candidate binary before any service change.
use crate::*;
use rusqlite::OptionalExtension;
use std::{fs, os::unix::fs::FileTypeExt, path::Path as DiskPath};
use tokio::{io::AsyncWriteExt, net::UnixListener};

pub fn check() -> Result<()> {
    let state = PathBuf::from(std::env::var("KAMIRU_STATE")?);
    let conf = PathBuf::from(std::env::var("KAMIRU_CONFIG")?);
    let path = state.join("core.sqlite");
    if !path.exists() {
        return Ok(());
    }
    let db = store::Store::inspect(&path, &conf)?;
    if db
        .db
        .query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))?
        != "ok"
    {
        return err("database");
    }
    db.cameras()?;
    db.removed()?;
    db.viewers()?;
    let hash: Option<String> = db
        .db
        .query_row("SELECT v FROM settings WHERE k=?1", [account::KEY], |r| {
            r.get(0)
        })
        .optional()?;
    let hash = hash.unwrap_or(fs::read_to_string(conf.join("admin.hash"))?);
    if !PasswordHash::new(&hash).is_ok_and(|h| h.algorithm.as_str() == "argon2id") {
        return err("admin");
    }
    host::check(&db)?;
    recording::summary(&path)?;
    log("preflight.ok", env!("CARGO_PKG_VERSION"));
    Ok(())
}

pub fn snapshot(a: &App) -> Result<Value> {
    let cams = a.db.lock().unwrap().cameras()?;
    let stats = a.streams.metrics(&cams);
    let subscribers = stats
        .iter()
        .map(|s| s["viewers"].as_u64().unwrap_or_default())
        .sum::<u64>();
    let now = Instant::now();
    let sessions = a.sessions.lock().unwrap();
    let current = sessions
        .values()
        .filter(|s| s.until > now && s.alive.load(Ordering::Acquire))
        .collect::<Vec<_>>();
    let users = current
        .iter()
        .map(|s| &s.name)
        .collect::<std::collections::HashSet<_>>()
        .len();
    let active = current.len();
    drop(current);
    drop(sessions);
    let recording = a.recording.activity();
    let (additional, workers, faults) = a.host.activity();
    let failed = stats
        .iter()
        .filter(|r| {
            r["viewers"] != 0 && (r["fault"] == 1 || r["ageMs"].as_u64().is_some_and(|n| n > 4000))
        })
        .count();
    Ok(json!({
        "version":env!("CARGO_PKG_VERSION"),"uptime":a.started.elapsed().as_secs(),
        "cameras":cams.len(),"users":users,"sessions":active,"subscriptions":subscribers,
        "apps":a.host.external_activity().0,"recordings":recording.recording,
        "continuous":recording.continuous,"confirmed":recording.confirmed,"overdue":recording.overdue,
        "plugins":recording.installed+additional,"jobs":recording.jobs+workers,
        "faults":recording.faults+failed+faults
    }))
}

// No camera addresses, names or tokens cross the workspace socket.
pub fn status(app: &Shared) -> Result<()> {
    let path = app.state.join("launcher.sock");
    if let Ok(meta) = fs::symlink_metadata(&path) {
        if !meta.file_type().is_socket() {
            return err("launcher socket collision");
        }
        fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    if std::env::var_os("KAMIRU_SERVICE").is_some() {
        // systemd's umask initially masks the operator's inherited named ACL.
        // Restore that mask for this socket only. The data directory excludes others.
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o660))?;
    }
    let weak = Arc::downgrade(app);
    tokio::spawn(async move {
        while let Ok((mut conn, _)) = listener.accept().await {
            let Some(app) = weak.upgrade() else { break };
            let Ok(info) = snapshot(&app) else { continue };
            let _ = tokio::time::timeout(
                Duration::from_millis(300),
                conn.write_all(info.to_string().as_bytes()),
            )
            .await;
        }
    });
    Ok(())
}
pub fn remove(state: &DiskPath) {
    let path = state.join("launcher.sock");
    if path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_socket())
    {
        let _ = fs::remove_file(path);
    }
}

/// Metadata is advisory only. Source activation also requires a local signature
/// check and an exact match between the commit and all archive members.
pub async fn releases(State(a): State<Shared>, h: HeaderMap) -> Reply {
    session(&a, &h)?.require_admin()?;
    static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _permit = LIMIT
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    log("update.check", "github");
    let data = package::public_get(
        "https://api.github.com/repos/effishen/KamiruCho/releases?per_page=20",
        1048576,
    )
    .await
    .map_err(|_| StatusCode::BAD_GATEWAY)?;
    let rows: Vec<Value> = serde_json::from_slice(&data).map_err(|_| StatusCode::BAD_GATEWAY)?;
    let version = semver::Version::parse(env!("CARGO_PKG_VERSION")).map_err(|_| ERROR)?;
    let available = rows
        .iter()
        .filter_map(|item| {
            if item["draft"] != false {
                return None;
            }
            let tag = item["tag_name"].as_str()?.strip_prefix('v')?;
            let v = semver::Version::parse(tag).ok()?;
            if tag.len() > 64 || (!v.pre.is_empty() && version.pre.is_empty()) {
                return None;
            }
            let assets = item["assets"].as_array()?;
            if ["", ".ed25519.sig", ".mldsa65.sig"]
                .into_iter()
                .all(|suffix| {
                    let name = format!("KamiruCho-{tag}.tar.gz{suffix}");
                    assets.iter().any(|entry| entry["name"] == name)
                })
            {
                Some(v)
            } else {
                None
            }
        })
        .max()
        .ok_or(StatusCode::NOT_FOUND)?;
    log("update.checked", "core");
    Ok(Json(
        json!({"available":available.to_string(),"newer":available>version}),
    ))
}
