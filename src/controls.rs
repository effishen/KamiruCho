//! A slow or unreachable head must not delay the stop timer on any other camera.
use crate::{BAD, Camera, DENIED, ERROR, Reply, Shared, log, lookup, onvif, session};
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, atomic::Ordering},
    time::{Duration, Instant},
};
use tokio::sync::Mutex as AsyncMutex;

struct Lease {
    owner: String,
    direction: String,
    deadline: Instant,
    camera: Camera,
}
type Head = Arc<AsyncMutex<Option<Lease>>>;
#[derive(Default)]
pub struct Controls(Mutex<HashMap<String, Head>>);
impl Controls {
    fn head(&self, id: &str) -> Head {
        self.0.lock().unwrap().entry(id.into()).or_default().clone()
    }
    pub async fn stop(&self, owner: Option<&str>) {
        let heads = self.0.lock().unwrap().values().cloned().collect::<Vec<_>>();
        let mut tasks = tokio::task::JoinSet::new();
        for head in heads {
            let owner = owner.map(str::to_owned);
            tasks.spawn(async move {
                let mut lease = head.lock().await;
                if lease
                    .as_ref()
                    .is_some_and(|l| owner.is_none() || owner.as_ref() == Some(&l.owner))
                    && let Some(l) = lease.take()
                {
                    halt(&l.camera).await;
                }
            });
        }
        while tasks.join_next().await.is_some() {}
    }
}

pub async fn owners(State(a): State<Shared>, h: HeaderMap) -> Reply {
    let s = session(&a, &h)?;
    let mut out = HashMap::new();
    for (id, head) in a.controls.0.lock().unwrap().iter() {
        if !s.permissions(id).view {
            continue;
        }
        match head.try_lock() {
            Ok(l) => {
                if let Some(l) = l.as_ref() {
                    out.insert(
                        id.clone(),
                        if l.owner == s.id {
                            "You"
                        } else {
                            "Other session"
                        },
                    );
                }
            }
            Err(_) => {
                out.insert(id.clone(), "Moving");
            }
        }
    }
    Ok(Json(json!(out)))
}

async fn halt(c: &Camera) -> bool {
    for _ in 0..2 {
        if onvif::motion(c, "stop").await.is_ok() {
            log("ptz.stop.ack", &c.id);
            return true;
        }
        log("ptz.stop.failed", &c.id);
    }
    false
}

async fn watchdog(head: Head) {
    loop {
        let deadline = {
            let mut lease = head.lock().await;
            let Some(l) = lease.as_ref() else { return };
            if Instant::now() >= l.deadline {
                log("ptz.expired", &l.camera.id);
                halt(&l.camera).await;
                lease.take();
                return;
            }
            l.deadline
        };
        tokio::time::sleep_until(deadline.into()).await;
    }
}

pub async fn motion(
    State(a): State<Shared>,
    h: HeaderMap,
    Path((id, dir)): Path<(String, String)>,
) -> Reply {
    let s = session(&a, &h)?;
    if !s.permissions(&id).pan {
        return Err(StatusCode::FORBIDDEN);
    }
    let c = lookup(&a, &id)?;
    if c.token.is_empty() || !matches!(dir.as_str(), "left" | "right" | "up" | "down" | "stop") {
        return Err(BAD);
    }
    let head = a.controls.head(&id);
    let issued = Instant::now();
    tokio::spawn(async move {
        let mut lease = head.lock().await;
        if lease.as_ref().is_some_and(|l| l.owner != s.id) {
            log("ptz.busy", &id);
            return Err(StatusCode::CONFLICT);
        }
        if dir == "stop" {
            let target = lease.take().map(|l| l.camera).unwrap_or(c);
            if !halt(&target).await {
                return Err(StatusCode::BAD_GATEWAY);
            }
        } else {
            if !s.alive.load(Ordering::Relaxed) || issued.elapsed() > Duration::from_millis(400) {
                return Err(DENIED);
            }
            if let Some(l) = lease.as_ref()
                && l.direction != dir
                && !halt(&l.camera).await
            {
                return Err(StatusCode::BAD_GATEWAY);
            }
            let idle = lease.is_none();
            *lease = Some(Lease {
                owner: s.id,
                direction: dir.clone(),
                deadline: issued + Duration::from_millis(650),
                camera: c.clone(),
            });
            if idle {
                tokio::spawn(watchdog(head.clone()));
            }
            if onvif::motion(&c, &dir).await.is_err() {
                log("ptz.move.failed", &id);
                halt(&c).await;
                lease.take();
                return Err(StatusCode::BAD_GATEWAY);
            }
            log("ptz.move.ack", &id);
        }
        Ok(Json(json!({})))
    })
    .await
    .map_err(|_| ERROR)?
}
