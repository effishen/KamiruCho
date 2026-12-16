//! Core mediates signed extensions. Workers never handle HTTP, camera
//! credentials or user sessions. Each assignment change creates a new grant.
pub mod automation;
mod bundle;
mod github;
pub mod intelligence;
pub mod kamiru_api;
pub mod tapo;
pub mod vision;
mod worker;
use crate::*;
use bundle::Bundle;
pub(crate) use github::recording_release;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use worker::{Client, Worker};

const UNAVAILABLE: StatusCode = StatusCode::SERVICE_UNAVAILABLE;
const CONFLICT: StatusCode = StatusCode::CONFLICT;
const MAX_COUNT: usize = 24;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    config: Value,
    cameras: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    archive: Option<bool>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    current: String,
    previous: Option<String>,
    selection: Selection,
    enabled: bool,
    pin: String,
}
#[derive(Clone)]
struct Installed {
    current: Arc<Bundle>,
    previous: Option<Arc<Bundle>>,
    selection: Selection,
    enabled: bool,
}
fn key(id: &str) -> String {
    format!("extension.{id}")
}
fn retained(id: &str) -> String {
    format!("retained.{id}")
}
impl Installed {
    fn load(db: &store::Store, k: &str) -> Result<Self> {
        let saved: Saved = serde_json::from_slice(&db.unseal(k)?.ok_or("missing")?)?;
        let current = Arc::new(Bundle::verify(saved.current)?);
        let m = &current.manifest;
        if key(&m.id) != k || current.fingerprint != saved.pin {
            return err("publisher");
        }
        current.config(&saved.selection.config, true)?;
        let previous = saved
            .previous
            .map(Bundle::verify)
            .transpose()?
            .map(Arc::new);
        if previous
            .as_ref()
            .is_some_and(|old| !current.upgrade(old) && !old.upgrade(&current))
        {
            return err("rollback");
        }
        Ok(Self {
            current,
            previous,
            selection: saved.selection,
            enabled: saved.enabled,
        })
    }
    fn save(&self, db: &store::Store) -> Result<()> {
        let id = &self.current.manifest.id;
        let data = serde_json::to_vec(&Saved {
            current: self.current.raw.clone(),
            previous: self.previous.as_ref().map(|p| p.raw.clone()),
            selection: self.selection.clone(),
            enabled: self.enabled,
            pin: self.current.fingerprint.clone(),
        })?;
        db.seal(&key(id), &data)?;
        Ok(())
    }
    fn check_cameras(&self, cams: &[Camera]) -> Result<()> {
        let ids = &self.selection.cameras;
        if ids.len() > 128
            || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
            || !ids.iter().all(|id| cams.iter().any(|cam| &cam.id == id))
        {
            return err("assignment");
        }
        Ok(())
    }
}
struct Slot {
    install: Installed,
    worker: Option<Worker>,
    revision: String,
    events: VecDeque<Value>,
}
impl Slot {
    fn new(install: Installed, worker: Option<Worker>) -> Self {
        Self {
            install,
            worker,
            revision: random(),
            events: VecDeque::new(),
        }
    }
    fn info(&self) -> Value {
        let item = &self.install;
        json!({"pack":item.current.info(),"previous":item.previous.as_ref().map(|p|p.info()),
            "enabled":item.enabled,"selection":item.selection,"worker":self.worker.as_ref().map(Worker::info),
            "revision":self.revision,"events":self.events})
    }
}
#[derive(Default)]
pub struct Host {
    vision: vision::Engine,
    automation: automation::Engine,
    intelligence: intelligence::Engine,
    tapo: tapo::Engine,
    kamiru_api: kamiru_api::Engine,
    slots: Mutex<BTreeMap<String, Slot>>,
    quarantined: Mutex<BTreeSet<String>>,
    pub(crate) operations: tokio::sync::Mutex<()>,
    closing: AtomicBool,
}
pub(crate) fn reorient(a: &App, camera: &Camera) -> Result<usize> {
    let db = a.db.lock().unwrap();
    let tx = db.db.unchecked_transaction()?;
    db.save(camera)?;
    let paused = automation::reorient(&a.host.automation, &db, &camera.id)?;
    tx.commit()?;
    a.host.vision.forget(&camera.id);
    Ok(paused)
}
// Retired standalone workers cannot grant access to their successors.
// Discard obsolete packages at boot, leaving the recording and search data.
const RETIRED: &[&str] = &[
    "effishen.kurokoro",
    "effishen.vision",
    "effishen.automation",
];
fn load(db: &store::Store, host: Option<&Host>) -> Result<Vec<Installed>> {
    let mut stmt = db
        .db
        .prepare("SELECT k FROM vault WHERE k GLOB 'extension.*' ORDER BY k")?;
    let keys = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let cams = db.cameras()?;
    let mut result = vec![];
    for k in keys {
        let name = k?;
        if RETIRED.iter().any(|id| name == key(id)) {
            continue;
        }
        let item = Installed::load(db, &name).and_then(|installed| {
            installed.check_cameras(&cams)?;
            if installed.current.manifest.id == tapo::ID {
                if let Some(host) = host {
                    host.tapo.restore(db, &installed.selection.cameras)?;
                } else {
                    tapo::Engine::default().restore(db, &installed.selection.cameras)?;
                }
            }
            Ok(installed)
        });
        match (item, host) {
            (Ok(i), _) => result.push(i),
            (Err(error), None) => return Err(error),
            (Err(_), Some(host)) => {
                host.quarantined.lock().unwrap().insert(name);
                log("extension.blocked", "saved package failed checks");
            }
        }
    }
    if result.len() > MAX_COUNT {
        return err("slot limit");
    }
    Ok(result)
}
pub fn check(db: &store::Store) -> Result<()> {
    let list = load(db, None)?;
    for item in &list {
        let m = &item.current.manifest;
        if m.id == intelligence::ID {
            automation::check(db)?;
        }
        log(
            "extension.verified",
            &format!(
                "{} version={} enabled={} assignments={} sha256={}",
                m.id,
                m.version,
                item.enabled,
                item.selection.cameras.len(),
                item.current.digest
            ),
        )
    }
    log("extensions.verified", &format!("installed={}", list.len()));
    Ok(())
}
impl Host {
    pub async fn boot(&self, db: &Mutex<store::Store>) -> Result<()> {
        let list = {
            let db = db.lock().unwrap();
            let items = load(&db, Some(self))?;
            for id in RETIRED {
                if db.db.execute(
                    "DELETE FROM vault WHERE k IN (?1,?2)",
                    [key(id), retained(id)],
                )? > 0
                {
                    log("extension.retired", id);
                }
            }
            items
        };
        for item in list {
            let id = item.current.manifest.id.clone();
            let job = if item.enabled {
                Some(Worker::start(item.current.clone(), item.selection.clone(), false).await?)
            } else {
                None
            };
            self.slots.lock().unwrap().insert(id, Slot::new(item, job));
        }
        Ok(())
    }
    pub async fn shutdown(&self) {
        self.closing.store(true, Ordering::Release);
        let _guard = self.operations.lock().await;
        self.slots.lock().unwrap().clear();
    }
    pub fn excluded(&self, id: &str) -> bool {
        self.slots
            .lock()
            .unwrap()
            .get(intelligence::ID)
            .is_some_and(|slot| !slot.install.selection.cameras.iter().any(|v| v == id))
    }
    pub fn external_activity(&self) -> (usize, usize) {
        self.kamiru_api.counts()
    }
    pub fn activity(&self) -> (usize, usize, usize) {
        let slots = self.slots.lock().unwrap();
        let jobs = slots
            .values()
            .filter_map(|v| v.worker.as_ref())
            .collect::<Vec<_>>();
        (
            slots.len(),
            jobs.len(),
            jobs.iter().filter(|w| w.info()["online"] != true).count()
                + self.quarantined.lock().unwrap().len(),
        )
    }
    pub fn overlays(&self, id: &str) -> Vec<String> {
        self.slots
            .lock()
            .unwrap()
            .values()
            .filter(|s| s.worker.is_some() && s.install.selection.cameras.iter().any(|v| v == id))
            .flat_map(|s| &s.install.current.manifest.gui)
            .filter(|g| g["view"] == "overlay")
            .filter_map(|g| g["label"].as_str().map(String::from))
            .take(8)
            .collect()
    }
    fn info(&self) -> Vec<Value> {
        self.slots
            .lock()
            .unwrap()
            .values()
            .map(Slot::info)
            .collect()
    }
    fn grant(
        &self,
        id: &str,
        cap: Option<&str>,
        camera: Option<&str>,
    ) -> std::result::Result<Grant, StatusCode> {
        let slots = self.slots.lock().unwrap();
        let slot = slots.get(id).ok_or(UNAVAILABLE)?;
        let pkg = &slot.install.current;
        let sel = &slot.install.selection;
        if !slot.install.enabled
            || cap.is_some_and(|v| !pkg.manifest.capabilities.iter().any(|s| s == v))
            || camera.is_some_and(|v| !sel.cameras.iter().any(|k| k == v))
        {
            return Err(StatusCode::FORBIDDEN);
        }
        let worker = slot.worker.as_ref().ok_or(UNAVAILABLE)?;
        let client = worker.client(cap).ok_or(UNAVAILABLE)?;
        Ok(Grant {
            id: id.into(),
            revision: slot.revision.clone(),
            client,
            pkg: pkg.clone(),
            selection: sel.clone(),
        })
    }
}
#[derive(Clone)]
struct Grant {
    selection: Selection,
    id: String,
    revision: String,
    client: Client,
    pkg: Arc<Bundle>,
}
impl Grant {
    fn valid(&self, a: &App) -> bool {
        a.host
            .slots
            .lock()
            .unwrap()
            .get(&self.id)
            .is_some_and(|slot| slot.revision == self.revision && slot.worker.is_some())
    }
    async fn call(&self, a: &App, req: Value) -> std::result::Result<Value, StatusCode> {
        let response = self.client.call(req).await.map_err(|_| UNAVAILABLE)?;
        if !self.valid(a) {
            return Err(CONFLICT);
        }
        if response["ok"] != true {
            return Err(BAD);
        }
        Ok(response)
    }
}
/// The camera and its default coverage become visible in one transaction.
/// A restored opt-out takes precedence over automatic inclusion.
pub async fn add_camera(
    a: &Shared,
    c: &Camera,
    excluded: bool,
) -> std::result::Result<(), StatusCode> {
    let host = &a.host;
    let _guard = host.operations.lock().await;
    let existing = host
        .slots
        .lock()
        .unwrap()
        .get(intelligence::ID)
        .filter(|_| !excluded)
        .map(|s| (s.install.clone(), s.worker.is_some()));
    let mut next = None;
    if let Some((mut item, running)) = existing {
        if item.selection.cameras.len() >= 128 {
            return Err(StatusCode::CONFLICT);
        }
        item.selection.cameras.push(c.id.clone());
        let job = if running {
            Some(
                Worker::start(item.current.clone(), item.selection.clone(), false)
                    .await
                    .map_err(|_| ERROR)?,
            )
        } else {
            None
        };
        next = Some(Slot::new(item, job));
    }
    {
        let db = a.db.lock().unwrap();
        let tx = db.db.unchecked_transaction().map_err(|_| ERROR)?;
        db.save(c).map_err(|_| ERROR)?;
        preferences::rejoined(&db, &c.id).map_err(|_| ERROR)?;
        if let Some(slot) = &next {
            slot.install.save(&db).map_err(|_| ERROR)?
        }
        tx.commit().map_err(|_| ERROR)?;
    }
    if let Some(slot) = next {
        host.slots
            .lock()
            .unwrap()
            .insert(intelligence::ID.into(), slot);
        log("intelligence.included", &c.id);
    }
    Ok(())
}

