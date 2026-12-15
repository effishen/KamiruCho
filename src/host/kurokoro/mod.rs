//! The HTTPS boundary lives in Core. A game never receives a browser session,
//! camera endpoint, underlying stream or recording handle.
mod images;
mod protocol;
mod recent;
use super::*;
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use openssl::{memcmp, rand::rand_bytes, sha::sha256};
pub use protocol::game;

pub const ID: &str = "effishen.kurokoro";
const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
const LIMIT: StatusCode = StatusCode::TOO_MANY_REQUESTS;
type Http<T> = std::result::Result<T, StatusCode>;
type Rect = [u16; 4];
const WHOLE: Rect = [0, 0, 1000, 1000];
const IDLE: Duration = Duration::from_secs(4);

fn secret() -> Http<String> {
    let mut bytes = [0u8; 32];
    rand_bytes(&mut bytes).map_err(|_| ERROR)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
fn label(name: &str) -> bool {
    !name.trim().is_empty()
        && name.trim() == name
        && name.len() <= 64
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn has(g: &Grant, cap: &str) -> bool {
    g.pkg.official && g.pkg.manifest.capabilities.iter().any(|item| item == cap)
}
fn assigned(a: &App, camera: Option<&str>) -> Http<Grant> {
    let g = a.host.grant(ID, Some("eyes.pair"), camera)?;
    if !has(&g, "eyes.live") || a.host.closing.load(Ordering::Acquire) || *a.revision.borrow() == 0
    {
        return Err(UNAVAILABLE);
    }
    Ok(g)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    id: String,
    revision: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    camera: String,
    alias: String,
    orientation: Orientation,
    crop: Rect,
    fps: u8,
    #[serde(default)]
    recent: bool,
    #[serde(default)]
    audio: bool,
    #[serde(default)]
    archive: bool,
    #[serde(default)]
    presets: Vec<String>,
    provider: Option<Model>,
}
impl View {
    fn check(&self, a: &App, g: &Grant) -> Http<()> {
        if !label(&self.alias)
            || !g.selection.cameras.contains(&self.camera)
            || !(1..=6).contains(&self.fps)
            || !images::valid(self.crop)
            || (self.audio || self.archive) && !self.recent
            || self.presets.len() > 16
            || self.presets.iter().collect::<BTreeSet<_>>().len() != self.presets.len()
        {
            return Err(BAD);
        }
        let c = lookup(a, &self.camera)?;
        if self.orientation != c.orientation {
            return Err(CONFLICT);
        }
        for (enabled, cap) in [
            (self.recent, "eyes.recent"),
            (self.audio, "eyes.audio"),
            (self.archive, "eyes.archive"),
            (!self.presets.is_empty(), "eyes.preset"),
            (self.provider.is_some(), "eyes.question"),
        ] {
            if enabled && !has(g, cap) {
                return Err(FORBIDDEN);
            }
        }
        if !self.presets.is_empty()
            && (self.crop != WHOLE
                || !c.capabilities.absolute
                || !c.capabilities.feedback
                || c.token.is_empty()
                || !self
                    .presets
                    .iter()
                    .all(|id| c.positions.iter().any(|p| &p.id == id)))
        {
            return Err(FORBIDDEN);
        }
        if let Some(m) = &self.provider {
            intelligence::game_model(a, &self.camera, &m.id, &m.revision)?;
        }
        if self.recent && !a.recording.recent_enabled(&self.camera) {
            return Err(CONFLICT);
        }
        Ok(())
    }
}
struct Eye {
    view: Arc<View>,
    gate: Arc<Mutex<Instant>>,
    active: Option<Arc<Live>>,
}
struct Live {
    view: Arc<View>,
    eye: String,
    since: i64,
    activated: Instant,
    actor: Session,
    gate: Arc<Mutex<Instant>>,
    feed: Mutex<Option<(frames::Receiver, Instant)>>,
    prior: Mutex<Option<(Rect, Instant, String)>>,
    busy: tokio::sync::Mutex<()>,
    usage: Mutex<BTreeMap<&'static str, u64>>,
}
impl Live {
    fn used(&self, op: &'static str) {
        let mut usage = self.usage.lock().unwrap();
        let n = usage.entry(op).or_default();
        *n += 1;
        if *n == 1 || (*n).is_multiple_of(128) {
            log(
                "game.access",
                &format!(
                    "camera={} actor={} op={op} count={n}",
                    self.view.camera,
                    self.actor.actor()
                ),
            );
        }
    }
    fn valid(&self) -> bool {
        self.actor.alive.load(Ordering::Acquire) && self.actor.until > Instant::now()
    }
    fn check(&self, a: &App, g: &Grant) -> Http<()> {
        // A selection change can replace the worker while retaining this
        // exact eye. The actor flag is one-way and is never reactivated.
        let current = assigned(a, Some(&self.view.camera))?;
        if !self.valid()
            || current.pkg.digest != g.pkg.digest
            || current.selection.config != g.selection.config
        {
            return Err(FORBIDDEN);
        }
        Ok(())
    }
}
impl Eye {
    fn add(&mut self, game: &str, id: String, until: Instant) {
        if self.active.is_some() {
            return;
        }
        let view = self.view.clone();
        let grants = BTreeMap::from([(
            view.camera.clone(),
            access::Grant {
                view: true,
                pan: !view.presets.is_empty(),
                preset_ids: view.presets.clone(),
                history: view.recent,
                listen: view.audio,
                ..Default::default()
            },
        )]);
        let actor = Session {
            name: format!("game:{id}"),
            grants,
            viewers: Default::default(),
            until,
            alive: Arc::new(AtomicBool::new(true)),
            id: format!("game:{}", random()),
        };
        log(
            "game.eye_open",
            &format!("game={game} camera={} actor={}", view.camera, actor.actor()),
        );
        self.active = Some(Arc::new(Live {
            view,
            eye: id,
            since: frames::now_ms(),
            activated: Instant::now(),
            actor,
            gate: self.gate.clone(),
            feed: Mutex::new(None),
            prior: Mutex::new(None),
            busy: tokio::sync::Mutex::new(()),
            usage: Default::default(),
        }));
    }
    fn remove(&mut self, a: &Shared) {
        if let Some(l) = self.active.take() {
            l.actor.alive.store(false, Ordering::Release);
            let uses = l.usage.lock().unwrap();
            for (op, n) in &*uses {
                log(
                    "game.access_end",
                    &format!(
                        "camera={} actor={} op={op} count={n}",
                        l.view.camera,
                        l.actor.actor()
                    ),
                );
            }
            drop(uses);
            l.feed.lock().unwrap().take();
            l.prior.lock().unwrap().take();
            if !l.view.presets.is_empty() {
                let a = a.clone();
                tokio::spawn(async move {
                    a.controls.stop(Some(&l.actor.id)).await;
                });
            }
        }
    }
}

struct Instance {
    name: String,
    digest: [u8; 32],
    paired: bool,
    invite_until: Instant,
    until: Instant,
    eyes: BTreeMap<String, Eye>,
    calls: VecDeque<Instant>,
}
impl Instance {
    fn deadline(&self) -> Instant {
        if self.paired {
            self.until
        } else {
            self.until.min(self.invite_until)
        }
    }
    fn summary(&self, id: &str) -> Value {
        let remaining = self
            .deadline()
            .saturating_duration_since(Instant::now())
            .as_secs();
        let eyes = self
            .eyes
            .values()
            .map(|e| json!({"view":e.view.as_ref(),"active":e.active.is_some()}))
            .collect::<Vec<_>>();
        json!({"id":id,"name":self.name,"paired":self.paired,"remaining":remaining,"eyes":eyes})
    }
    fn authorize(&mut self, when: Instant) -> Http<()> {
        if self.deadline() <= when {
            return Err(DENIED);
        }
        self.calls.retain(|t| t.elapsed() < Duration::from_secs(1));
        if self.calls.len() >= 48 {
            return Err(LIMIT);
        }
        self.calls.push_back(when);
        Ok(())
    }
}

#[derive(Default)]
pub struct Engine(Mutex<BTreeMap<String, Instance>>);
impl Engine {
    // Deactivate while holding the same lock used by add and pair. Old Arc
    // references stay revoked if the same eye is added again immediately.
    fn retain(&self, a: &Shared, keep: impl Fn(&str, &View) -> bool) {
        let now = Instant::now();
        self.0.lock().unwrap().retain(|id, game| {
            let expired = game.deadline() <= now;
            game.eyes.retain(|_, eye| {
                if expired || !keep(id, &eye.view) {
                    eye.remove(a);
                    log(
                        "game.eye_revoked",
                        &format!("game={id} camera={}", eye.view.camera),
                    );
                    return false;
                }
                if let Some(l) = &eye.active {
                    let mut feed = l.feed.lock().unwrap();
                    if feed.as_ref().is_some_and(|(_, t)| t.elapsed() > IDLE) {
                        feed.take();
                    }
                }
                true
            });
            if game.eyes.is_empty() {
                log(
                    if expired {
                        "game.expired"
                    } else {
                        "game.revoked"
                    },
                    id,
                );
                return false;
            }
            true
        })
    }
    pub(super) fn scope(&self, a: &Shared, cameras: &[String]) {
        self.retain(a, |_, v| cameras.contains(&v.camera))
    }
    pub(super) fn counts(&self) -> (usize, usize) {
        let games = self.0.lock().unwrap();
        (
            games.values().filter(|g| g.paired).count(),
            games
                .values()
                .flat_map(|g| g.eyes.values())
                .filter(|e| e.active.is_some())
                .count(),
        )
    }
}

pub fn forget_camera(a: &Shared, id: &str) {
    a.host.kurokoro.retain(a, |_, v| v.camera != id);
}
pub fn start(a: &Shared) {
    let weak = Arc::downgrade(a);
    tokio::spawn(async move {
        let mut generation = None;
        loop {
            tokio::time::sleep(Duration::from_millis(120)).await;
            let Some(a) = weak.upgrade() else { break };
            if a.host.closing.load(Ordering::Acquire) {
                break;
            }
            let current = {
                let slots = a.host.slots.lock().unwrap();
                slots
                    .get(ID)
                    .and_then(|s| s.worker.as_ref().map(|w| (s.revision.clone(), w.info())))
            };
            let mut available = false;
            if let Some((rev, info)) = current {
                let failed = info["failures"].as_u64().unwrap_or_default();
                // An unassignment replaces the worker without waiting for startup.
                // Kept eyes stay authorised but unavailable until the new worker is ready.
                available = (info["online"] == true || failed == 0)
                    && generation
                        .as_ref()
                        .is_none_or(|(r, n)| r != &rev || *n == failed);
                generation = Some((rev, failed));
            } else {
                generation = None
            }
            a.host.kurokoro.retain(&a, |_, _| available);
        }
    });
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum Admin {
    State,
    Certificate,
    Preview {
        camera: String,
    },
    Create {
        name: String,
        minutes: u16,
        views: Vec<View>,
        revision: String,
    },
    Revoke {
        id: String,
    },
}
fn state(a: &App, g: &Grant) -> Http<Value> {
    let models = intelligence::game_models(a)?;
    let cameras=g.selection.cameras.iter().map(|id| {
        let c=lookup(a,id)?;
        let online=a.host.grant(intelligence::ID,Some("frames.still"),Some(id)).is_ok();
        let positions=if c.capabilities.absolute && c.capabilities.feedback {controls::list(&c,&[])}else{vec![]};
        Ok(json!({"id":id,"orientation":c.orientation,"presets":positions,"models":online,"recording":a.recording.recent_enabled(id)}))
    }).collect::<Http<Vec<_>>>()?;
    let games = a
        .host
        .kurokoro
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|(k, v)| v.summary(k))
        .collect::<Vec<_>>();
    Ok(json!({"games":games,"cameras":cameras,"models":models}))
}

pub async fn admin(State(a): State<Shared>, h: HeaderMap, Json(req): Json<Admin>) -> Reply {
    let user = session(&a, &h)?;
    user.require_admin()?;
    let g = assigned(&a, None)?;
    match req {
        Admin::State => Ok(Json(state(&a, &g)?)),
        Admin::Certificate => Ok(Json(json!({"pem":a.public_cert}))),
        Admin::Preview { camera } => {
            if !g.selection.cameras.contains(&camera) {
                return Err(FORBIDDEN);
            }
            let c = lookup(&a, &camera)?;
            let mut rx = images::subscribe(&a, &c)?;
            let image = images::fresh(&mut rx, Instant::now()).await?;
            if !g.valid(&a)
                || !user.alive.load(Ordering::Acquire)
                || user.until <= Instant::now()
                || c.orientation != lookup(&a, &camera)?.orientation
            {
                return Err(CONFLICT);
            }
            log("game.preview", &camera);
            Ok(Json(
                json!({"jpeg":STANDARD.encode(&image.jpeg),"orientation":c.orientation}),
            ))
        }
        Admin::Revoke { id } => {
            let engine = &a.host.kurokoro;
            if !engine.0.lock().unwrap().contains_key(&id) {
                return Err(StatusCode::NOT_FOUND);
            }
            engine.retain(&a, |k, _| k != id);
            Ok(Json(json!({"revoked":true})))
        }
        Admin::Create {
            name,
            minutes,
            views,
            revision,
        } => {
            let _camera = a.camera_ops.try_lock().map_err(|_| CONFLICT)?;
            let _ops = a.host.operations.try_lock().map_err(|_| CONFLICT)?;
            if revision != g.revision || !g.valid(&a) {
                return Err(CONFLICT);
            }
            if !label(&name)
                || !(1..=1440).contains(&minutes)
                || views.is_empty()
                || views.len() > 8
                || views
                    .iter()
                    .map(|v| &v.camera)
                    .collect::<BTreeSet<_>>()
                    .len()
                    != views.len()
                || views
                    .iter()
                    .map(|v| v.alias.to_lowercase())
                    .collect::<BTreeSet<_>>()
                    .len()
                    != views.len()
            {
                return Err(BAD);
            }
            let mut eyes = BTreeMap::new();
            for view in views {
                view.check(&a, &g)?;
                eyes.insert(
                    random(),
                    Eye {
                        view: Arc::new(view),
                        gate: Arc::new(Mutex::new(Instant::now())),
                        active: None,
                    },
                );
            }
            let mut entries = a.host.kurokoro.0.lock().unwrap();
            if entries.len() >= 16
                || entries.values().map(|v| v.eyes.len()).sum::<usize>() + eyes.len() > 32
            {
                return Err(LIMIT);
            }
            if entries
                .values()
                .any(|v| v.name.to_lowercase() == name.to_lowercase())
            {
                return Err(CONFLICT);
            }
            // A game must not move a camera that another game sees through a crop.
            if eyes.values().any(|e| {
                entries.values().flat_map(|v| v.eyes.values()).any(|b| {
                    b.view.camera == e.view.camera
                        && ((!e.view.presets.is_empty() && b.view.crop != WHOLE)
                            || (!b.view.presets.is_empty() && e.view.crop != WHOLE))
                })
            }) {
                return Err(CONFLICT);
            }
            let code = secret()?;
            let id = random();
            let now = Instant::now();
            for eye in eyes.values() {
                log(
                    "game.allowed",
                    &format!(
                        "game={id} camera={} fps={} cropped={} recent={} archive={} audio={} places={} questions={}",
                        eye.view.camera,
                        eye.view.fps,
                        eye.view.crop != WHOLE,
                        eye.view.recent,
                        eye.view.archive,
                        eye.view.audio,
                        eye.view.presets.len(),
                        eye.view.provider.is_some()
                    ),
                );
            }
            entries.insert(
                id.clone(),
                Instance {
                    name,
                    digest: sha256(code.as_bytes()),
                    paired: false,
                    invite_until: now + Duration::from_secs(300),
                    until: now + Duration::from_secs(u64::from(minutes) * 60),
                    eyes,
                    calls: VecDeque::new(),
                },
            );
            Ok(Json(
                json!({"id":id,"code":code,"seconds":300u32.min(u32::from(minutes)*60)}),
            ))
        }
    }
}
