//! Core owns assignments, supervision and the authenticated media boundary.
//! The installed extension owns recording, indexing and retention.
mod progress;
mod quality;
use crate::{package::Package, *};
use std::{collections::BTreeMap, path::Path as FsPath};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::{Semaphore, watch},
    time::timeout,
};
const KEY: &str = "plugin.recording.v1";
const UNAVAILABLE: StatusCode = StatusCode::SERVICE_UNAVAILABLE;

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    enabled: bool,
    cameras: Vec<String>,
    audio: bool,
    hours: u16,
    archive: bool,
    rolling: bool,
    #[serde(default)]
    rules: BTreeMap<String, schedule::Rule>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    quality: BTreeMap<String, quality::Mode>,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: false,
            cameras: vec![],
            audio: false,
            hours: 168,
            archive: false,
            rolling: true,
            rules: BTreeMap::new(),
            quality: BTreeMap::new(),
        }
    }
}
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    current: Option<String>,
    previous: Option<String>,
    policy: Policy,
}
struct Task {
    profile: u8,
    stop: watch::Sender<bool>,
    done: tokio::task::JoinHandle<()>,
    progress: progress::Tracker,
}
#[derive(Default)]
struct StateData {
    current: Option<Package>,
    previous: Option<Package>,
    policy: Policy,
    jobs: BTreeMap<String, Task>,
    triggered: BTreeMap<String, Instant>,
    status: BTreeMap<String, String>,
    fault: String,
}
pub struct Manager {
    media: PathBuf,
    updates: Option<PathBuf>,
    archive: archive::Destinations,
    state: Mutex<StateData>,
    operations: tokio::sync::Mutex<()>,
    maintenance: tokio::sync::Mutex<()>,
    closing: AtomicBool,
    reads: Semaphore,
    trials: Arc<Semaphore>,
    fast_previews: exports::FastPreviews,
}
impl Manager {
    pub(crate) fn recent_enabled(&self, id: &str) -> bool {
        let s = self.state.lock().unwrap();
        s.policy.enabled
            && s.policy.cameras.iter().any(|v| v == id)
            && s.current.as_ref().is_some_and(|p| p.library)
    }
    pub(crate) async fn recent(
        &self,
        id: &str,
        since: i64,
    ) -> std::result::Result<Value, StatusCode> {
        if !self.recent_enabled(id) {
            return Err(StatusCode::FORBIDDEN);
        }
        let pkg = self.current()?;
        self.rpc(
            &pkg,
            json!({"op":"list","camera":id,"allowed":[id],"since":since/1000,"limit":128}),
            false,
        )
        .await
    }
    pub fn load(db: &store::Store, root: &FsPath) -> Self {
        let saved = serde_json::from_str::<Saved>(&db.layout(KEY)).unwrap_or_default();
        let expected = saved.current.is_some();
        let current = saved.current.and_then(|s| Package::restore(s).ok());
        let mut state = StateData {
            current,
            previous: saved.previous.and_then(|s| Package::restore(s).ok()),
            policy: saved.policy,
            ..Default::default()
        };
        if expected && state.current.is_none() {
            state.fault = "Package verification failed".into();
            state.policy.enabled = false;
        }
        Self {
            media: std::env::var_os("KAMIRU_RECORDINGS")
                .map(PathBuf::from)
                .unwrap_or_else(|| root.join("recordings")),
            updates: std::env::var_os("KAMIRU_UPDATES").map(PathBuf::from),
            archive: archive::Destinations::load(db),
            state: Mutex::new(state),
            operations: Default::default(),
            maintenance: Default::default(),
            closing: AtomicBool::new(false),
            reads: Semaphore::new(3),
            trials: Arc::new(Semaphore::new(1)),
            fast_previews: Default::default(),
        }
    }
    fn current(&self) -> std::result::Result<Package, StatusCode> {
        self.state
            .lock()
            .unwrap()
            .current
            .clone()
            .ok_or(StatusCode::NOT_FOUND)
    }
    fn report(&self, cam: &str, status: &str) {
        let mut s = self.state.lock().unwrap();
        if status == "Connecting"
            && let Some(job) = s.jobs.get_mut(cam)
        {
            job.progress.reconnecting();
        }
        if s.status.get(cam).is_none_or(|old| old != status) {
            log("recording.state", &format!("{cam} state={status}"));
            s.status.insert(cam.to_string(), status.to_string());
        }
    }
    async fn rpc(
        &self,
        pkg: &Package,
        param: Value,
        grant: bool,
    ) -> std::result::Result<Value, StatusCode> {
        let _slot = self
            .reads
            .try_acquire()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
        let arch = if grant {
            Some(self.archive.current().ok_or(UNAVAILABLE)?)
        } else {
            None
        };
        pkg.call(&self.media, arch.as_ref(), param)
            .await
            .map_err(|_| UNAVAILABLE)
    }
    async fn drain(&self, keep: &[String]) {
        let jobs = {
            let mut s = self.state.lock().unwrap();
            let ids: Vec<_> = s
                .jobs
                .keys()
                .filter(|id| !keep.contains(id))
                .cloned()
                .collect();
            ids.into_iter()
                .filter_map(|id| s.jobs.remove(&id))
                .collect::<Vec<_>>()
        };
        for job in &jobs {
            let _ = job.stop.send(true);
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        for mut job in jobs {
            if tokio::time::timeout_at(deadline, &mut job.done)
                .await
                .is_err()
            {
                job.done.abort();
                log("recording.close_timeout", "worker");
            }
        }
        self.state
            .lock()
            .unwrap()
            .status
            .retain(|k, _| keep.contains(k));
    }
    pub async fn shutdown(&self) {
        self.closing.store(true, Ordering::SeqCst);
        let _guard = self.operations.lock().await;
        self.drain(&[]).await;
    }
}

fn desired(policy: &Policy, events: &BTreeMap<String, Instant>) -> Vec<String> {
    if !policy.enabled {
        return vec![];
    }
    let now = schedule::local();
    policy
        .cameras
        .iter()
        .filter(|id| {
            policy.rules.get(*id).is_none_or(|rule| {
                rule.active(now, events.get(*id).is_some_and(|t| *t > Instant::now()))
            })
        })
        .cloned()
        .collect()
}
async fn scheduler(a: std::sync::Weak<App>) {
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Some(a) = a.upgrade() else { break };
        let m = &a.recording;
        if m.closing.load(Ordering::SeqCst) {
            break;
        }
        m.fast_previews.expire();
        let Ok(_guard) = m.operations.try_lock() else {
            continue;
        };
        let keep = {
            let mut s = m.state.lock().unwrap();
            if !s.policy.enabled || s.current.is_none() {
                continue;
            }
            s.triggered.retain(|_, expiry| *expiry > Instant::now());
            s.jobs.retain(|_, t| !t.done.is_finished());
            for (id, job) in &mut s.jobs {
                job.progress.check(id);
            }
            let ids = desired(&s.policy, &s.triggered);
            if s.jobs.len() == ids.len() && ids.iter().all(|id| s.jobs.contains_key(id)) {
                continue;
            }
            ids
        };
        let low = m.low_sources();
        m.drain(&keep).await;
        start(&a);
        if low != m.low_sources() {
            a.notify();
        }
    }
}
pub fn armed(a: &App, camera: &str) -> bool {
    let s = a.recording.state.lock().unwrap();
    s.policy.enabled
        && s.policy.cameras.iter().any(|v| v == camera)
        && s.policy
            .rules
            .get(camera)
            .is_some_and(|r| r.mode == schedule::Mode::Event)
}
pub async fn trigger(a: &Shared, camera: &str) -> Reply {
    let m = &a.recording;
    let _guard = m.operations.try_lock().map_err(|_| StatusCode::CONFLICT)?;
    let seconds = {
        let mut s = m.state.lock().unwrap();
        if !s.policy.enabled || !s.policy.cameras.iter().any(|id| id == camera) {
            return Err(BAD);
        }
        let rule = s
            .policy
            .rules
            .get(camera)
            .filter(|r| r.mode == schedule::Mode::Event)
            .ok_or(BAD)?;
        let seconds = rule.seconds;
        s.triggered.insert(
            camera.into(),
            Instant::now() + Duration::from_secs(seconds.into()),
        );
        seconds
    };
    let low = m.low_sources();
    start(a);
    if low != m.low_sources() {
        a.notify();
    }
    log("recording.event", camera);
    Ok(Json(json!({"seconds":seconds})))
}
fn start(a: &Shared) {
    let m = &a.recording;
    if m.closing.load(Ordering::SeqCst) {
        return;
    }
    let cameras = a.db.lock().unwrap().cameras().unwrap_or_default();
    let mut s = m.state.lock().unwrap();
    let Some(pkg) = s.current.clone() else { return };
    if !s.policy.enabled {
        return;
    }
    let ids = desired(&s.policy, &s.triggered);
    for c in cameras {
        if !ids.contains(&c.id) || s.jobs.contains_key(&c.id) {
            continue;
        }
        if c.orientation != Orientation::Normal && !pkg.orientation {
            s.fault = "Update Recording to support camera orientation".into();
            continue;
        }
        let (stop, rx) = watch::channel(false);
        let id = c.id.clone();
        let source = quality::Selector::new(s.policy.mode(&c));
        let profile = source.profile;
        let done = tokio::spawn(supervise(
            a.clone(),
            pkg.clone(),
            c,
            s.policy.audio,
            source,
            rx,
        ));
        s.jobs.insert(
            id,
            Task {
                profile,
                stop,
                done,
                progress: progress::Tracker::new(),
            },
        );
    }
}
/// Rotate only this writer. Existing files retain their original display matrix.
/// Lock order is camera operations, host operations, then recording operations.
pub async fn reorient(a: &Shared, c: &Camera) -> std::result::Result<usize, StatusCode> {
    let _host = a
        .host
        .operations
        .try_lock()
        .map_err(|_| StatusCode::CONFLICT)?;
    let m = &a.recording;
    let _guard = m.operations.try_lock().map_err(|_| StatusCode::CONFLICT)?;
    let keep = {
        let s = m.state.lock().unwrap();
        if c.orientation != Orientation::Normal
            && s.policy.cameras.contains(&c.id)
            && s.current.as_ref().is_some_and(|p| !p.orientation)
        {
            return Err(StatusCode::PRECONDITION_FAILED);
        }
        s.jobs
            .keys()
            .filter(|id| **id != c.id)
            .cloned()
            .collect::<Vec<_>>()
    };
    host::kamiru_api::forget_camera(a, &c.id)?;
    let paused = host::reorient(a, c).map_err(|_| ERROR)?;
    a.frames.invalidate(&c.id);
    a.controls.clear(&c.id).await;
    m.drain(&keep).await;
    start(a);
    Ok(paused)
}