pub async fn remove_camera(a: &Shared, id: &str) -> std::result::Result<(), StatusCode> {
    let host = &a.host;
    let _guard = host.operations.lock().await;
    kamiru_api::forget_camera(a, id)?;
    let affected = host
        .slots
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, s)| s.install.selection.cameras.iter().any(|v| v == id))
        .map(|(k, s)| (k.clone(), s.install.clone(), s.worker.is_some()))
        .collect::<Vec<_>>();
    for (name, mut install, restart) in affected {
        install.selection.cameras.retain(|v| v != id);
        {
            let db = a.db.lock().unwrap();
            let tx = rusqlite::Transaction::new_unchecked(
                &db.db,
                rusqlite::TransactionBehavior::Immediate,
            )
            .map_err(|_| ERROR)?;
            if name == tapo::ID {
                tapo::prune(&db, &install.selection.cameras).map_err(|_| ERROR)?;
            }
            if name == intelligence::ID {
                automation::prune(&db, &install.selection.cameras, true).map_err(|_| ERROR)?;
            }
            install.save(&db).map_err(|_| ERROR)?;
            tx.commit().map_err(|_| ERROR)?;
        }
        let job = if restart {
            Some(
                Worker::start(install.current.clone(), install.selection.clone(), false)
                    .await
                    .map_err(|_| ERROR)?,
            )
        } else {
            None
        };
        host.slots
            .lock()
            .unwrap()
            .insert(name.clone(), Slot::new(install, job));
        if name == tapo::ID {
            host.tapo.forget_camera(id);
        }
        log("extension.revoke", &format!("{name} camera={id}"));
    }
    Ok(())
}
pub async fn status(State(a): State<Shared>, h: HeaderMap) -> Reply {
    session(&a, &h)?.require_admin()?;
    Ok(Json(
        json!({"installed":a.host.info(),"quarantined":a.host.quarantined.lock().unwrap().len()}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    action: String,
    archive: Option<bool>,
    id: Option<String>,
    revision: Option<String>,
    package: Option<String>,
    digest: Option<String>,
    trust: Option<String>,
    selection: Option<Selection>,
    keep: Option<bool>,
    source: Option<String>,
    credential: Option<String>,
    command: Option<String>,
    camera: Option<String>,
}

pub async fn edit(State(a): State<Shared>, h: HeaderMap, Json(c): Json<Change>) -> Reply {
    let user = session(&a, &h)?;
    user.require_admin()?;
    match c.action.as_str() {
        "github" => {
            static READS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
            let _guard = READS
                .try_acquire()
                .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
            log("extension.lookup", "github");
            github::lookup(c.source.as_deref().ok_or(BAD)?, c.credential.as_deref())
                .await
                .map(Json)
                .map_err(|_| StatusCode::BAD_GATEWAY)
        }
        "compatibility" => compatibility(&a, &c),
        "discover" => Ok(Json(
            json!({"available":bundle::candidates().iter().map(Bundle::info).collect::<Vec<_>>()}),
        )),
        "preview" => {
            let pkg = Bundle::verify(c.package.ok_or(BAD)?).map_err(|_| BAD)?;
            Ok(Json(pkg.info()))
        }
        "invoke" => invoke(&a, &c).await,
        _ => tokio::spawn(change(a, c, user)).await.map_err(|_| ERROR)?,
    }
}
fn compatibility(a: &App, c: &Change) -> Reply {
    let id = c.id.as_deref().ok_or(BAD)?;
    let digest = c.digest.as_deref().ok_or(BAD)?;
    let pkg = if let Some(raw) = &c.package {
        Bundle::verify(raw.clone()).map_err(|_| BAD)?
    } else {
        bundle::candidates()
            .into_iter()
            .find(|p| p.digest == digest)
            .ok_or(BAD)?
    };
    if pkg.manifest.id != id || pkg.digest != digest {
        return Err(BAD);
    }
    let items = a.host.slots.lock().unwrap();
    let slot = items.get(id);
    let problem = if slot.map(|i| &i.revision) != c.revision.as_ref() {
        "Settings changed. Check the package again."
    } else if items.values().any(|i| {
        i.install.current.manifest.publisher == pkg.manifest.publisher
            && i.install.current.fingerprint != pkg.fingerprint
    }) {
        "The publisher keys differ from the installed publisher."
    } else if slot.is_some_and(|i| !pkg.upgrade(&i.install.current)) {
        "Use a newer version from the same source and publisher, or restore a previous version in Updates."
    } else if slot.is_none() && items.len() >= MAX_COUNT {
        "The worker limit has been reached."
    } else if !std::path::Path::new("/usr/bin/bwrap").exists() {
        "Run ./kamirucho.sh --prepare extensions on the server first."
    } else {
        ""
    };
    Ok(Json(
        json!({"allowed":problem.is_empty(),"problem":problem}),
    ))
}
async fn invoke(a: &Shared, c: &Change) -> Reply {
    let id = c.id.as_deref().ok_or(BAD)?;
    let grant = a.host.grant(id, None, c.camera.as_deref())?;
    if c.revision.as_ref() != Some(&grant.revision) {
        return Err(CONFLICT);
    }
    let m = &grant.pkg.manifest;
    let command = c.command.as_deref().ok_or(BAD)?;
    let view = if c.camera.is_some() {
        "camera"
    } else {
        "action"
    };
    if !m
        .gui
        .iter()
        .any(|item| item["view"] == view && item["command"] == command)
    {
        return Err(BAD);
    }
    let mut data = json!({"op":"action","command":command,"camera":c.camera});
    if let Some(camera) = &c.camera
        && m.capabilities.iter().any(|s| s == "camera.status")
    {
        data["fresh"] = json!(a.streams.fresh(camera));
    }
    log("extension.command", id);
    let result = grant.call(a, data).await?;
    let message = result["message"]
        .as_str()
        .filter(|s| s.len() <= 320 && !s.chars().any(char::is_control))
        .ok_or(BAD)?;
    if m.capabilities.iter().any(|s| s == "events.publish") && result["event"] == true {
        let mut slots = a.host.slots.lock().unwrap();
        let slot = slots
            .get_mut(id)
            .filter(|s| s.revision == grant.revision)
            .ok_or(CONFLICT)?;
        slot.events.truncate(9);
        slot.events.push_front(json!({"message":message,"camera":c.camera,"time":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()}));
    }
    Ok(Json(json!({"message":message})))
}

async fn change(a: Shared, c: Change, user: Session) -> Reply {
    let _camera = if matches!(c.action.as_str(), "save" | "install") {
        Some(a.camera_ops.lock().await)
    } else {
        None
    };
    let host = &a.host;
    let _guard = host.operations.try_lock().map_err(|_| CONFLICT)?;
    if host.closing.load(Ordering::Acquire) {
        return Err(UNAVAILABLE);
    }
    let id =
        c.id.as_deref()
            .filter(|s| extensions::token(s))
            .ok_or(BAD)?;
    if !matches!(
        c.action.as_str(),
        "install"
            | "save"
            | "enable"
            | "archives"
            | "disable"
            | "start"
            | "stop"
            | "restart"
            | "rollback"
            | "remove"
    ) {
        return Err(BAD);
    }
    let (old, running) = {
        let slots = host.slots.lock().unwrap();
        let slot = slots.get(id);
        if slot.map(|s| &s.revision) != c.revision.as_ref() {
            return Err(CONFLICT);
        }
        if slot.is_none() && slots.len() >= MAX_COUNT {
            return Err(CONFLICT);
        }
        (
            slot.map(|s| s.install.clone()),
            slot.is_some_and(|s| s.worker.is_some()),
        )
    };
    log("extension.request", &format!("{id} action={}", c.action));
    if c.action == "remove" {
        let prev = old.ok_or(BAD)?;
        let keep = c.keep.ok_or(BAD)?;
        {
            let db = a.db.lock().unwrap();
            let tx = rusqlite::Transaction::new_unchecked(
                &db.db,
                rusqlite::TransactionBehavior::Immediate,
            )
            .map_err(|_| ERROR)?;
            if keep {
                db.seal(
                    &retained(id),
                    &serde_json::to_vec(&json!({"pin":prev.current.fingerprint,
                    "source":prev.current.manifest.update_source,"config":prev.selection.config}))
                    .map_err(|_| ERROR)?,
                )
                .map_err(|_| ERROR)?;
            } else {
                tx.execute("DELETE FROM vault WHERE k=?1", [retained(id)])
                    .map_err(|_| ERROR)?;
            }
            if id == intelligence::ID {
                automation::prune(&db, &[], keep).map_err(|_| ERROR)?;
            }
            if id == tapo::ID {
                tapo::prune(&db, &[]).map_err(|_| ERROR)?;
            }
            if id == intelligence::ID {
                intelligence::forget(&db).map_err(|_| ERROR)?;
            }
            tx.execute("DELETE FROM vault WHERE k=?1", [key(id)])
                .map_err(|_| ERROR)?;
            tx.commit().map_err(|_| ERROR)?;
        }
        host.slots.lock().unwrap().remove(id);
        if id == tapo::ID {
            host.tapo
                .restore(&a.db.lock().unwrap(), &[])
                .map_err(|_| ERROR)?;
        }
        if id == intelligence::ID {
            host.vision.clear(&a, keep).map_err(|_| ERROR)?;
            host.intelligence.clear();
            host.automation.clear();
        }
        log("extension.removed", id);
        a.notify();
        return Ok(Json(json!({"installed":host.info()})));
    }
    let mut run = running;
    let mut preflight = false;
    let mut revoke = false;
    let mut item = if c.action == "install" {
        let digest = c.digest.as_deref().ok_or(BAD)?;
        let pkg = Arc::new(if let Some(raw) = c.package {
            Bundle::verify(raw).map_err(|_| BAD)?
        } else {
            bundle::candidates()
                .into_iter()
                .find(|p| p.digest == digest)
                .ok_or(BAD)?
        });
        if pkg.manifest.id != id || pkg.digest != digest {
            return Err(BAD);
        }
        let pinned = {
            let slots = host.slots.lock().unwrap();
            slots
                .values()
                .find(|s| s.install.current.manifest.publisher == pkg.manifest.publisher)
                .map(|s| s.install.current.fingerprint.clone())
        };
        if pinned.as_ref().is_some_and(|pin| pin != &pkg.fingerprint)
            || !pkg.official && pinned.is_none() && c.trust.as_ref() != Some(&pkg.fingerprint)
        {
            return Err(StatusCode::FORBIDDEN);
        }
        preflight = true;
        if let Some(mut prev) = old {
            if !pkg.upgrade(&prev.current) {
                return Err(CONFLICT);
            }
            prev.selection.config = pkg.config(&prev.selection.config, false).map_err(|_| BAD)?;
            prev.previous = Some(prev.current);
            prev.current = pkg;
            prev
        } else {
            let cfg =
                a.db.lock()
                    .unwrap()
                    .unseal(&retained(id))
                    .map_err(|_| ERROR)?
                    .and_then(|data| serde_json::from_slice::<Value>(&data).ok())
                    .filter(|v| {
                        v["pin"] == pkg.fingerprint && v["source"] == pkg.manifest.update_source
                    })
                    .map(|v| v["config"].clone())
                    .unwrap_or(Value::Null);
            let config = pkg.config(&cfg, false).map_err(|_| BAD)?;
            Installed {
                current: pkg,
                previous: None,
                enabled: false,
                selection: Selection {
                    cameras: if id == intelligence::ID {
                        a.db.lock()
                            .unwrap()
                            .cameras()
                            .map_err(|_| ERROR)?
                            .into_iter()
                            .map(|v| v.id)
                            .collect()
                    } else {
                        vec![]
                    },
                    config,
                    archive: None,
                },
            }
        }
    } else {
        old.ok_or(BAD)?
    };
    match c.action.as_str() {
        "install" => {}
        "rollback" => {
            let prev = item.previous.take().ok_or(BAD)?;
            if c.digest.as_ref() != Some(&prev.digest) {
                return Err(BAD);
            }
            item.selection.config = prev
                .config(&item.selection.config, false)
                .map_err(|_| BAD)?;
            item.previous = Some(item.current);
            item.current = prev;
            preflight = true;
        }
        "save" => {
            let mut sel = c.selection.ok_or(BAD)?;
            if sel.archive.is_some() && sel.archive != item.selection.archive {
                return Err(BAD);
            }
            sel.archive = item.selection.archive;
            item.current.config(&sel.config, true).map_err(|_| BAD)?;
            revoke = item
                .selection
                .cameras
                .iter()
                .any(|cam| !sel.cameras.contains(cam));
            item.selection = sel;
        }
        "archives" if id == intelligence::ID => {
            item.selection.archive = Some(c.archive.ok_or(BAD)?);
            log(
                "intelligence.archive",
                if c.archive == Some(true) {
                    "included"
                } else {
                    "excluded"
                },
            );
        }
        "enable" => {
            if let Some(archive) = c.archive {
                if id != intelligence::ID {
                    return Err(BAD);
                }
                item.selection.archive = Some(archive);
                log(
                    "intelligence.archive",
                    if archive { "included" } else { "excluded" },
                );
            }
            item.enabled = true;
            run = true;
        }
        "disable" => {
            item.enabled = false;
            run = false;
        }
        "stop" => run = false,
        "restart" | "start" if item.enabled => run = true,
        _ => return Err(BAD),
    }
    item.check_cameras(&a.db.lock().unwrap().cameras().map_err(|_| ERROR)?)
        .map_err(|_| BAD)?;
    let worker = if run || preflight {
        let mut sel = item.selection.clone();
        if !run {
            sel.cameras.clear()
        }
        let process = Worker::start(item.current.clone(), sel, !revoke)
            .await
            .map_err(|_| {
                log("extension.probe_failed", id);
                UNAVAILABLE
            })?;
        run.then_some(process)
    } else {
        None
    };
    if !user.valid() {
        return Err(DENIED);
    }
    if host.closing.load(Ordering::Acquire) {
        return Err(UNAVAILABLE);
    }
    {
        let db = a.db.lock().unwrap();
        let tx =
            rusqlite::Transaction::new_unchecked(&db.db, rusqlite::TransactionBehavior::Immediate)
                .map_err(|_| ERROR)?;
        if id == tapo::ID && revoke {
            tapo::prune(&db, &item.selection.cameras).map_err(|_| ERROR)?;
            host.tapo
                .restore(&db, &item.selection.cameras)
                .map_err(|_| ERROR)?;
        }
        if id == intelligence::ID && revoke {
            automation::prune(&db, &item.selection.cameras, true).map_err(|_| ERROR)?;
        }
        item.save(&db).map_err(|_| ERROR)?;
        tx.execute("DELETE FROM vault WHERE k=?1", [retained(id)])
            .map_err(|_| ERROR)?;
        tx.commit().map_err(|_| ERROR)?;
    }
    host.quarantined.lock().unwrap().remove(&key(id));
    for camera in &item.selection.cameras {
        log("extension.assigned", &format!("{id} camera={camera}"))
    }
    host.slots
        .lock()
        .unwrap()
        .insert(id.into(), Slot::new(item, worker));
    if id == intelligence::ID {
        host.intelligence.clear();
        host.automation.clear();
    }
    log(
        "extension.applied",
        &format!("{id} action={} active={run}", c.action),
    );
    a.notify();
    Ok(Json(json!({"installed":host.info()})))
}
