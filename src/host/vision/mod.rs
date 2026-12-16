//! Scope every image to the active worker generation. Do not store pixels.
mod detail;
mod illumination;
pub(super) mod index;
mod library;
mod review;
use super::intelligence::ID;
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rusqlite::Connection;
use tokio::{sync::Semaphore, task::JoinHandle};
type Http<T> = std::result::Result<T, StatusCode>;
const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;

struct Latest {
    picture: Arc<frames::Picture>,
    row: Value,
    revision: String,
    latency: u128,
    skipped: u64,
}
#[derive(Default)]
pub struct Engine {
    latest: Mutex<HashMap<String, Latest>>,
    db: Mutex<Option<Connection>>,
    failure: AtomicBool,
    queue: library::Queue,
}
impl Engine {
    pub(super) fn forget(&self, camera: &str) {
        self.latest.lock().unwrap().remove(camera);
    }
    pub(super) fn with<T>(&self, a: &App, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut db = self.db.lock().unwrap();
        if db.is_none() {
            *db = Some(index::open(&a.state)?)
        }
        f(db.as_ref().ok_or("index")?)
    }
    pub(super) fn clear(&self, a: &App, keep: bool) -> Result<()> {
        self.latest.lock().unwrap().clear();
        if !keep {
            self.with(a, index::erase)?;
        }
        Ok(())
    }
}

pub fn start(a: &Shared) {
    library::start(a);
    let weak = Arc::downgrade(a);
    tokio::spawn(async move {
        let mut tasks = HashMap::<String, JoinHandle<()>>::new();
        let mut revision = String::new();
        let mut cleanup: Option<Instant> = None;
        let mut settings = String::new();
        loop {
            tokio::time::sleep(Duration::from_millis(240)).await;
            let Some(a) = weak.upgrade() else { break };
            if a.host.closing.load(Ordering::Acquire) {
                break;
            }
            let grant = a.host.grant(ID, Some("frames.sample"), None).ok();
            let new = grant
                .as_ref()
                .map(|g| g.revision.as_str())
                .unwrap_or_default();
            if revision != new {
                for (_, t) in tasks.drain() {
                    t.abort()
                }
                a.host.vision.latest.lock().unwrap().clear();
                revision = new.into();
            }
            let installed = a.host.slots.lock().unwrap().get(ID).map(|s| {
                (
                    s.revision.clone(),
                    s.install.selection.config["days"].as_i64().unwrap_or(7),
                )
            });
            if let Some((key, days)) = installed
                && (settings != key
                    || cleanup.is_none_or(|t| t.elapsed() >= Duration::from_secs(120)))
            {
                cleanup = Some(Instant::now());
                settings = key.clone();
                let weak = weak.clone();
                tokio::task::spawn_blocking(move || {
                    let Some(a) = weak.upgrade() else { return };
                    if !a.state.join("extensions/observations.sqlite").exists() {
                        return;
                    }
                    let engine = &a.host.vision;
                    let cleanup = engine.with(&a, |db| {
                        let valid = a
                            .host
                            .slots
                            .lock()
                            .unwrap()
                            .get(ID)
                            .is_some_and(|s| s.revision == key);
                        if valid {
                            index::expire(db, days)
                        } else {
                            Ok(0)
                        }
                    });
                    match cleanup {
                        Ok(n) if n > 0 => log("vision.expired", &format!("entries={n}")),
                        Ok(_) => {}
                        Err(_) => {
                            engine.failure.store(true, Ordering::Release);
                            log("vision.index_failed", "retention")
                        }
                    }
                });
            }
            let Some(g) = grant else { continue };
            if !g
                .pkg
                .manifest
                .capabilities
                .iter()
                .any(|s| s == "observations.write")
            {
                continue;
            }
            let sel = &g.selection;
            let hz = sel.config["sampling"].as_u64().unwrap_or(1).clamp(1, 4);
            tasks.retain(|_, v| !v.is_finished());
            for (pos, id) in sel.cameras.iter().enumerate() {
                if tasks.contains_key(id) {
                    continue;
                }
                if let Ok(camera) = lookup(&a, id) {
                    let profile = if camera.formats.len() > 1 { 2 } else { 1 };
                    if let Ok(rx) = a.frames.subscribe(&a, &camera, profile) {
                        let task = tokio::spawn(sample(
                            weak.clone(),
                            g.clone(),
                            id.clone(),
                            rx,
                            Duration::from_millis(1000 / hz),
                            Duration::from_millis(
                                1000 * pos as u64 / sel.cameras.len() as u64 / hz,
                            ),
                        ));
                        tasks.insert(id.clone(), task);
                    }
                }
            }
        }
        for (_, t) in tasks {
            t.abort()
        }
    });
}