pub async fn device_changed(
    a: &Shared,
    id: &str,
    remove: bool,
) -> std::result::Result<(), StatusCode> {
    let m = &a.recording;
    let _guard = m.operations.lock().await;
    let (keep, updated) = {
        let s = m.state.lock().unwrap();
        let keep = s
            .jobs
            .keys()
            .filter(|k| k.as_str() != id)
            .cloned()
            .collect::<Vec<_>>();
        let mut policy = s.policy.clone();
        policy.cameras.retain(|cam| cam != id);
        policy.quality.remove(id);
        // Retention and schedules belong to the remembered identity. Removing
        // access clears assignment and any active trigger, never those settings.
        if policy.cameras.is_empty() {
            policy.enabled = false;
        }
        let saved = Saved {
            current: s.current.as_ref().map(|p| p.raw.clone()),
            previous: s.previous.as_ref().map(|p| p.raw.clone()),
            policy,
        };
        (keep, saved)
    };
    if remove {
        let db = a.db.lock().unwrap();
        let label = db
            .cameras()
            .map_err(|_| ERROR)?
            .into_iter()
            .find(|c| c.id == id)
            .ok_or(StatusCode::NOT_FOUND)?
            .login
            .name;
        let tx = db.db.unchecked_transaction().map_err(|_| ERROR)?;
        db.seal(&format!("former.{id}"), label.as_bytes())
            .map_err(|_| ERROR)?;
        for mut v in db.viewers().map_err(|_| ERROR)? {
            if let Some(g) = v.grants.get_mut(id) {
                g.historical();
                tx.execute(
                    "UPDATE viewers SET grants=?1 WHERE name=?2",
                    [serde_json::to_string(&v.grants).map_err(|_| ERROR)?, v.name],
                )
                .map_err(|_| ERROR)?;
            }
        }
        tx.execute(
            "DELETE FROM settings WHERE k=?1",
            [format!("camera.local.{id}")],
        )
        .map_err(|_| ERROR)?;
        tx.execute("DELETE FROM cameras WHERE id=?1", [id])
            .map_err(|_| ERROR)?;
        if updated.current.is_some() {
            tx.execute(
                "INSERT OR REPLACE INTO settings VALUES(?1,?2)",
                [KEY, &serde_json::to_string(&updated).map_err(|_| ERROR)?],
            )
            .map_err(|_| ERROR)?;
        }
        tx.commit().map_err(|_| ERROR)?;
        for s in a.sessions.lock().unwrap().values_mut() {
            if let Some(g) = s.grants.get_mut(id) {
                g.historical()
            }
        }
        let mut s = m.state.lock().unwrap();
        s.policy = updated.policy;
        s.triggered.remove(id);
    }
    m.drain(&keep).await;
    a.streams.disconnect(id);
    if !remove {
        start(a)
    }
    Ok(())
}
pub fn boot(a: &Shared) {
    start(a);
    tokio::spawn(scheduler(Arc::downgrade(a)));
    let weak = Arc::downgrade(a);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(25)).await;
            let Some(app) = weak.upgrade() else { break };
            let m = &app.recording;
            if m.closing.load(Ordering::SeqCst) {
                break;
            }
            let Ok(_guard) = m.maintenance.try_lock() else {
                continue;
            };
            let (pkg, policy) = {
                let s = m.state.lock().unwrap();
                (s.current.clone(), s.policy.clone())
            };
            let Some(pkg) = pkg else { continue };
            if !policy.enabled || (!policy.archive && !policy.rolling) {
                continue;
            }
            let result = maintain(&app, &pkg, &policy).await;
            if result.is_err() {
                log("recording.maintenance_failed", "worker");
            }
        }
    });
}
async fn maintain(a: &Shared, pkg: &Package, policy: &Policy) -> Reply {
    let m = &a.recording;
    let param = if policy.archive {
        json!({"op":"sweep","limit":32,"changes":true})
    } else if policy.rolling {
        json!({"op":"rotate","localOnly":true,"changes":true})
    } else {
        return Err(BAD);
    };
    let result = m.rpc(pkg, param, policy.archive).await;
    m.state.lock().unwrap().fault = if result.is_err() {
        "Storage unavailable. Unarchived clips retained.".into()
    } else {
        String::new()
    };
    let mut result = match result {
        Ok(v) => v,
        Err(code) => {
            host::vision::rescan(a);
            return Err(code);
        }
    };
    if let Some(ids) = result
        .as_object_mut()
        .and_then(|r| r.remove("changed"))
        .and_then(|ids| serde_json::from_value::<Vec<String>>(ids).ok())
        && ids.len() <= 128
        && result["evicted"] == ids.len()
    {
        for id in &ids {
            m.fast_previews.remove(id);
        }
        host::vision::changed_recordings(a, ids, policy.archive).await;
    } else if result["evicted"] != 0 {
        m.fast_previews.clear();
        host::vision::rescan(a);
    }
    Ok(Json(result))
}
async fn supervise(
    a: Shared,
    pkg: Package,
    c: Camera,
    audio: bool,
    mut source: quality::Selector,
    mut stop: watch::Receiver<bool>,
) {
    while !*stop.borrow() {
        if a.recording.selected(&c.id, source.profile) {
            a.notify();
        }
        a.recording.report(&c.id, "Connecting");
        let profile = source.profile;
        let result = capture(&a, &pkg, &c, audio, &mut source, &mut stop).await;
        if matches!(result, Ok(false)) {
            a.recording.report(&c.id, "Update Recording for HEVC");
            a.recording.state.lock().unwrap().fault =
                "This camera sends HEVC. Update Recording to 0.1.0-dev.6 or later.".into();
            break;
        }
        if result.is_err() {
            log("recording.interrupted", &c.id);
        }
        if *stop.borrow() {
            break;
        }
        if source.profile != profile {
            continue;
        }
        source.reconnecting(&c.id);
        a.recording.report(&c.id, "Retrying");
        let retry = if result.is_ok() {
            Duration::from_millis(350)
        } else {
            Duration::from_secs(4)
        };
        tokio::select! {_=stop.changed()=>break,_=tokio::time::sleep(retry)=>{}}
    }
}
// Recording API 1 takes one AVC NAL per message. Stop and reconnect can
// arrive between the slices of a single picture. Keep those NALs together
// until the parser marks the last one. On senders without a marker the next
// presentation timestamp closes the previous picture. At shutdown, discard
// only the unconfirmed tail. PCMA and HEVC already arrive as whole units.
#[derive(Default)]
struct AvcPicture {
    units: Vec<gstreamer::Buffer>,
    bytes: usize,
    pts: u64,
}
impl AvcPicture {
    async fn flush(&mut self, input: &mut tokio::process::ChildStdin) -> Result<()> {
        for nal in self.units.drain(..) {
            write_unit(input, 0, self.pts, &nal).await?;
        }
        self.bytes = 0;
        Ok(())
    }

