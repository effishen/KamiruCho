//! A slow or unreachable head must not delay the stop timer on any other camera.
use crate::{BAD, Camera, ERROR, Reply, Shared, log, lookup, onvif, session};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{Mutex as AsyncMutex, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError};

// Camera configuration and registration require exclusive access. Preset
// edits may share the registry while each holds its own idle camera head.
#[derive(Default)]
pub(super) struct CameraOps(RwLock<()>);
impl CameraOps {
    pub(super) async fn lock(&self) -> RwLockWriteGuard<'_, ()> {
        self.0.write().await
    }
    pub(super) fn try_lock(&self) -> Result<RwLockWriteGuard<'_, ()>, TryLockError> {
        self.0.try_write()
    }
    fn try_preset(&self) -> Result<RwLockReadGuard<'_, ()>, TryLockError> {
        self.0.try_read()
    }
}

struct Lease {
    owner: String,
    direction: String,
    started: Instant,
    deadline: Instant,
    camera: Camera,
}
type Head = Arc<AsyncMutex<Option<Lease>>>;
#[derive(Default)]
pub struct Controls(
    Mutex<HashMap<String, Head>>,
    Mutex<HashMap<(String, String), Instant>>,
);
impl Controls {
    fn head(&self, id: &str) -> Head {
        self.0.lock().unwrap().entry(id.into()).or_default().clone()
    }
    fn interrupt(&self, id: &str, owner: &str) {
        let mut stops = self.1.lock().unwrap();
        stops.retain(|_, t| t.elapsed() < Duration::from_secs(1));
        stops.insert((id.into(), owner.into()), Instant::now());
    }
    fn cancelled(&self, id: &str, owner: &str, at: Instant) -> bool {
        let stops = self.1.lock().unwrap();
        [owner, ""].iter().any(|who| {
            stops
                .get(&(id.into(), who.to_string()))
                .is_some_and(|stop| *stop >= at)
        })
    }
    pub(crate) fn reserve_idle(&self, id: &str) -> Result<impl Send + use<>, StatusCode> {
        let hold = self
            .head(id)
            .try_lock_owned()
            .map_err(|_| StatusCode::CONFLICT)?;
        if hold.is_some() {
            return Err(StatusCode::CONFLICT);
        }
        Ok(hold)
    }
    pub async fn clear(&self, id: &str) {
        self.interrupt(id, "");
        let head = self.head(id);
        let mut lease = head.lock().await;
        if let Some(active) = lease.take() {
            halt(&active.camera).await;
        }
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
                        } else if l.owner.starts_with("external:") {
                            "External app"
                        } else {
                            "Other session"
                        },
                    );
                }
            }
            Err(_) => {
                // Reading a preset angle also holds the head without moving it.
                out.insert(id.clone(), "Busy");
            }
        }
    }
    for id in crate::host::tapo::observed(&a) {
        if s.permissions(&id).view && crate::host::tapo::automatic(&a, &id) {
            out.entry(id).or_insert("Camera");
        }
    }
    Ok(Json(json!(out)))
}