fn observation(reply: Value, camera: &str, stamp: i64, clip: Option<&str>) -> Http<Value> {
    if !reply["objects"].is_array() || !reply["motion"].is_number() || !reply["scene"].is_object() {
        return Err(BAD);
    }
    let mut data = json!({"camera":camera,"stamp":stamp,"clip":clip});
    for k in [
        "engine", "model", "version", "motion", "objects", "scene", "sampled", "gap",
    ] {
        data[k] = reply[k].clone()
    }
    Ok(data)
}
fn write(a: &App, g: &Grant, row: &Value) -> Result<()> {
    a.host.vision.with(a, |db| {
        if !g.valid(a) {
            return err("revoked");
        }
        index::store(db, row)
    })
}
async fn area_features(
    a: &App,
    g: &Grant,
    camera: &str,
    jpeg: &[u8],
    regions: &[index::Rect],
    row: &mut Value,
) {
    if regions.is_empty() {
        return;
    }
    let mut list = vec![];
    let jpeg = STANDARD.encode(jpeg);
    for zone in regions.iter().take(20) {
        if !g.valid(a) {
            break;
        }
        if let Ok(v) = g
            .call(
                a,
                json!({"op":"reference","camera":camera,"jpeg":jpeg,"box":zone}),
            )
            .await
        {
            list.push(json!({"box":zone,"signature":v["signature"]}));
        }
    }
    if !list.is_empty() {
        row["areas"] = json!(list);
    }
}

pub(super) fn latest(a: &App, g: &Grant, camera: &str) -> Option<Arc<frames::Picture>> {
    let latest = a.host.vision.latest.lock().unwrap();
    let item = latest.get(camera)?;
    (item.revision == g.revision && item.picture.taken.elapsed() < Duration::from_secs(3))
        .then(|| item.picture.clone())
}

