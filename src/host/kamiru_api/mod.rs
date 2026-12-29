//! Scoped camera access for external apps. Clients never receive a browser session,
//! camera endpoint, underlying stream or recording handle.
mod analysis;
mod images;
mod protocol;
mod recent;
use super::*;
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use openssl::{memcmp, rand::rand_bytes, sha::sha256};
pub use protocol::client;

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
fn ready(a: &App) -> Http<()> {
    if a.host.closing.load(Ordering::Acquire) || *a.revision.borrow() == 0 {
        return Err(UNAVAILABLE);
    }
    Ok(())
}
fn default_change() -> u8 {
    5
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    id: String,
    revision: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    camera: String,
    alias: String,
    orientation: Orientation,
    crop: Rect,
    fps: u8,
    #[serde(default = "default_change")]
    change: u8,
    #[serde(default)]
    objects: bool,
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
    fn validate(&self) -> Http<()> {
        if !label(&self.alias)
            || !(1..=50).contains(&self.change)
            || !(1..=6).contains(&self.fps)
            || !images::valid(self.crop)
            || (self.audio || self.archive) && !self.recent
            || self.presets.len() > 16
            || self.presets.iter().collect::<BTreeSet<_>>().len() != self.presets.len()
        {
            return Err(BAD);
        }
        Ok(())
    }
    fn check(&self, a: &App) -> Http<()> {
        self.validate()?;
        let c = lookup(a, &self.camera)?;
        if self.orientation != c.orientation {
            return Err(CONFLICT);
        }
        if self.objects
            && a.host
                .grant(intelligence::ID, Some("models.local"), Some(&self.camera))
                .is_err()
        {
            return Err(FORBIDDEN);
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
            intelligence::app_model(a, &self.camera, &m.id, &m.revision)?;
        }
        if self.recent && !a.recording.recent_enabled(&self.camera) {
            return Err(CONFLICT);
        }
        Ok(())
    }
}
struct Channel {
    view: Arc<View>,
    gate: Arc<Mutex<Instant>>,
    active: Option<Arc<Live>>,
}
struct Live {
    view: Arc<View>,
    handle: String,
    since: i64,
    activated: Instant,
    actor: Session,
    gate: Arc<Mutex<Instant>>,
    feed: Mutex<Option<(frames::Receiver, Instant)>>,
    prior: Mutex<Option<(Rect, Instant, Vec<u8>)>>,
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
                "api.access",
                &format!(
                    "camera={} actor={} op={op} count={n}",
                    self.view.camera,
                    self.actor.actor()
                ),
            );
        }
    }
    fn valid(&self) -> bool {
        self.actor.valid()
    }
    fn check(&self, a: &App) -> Http<()> {
        // Revocation permanently invalidates this actor even if the camera
        // is immediately opened again with a different scope.
        if !self.valid() {
            return Err(FORBIDDEN);
        }
        ready(a)
    }
}
impl Channel {
    fn new(view: View) -> Self {
        Self {
            view: Arc::new(view),
            gate: Arc::new(Mutex::new(Instant::now())),
            active: None,
        }
    }
    fn open(&mut self, client: &str, id: String, until: Option<Instant>) {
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
            name: format!("external:{id}"),
            trusted: false,
            issued: 0,
            grants,
            viewers: Default::default(),
            until,
            alive: Arc::new(AtomicBool::new(true)),
            id: format!("external:{}", random()),
        };
        log(
            "api.view_open",
            &format!(
                "client={client} camera={} actor={}",
                view.camera,
                actor.actor()
            ),
        );
        self.active = Some(Arc::new(Live {
            view,
            handle: id,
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
    fn release(&mut self, a: &Shared) {
        if let Some(l) = self.active.take() {
            l.actor.alive.store(false, Ordering::Release);
            let uses = l.usage.lock().unwrap();
            for (op, n) in &*uses {
                log(
                    "api.access_end",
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
    created: i64,
    minutes: u16,
    until: Option<Instant>,
    channels: BTreeMap<String, Channel>,
    calls: VecDeque<Instant>,
}
impl Instance {
    fn remaining(&self, now: Instant) -> Option<Duration> {
        let until = self
            .until
            .map(|deadline| deadline.saturating_duration_since(now));
        let clock = remaining_ms(self.created, self.minutes).map(Duration::from_millis);
        until.zip(clock).map(|(a, b)| a.min(b))
    }
    fn expired(&self, now: Instant) -> bool {
        (!self.paired && now >= self.invite_until) || self.remaining(now) == Some(Duration::ZERO)
    }
    fn summary(&self, id: &str) -> Value {
        let now = Instant::now();
        let remaining = if self.paired {
            self.remaining(now)
        } else {
            Some(self.invite_until.saturating_duration_since(now))
        }
        .map(|t| t.as_secs_f64().ceil() as u64);
        let channels = self
            .channels
            .values()
            .map(|e| json!({"view":e.view.as_ref(),"active":e.active.is_some()}))
            .collect::<Vec<_>>();
        json!({"id":id,"name":self.name,"paired":self.paired,"remaining":remaining,"minutes":self.minutes,"views":channels})
    }
    fn authorize(&mut self, when: Instant) -> Http<()> {
        if self.expired(when) {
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
pub struct Engine(Mutex<Registry>);

// App grants survive a Core restart. Pairing codes, live views, temporary
// frame data and usable bearer tokens are never written to disk.
const ACCESS_KEY: &str = "kamiru.api.grants";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Access {
    enabled: bool,
    apps: BTreeMap<String, Paired>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Paired {
    name: String,
    digest: [u8; 32],
    created: i64,
    minutes: u16,
    views: BTreeMap<String, View>,
}

fn duration_allowed(minutes: u16) -> bool {
    matches!(minutes, 0 | 30 | 60 | 1440 | 10080 | 20160)
}

fn remaining_ms(created: i64, minutes: u16) -> Option<u64> {
    if minutes == 0 {
        return None;
    }
    let age = frames::now_ms().checked_sub(created).filter(|n| *n >= 0);
    // A clock earlier than the grant must not extend temporary access.
    Some(age.map_or(0, |n| (i64::from(minutes) * 60_000 - n).max(0) as u64))
}

impl Registry {
    fn load(db: &store::Store) -> Result<Self> {
        let mut registry = Self::default();
        let Some(raw) = db.unseal(ACCESS_KEY)? else {
            return Ok(registry);
        };
        let saved: Access = serde_json::from_slice(&raw)?;
        if (!saved.enabled && !saved.apps.is_empty())
            || saved.apps.len() > 16
            || saved
                .apps
                .values()
                .map(|app| app.views.len())
                .sum::<usize>()
                > 32
        {
            return err("api grants");
        }
        registry.enabled = saved.enabled;
        let cameras = db.cameras()?;
        let now = Instant::now();
        for (id, app) in saved.apps {
            if !duration_allowed(app.minutes)
                || !label(&app.name)
                || app.views.is_empty()
                || app.views.len() > 8
                || app.created <= 0
            {
                return err("api grant");
            }
            let left = remaining_ms(app.created, app.minutes);
            if left == Some(0) {
                continue;
            }
            let mut channels = BTreeMap::new();
            for (handle, view) in app.views {
                // Optional recording and model services may come up later.
                // Their grants are checked again when the app uses them.
                if view.validate().is_err() {
                    return err("api view");
                }
                if cameras
                    .iter()
                    .any(|c| c.id == view.camera && c.orientation == view.orientation)
                {
                    channels.insert(handle, Channel::new(view));
                }
            }
            if !channels.is_empty() {
                registry.apps.insert(
                    id,
                    Instance {
                        name: app.name,
                        digest: app.digest,
                        created: app.created,
                        minutes: app.minutes,
                        paired: true,
                        invite_until: now,
                        until: left.map(|ms| now + Duration::from_millis(ms)),
                        channels,
                        calls: VecDeque::new(),
                    },
                );
            }
        }
        Ok(registry)
    }

    // Commit the new scope first, under the same lock as dispatch. A failed
    // write must never report a successful revocation that vanishes on boot.
    fn save(&self, a: &App, enabled: bool, keep: impl Fn(&str, &View) -> bool) -> Http<()> {
        let mut apps = BTreeMap::new();
        for (id, app) in &self.apps {
            if !enabled || !app.paired || app.expired(Instant::now()) {
                continue;
            }
            let views: BTreeMap<_, _> = app
                .channels
                .iter()
                .filter(|(_, c)| keep(id, &c.view))
                .map(|(key, c)| (key.clone(), c.view.as_ref().clone()))
                .collect();
            if !views.is_empty() {
                apps.insert(
                    id.clone(),
                    Paired {
                        name: app.name.clone(),
                        digest: app.digest,
                        created: app.created,
                        minutes: app.minutes,
                        views,
                    },
                );
            }
        }
        let data = serde_json::to_vec(&Access { enabled, apps }).map_err(|_| ERROR)?;
        a.db.lock().unwrap().seal(ACCESS_KEY, &data).map_err(|_| {
            log("api.save_failed", "core");
            ERROR
        })
    }
    fn revoke(&mut self, a: &Shared, keep: impl Fn(&str, &View) -> bool) -> Http<()> {
        self.save(a, self.enabled, &keep)?;
        self.retain(a, keep);
        Ok(())
    }
}

pub fn check(db: &store::Store) -> Result<()> {
    Registry::load(db).map(|_| ())
}

struct Registry {
    enabled: bool,
    revision: String,
    apps: BTreeMap<String, Instance>,
}
impl Default for Registry {
    fn default() -> Self {
        Self {
            enabled: false,
            revision: random(),
            apps: BTreeMap::new(),
        }
    }
}
impl Registry {
    fn authorize(&self, revision: &str) -> Http<()> {
        if !self.enabled {
            return Err(FORBIDDEN);
        }
        if self.revision != revision {
            return Err(CONFLICT);
        }
        Ok(())
    }

    // Deactivate while holding the same lock used by add and pair. Old Arc
    // references stay revoked if the same channel is added again immediately.
    fn retain(&mut self, a: &Shared, keep: impl Fn(&str, &View) -> bool) {
        let now = Instant::now();
        self.apps.retain(|id, client| {
            let expired = client.expired(now);
            client.channels.retain(|_, channel| {
                if expired || !keep(id, &channel.view) {
                    channel.release(a);
                    log(
                        "api.view_revoked",
                        &format!("client={id} camera={}", channel.view.camera),
                    );
                    return false;
                }
                if let Some(l) = &channel.active {
                    let mut prior = l.prior.lock().unwrap();
                    if prior.as_ref().is_some_and(|(_, t, _)| t.elapsed() > IDLE) {
                        prior.take();
                    }
                    drop(prior);
                    let mut feed = l.feed.lock().unwrap();
                    if feed.as_ref().is_some_and(|(_, t)| t.elapsed() > IDLE) {
                        feed.take();
                    }
                }
                true
            });
            if client.channels.is_empty() {
                log(
                    if expired {
                        "api.expired"
                    } else {
                        "api.revoked"
                    },
                    id,
                );
                return false;
            }
            true
        })
    }
}

impl Engine {
    pub(super) fn counts(&self) -> (usize, usize) {
        let state = self.0.lock().unwrap();
        (
            state.apps.values().filter(|app| app.paired).count(),
            state
                .apps
                .values()
                .flat_map(|app| app.channels.values())
                .filter(|c| c.active.is_some())
                .count(),
        )
    }
}

pub fn forget_camera(a: &Shared, id: &str) -> Http<()> {
    let mut registry = a.host.kamiru_api.0.lock().unwrap();
    if registry
        .apps
        .values()
        .flat_map(|app| app.channels.values())
        .any(|c| c.view.camera == id)
    {
        registry.revoke(a, |_, v| v.camera != id)?;
    }
    registry.revision = random();
    Ok(())
}
pub fn start(a: &Shared) -> Result<()> {
    let registry = Registry::load(&a.db.lock().unwrap())?;
    if registry.enabled {
        log("api.restored", &format!("grants={}", registry.apps.len()));
        registry
            .save(a, true, |_, _| true)
            .map_err(|_| "api grants")?;
    }
    *a.host.kamiru_api.0.lock().unwrap() = registry;
    let weak = Arc::downgrade(a);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let Some(a) = weak.upgrade() else { break };
            let online = ready(&a).is_ok();
            let mut registry = a.host.kamiru_api.0.lock().unwrap();
            let before = registry.apps.len();
            registry.retain(&a, |_, _| online);
            if online && registry.apps.len() != before {
                // Expiry is also checked against the original deadline at load.
                let _ = registry.save(&a, registry.enabled, |_, _| true);
            }
            if !online {
                break;
            }
        }
    });
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum Admin {
    State {},
    Certificate {},
    Configure {
        enabled: bool,
        revision: String,
    },
    Preview {
        camera: String,
        revision: String,
    },
    Create {
        name: String,
        minutes: u16,
        views: Vec<View>,
        revision: String,
    },
    Revoke {
        id: String,
        camera: Option<String>,
    },
}

fn state(a: &App) -> Http<Value> {
    let (enabled, revision, apps) = {
        let registry = a.host.kamiru_api.0.lock().unwrap();
        (
            registry.enabled,
            registry.revision.clone(),
            registry
                .apps
                .iter()
                .map(|(id, instance)| instance.summary(id))
                .collect::<Vec<_>>(),
        )
    };
    if !enabled {
        return Ok(json!({"enabled":false,"revision":revision,"apps":[],"cameras":[],"models":[]}));
    }
    let models = intelligence::app_models(a)?;
    let cameras = a.db.lock().unwrap().cameras().map_err(|_| ERROR)?;
    let cameras = cameras
        .iter()
        .map(|c| {
            let id = &c.id;
            let online = a
                .host
                .grant(intelligence::ID, Some("frames.still"), Some(id))
                .is_ok();
            let objects = a
                .host
                .grant(intelligence::ID, Some("models.local"), Some(id))
                .is_ok();
            let positions = if c.capabilities.absolute && c.capabilities.feedback {
                controls::list(c, &[])
            } else {
                vec![]
            };
            json!({
                "id": id, "orientation": c.orientation, "presets": positions,
                "models": online, "objects": objects,
                "recording": a.recording.recent_enabled(id)
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({"enabled":enabled,"revision":revision,"apps":apps,"cameras":cameras,"models":models}))
}

pub async fn admin(State(a): State<Shared>, h: HeaderMap, Json(req): Json<Admin>) -> Reply {
    let user = session(&a, &h)?;
    user.require_admin()?;
    ready(&a)?;
    let api = &a.host.kamiru_api;
    match req {
        Admin::State {} => Ok(Json(state(&a)?)),
        Admin::Certificate {} => Ok(Json(json!({"pem":a.public_cert}))),
        Admin::Configure { enabled, revision } => {
            let mut registry = api.0.lock().unwrap();
            if registry.revision != revision {
                return Err(CONFLICT);
            }
            if registry.enabled != enabled {
                registry.save(&a, enabled, |_, _| true)?;
                registry.enabled = enabled;
                registry.revision = random();
                if !enabled {
                    registry.retain(&a, |_, _| false);
                }
                log(
                    if enabled {
                        "api.enabled"
                    } else {
                        "api.disabled"
                    },
                    "admin",
                );
            }
            Ok(Json(json!({"enabled":enabled})))
        }
        Admin::Preview { camera, revision } => {
            api.0.lock().unwrap().authorize(&revision)?;
            let c = lookup(&a, &camera)?;
            let mut rx = images::subscribe(&a, &c)?;
            let image = images::fresh(&mut rx, Instant::now()).await?;
            ready(&a)?;
            if !user.valid() || c.orientation != lookup(&a, &camera)?.orientation {
                return Err(CONFLICT);
            }
            api.0.lock().unwrap().authorize(&revision)?;
            log("api.preview", &camera);
            Ok(Json(
                json!({"jpeg":STANDARD.encode(&image.jpeg),"orientation":c.orientation}),
            ))
        }
        Admin::Revoke { id, camera } => {
            let mut registry = api.0.lock().unwrap();
            let app = registry.apps.get(&id).ok_or(StatusCode::NOT_FOUND)?;
            if let Some(cam) = &camera
                && !app.channels.values().any(|c| &c.view.camera == cam)
            {
                return Err(StatusCode::NOT_FOUND);
            }
            registry.revoke(&a, |key, view| {
                key != id || camera.as_ref().is_some_and(|cam| cam != &view.camera)
            })?;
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
            api.0.lock().unwrap().authorize(&revision)?;
            if !label(&name)
                || !duration_allowed(minutes)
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
            let mut channels = BTreeMap::new();
            for view in views {
                view.check(&a)?;
                channels.insert(random(), Channel::new(view));
            }
            let mut registry = api.0.lock().unwrap();
            registry.authorize(&revision)?;
            let entries = &mut registry.apps;
            if entries.len() >= 16
                || entries.values().map(|v| v.channels.len()).sum::<usize>() + channels.len() > 32
            {
                return Err(LIMIT);
            }
            if entries
                .values()
                .any(|v| v.name.to_lowercase() == name.to_lowercase())
            {
                return Err(CONFLICT);
            }
            // A client cannot move a camera shared through a crop.
            if channels.values().any(|e| {
                entries.values().flat_map(|v| v.channels.values()).any(|b| {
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
            for channel in channels.values() {
                log(
                    "api.allowed",
                    &format!(
                        "client={id} camera={} minutes={minutes} fps={} cropped={} recent={} archive={} audio={} places={} objects={} questions={}",
                        channel.view.camera,
                        channel.view.fps,
                        channel.view.crop != WHOLE,
                        channel.view.recent,
                        channel.view.archive,
                        channel.view.audio,
                        channel.view.presets.len(),
                        channel.view.objects,
                        channel.view.provider.is_some()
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
                    created: frames::now_ms(),
                    minutes,
                    until: (minutes != 0)
                        .then(|| now + Duration::from_secs(u64::from(minutes) * 60)),
                    channels,
                    calls: VecDeque::new(),
                },
            );
            Ok(Json(
                json!({"id":id,"code":code,"seconds":300,"minutes":minutes}),
            ))
        }
    }
}