    async fn push(
        &mut self,
        input: &mut tokio::process::ChildStdin,
        pts: u64,
        nal: gstreamer::Buffer,
    ) -> Result<()> {
        if self.pts != pts && !self.units.is_empty() {
            self.flush(input).await?;
        }
        self.pts = pts;
        self.bytes = self.bytes.saturating_add(nal.size());
        if self.bytes > 8 * 1024 * 1024 || self.units.len() >= 1024 {
            return err("AVC picture limit");
        }
        let complete = nal.flags().contains(gstreamer::BufferFlags::MARKER);
        self.units.push(nal);
        if complete {
            self.flush(input).await?;
        }
        Ok(())
    }
}

async fn write_unit(
    input: &mut tokio::process::ChildStdin,
    kind: u8,
    pts: u64,
    buffer: &gstreamer::Buffer,
) -> Result<()> {
    let data = buffer.map_readable()?;
    let mut header = [0u8; 13];
    header[0] = kind;
    header[1..9].copy_from_slice(&pts.to_be_bytes());
    header[9..].copy_from_slice(&(data.len() as u32).to_be_bytes());
    input.write_all(&header).await?;
    input.write_all(&data).await?;
    Ok(())
}

async fn capture(
    a: &App,
    pkg: &Package,
    c: &Camera,
    audio: bool,
    source: &mut quality::Selector,
    stop: &mut watch::Receiver<bool>,
) -> Result<bool> {
    let mut child = pkg
        .launch(
            &a.recording.media,
            None,
            Some((&c.id, audio, c.orientation)),
        )
        .await?;
    let mut input = child.stdin.take().ok_or("pipe")?;
    let mut lines = BufReader::new(child.stdout.take().ok_or("worker")?).lines();
    let mut feed = source.open(a, c);
    let mut probe = tokio::time::interval(Duration::from_secs(1));
    probe.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut deadline = Instant::now() + source.startup();
    let mut last_video: Option<Instant> = None;
    let mut pts_video = 0;
    let mut avc = AvcPicture::default();
    let mut healthy = true;
    let mut writing = false;
    let mut supported = true;
    loop {
        tokio::select! {
            biased;
            _=stop.changed()=>break,
            line=lines.next_line()=>{
                let Some(line)=line? else{healthy=false;break};
                let data:Value=serde_json::from_str(&line)?;
                match data["event"].as_str(){
                    Some("writing")=>{
                        writing=true;
                        a.recording.report(&c.id,"Recording");
                        if audio && let Some(present)=data["audio"].as_bool(){
                            a.recording.audio_missing(&c.id,!present);
                        }
                    },
                    Some("audio_unavailable") if audio=>a.recording.audio_missing(&c.id,true),
                    Some("committed")=>{
                        a.recording.committed(&c.id);
                        host::vision::new_recordings(a);
                    },
                    Some("recovered")=>{
                        log("recording.recovered",&c.id);
                        host::vision::new_recordings(a);
                    },
                    Some("incomplete")=>log("recording.incomplete",&c.id),
                    _=>{let code=data["reason"].as_str().unwrap_or("unknown");
                    if code.len()<80 && code.bytes().all(|ch|ch.is_ascii_alphanumeric()||ch==b'_') {log("recording.worker_failed",code);}
                    a.recording.report(&c.id,if code=="space_low"{"Low space"}else{"Worker error"});healthy=false;break;}
                }
            }
            _=tokio::time::sleep_until(deadline.into())=>{
                log("recording.source_gap",&c.id);
                source.interrupted();
                healthy=false;
                break;
            }
            _=probe.tick(), if source.probing()=>{
                let fresh = writing && last_video.is_some_and(|t|t.elapsed()<Duration::from_millis(1500));
                if source.promote(a,c,fresh){ break; }
            }
            frame=feed.frames.recv()=>{
                let Ok((kind,pts,buf))=frame else{
                    log("recording.source_gap",&c.id);
                    source.interrupted();
                    healthy=false;
                    break;
                };
                // Close before a new source session so a gap remains a gap.
                if kind==2 {log("recording.source_restart",&c.id);source.interrupted();break;}
                if kind==3 && !pkg.hevc {supported=false;break;}
                // Codec headers often carry no PTS. They belong to the current GOP.
                let pts=if pts==u64::MAX{pts_video}else{pts};
                if matches!(kind,0|3) && pts.saturating_add(500_000_000)<pts_video{log("recording.discontinuity",&c.id);healthy=false;break;}
                if kind==1 && !audio{continue;}
                if matches!(kind,0|3){
                    let now=Instant::now();
                    deadline=now+Duration::from_secs(7);
                    last_video=Some(now);
                    pts_video=pts;
                }
                timeout(Duration::from_secs(4),async{
                    if kind==0 {
                        avc.push(&mut input,pts,buf).await
                    } else {
                        write_unit(&mut input,kind,pts,&buf).await
                    }
                }).await??;
            }
        }
    }
    drop(feed);
    drop(input);
    a.recording.report(&c.id, "Finalising");
    // EOF can close a valid short fragment after a network interruption.
    // Count the worker's actual commit without confirming its replacement.
    let status = timeout(Duration::from_secs(9), async {
        while let Some(line) = lines.next_line().await? {
            let data: Value = serde_json::from_str(&line)?;
            match data["event"].as_str() {
                Some("committed") => {
                    a.recording.committed(&c.id);
                    host::vision::new_recordings(a);
                }
                Some("incomplete") => log("recording.incomplete", &c.id),
                _ => {}
            }
        }
        Result::Ok(child.wait().await?)
    })
    .await??;
    if !supported {
        return Ok(false);
    }
    if !status.success() || !healthy {
        return err("capture");
    }
    if !writing {
        log("recording.no_frames", &c.id);
    }
    host::vision::new_recordings(a);
    log("recording.closed", &c.id);
    Ok(true)
}

