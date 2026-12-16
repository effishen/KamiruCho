//! Explicitly activated rules. The isolated worker evaluates counts and schedules.
//! Core owns permissions, expiry, storage, time, notifications and recorder access.
mod history;
mod runtime;
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
pub use runtime::start;
use tokio::sync::Semaphore;
use vision::index::{self, Rect};

use super::intelligence::ID;
const KEY: &str = "automation.book";
const MONITORS: &str = "automation.monitor";
const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
type Http<T> = std::result::Result<T, StatusCode>;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Plan {
    camera: String,
    zone: String,
    #[serde(rename = "box")]
    region: Option<Rect>,
    trigger: String,
    label: String,
    color: String,
    minimum: u8,
    duration: u32,
    days: u8,
    start: u16,
    end: u16,
    action: String,
    repeat: u32,
    reference: String,
    similarity: u8,
}
impl Plan {
    fn visual(&self) -> bool {
        matches!(self.trigger.as_str(), "change" | "object")
    }
    fn fixed(&self) -> bool {
        !self.reference.is_empty() && self.region.is_some()
    }
    fn record(&self) -> bool {
        self.action != "notify"
    }
    fn valid(&self, g: &Grant) -> bool {
        let cap = |name: &str| g.pkg.manifest.capabilities.iter().any(|v| v == name);
        let simple = |s: &str| s.len() <= 80 && !s.chars().any(|c| c.is_control());
        (1..=127).contains(&self.days)
            && self.start < 1440
            && self.end < 1440
            && self.duration <= 86400
            && (self.repeat == 0 || (5..=86400).contains(&self.repeat))
            && (1..=32).contains(&self.minimum)
            && (20..=100).contains(&self.similarity)
            && matches!(self.action.as_str(), "notify" | "record" | "both")
            && (!self.record() || cap("recordings.trigger"))
            && (self.action == "record" || cap("events.notify"))
            && (match self.trigger.as_str() {
                "schedule" => true,
                "offline" => cap("camera.status"),
                "object" | "change" => cap("observations.read"),
                _ => false,
            })
            && simple(&self.zone)
            && simple(&self.label)
            && simple(&self.color)
            && (self.reference.is_empty() || index::descriptor(&json!(self.reference)).is_some())
            && (!self.fixed() || self.minimum == 1)
            && self.region.is_none_or(|b| index::rect(&json!(b)).is_some())
            && (self.zone.is_empty() == self.region.is_none())
            && (self.visual()
                || self.region.is_none() && self.reference.is_empty() && self.minimum == 1)
            && (self.trigger == "object" || self.minimum == 1)
    }
    fn verify(&self, g: &Grant) -> Http<()> {
        if !g.selection.cameras.contains(&self.camera) {
            return Err(FORBIDDEN);
        }
        if !self.valid(g) {
            return Err(BAD);
        }
        Ok(())
    }
    fn gap(&self, v: Option<&Grant>) -> i64 {
        if self.trigger == "object" && !self.fixed() {
            let interval = v
                .and_then(|g| g.selection.config["interval"].as_i64())
                .unwrap_or(5);
            (interval + 3).clamp(4, 63) * 1000
        } else {
            3200
        }
    }
}
#[derive(Serialize, Deserialize, Clone)]
struct Rule {
    id: String,
    key: String,
    title: String,
    enabled: bool,
    plan: Plan,
    fired: Option<i64>,
}
#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    id: String,
    rule: String,
    title: String,
    camera: String,
    stamp: i64,
    action: String,
    recorded: String,
    seen: bool,
}
#[derive(Default, Serialize, Deserialize)]
struct Book {
    revision: String,
    rules: Vec<Rule>,
    entries: VecDeque<Entry>,
}
impl Book {
    fn load(db: &store::Store) -> Result<Self> {
        Ok(match db.unseal(KEY)? {
            Some(data) => serde_json::from_slice(&data)?,
            None => Self::default(),
        })
    }
    fn save(&self, db: &store::Store) -> Result<()> {
        db.seal(KEY, &serde_json::to_vec(self)?)
    }
    fn change(&mut self) {
        self.revision = random()
    }
    fn expire(&mut self, g: &Grant, now: i64) -> bool {
        let oldest = history::cutoff(g, now);
        let count = self.entries.len();
        self.entries.retain(|e| e.stamp >= oldest);
        self.entries.truncate(
            g.selection.config["history"]
                .as_u64()
                .unwrap_or(150)
                .clamp(20, 500) as usize,
        );
        self.entries.len() != count
    }
    fn filter(&mut self, ids: &[String]) {
        self.rules.retain(|r| ids.contains(&r.plan.camera));
        self.entries.retain(|e| ids.contains(&e.camera));
    }
    fn unread(&self) -> usize {
        self.entries.iter().filter(|e| !e.seen).count()
    }
}