async fn sample(
    weak: std::sync::Weak<App>,
    g: Grant,
    camera: String,
    mut rx: frames::Receiver,
    interval: Duration,
    phase: Duration,
) {
    let mut last = 0;
    let mut indexed = 0;
    let mut skipped = 0;
    let mut deadline = Instant::now() + phase;
    while rx.changed().await.is_ok() {
        let Some(shot) = rx.borrow_and_update().clone() else {
            continue;
        };
        if Instant::now() < deadline {
            continue;
        }
        deadline = Instant::now() + interval.saturating_sub(Duration::from_millis(25));
        let Some(a) = weak.upgrade() else { break };
        if !g.valid(&a) {
            break;
        }
        if shot.taken.elapsed() > Duration::from_secs(1) || shot.serial == last {
            skipped += 1;
            continue;
        }
        last = shot.serial;
        let now = Instant::now();
        let request = json!({"op":"frame","stamp":shot.stamp,"camera":camera,"jpeg":STANDARD.encode(&shot.jpeg)});
        let Ok(reply) = g.call(&a, request).await else {
            skipped += 1;
            continue;
        };
        if shot.taken.elapsed() > Duration::from_secs(3) {
            skipped += 1;
            continue;
        }
        let Ok(mut row) = observation(reply, &camera, shot.stamp, None) else {
            continue;
        };
        let engine = &a.host.vision;
        let areas = a.host.automation.areas(&camera, &g.revision, shot.stamp);
        area_features(&a, &g, &camera, &shot.jpeg, &areas, &mut row).await;
        if !g.valid(&a) {
            break;
        }
        if rx.borrow().is_none() {
            break;
        }
        a.host.automation.accept(&camera, &g.revision, &row);
        if row["sampled"] == true
            || row["areas"].is_array()
            || row["objects"].as_array().is_some_and(|arr| !arr.is_empty())
            || shot.stamp - indexed >= 10000
        {
            indexed = shot.stamp;
            let data = row.clone();
            let app = a.clone();
            let grant = g.clone();
            let ok = tokio::task::spawn_blocking(move || write(&app, &grant, &data))
                .await
                .is_ok_and(|r| r.is_ok());
            if !ok && !engine.failure.swap(true, Ordering::AcqRel) {
                log("vision.index_failed", "sample")
            }
            if ok {
                engine.failure.store(false, Ordering::Release)
            }
        }
        if !g.valid(&a) {
            break;
        }
        let mut latest = engine.latest.lock().unwrap();
        if rx.borrow().is_none() {
            break;
        }
        latest.insert(
            camera.clone(),
            Latest {
                picture: shot,
                row,
                revision: g.revision.clone(),
                latency: now.elapsed().as_millis(),
                skipped,
            },
        );
    }
}

fn live(a: &App, g: &Grant, preview: Option<&str>) -> Value {
    let mut items = json!({});
    let latest = a.host.vision.latest.lock().unwrap();
    for id in &g.selection.cameras {
        let Some(item) = latest.get(id).filter(|i| {
            i.revision == g.revision && i.picture.taken.elapsed() < Duration::from_secs(4)
        }) else {
            continue;
        };
        let mut row = item.row.clone();
        row["latencyMs"] = json!(item.latency);
        row["ageMs"] = json!(item.picture.taken.elapsed().as_millis());
        row["skipped"] = json!(item.skipped);
        if preview == Some(id) {
            row["jpeg"] = json!(STANDARD.encode(&item.picture.jpeg))
        }
        items[id] = row;
    }
    items
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    plan: Option<review::Plan>,
    pair: Option<review::Pair>,
    op: String,
    camera: Option<String>,
    name: Option<String>,
    region: Option<index::Rect>,
    filter: Option<index::Filter>,
    jpeg: Option<String>,
    clip: Option<String>,
    scope: Option<String>,
}
// Playback inside Intelligence uses the same grant and storage boundary as
// analysis. A clip can have moved from local storage since the last query.
pub(crate) async fn scene(a: &App, user: &Session, id: &str, route: &str) -> Http<Vec<u8>> {
    user.require_admin()?;
    let (scope, camera) = route.split_once(':').ok_or(BAD)?;
    let camera = uuid::Uuid::parse_str(camera).map_err(|_| BAD)?.to_string();
    let grant = a.host.grant(ID, Some("observations.read"), Some(&camera))?;
    let remote = match scope {
        "local" => false,
        "archive" if grant.selection.archive == Some(true) => true,
        _ => return Err(FORBIDDEN),
    };
    let valid = || grant.valid(a) && user.valid();
    let (_, bytes) = recording::analysis_clip(a, &camera, id, remote, valid).await?;
    let data = exports::playback(bytes, true, exports::Playback::Compatible).await?;
    if !valid() {
        return Err(FORBIDDEN);
    }
    Ok(data)
}

pub(super) static READS: Semaphore = Semaphore::const_new(3);
static REPLAY: Semaphore = Semaphore::const_new(1);