fn snapshot(m: &Manager) -> Json<Value> {
    let candidates = package::discover(m.updates.as_ref())
        .iter()
        .map(Package::info)
        .collect::<Vec<_>>();
    let s = m.state.lock().unwrap();
    let progress = s.progress();
    let profiles = s
        .jobs
        .iter()
        .map(|(id, job)| (id, job.profile))
        .collect::<BTreeMap<_, _>>();
    Json(
        json!({"installed":s.current.as_ref().map(Package::info),"previous":s.previous.as_ref().map(Package::info),
    "policy":s.policy,"profiles":profiles,"serverClock":schedule::local(),"streams":s.streams(&progress),"saves":progress,"fault":s.fault,"available":candidates,
    "destination":m.archive.current().is_some(), "archive":m.archive.info()}),
    )
}
pub async fn status(State(a): State<Shared>, h: HeaderMap) -> Reply {
    session(&a, &h)?.require_admin()?;
    Ok(snapshot(&a.recording))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    action: String,
    digest: Option<String>,
    expected: Option<String>,
    package: Option<String>,
    policy: Option<Policy>,
}

pub async fn edit(State(a): State<Shared>, h: HeaderMap, Json(req): Json<Change>) -> Reply {
    session(&a, &h)?.require_admin()?;
    if req.action == "github" {
        let _slot = a
            .recording
            .reads
            .try_acquire()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
        log("plugin.discovery", "github");
        return host::recording_release(req.package.as_deref().ok_or(BAD)?)
            .await
            .map(Json)
            .map_err(|_| BAD);
    }
    // Do not leave the service in a partially stopped state if the browser disconnects.
    tokio::spawn(change(a, req)).await.map_err(|_| ERROR)?
}
async fn change(a: Shared, req: Change) -> Reply {
    let m = &a.recording;
    let _guard = m.operations.try_lock().map_err(|_| StatusCode::CONFLICT)?;
    if m.closing.load(Ordering::SeqCst) {
        return Err(UNAVAILABLE);
    }
    // A slow archive must never prevent a stop.
    let stopping = req.action == "save"
        && req.policy.as_ref().is_some_and(|p| !p.enabled)
        && m.state.lock().unwrap().policy.enabled;
    let _maint = if stopping {
        None
    } else {
        Some(m.maintenance.try_lock().map_err(|_| StatusCode::CONFLICT)?)
    };

    let (mut pkg, mut prev, mut policy) = {
        let s = m.state.lock().unwrap();
        (s.current.clone(), s.previous.clone(), s.policy.clone())
    };
    let mut restart = true;
    let mut keep = vec![];
    match req.action.as_str() {
        "preview" | "install" | "upgrade" => {
            let new = if let Some(raw) = req.package {
                Package::verify(raw).map_err(|_| BAD)?
            } else {
                package::discover(m.updates.as_ref())
                    .into_iter()
                    .find(|x| Some(&x.digest) == req.digest.as_ref())
                    .ok_or(BAD)?
            };
            if req.action == "preview" {
                return Ok(Json(new.info()));
            }
            // A confirmed upgrade checks the exact running revision. Save the
            // new package and unchanged policy together before cycling writers.
            let upgrading = req.action == "upgrade";
            if upgrading
                && !pkg.as_ref().is_some_and(|old| {
                    req.expected.as_ref() == Some(&old.digest)
                        && semver::Version::parse(&old.version)
                            .ok()
                            .zip(semver::Version::parse(&new.version).ok())
                            .is_some_and(|(from, to)| to > from)
                })
            {
                return Err(StatusCode::CONFLICT);
            }
            if req.digest.as_ref() != Some(&new.digest)
                || (pkg.is_some() || policy.enabled) && !upgrading
                || pkg.as_ref().is_some_and(|p| p.digest == new.digest)
            {
                return Err(StatusCode::CONFLICT);
            }
            prev = pkg.replace(new);
        }
        "rollback" => {
            if policy.enabled || prev.is_none() {
                return Err(StatusCode::CONFLICT);
            }
            std::mem::swap(&mut pkg, &mut prev);
        }
        "remove" => {
            if policy.enabled {
                return Err(StatusCode::CONFLICT);
            }
            pkg = None;
            prev = None;
            policy = Policy::default();
        }
        "save" => {
            if pkg.is_none() {
                return Err(BAD);
            }
            let mut next = req.policy.ok_or(BAD)?;
            let cams = a.db.lock().unwrap().cameras().map_err(|_| ERROR)?;
            // Keep detached cameras' saved limits in force for historical clips.
            // They cannot be edited or granted recording access until re-added.
            for (id, rule) in &policy.rules {
                if !cams.iter().any(|c| c.id == *id) {
                    next.rules.entry(id.clone()).or_insert_with(|| rule.clone());
                }
            }
            if !matches!(next.hours, 24 | 72 | 168 | 336)
                || next.cameras.len() > cams.len()
                || next.quality.len() > cams.len()
                || next.quality.keys().any(|id| {
                    !next.cameras.contains(id)
                        || !cams.iter().any(|c| c.id == *id && c.formats.len() > 1)
                })
                || next.rules.len() > 128
                || next.rules.iter().any(|(id, rule)| {
                    !rule.valid()
                        || (!cams.iter().any(|c| c.id == *id) && policy.rules.get(id) != Some(rule))
                })
                || (!next.rules.is_empty() && !pkg.as_ref().is_some_and(|p| p.library))
                || next.cameras.iter().enumerate().any(|(i, id)| {
                    next.cameras[..i].contains(id) || !cams.iter().any(|c| c.id == *id)
                })
                || (next.enabled && next.archive && m.archive.current().is_none())
                || (next.rolling && next.archive)
            {
                return Err(BAD);
            }
            next.quality.retain(|_, mode| *mode != quality::Mode::Main);
            if next.enabled && policy.audio == next.audio {
                keep = desired(&next, &m.state.lock().unwrap().triggered);
                keep.retain(|id| next.quality.get(id) == policy.quality.get(id));
            }
            restart = false;
            policy = next;
        }
        "restart" if policy.enabled => {}
        _ => return Err(BAD),
    }
    if let Some(p) = &pkg
        && !stopping
    {
        if !p.orientation
            && a.db
                .lock()
                .unwrap()
                .cameras()
                .map_err(|_| ERROR)?
                .iter()
                .any(|c| c.orientation != Orientation::Normal && policy.cameras.contains(&c.id))
        {
            return Err(StatusCode::PRECONDITION_FAILED);
        }
        if matches!(req.action.as_str(), "install" | "upgrade" | "rollback") {
            m.rpc(p, json!({"op":"check"}), false).await?;
        }
        let reply = m.rpc(p, json!({"op":"status"}), false).await?;
        if prev.is_none() && req.action == "install" && reply["paired"] == true {
            policy.rolling = false;
        }
        if policy.rolling && reply["paired"] == true {
            return Err(StatusCode::CONFLICT);
        }
        if policy.archive
            && policy.enabled
            && (reply["paired"] != true || {
                let s = m.state.lock().unwrap();
                !s.policy.archive || !s.policy.enabled
            })
        {
            m.rpc(p, json!({"op":"pair"}), true).await?;
        }
        m.rpc(
            p,
            json!({"op":"configure","hours":policy.hours,"limits":policy.rules}),
            false,
        )
        .await?;
    }
    let saved = Saved {
        current: pkg.as_ref().map(|p| p.raw.clone()),
        previous: prev.as_ref().map(|p| p.raw.clone()),
        policy: policy.clone(),
    };
    let data = serde_json::to_string(&saved).map_err(|_| ERROR)?;
    a.db.lock()
        .unwrap()
        .save_layout(KEY, &data)
        .map_err(|_| ERROR)?;
    m.drain(if restart { &[] } else { &keep }).await;
    {
        let mut s = m.state.lock().unwrap();
        s.current = pkg;
        s.previous = prev;
        s.triggered.retain(|cam, _| {
            !restart
                && policy.enabled
                && policy.cameras.contains(cam)
                && policy
                    .rules
                    .get(cam)
                    .is_some_and(|r| r.mode == schedule::Mode::Event)
        });
        s.policy = policy;
        s.fault.clear();
    }
    m.fast_previews.clear();
    start(&a);
    a.notify();
    log("plugin.changed", &req.action);
    Ok(snapshot(m))
}