pub(super) fn reorient(engine: &Engine, db: &store::Store, camera: &str) -> Result<usize> {
    let mut book = Book::load(db)?;
    let mut paused = 0;
    for rule in &mut book.rules {
        if rule.enabled && rule.plan.camera == camera && rule.plan.visual() {
            rule.enabled = false;
            rule.key = random();
            rule.fired = None;
            paused += 1;
        }
    }
    if paused != 0 {
        book.change();
        book.save(db)?
    }
    engine
        .tests
        .lock()
        .unwrap()
        .retain(|_, r| r.plan.camera != camera || !r.plan.visual());
    engine.taps.lock().unwrap().remove(camera);
    Ok(paused)
}

pub(super) fn check(db: &store::Store) -> Result<()> {
    Book::load(db)?;
    history::spans(db)?;
    Ok(())
}

pub(super) fn prune(db: &store::Store, allowed: &[String], keep: bool) -> Result<()> {
    if !keep {
        db.db
            .execute("DELETE FROM vault WHERE k IN (?1,?2)", [KEY, MONITORS])?;
        return Ok(());
    }
    let mut book = Book::load(db)?;
    let mut changed = false;
    for rule in &mut book.rules {
        if rule.enabled && !allowed.contains(&rule.plan.camera) {
            rule.enabled = false;
            rule.fired = None;
            rule.key = random();
            changed = true;
        }
    }
    if changed {
        book.change();
        book.save(db)?;
    }
    Ok(())
}

