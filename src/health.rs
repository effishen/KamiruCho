//! Export aggregate operational data only. Never serialise credentials, raw logs,
//! connection strings, SDP, device addresses or private account information.
use crate::{ERROR, Reply, Shared, session};
use axum::{Json, extract::State, http::HeaderMap};
use serde_json::json;
use std::{sync::atomic::Ordering, time::Instant};

pub async fn report(State(app): State<Shared>, headers: HeaderMap) -> Reply {
    session(&app, &headers)?.require_admin()?;
    let cameras = app.db.lock().unwrap().cameras().map_err(|_| ERROR)?;
    let users = app
        .sessions
        .lock()
        .unwrap()
        .values()
        .filter(|s| s.until > Instant::now() && s.alive.load(Ordering::Relaxed))
        .map(|s| s.name.clone())
        .collect::<std::collections::HashSet<_>>()
        .len();
    let data = app.streams.metrics(&cameras);
    let (installed, workers, failed) = app.host.activity();
    let (apps, views) = app.host.external_activity();
    let rss_kib = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                line.strip_prefix("VmRSS:")?
                    .split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
        });
    let disk = std::fs::metadata(&app.state).ok().and_then(|_| {
        let path = std::ffi::CString::new(app.state.as_os_str().as_encoded_bytes()).ok()?;
        let mut buf = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: path is NUL terminated and statvfs only writes to the provided buffer.
        let status = unsafe { libc::statvfs(path.as_ptr(), buf.as_mut_ptr()) };
        if status != 0 {
            return None;
        }
        // SAFETY: a successful statvfs call initialised the structure.
        let fs = unsafe { buf.assume_init() };
        Some(fs.f_bavail.saturating_mul(fs.f_frsize))
    });
    Ok(Json(json!({
        "version":env!("CARGO_PKG_VERSION"),"architecture":std::env::consts::ARCH,
        "uptime":app.started.elapsed().as_secs(),"sessions":users,"cameras":cameras.len(),
        "mode":if std::env::var_os("KAMIRU_SERVICE").is_some(){"systemd"}else{"manual"},
        "frames":app.frames.stats(),"apps":apps,"appViews":views,
        "extensions":{"installed":installed,"running":workers,"faults":failed},
        "memoryKiB":rss_kib,"freeBytes":disk,"streams":data,
        "sampledAt":time::OffsetDateTime::now_utc().unix_timestamp()
    })))
}