pub async fn library(State(a): State<Shared>, h: HeaderMap, Json(mut req): Json<Value>) -> Reply {
    let caller = session(&a, &h)?;
    let m = &a.recording;
    if !caller.admin() {
        if !caller.grants.values().any(|g| g.history) {
            return Err(StatusCode::FORBIDDEN);
        }
        let pkg = m.current()?;
        if !pkg.library {
            return Err(StatusCode::FORBIDDEN);
        }
        match req["op"].as_str() {
            Some("list" | "timeline") if req.get("incident").is_none() => {
                req["allowed"] = json!(
                    caller
                        .grants
                        .iter()
                        .filter_map(|(id, g)| g.history.then_some(id))
                        .collect::<Vec<_>>()
                );
            }
            Some("delete") => {
                let grant = owner(m, &pkg, &caller, req["id"].as_str().ok_or(BAD)?).await?;
                if !grant.delete {
                    return Err(StatusCode::FORBIDDEN);
                }
            }
            _ => return Err(StatusCode::FORBIDDEN),
        }
    }
    let pkg = m.current()?;
    match req["op"].as_str() {
        Some("probe" | "locate" | "forget") => {
            let _lock = m.maintenance.try_lock().map_err(|_| StatusCode::CONFLICT)?;
            if !pkg.library {
                return Err(StatusCode::UPGRADE_REQUIRED);
            }
            let save = req["op"] == "locate";
            let forget = req["op"] == "forget";
            if save || forget {
                let s = m.state.lock().unwrap();
                if s.policy.enabled && s.policy.archive {
                    return Err(StatusCode::CONFLICT);
                }
            }
            if forget {
                if m.rpc(&pkg, json!({"op":"status"}), false).await?["paired"] == true {
                    return Err(StatusCode::CONFLICT);
                }
                m.archive
                    .save(&a.db.lock().unwrap(), None)
                    .map_err(|_| ERROR)?;
                log("archive.detached", "admin");
                return Ok(Json(json!({"removed":true})));
            }
            let loc: archive::Location =
                serde_json::from_value(req["location"].take()).map_err(|_| BAD)?;
            let grant = m.archive.resolve(&loc).ok_or(BAD)?;
            let _slot = m
                .archive
                .slot
                .try_acquire()
                .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
            log("archive.check", "started");
            let result = pkg
                .call(&m.media, Some(&grant), json!({"op":"probe"}))
                .await
                .map_err(|_| {
                    log("archive.check", "failed");
                    StatusCode::UNPROCESSABLE_ENTITY
                })?;
            log("archive.check", "verified");
            if save {
                m.archive
                    .save(&a.db.lock().unwrap(), Some(loc))
                    .map_err(|_| ERROR)?;
                log("archive.saved", "admin");
            }
            return Ok(Json(result));
        }
        Some("trigger") => return trigger(&a, req["camera"].as_str().ok_or(BAD)?).await,
        Some("sweep") => {
            let _lock = m.maintenance.try_lock().map_err(|_| StatusCode::CONFLICT)?;
            let policy = m.state.lock().unwrap().policy.clone();
            if !policy.enabled {
                return Err(BAD);
            }
            return maintain(&a, &pkg, &policy).await;
        }
        Some("pin") => {
            log("recording.pin", "admin");
        }
        Some("list") => {
            req["limit"] = json!(30);
        }
        Some("status" | "timeline" | "incidents" | "incident" | "release" | "delete") => {}
        Some("rebuild") => {
            let grant = req["archive"] == true;
            log("recording.rebuild", "admin");
            let rebuilt = m.rpc(&pkg, req, grant).await?;
            host::vision::rescan(&a);
            return Ok(Json(rebuilt));
        }
        _ => return Err(BAD),
    }
    let action = req["op"].as_str().ok_or(BAD)?.to_owned();
    let data = m.rpc(&pkg, req, false).await?;
    if action == "delete"
        && let Some(id) = data["removed"].as_str()
    {
        m.fast_previews.remove(id);
        host::vision::changed_recordings(&a, vec![id.to_owned()], false).await;
    }
    if !caller.valid() {
        return Err(DENIED);
    }
    if action != "status" {
        log(&format!("recording.{action}"), &caller.actor());
    }
    Ok(Json(data))
}