pub async fn handle(State(a): State<Shared>, h: HeaderMap, Json(req): Json<Command>) -> Reply {
    let user = session(&a, &h)?;
    user.require_admin()?;
    let camera = req.camera.as_deref();
    let g = a.host.grant(
        ID,
        Some(match req.op.as_str() {
            "index" | "scan" | "pause" | "resume" | "retry" | "search" => "observations.read",
            _ => "observations.write",
        }),
        camera,
    )?;
    let data = match req.op.as_str() {
        "index" | "scan" | "pause" | "resume" | "retry" => {
            library::control(&a, &g, &req.op, req.scope.as_deref()).await?
        }
        "plan" | "reviews" | "review" => a
            .host
            .vision
            .with(&a, |db| {
                if !g.valid(&a) {
                    return err("revoked");
                }
                review::edit(db, req, &g.selection.cameras)
            })
            .map_err(|_| BAD)?,
        "status" => {
            let details = g.call(&a, json!({"op":"engine"})).await?;
            let regions = a
                .host
                .vision
                .with(&a, |db| index::regions(db, &g.selection.cameras))
                .map_err(|_| UNAVAILABLE)?;
            json!({"engine":details["engine"],"detector":details["detector"],"regions":regions,"fault":a.host.vision.failure.load(Ordering::Acquire),"live":live(&a,&g,camera)})
        }
        "region" => {
            let camera = camera.ok_or(BAD)?;
            let name = req.name.as_deref().ok_or(BAD)?;
            a.host
                .vision
                .with(&a, |db| {
                    if !g.valid(&a) {
                        return err("revoked");
                    }
                    index::region(db, camera, name, &json!(req.region))
                })
                .map_err(|_| BAD)?;
            log("vision.region", camera);
            json!({"ok":true})
        }
        "search" => {
            let _guard = READS
                .try_acquire()
                .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
            let mut f = req.filter.unwrap_or_default();
            f.archives = g.selection.archive == Some(true);
            if f.camera
                .as_ref()
                .is_some_and(|id| !g.selection.cameras.contains(id))
            {
                return Err(FORBIDDEN);
            }
            let cams = g.selection.cameras.clone();
            let app = a.clone();
            log("vision.search", "admin");
            tokio::task::spawn_blocking(move || {
                let db = index::open(&app.state)?;
                index::search(&db, &cams, &f)
            })
            .await
            .map_err(|_| ERROR)?
            .map_err(|_| BAD)?
        }
        "reference" => {
            let camera = camera.ok_or(BAD)?;
            let jpeg = req.jpeg.ok_or(BAD)?;
            if jpeg.len() > 700000 {
                return Err(BAD);
            }
            let box_ = req.region.unwrap_or([0, 0, 1000, 1000]);
            let reply = g
                .call(
                    &a,
                    json!({"op":"reference","camera":camera,"jpeg":jpeg,"box":box_}),
                )
                .await?;
            log("vision.reference", camera);
            json!({"color":reply["color"],"signature":reply["signature"]})
        }
        "replay" => {
            if !g
                .pkg
                .manifest
                .capabilities
                .iter()
                .any(|v| v == "recordings.analyze")
            {
                return Err(FORBIDDEN);
            }
            let _slot = REPLAY
                .try_acquire()
                .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
            replay(
                &a,
                &user,
                &g,
                camera.ok_or(BAD)?,
                req.clip.as_deref().ok_or(BAD)?,
            )
            .await?
        }
        _ => return Err(BAD),
    };
    if !user.valid() {
        return Err(DENIED);
    }
    if !g.valid(&a) {
        return Err(CONFLICT);
    }
    Ok(Json(data))
}