struct Receipt {
    at: Instant,
    session: String,
    revision: String,
    vision: Option<String>,
    plan: Plan,
}
#[derive(Default)]
pub struct Engine {
    taps: Mutex<BTreeMap<String, runtime::Tap>>,
    live: Mutex<BTreeMap<String, Value>>,
    tests: Mutex<HashMap<String, Receipt>>,
    fault: AtomicBool,
}
impl Engine {
    pub(super) fn clear(&self) {
        self.taps.lock().unwrap().clear();
        self.live.lock().unwrap().clear();
        self.tests.lock().unwrap().clear();
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    op: String,
    id: Option<String>,
    revision: Option<String>,
    title: Option<String>,
    plan: Option<Plan>,
    camera: Option<String>,
    #[serde(rename = "box")]
    region: Option<Rect>,
    jpeg: Option<String>,
    enabled: Option<bool>,
    receipt: Option<String>,
    since: Option<i64>,
    until: Option<i64>,
}
fn vision_grant(a: &App, camera: Option<&str>) -> Option<Grant> {
    a.host
        .grant(intelligence::ID, Some("observations.write"), camera)
        .ok()
}
fn status(a: &App, g: &Grant) -> Http<Value> {
    let mut book = Book::load(&a.db.lock().unwrap()).map_err(|_| ERROR)?;
    let cams = &g.selection.cameras;
    book.filter(cams);
    book.expire(g, frames::now_ms());
    let vision = vision_grant(a, None);
    let shared: Vec<_> = cams
        .iter()
        .filter(|c| {
            vision
                .as_ref()
                .is_some_and(|v| v.selection.cameras.contains(c))
        })
        .cloned()
        .collect();
    let zones = if shared.is_empty() {
        vec![]
    } else {
        a.host
            .vision
            .with(a, |db| index::regions(db, &shared))
            .map_err(|_| ERROR)?
    };
    if vision.is_some_and(|v| !v.valid(a)) {
        return Err(CONFLICT);
    }
    let armed: Vec<_> = cams.iter().filter(|c| recording::armed(a, c)).collect();
    let engine = &a.host.automation;
    let states = engine.live.lock().unwrap();
    let rules: Vec<_> = book
        .rules
        .iter()
        .map(|r| {
            json!({"id":r.id,"title":r.title,"enabled":r.enabled,
        "plan":r.plan,"last":r.fired,"progress":if r.enabled{states.get(&r.key)}else{None}})
        })
        .collect();
    Ok(
        json!({"rules":rules,"entries":book.entries,"unread":book.unread(),"revision":book.revision,
        "vision":shared,"zones":zones,"armed":armed,"fault":engine.fault.load(Ordering::Acquire)}),
    )
}
pub async fn unread(State(a): State<Shared>, h: HeaderMap) -> Reply {
    let user = session(&a, &h)?;
    user.require_admin()?;
    let Ok(g) = a.host.grant(ID, Some("events.notify"), None) else {
        return Ok(Json(json!({"count":0})));
    };
    let mut book = Book::load(&a.db.lock().unwrap()).map_err(|_| ERROR)?;
    book.filter(&g.selection.cameras);
    book.expire(&g, frames::now_ms());
    if !g.valid(&a) {
        return Err(CONFLICT);
    }
    Ok(Json(json!({"count":book.unread()})))
}

async fn edit(a: &App, g: &Grant, user: &Session, r: Request) -> Http<Value> {
    let _guard = a.host.operations.lock().await;
    if !user.valid() {
        return Err(DENIED);
    }
    if !g.valid(a) {
        return Err(CONFLICT);
    }
    let db = a.db.lock().unwrap();
    let mut book = Book::load(&db).map_err(|_| ERROR)?;
    if r.revision.as_ref() != Some(&book.revision) {
        return Err(CONFLICT);
    }
    let id = r.id.as_deref().unwrap_or("");
    let cams = &g.selection.cameras;
    let at = book
        .rules
        .iter()
        .position(|v| v.id == id && cams.contains(&v.plan.camera));
    match r.op.as_str() {
        "save" => {
            let title = r
                .title
                .filter(|s| {
                    !s.trim().is_empty() && s.len() <= 96 && !s.chars().any(char::is_control)
                })
                .ok_or(BAD)?;
            let plan = r.plan.ok_or(BAD)?;
            plan.verify(g)?;
            let enabled = r.enabled.ok_or(BAD)?;
            if enabled {
                let token = r.receipt.ok_or(CONFLICT)?;
                let mut tests = a.host.automation.tests.lock().unwrap();
                let proof = tests.get(&token).ok_or(CONFLICT)?;
                if proof.revision != g.revision
                    || proof.plan != plan
                    || proof.session != user.id
                    || proof.at.elapsed() > Duration::from_secs(900)
                {
                    return Err(CONFLICT);
                }
                if plan.record() && !recording::armed(a, &plan.camera) {
                    return Err(CONFLICT);
                }
                if plan.visual()
                    && vision_grant(a, Some(&plan.camera))
                        .is_none_or(|v| proof.vision.as_ref() != Some(&v.revision))
                {
                    return Err(CONFLICT);
                }
                if plan.fixed()
                    && book
                        .rules
                        .iter()
                        .filter(|s| {
                            s.enabled
                                && s.id != id
                                && s.plan.camera == plan.camera
                                && s.plan.fixed()
                        })
                        .count()
                        >= 4
                {
                    return Err(BAD);
                }
                tests.remove(&token);
            }
            let row = Rule {
                id: if id.is_empty() {
                    random()
                } else {
                    id.to_string()
                },
                key: random(),
                title,
                enabled,
                plan,
                fired: None,
            };
            log(
                "automation.rule",
                &format!("camera={} enabled={enabled}", row.plan.camera),
            );
            if id.is_empty() {
                if book.rules.len() >= 48 {
                    return Err(BAD);
                }
                book.rules.push(row)
            } else {
                book.rules[at.ok_or(FORBIDDEN)?] = row
            }
        }
        "pause" => {
            let rule = &mut book.rules[at.ok_or(FORBIDDEN)?];
            rule.enabled = false;
            rule.key = random();
            rule.fired = None;
            log("automation.paused", &rule.plan.camera)
        }
        "delete" => {
            let removed = book.rules.remove(at.ok_or(FORBIDDEN)?);
            log("automation.deleted", &removed.plan.camera)
        }
        "read" => {
            for e in &mut book.entries {
                if cams.contains(&e.camera) && (id.is_empty() || id == e.id) {
                    e.seen = true;
                }
            }
            log("automation.acknowledged", "admin")
        }
        "clear" => {
            book.entries
                .retain(|v| !v.seen || !cams.contains(&v.camera));
            log("automation.cleared", "read entries")
        }
        _ => return Err(BAD),
    }
    if !matches!(r.op.as_str(), "clear" | "read") {
        book.change()
    }
    book.save(&db).map_err(|_| ERROR)?;
    drop(db);
    status(a, g)
}

async fn reference(a: &Shared, g: &Grant, r: Request) -> Http<Value> {
    let id = r.camera.ok_or(BAD)?;
    if !g.selection.cameras.contains(&id) {
        return Err(FORBIDDEN);
    }
    let v = vision_grant(a, Some(&id)).ok_or(UNAVAILABLE)?;
    let (jpeg, region) = if let Some(jpeg) = r.jpeg {
        if jpeg.len() > 700000 {
            return Err(BAD);
        }
        (jpeg, [0, 0, 1000, 1000])
    } else {
        let region = r
            .region
            .filter(|z| index::rect(&json!(z)).is_some())
            .ok_or(BAD)?;
        let picture = vision::latest(a, &v, &id).ok_or(UNAVAILABLE)?;
        (STANDARD.encode(&picture.jpeg), region)
    };
    let data = v
        .call(
            a,
            json!({"op":"reference","camera":id,"jpeg":jpeg,"box":region}),
        )
        .await?;
    log("automation.reference", &id);
    Ok(json!({"signature":data["signature"],"color":data["color"]}))
}

pub async fn handle(State(a): State<Shared>, h: HeaderMap, Json(req): Json<Request>) -> Reply {
    let user = session(&a, &h)?;
    user.require_admin()?;
    let g = a.host.grant(ID, Some("rules.run"), req.camera.as_deref())?;
    let data = match req.op.as_str() {
        "status" => status(&a, &g)?,
        "reference" => reference(&a, &g, req).await?,
        "test" => history::test(&a, &g, &user, req).await?,
        _ => edit(&a, &g, &user, req).await?,
    };
    if !user.valid() {
        return Err(DENIED);
    }
    if !g.valid(&a) {
        return Err(CONFLICT);
    }
    Ok(Json(data))
}