fn permission(s: &Session, cam: &Value) -> access::Grant {
    let id = cam
        .as_str()
        .and_then(|v| uuid::Uuid::parse_str(v).ok())
        .map(|v| v.to_string())
        .unwrap_or_default();
    s.permissions(&id)
}
async fn owner(
    m: &Manager,
    pkg: &Package,
    s: &Session,
    id: &str,
) -> std::result::Result<access::Grant, StatusCode> {
    let row = m
        .rpc(pkg, json!({"op":"owner","id":id}), false)
        .await
        .map_err(|_| StatusCode::FORBIDDEN)?;
    let grant = permission(s, &row["camera"]);
    if !grant.history {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(grant)
}
pub async fn file(
    State(a): State<Shared>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> std::result::Result<Response, StatusCode> {
    let s = session(&a, &h)?;
    let data: axum::body::Bytes = if let Some(route) = h.get("x-kamiru-scene") {
        host::vision::scene(&a, &s, &id, route.to_str().map_err(|_| BAD)?)
            .await?
            .into()
    } else {
        let (meta, bytes, grant) = read(&a, &s, &id, false).await?;
        match h.get("x-kamiru-playback").map(|v| v.as_bytes()) {
            Some(b"timeline-fast") => {
                a.recording
                    .fast_previews
                    .get(
                        &s,
                        &id,
                        meta["digest"].as_str().ok_or(UNAVAILABLE)?,
                        !grant.listen,
                        bytes,
                    )
                    .await?
            }
            Some(b"compatible") => {
                exports::playback(bytes, !grant.listen, exports::Playback::Compatible)
                    .await?
                    .into()
            }
            _ => exports::playback(bytes, !grant.listen, exports::Playback::Original)
                .await?
                .into(),
        }
    };
    if !s.valid() {
        return Err(DENIED);
    }
    log("recording.play", &format!("{} actor={}", id, s.actor()));
    Ok(([(header::CONTENT_TYPE, "video/mp4")], data).into_response())
}
pub async fn read(
    a: &App,
    s: &Session,
    id: &str,
    export: bool,
) -> std::result::Result<(Value, Vec<u8>, access::Grant), StatusCode> {
    read_scoped(a, s, id, export, true).await
}

pub(crate) async fn read_scoped(
    a: &App,
    s: &Session,
    id: &str,
    export: bool,
    allow_archive: bool,
) -> std::result::Result<(Value, Vec<u8>, access::Grant), StatusCode> {
    if !s.admin()
        && !s
            .grants
            .values()
            .any(|g| g.history && (!export || g.export))
    {
        return Err(StatusCode::FORBIDDEN);
    }
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(BAD);
    }
    let m = &a.recording;
    let pkg = m.current()?;
    if !s.admin() && (!pkg.library || !owner(m, &pkg, s, id).await?.export && export) {
        return Err(StatusCode::FORBIDDEN);
    }
    let _slot = m
        .reads
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let query = json!({"op":"open","id":id});
    let archive = if allow_archive {
        m.archive.current()
    } else {
        None
    };
    let meta = match pkg.call(&m.media, None, query.clone()).await {
        Ok(local) => local,
        Err(_) if archive.is_some() => pkg
            .call(&m.media, archive.as_ref(), query)
            .await
            .map_err(|_| UNAVAILABLE)?,
        _ => return Err(UNAVAILABLE),
    };
    let grant = permission(s, &meta["camera"]);
    if !grant.history || export && !grant.export {
        return Err(StatusCode::FORBIDDEN);
    }
    let bytes = checked_bytes(m, &meta, id, archive).await?;
    if !s.valid() {
        return Err(DENIED);
    }
    log("recording.access", &format!("{} actor={}", id, s.actor()));
    Ok((meta, bytes, grant))
}

pub fn summary(path: &FsPath) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let result = db.query_row("SELECT v FROM settings WHERE k=?1", [KEY], |row| {
        row.get::<_, String>(0)
    });
    if matches!(result, Err(rusqlite::Error::QueryReturnedNoRows)) {
        return Ok(());
    }
    let saved: Saved = serde_json::from_str(&result?)?;
    if saved.current.is_none() && saved.policy.enabled {
        return err("missing recorder");
    }
    if let Some(raw) = saved.previous {
        Package::restore(raw)?;
    }
    if let Some(raw) = saved.current {
        let pkg = Package::restore(raw)?;
        log(
            "plugin.installed",
            &format!(
                "effishen.recording version={} enabled={} assignments={} archive={}",
                pkg.version,
                saved.policy.enabled,
                saved.policy.cameras.len(),
                saved.policy.archive
            ),
        );
    }
    Ok(())
}