async fn replay(a: &Shared, user: &Session, g: &Grant, camera: &str, clip: &str) -> Http<Value> {
    log("vision.replay", camera);
    let epoch = a.host.vision.queue.epoch();
    let (meta, bytes, _) =
        recording::read_scoped(a, user, clip, false, g.selection.archive == Some(true)).await?;
    if uuid::Uuid::parse_str(meta["camera"].as_str().ok_or(BAD)?)
        .map_err(|_| BAD)?
        .to_string()
        != camera
    {
        return Err(FORBIDDEN);
    }
    let start = meta["startMs"].as_i64().ok_or(BAD)?;
    let end = meta["endMs"].as_i64().ok_or(BAD)?;
    let zones = a
        .host
        .vision
        .with(a, |db| index::regions(db, &[camera.to_owned()]))
        .map_err(|_| ERROR)?
        .into_iter()
        .filter_map(|s| index::rect(&s["box"]))
        .collect::<Vec<_>>();
    let shots = exports::sampled_frames(bytes, 60).await?;
    let job = random();
    let mut entries = vec![];
    for (i, jpeg) in shots.into_iter().enumerate() {
        if !g.valid(a) || !user.valid() {
            return Err(FORBIDDEN);
        }
        let stamp = start + i as i64 * 1000;
        if stamp >= end {
            break;
        }
        let r=g.call(a,json!({"op":"replay","jpeg":STANDARD.encode(&jpeg),"stamp":stamp,"camera":camera,"job":job})).await?;
        let mut row = observation(r, camera, stamp, Some(clip))?;
        area_features(a, g, camera, &jpeg, &zones, &mut row).await;
        entries.push(row);
        tokio::time::sleep(Duration::from_millis(35)).await;
    }
    if entries.is_empty() {
        return Err(UNAVAILABLE);
    }
    let count = entries.len();
    a.host
        .vision
        .with(a, |db| {
            if !g.valid(a) {
                return err("revoked");
            }
            if epoch!=a.host.vision.queue.epoch() {
                let present:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM clip_index WHERE clip=?1 AND camera=?2 AND remote=?3)",rusqlite::params![clip,camera,meta["remote"]==true],|r|r.get(0))?;
                if !present{return err("changed clip")}
            }
            library::commit(db, clip, camera, meta["remote"] == true, end, &entries)
        })
        .map_err(|_| UNAVAILABLE)?;
    log("vision.indexed", &format!("{camera} samples={count}"));
    Ok(json!({"count":count,"startMs":start,"endMs":end,"partial":end-start>60000}))
}

/// Never answer an app from a full-frame index. A fresh replay job runs on
/// the approved crop without touching live tracks or writing observations.
pub(super) async fn app_ready(a: &App, camera: &str) -> bool {
    let Ok(g) = a.host.grant(ID, Some("models.local"), Some(camera)) else {
        return false;
    };
    g.call(a, json!({"op":"engine"}))
        .await
        .is_ok_and(|v| v["engine"] == "ready")
}
pub(super) async fn app_objects(
    a: &App,
    camera: &str,
    jpeg: &[u8],
    stamp: i64,
) -> Http<(Grant, Value)> {
    let g = a.host.grant(ID, Some("models.local"), Some(camera))?;
    let _slot = REPLAY
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let reply=g.call(a,json!({"op":"replay","camera":camera,"job":random(),"jpeg":STANDARD.encode(jpeg),"stamp":stamp})).await?;
    if reply["engine"] != "ready" || reply["sampled"] != true {
        return Err(UNAVAILABLE);
    }
    let objects=reply["objects"].as_array().ok_or(UNAVAILABLE)?.iter()
        .map(|o|json!({"label":o["label"],"box":o["box"],"score":o["score"],"color":o["color"],"state":o["state"]})).collect::<Vec<_>>();
    Ok((g, Value::Array(objects)))
}

pub(crate) fn new_recordings(a: &App) {
    a.host.vision.queue.recent()
}
pub(crate) fn rescan(a: &App) {
    a.host.vision.queue.refresh()
}

pub(crate) async fn changed_recordings(a: &Shared, ids: Vec<String>, remote: bool) {
    if ids.is_empty() {
        return;
    }
    let app = a.clone();
    if !matches!(
        tokio::task::spawn_blocking(move || library::changed(&app, &ids, remote)).await,
        Ok(Ok(()))
    ) {
        log("intelligence.reconcile.deferred", "catalogue");
        rescan(a)
    }
}