async fn halt(c: &Camera) -> bool {
    for _ in 0..2 {
        if onvif::motion(c, onvif::Move::Stop).await.is_ok() {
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

/// Stored only inside the encrypted camera record. IDs stay unique when a
/// name is reused so a viewer never inherits access to a replacement target.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub struct Position {
    pub id: String,
    name: String,
    x: f32,
    y: f32,
    #[serde(default)]
    space: Option<onvif::PositionSpace>,
}

pub(crate) fn list(c: &Camera, allowed: &[String]) -> Vec<serde_json::Value> {
    c.positions
        .iter()
        .filter(|p| allowed.is_empty() || allowed.contains(&p.id))
        .map(|p| json!({"id":p.id,"name":p.name}))
        .collect()
}

#[derive(serde::Deserialize)]
pub struct PositionQuery {
    compare: Option<String>,
    #[serde(default)]
    saved: bool,
}
const POSITION_TOLERANCE: f32 = 0.002;

pub async fn positions(
    State(a): State<Shared>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<PositionQuery>,
) -> Reply {
    let s = session(&a, &h)?;
    let grant = s.permissions(&id);
    if !grant.moves() {
        return Err(StatusCode::FORBIDDEN);
    }
    let c = lookup(&a, &id)?;
    if c.token.is_empty() {
        return Err(BAD);
    }
    if query.compare.is_some() && !grant.preset_ids.is_empty() {
        return Err(StatusCode::FORBIDDEN);
    }
    // Opening the menu only needs the saved names from the encrypted record.
    // Fetch position feedback when saving a direction or checking alignment.
    if query.saved && query.compare.is_some() {
        return Err(BAD);
    }
    let feedback = if !query.saved
        && c.capabilities.feedback
        && grant.preset_ids.is_empty()
        && onvif::verify(&c).await.is_ok()
    {
        onvif::feedback(&c).await.ok()
    } else {
        None
    };
    // A command acknowledgement and even the camera's own coordinates
    // cannot prove visual alignment. Never issue a corrective movement.
    let mut comparison = None;
    if let Some(target) = query.compare {
        let saved = c
            .positions
            .iter()
            .find(|p| p.id == target)
            .ok_or(StatusCode::NOT_FOUND)?;
        if !onvif::PositionSpace::equivalent(saved.space, c.position_space) {
            return Err(StatusCode::CONFLICT);
        }
        let mut state = "unavailable";
        if let Some((x, y)) = feedback {
            tokio::time::sleep(Duration::from_millis(240)).await;
            if let Ok((u, v)) = onvif::feedback(&c).await {
                let _idle = a.controls.reserve_idle(&id)?;
                let current = lookup(&a, &id)?;
                if current.identity != c.identity
                    || current.login != c.login
                    || current.position_space != c.position_space
                    || current.token != c.token
                    || !current.positions.iter().any(|p| p.id == target)
                {
                    return Err(StatusCode::CONFLICT);
                }
                state = if (x - u).hypot(y - v) > POSITION_TOLERANCE {
                    "unstable"
                } else if (saved.x - u).hypot(saved.y - v) <= POSITION_TOLERANCE {
                    "matched"
                } else {
                    "offset"
                };
            }
        }
        log("ptz.preset.checked", &format!("{id} result={state}"));
        comparison = Some(state);
    }
    if !s.valid() || !grant.moves() {
        return Err(StatusCode::FORBIDDEN);
    }
    log("ptz.read", &id);
    Ok(Json(
        json!({"presets":list(&c,&grant.preset_ids),"feedback":feedback,"comparison":comparison}),
    ))
}

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum EditPosition {
    Check {},
    Save {
        name: String,
    },
    Overwrite {
        id: String,
        name: String,
        confirm: bool,
    },
    Rename {
        id: String,
        previous: String,
        name: String,
    },
    Remove {
        id: String,
        name: String,
        confirm: bool,
    },
    Reorder {
        id: String,
        name: String,
        order: Vec<String>,
        index: usize,
    },
}

// Bind each change to the exact entry the administrator reviewed, including
// when another session renames the entry or reuses its old name.
fn reviewed(c: &Camera, id: &str, name: &str) -> Result<usize, StatusCode> {
    c.positions
        .iter()
        .position(|p| p.id == id && p.name == name)
        .ok_or(StatusCode::PRECONDITION_FAILED)
}

// Only fixed codes from this module survive the error response filter.
// Never forward camera replies, names or credentials to the browser.
#[derive(Clone)]
pub(super) struct PresetIssue(&'static str);
impl PresetIssue {
    pub(super) fn header(self) -> axum::http::HeaderValue {
        axum::http::HeaderValue::from_static(self.0)
    }
}
fn issue(status: StatusCode, code: &'static str) -> axum::response::ErrorResponse {
    (axum::Extension(PresetIssue(code)), status).into()
}

fn valid_name(c: &Camera, name: &str, except: Option<&str>) -> axum::response::Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 48 || name.chars().any(char::is_control) {
        return Err(issue(BAD, "invalid-name"));
    }
    if c.positions
        .iter()
        .any(|p| Some(p.id.as_str()) != except && p.name.to_lowercase() == name.to_lowercase())
    {
        return Err(issue(StatusCode::CONFLICT, "duplicate"));
    }
    Ok(name.into())
}

// Capture physical feedback only. The caller holds the camera edit lock
// and the idle head for the entire read and the encrypted record update.
async fn capture_position(c: &Camera) -> axum::response::Result<(f32, f32)> {
    if c.token.is_empty() || !c.capabilities.feedback || !c.capabilities.absolute {
        return Err(issue(BAD, "unsupported"));
    }
    log("ptz.preset.read_position", &c.id);
    onvif::verify(c).await.map_err(|failure| {
        issue(
            StatusCode::BAD_GATEWAY,
            match failure {
                onvif::Verification::Credentials => "credentials",
                onvif::Verification::Identity => "identity-changed",
                onvif::Verification::Unavailable => "unavailable",
            },
        )
    })?;
    let (first_x, first_y) = onvif::feedback(c)
        .await
        .map_err(|_| issue(StatusCode::BAD_GATEWAY, "feedback-unavailable"))?;
    tokio::time::sleep(Duration::from_millis(240)).await;
    let (x, y) = onvif::feedback(c)
        .await
        .map_err(|_| issue(StatusCode::BAD_GATEWAY, "feedback-unavailable"))?;
    if (x - first_x).hypot(y - first_y) > POSITION_TOLERANCE {
        log("ptz.preset.unstable", &c.id);
        return Err(issue(StatusCode::CONFLICT, "unstable"));
    }
    Ok((x, y))
}

pub async fn edit_position(
    State(a): State<Shared>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(edit): Json<EditPosition>,
) -> axum::response::Result<Json<serde_json::Value>> {
    let s = session(&a, &h)?;
    s.require_admin()?;
    let _devices = a
        .camera_ops
        .try_preset()
        .map_err(|_| issue(StatusCode::CONFLICT, "camera-busy"))?;
    // Reserve the head before releasing the database snapshot. A second
    // edit must never save an older list after the first edit completes.
    let (mut c, _idle) = {
        let db = a.db.lock().unwrap();
        let c = crate::lookup_camera(&db, &id)?;
        let idle = a
            .controls
            .reserve_idle(&id)
            .map_err(|status| issue(status, "control-busy"))?;
        (c, idle)
    };
    let mut feedback = None;
    let (op, selected) = match edit {
        EditPosition::Check {} => {
            if c.token.is_empty() {
                return Err(BAD.into());
            }
            log("credential.use", &format!("{id} purpose=position_check"));
            log("ptz.preset.check", &format!("{id} actor={}", s.actor()));
            let Ok(Ok(space)) =
                tokio::time::timeout(Duration::from_secs(10), onvif::check_positions(&c)).await
            else {
                log("ptz.preset.unverified", &id);
                return Err(StatusCode::BAD_GATEWAY.into());
            };
            if !s.valid() {
                return Err(StatusCode::UNAUTHORIZED.into());
            }
            let current = lookup(&a, &id)?;
            if c.identity != current.identity
                || c.login != current.login
                || c.token != current.token
                || (c.capabilities.absolute
                    && !onvif::PositionSpace::equivalent(Some(space), c.position_space))
            {
                return Err(StatusCode::CONFLICT.into());
            }
            a.db.lock()
                .unwrap()
                .remember_space(&id, space)
                .map_err(|_| ERROR)?;
            a.notify();
            log("ptz.preset.supported", &id);
            return Ok(Json(json!({"supported":true})));
        }
        EditPosition::Save { name } => {
            if c.positions.len() >= 128 {
                return Err(issue(StatusCode::CONFLICT, "full"));
            }
            let name = valid_name(&c, &name, None)?;
            let (x, y) = capture_position(&c).await?;
            feedback = Some((x, y));
            let key = crate::random() + &crate::random();
            c.positions.push(Position {
                id: key.clone(),
                name,
                x,
                y,
                space: c.position_space,
            });
            ("save", key)
        }
        EditPosition::Overwrite {
            id: target,
            name,
            confirm: true,
        } => {
            let index = reviewed(&c, &target, &name)?;
            let (x, y) = capture_position(&c).await?;
            feedback = Some((x, y));
            let saved = &mut c.positions[index];
            // Grants to viewers and paired apps authorise one physical
            // target. Keep the slot and name but never retarget a grant.
            if saved.x != x
                || saved.y != y
                || !onvif::PositionSpace::equivalent(saved.space, c.position_space)
            {
                saved.id = crate::random() + &crate::random();
            }
            saved.x = x;
            saved.y = y;
            saved.space = c.position_space;
            ("overwrite", saved.id.clone())
        }
        EditPosition::Rename { id, previous, name } => {
            let index = reviewed(&c, &id, &previous)?;
            c.positions[index].name = valid_name(&c, &name, Some(&id))?;
            ("rename", id)
        }
        EditPosition::Remove {
            id,
            name,
            confirm: true,
        } => {
            let index = reviewed(&c, &id, &name)?;
            c.positions.remove(index);
            ("remove", String::new())
        }
        EditPosition::Reorder {
            id,
            name,
            order,
            index,
        } => {
            let from = reviewed(&c, &id, &name)?;
            // Compare with the list that was on screen under the edit lock.
            // Always move the stored object, including its access ID and space.
            if !c.positions.iter().map(|p| &p.id).eq(&order) {
                return Err(StatusCode::PRECONDITION_FAILED.into());
            }
            if index >= c.positions.len() || index == from {
                return Err(BAD.into());
            }
            let position = c.positions.remove(from);
            c.positions.insert(index, position);
            ("reorder", id)
        }
        _ => return Err(BAD.into()),
    };
    if !s.valid() {
        return Err(StatusCode::UNAUTHORIZED.into());
    }
    a.db.lock().unwrap().save(&c).map_err(|_| ERROR)?;
    a.notify();
    log(
        &format!("ptz.preset.{op}"),
        &format!("{id} actor={}", s.actor()),
    );
    Ok(Json(
        json!({"presets":list(&c,&[]),"selected":selected,"feedback":feedback}),
    ))
}

#[derive(Clone, Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Command {
    action: String,
    x: f32,
    y: f32,
    preset: String,
}
#[derive(serde::Deserialize)]
pub struct Group {
    ids: Vec<String>,
    #[serde(flatten)]
    command: Command,
}

pub async fn group(State(a): State<Shared>, h: HeaderMap, Json(req): Json<Group>) -> Reply {
    let s = session(&a, &h)?;
    let ids = req.ids.iter().collect::<std::collections::BTreeSet<_>>();
    if ids.is_empty()
        || ids.len() > 12
        || ids.len() != req.ids.len()
        || ids.iter().any(|id| uuid::Uuid::parse_str(id).is_err())
    {
        return Err(BAD);
    }
    let mut tasks = tokio::task::JoinSet::new();
    for id in req.ids {
        let (a, s, cmd) = (a.clone(), s.clone(), req.command.clone());
        tasks.spawn(async move {
            let result = perform(&a, &s, &id, cmd).await;
            (id, result)
        });
    }
    let mut out = HashMap::new();
    while let Some(result) = tasks.join_next().await {
        let (id, res) = result.map_err(|_| ERROR)?;
        out.insert(
            id,
            match res {
                Ok(()) => "Acknowledged",
                Err(StatusCode::CONFLICT) => "Busy",
                Err(StatusCode::PRECONDITION_FAILED) => "Preset limits changed",
                Err(StatusCode::FAILED_DEPENDENCY) => "Preset limits unavailable",
                Err(StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED) => "Denied",
                Err(StatusCode::NOT_FOUND) => "Removed",
                Err(StatusCode::BAD_GATEWAY) => "Unconfirmed",
                Err(StatusCode::REQUEST_TIMEOUT) => "Expired",
                Err(_) => "Unsupported",
            },
        );
    }
    Ok(Json(json!(out)))
}

pub async fn motion(
    State(a): State<Shared>,
    h: HeaderMap,
    Path((id, dir)): Path<(String, String)>,
) -> Reply {
    let s = session(&a, &h)?;
    let (x, y) = match dir.as_str() {
        "left" => (-0.35, 0.),
        "right" => (0.35, 0.),
        "up" => (0., 0.35),
        "down" => (0., -0.35),
        "stop" => (0., 0.),
        _ => return Err(BAD),
    };
    let action = if dir == "stop" { "stop" } else { "velocity" };
    perform(
        &a,
        &s,
        &id,
        Command {
            action: action.into(),
            x,
            y,
            ..Default::default()
        },
    )
    .await?;
    Ok(Json(json!({})))
}

pub(crate) async fn external(
    a: &Shared,
    s: &crate::Session,
    id: &str,
    action: &str,
    preset: String,
) -> Result<(), StatusCode> {
    if !s.id.starts_with("external:")
        || s.permissions(id).preset_ids.is_empty()
        || !matches!(action, "preset" | "renew" | "stop")
    {
        return Err(StatusCode::FORBIDDEN);
    }
    perform(
        a,
        s,
        id,
        Command {
            action: action.to_owned(),
            preset,
            ..Default::default()
        },
    )
    .await
}
async fn perform(a: &Shared, s: &crate::Session, id: &str, cmd: Command) -> Result<(), StatusCode> {
    let issued = Instant::now();
    let grant = s.permissions(id);
    let action = cmd.action.as_str();
    if !grant.pan
        || (!grant.moves() && action != "stop")
        || (action == "override" && !s.admin())
        || !(grant.preset_ids.is_empty()
            || matches!(action, "stop" | "renew")
            || action == "preset" && grant.preset_ids.contains(&cmd.preset))
    {
        log("ptz.denied", &s.actor());
        return Err(StatusCode::FORBIDDEN);
    }
    let c = lookup(a, id)?;
    if c.token.is_empty() {
        return Err(BAD);
    }
    if matches!(action, "stop" | "override") {
        a.controls
            .interrupt(id, if action == "override" { "" } else { &s.id });
    }
    let head = a.controls.head(id);
    let (a, s, id) = (a.clone(), s.clone(), id.to_string());
    // The worker owns the stop deadline even if its HTTP request goes away.
    tokio::spawn(async move {
        let mut lease = head.lock().await;
        let action = cmd.action.as_str();
        if action != "override" && lease.as_ref().is_some_and(|l| l.owner != s.id) {
            log("ptz.busy", &id);
            return Err(StatusCode::CONFLICT);
        }
        if matches!(action, "stop" | "override") {
            if s.id.starts_with("external:") && lease.is_none() {
                return Ok(());
            }
            let target = lease.take().map(|l| l.camera).unwrap_or(c);
            if !halt(&target).await {
                return Err(StatusCode::BAD_GATEWAY);
            }
            if action == "override" {
                log("ptz.override", &id);
                *lease = Some(Lease {
                    owner: s.id,
                    direction: "override".into(),
                    started: issued,
                    deadline: Instant::now() + Duration::from_secs(2),
                    camera: target,
                });
                tokio::spawn(watchdog(head.clone()));
            }
            return Ok(());
        }
        if crate::host::tapo::automatic(&a, &id) {
            log("ptz.camera_automatic", &id);
            return Err(StatusCode::CONFLICT);
        }
        let active = || {
            !a.controls.cancelled(&id, &s.id, issued)
                && s.valid()
                && grant.moves()
                && issued.elapsed() < Duration::from_millis(500)
        };
        if !active() {
            log("ptz.request_expired", &id);
            return Err(StatusCode::REQUEST_TIMEOUT);
        }
        if action == "renew" {
            let l = lease.as_mut().ok_or(StatusCode::CONFLICT)?;
            if !matches!(l.direction.as_str(), "preset" | "home")
                || l.started.elapsed() > Duration::from_secs(6)
                || l.deadline <= Instant::now()
            {
                return Err(StatusCode::CONFLICT);
            }
            l.deadline = issued + Duration::from_millis(650);
            return Ok(());
        }
        let (x, y) = c.orientation.direction(cmd.x, cmd.y);
        let length = x.hypot(y);
        let op = match action {
            "velocity"
                if (c.capabilities.continuous || !c.capabilities.stream_discovery)
                    && (0.02..=0.8).contains(&length) =>
            {
                onvif::Move::Velocity(x, y)
            }
            "step" if c.capabilities.relative && (0.001..=0.1).contains(&length) => {
                onvif::Move::Relative(x, y)
            }
            "home" if c.capabilities.home => onvif::Move::Home,
            "preset" if c.capabilities.absolute && c.capabilities.feedback => {
                // Only a saved local target can be recalled. Check under the
                // same lock used by deletion, including for restricted users.
                let current = lookup(&a, &id)?;
                let saved = current
                    .positions
                    .iter()
                    .find(|p| p.id == cmd.preset)
                    .ok_or(BAD)?;
                if !onvif::PositionSpace::equivalent(saved.space, c.position_space) {
                    return Err(StatusCode::PRECONDITION_FAILED);
                }
                onvif::Move::Absolute(saved.x, saved.y)
            }
            _ => return Err(BAD),
        };
        // A previous stream does not establish the identity of a new PTZ connection.
        if action == "preset"
            || lease.is_none()
            || lease.as_ref().is_some_and(|l| l.direction == "override")
        {
            // Keep all reads inside the original movement deadline. Do not
            // send an old target if the head now uses different coordinates.
            let check = async {
                onvif::verify(&c)
                    .await
                    .map_err(|_| StatusCode::BAD_GATEWAY)?;
                if action == "preset" {
                    let live = onvif::position_space(&c)
                        .await
                        .map_err(|_| StatusCode::FAILED_DEPENDENCY)?;
                    if !onvif::PositionSpace::equivalent(Some(live), c.position_space) {
                        return Err(StatusCode::PRECONDITION_FAILED);
                    }
                }
                Ok::<_, StatusCode>(())
            };
            tokio::time::timeout(Duration::from_millis(450), check)
                .await
                .map_err(|_| {
                    log("ptz.deferred", &id);
                    StatusCode::REQUEST_TIMEOUT
                })??;
        }
        let current = lookup(&a, &id)?;
        if !active()
            || current.login != c.login
            || current.orientation != c.orientation
            || current.position_space != c.position_space
            || current.token != c.token
            || current.identity != c.identity
        {
            log("ptz.request_expired", &id);
            return Err(StatusCode::REQUEST_TIMEOUT);
        }
        let idle = lease.is_none();
        if let Some(l) = lease.as_ref()
            && (l.direction != action || action != "velocity")
            && !halt(&l.camera).await
        {
            return Err(StatusCode::BAD_GATEWAY);
        }
        if !active() {
            log("ptz.request_expired", &id);
            return Err(StatusCode::REQUEST_TIMEOUT);
        }
        *lease = Some(Lease {
            owner: s.id.clone(),
            direction: action.into(),
            started: issued,
            deadline: issued + Duration::from_millis(650),
            camera: c.clone(),
        });
        if idle {
            tokio::spawn(watchdog(head.clone()));
        }
        if onvif::motion(&c, op).await.is_err() {
            log("ptz.move.failed", &id);
            halt(&c).await;
            lease.take();
            return Err(StatusCode::BAD_GATEWAY);
        }
        log(
            "ptz.move.ack",
            &format!("{id} actor={} op={action}", s.actor()),
        );
        Ok(())
    })
    .await
    .map_err(|_| ERROR)?
}