// The catalogue and the archive grant belong to Recording. Analysis gets
// bounded, authenticated bytes for one already-authorised camera, never a
// session, a media path, a copy of the credentials or the catalogue itself.
pub(crate) async fn inventory(
    a: &App,
    cameras: &[String],
    archives: bool,
    before: Value,
    since: i64,
) -> std::result::Result<Value, StatusCode> {
    let m = &a.recording;
    let package = m.current()?;
    m.rpc(
        &package,
        json!({"op":"inventory","allowed":cameras,"archive":archives,
          "since":since.max(0),"before":before,"limit":2048}),
        false,
    )
    .await
}

pub(crate) async fn analysis_clip(
    a: &App,
    camera: &str,
    id: &str,
    remote: bool,
    valid: impl Fn() -> bool,
) -> std::result::Result<(Value, Vec<u8>), StatusCode> {
    if !valid() || id.len() != 64 || !id.bytes().all(|v| v.is_ascii_hexdigit()) {
        return Err(StatusCode::FORBIDDEN);
    }
    let m = &a.recording;
    let _permit = m
        .reads
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let package = m.current()?;
    let archive = if remote {
        Some(m.archive.current().ok_or(UNAVAILABLE)?)
    } else {
        None
    };
    let meta = package
        .call(&m.media, archive.as_ref(), json!({"op":"open","id":id}))
        .await
        .map_err(|_| UNAVAILABLE)?;
    let owner = meta["camera"]
        .as_str()
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
        .ok_or(BAD)?;
    if owner.to_string() != camera || meta["remote"] != remote || !valid() {
        return Err(StatusCode::FORBIDDEN);
    }
    let bytes = checked_bytes(m, &meta, id, archive).await?;
    if !valid() {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok((meta, bytes))
}

async fn checked_bytes(
    m: &Manager,
    meta: &Value,
    id: &str,
    archive: Option<archive::Grant>,
) -> std::result::Result<Vec<u8>, StatusCode> {
    let size = meta["bytes"].as_u64().ok_or(UNAVAILABLE)?;
    let expected = meta["digest"].clone();
    if size == 0 || size > 96 * 1024 * 1024 {
        return Err(UNAVAILABLE);
    }
    let bytes = if meta["remote"] == true {
        let _permit = m
            .archive
            .slot
            .try_acquire()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
        archive
            .ok_or(UNAVAILABLE)?
            .read(id, size)
            .await
            .map_err(|_| UNAVAILABLE)?
    } else {
        let path = m.media.join(format!("{id}.mp4"));
        tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
            use std::{io::Read, os::unix::fs::OpenOptionsExt};
            let f = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)?;
            if !f.metadata()?.is_file() || size > 96 * 1024 * 1024 || size != f.metadata()?.len() {
                return err("size");
            }
            let mut bytes = Vec::with_capacity(size as usize);
            f.take(size).read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .await
        .map_err(|_| ERROR)?
        .map_err(|_| UNAVAILABLE)?
    };
    let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        let digest: String = openssl::sha::sha256(&bytes)
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect();
        if digest != expected {
            return err("integrity");
        }
        Ok(bytes)
    })
    .await
    .map_err(|_| ERROR)?
    .map_err(|_| UNAVAILABLE)?;
    Ok(bytes)
}
