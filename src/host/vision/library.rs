//! Restartable inventory and background analysis. An observation transaction
//! also commits its clip checkpoint. No recording bytes enter this database.
use super::*;
use rusqlite::{OptionalExtension, params};
use std::sync::atomic::{AtomicU8, AtomicU64};
use tokio::time::sleep;

pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS clip_index(
        clip TEXT PRIMARY KEY, camera TEXT NOT NULL, created INTEGER NOT NULL,
        remote INTEGER NOT NULL, mark INTEGER NOT NULL, state INTEGER NOT NULL DEFAULT 0,
        samples INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0,
        due INTEGER NOT NULL DEFAULT 0);
    CREATE INDEX IF NOT EXISTS clip_queue ON clip_index(remote,state,created DESC);
    CREATE INDEX IF NOT EXISTS clip_scope ON clip_index(remote,state,camera);
    CREATE INDEX IF NOT EXISTS obs_by_clip ON observations(clip) WHERE clip!='';
    CREATE TABLE IF NOT EXISTS indexing(id INTEGER PRIMARY KEY,paused INTEGER NOT NULL);
    INSERT OR IGNORE INTO indexing VALUES(1,0);
";

#[derive(Default)]
pub(super) struct Queue {
    view: Mutex<View>,
    paused: AtomicU8,
    requested: AtomicU64,
    recent: AtomicBool,
    epoch: AtomicU64,
}
#[derive(Default)]
struct View {
    revision: String,
    scanning: bool,
    complete: u64,
    issue: &'static str,
    detail: bool,
    scanned: Option<i64>,
    working: Option<bool>,
}

impl Queue {
    pub(super) fn allowed(&self, remote: bool) -> bool {
        self.paused.load(Ordering::Acquire) & (1 << u8::from(remote)) == 0
    }
    pub(super) fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }
    pub fn refresh(&self) {
        self.requested.fetch_add(1, Ordering::AcqRel);
    }
    pub fn recent(&self) {
        self.recent.store(true, Ordering::Release)
    }
}

// The catalogue is authoritative for the lifetime of a recording. Invalidate
// pending inventory pages under the same lock used to publish observations.
pub(super) fn changed(a: &App, ids: &[String], remote: bool) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let engine = &a.host.vision;
    if !a.state.join("extensions/observations.sqlite").is_file() {
        return Ok(());
    }
    let include = remote
        && a.host
            .grant(ID, Some("recordings.analyze"), None)
            .is_ok_and(|g| g.selection.archive == Some(true));
    engine.with(a, |db|{
        engine.queue.epoch.fetch_add(1,Ordering::AcqRel);
        let tx=db.unchecked_transaction()?;
        for id in ids {
            if id.len()!=64 || !id.bytes().all(|b|b.is_ascii_hexdigit()) {return err("clip id")}
            if include{
                tx.execute("UPDATE clip_index SET remote=1,attempts=0,due=0,state=CASE WHEN state=1 THEN 1 ELSE 0 END WHERE clip=?1",[id])?;
            }else{
                tx.execute("DELETE FROM observations WHERE clip!='' AND clip=?1",[id])?;
                tx.execute("DELETE FROM clip_index WHERE clip=?1",[id])?;
            }
        }
        tx.commit()?;
        Ok(())
    })
}

fn mask(db: &Connection) -> Result<u8> {
    Ok(db.query_row("SELECT paused FROM indexing WHERE id=1", [], |r| r.get(0))?)
}

fn totals(db: &Connection, cameras: &[String], remote: bool, paused: u8) -> Result<Value> {
    let mut stmt = db.prepare(
        "SELECT state,count(*) FROM clip_index
        WHERE remote=? AND camera IN (SELECT value FROM json_each(?)) GROUP BY state",
    )?;
    let mut rows = stmt.query(params![remote, serde_json::to_string(cameras)?])?;
    let mut counts = [0u64; 3];
    while let Some(row) = rows.next()? {
        counts[row.get::<_, usize>(0)?.min(2)] = row.get(1)?;
    }
    let [queued, indexed, failed] = counts;
    let total = queued + indexed + failed;
    Ok(
        json!({"indexed":indexed,"total":total,"failed":failed,"queued":queued,
        "detail":detail::progress(db,cameras,remote)?,
        "percent":(indexed*100).checked_div(total),"paused":paused&(1<<u8::from(remote))!=0}),
    )
}

pub(super) async fn control(a: &Shared, g: &Grant, op: &str, scope: Option<&str>) -> Http<Value> {
    let include = g.selection.archive == Some(true);
    let remote = match scope {
        Some("archive") if include => true,
        Some("archive") => return Err(FORBIDDEN),
        Some("local") => false,
        None if op == "index" || op == "scan" => false,
        _ => return Err(BAD),
    };
    let app = a.clone();
    let grant = g.clone();
    let op = op.to_owned();
    tokio::task::spawn_blocking(move||{
        let a=&app;
        let g=&grant;
        let engine=&a.host.vision;
        let queue=&engine.queue;
        let (mut local,mut archive)=engine.with(a,|db|{
            if !g.valid(a){return err("revoked")}
            let mut paused=mask(db)?;
            let bit=1<<u8::from(remote);
            match op.as_str(){
                "pause"|"resume"=>{
                    if op=="pause"{paused|=bit}else{paused&=!bit}
                    db.execute("UPDATE indexing SET paused=?1 WHERE id=1",[paused])?;
                    queue.paused.store(paused,Ordering::Release);
                }
                "retry"=>{
                    db.execute("UPDATE clip_index SET state=0,attempts=0,due=0 WHERE remote=?1 AND state=2",[remote])?;
                    db.execute("UPDATE clip_detail SET state=0,attempts=0,due=0 WHERE state=2 AND clip IN (SELECT clip FROM clip_index WHERE remote=?1)",[remote])?;
                    queue.refresh();
                }
                "scan"=>queue.refresh(),
                "index"=>{},
                _=>return err("operation")
            }
            if op!="index"{log("intelligence.index.control",&format!("action={op} archive={remote}"))}
            let cams=&g.selection.cameras;
            Ok((totals(db,cams,false,paused)?,if include{totals(db,cams,true,paused)?}else{Value::Null}))
        }).map_err(|_|UNAVAILABLE)?;
        let v=queue.view.lock().unwrap();
        let pending=v.complete!=queue.requested.load(Ordering::Acquire);
        let ready=v.revision==g.revision && v.scanned.is_some() && !pending && v.issue!="noRecording" && v.issue!="catalogue";
        if !ready{
            local["percent"]=Value::Null;
            if include{archive["percent"]=Value::Null;}
        }
        Ok(json!({"local":local,"archive":archive,"consent":g.selection.archive,"ready":ready,"detail":v.detail,
           "scanning":v.scanning || (pending && v.issue.is_empty()),"scannedAt":v.scanned,"issue":v.issue,
           "working":v.working.map(|remote|if remote{"archive"}else{"local"})}))
    }).await.map_err(|_|ERROR)?
}

type Page = Vec<(String, String, i64, i64, u8)>;

async fn inventory(a: &Shared, g: &Grant, full: bool, after: i64) -> Http<()> {
    let engine = &a.host.vision;
    let archives = g.selection.archive == Some(true);
    let mark = frames::now_ms();
    let mut before = Value::Null;
    loop {
        if !g.valid(a) {
            return Err(CONFLICT);
        }
        let epoch = engine.queue.epoch();
        let mut page = recording::inventory(
            a,
            &g.selection.cameras,
            archives,
            before.clone(),
            if full { 0 } else { after },
        )
        .await?;
        let rows: Page = serde_json::from_value(page["clips"].take()).map_err(|_| UNAVAILABLE)?;
        let next = page["before"].take();
        if rows.len() > 2048 || (!next.is_null() && (rows.is_empty() || next == before)) {
            return Err(UNAVAILABLE);
        }
        let app = a.clone();
        let grant = g.clone();
        tokio::task::spawn_blocking(move||app.host.vision.with(&app,|db|{
            if !grant.valid(&app) || app.host.vision.queue.epoch()!=epoch {return err("revoked")}
            let tx=db.unchecked_transaction()?;
            {
                let mut insert=tx.prepare_cached("INSERT INTO clip_index(clip,camera,created,remote,mark)
                       VALUES(?1,?2,?3,?4,?5) ON CONFLICT(clip) DO UPDATE SET remote=excluded.remote,mark=excluded.mark
                       WHERE ?6 OR remote!=excluded.remote")?;
                for (id,owner,from,to,remote) in rows {
                    let camera=uuid::Uuid::parse_str(&owner)?.to_string();
                    if !grant.selection.cameras.contains(&camera) || remote>u8::from(archives) ||
                        from>=to || id.len()!=64 || !id.bytes().all(|v|v.is_ascii_hexdigit()){
                        return err("inventory scope");
                    }
                    insert.execute(params![id,camera,to,remote,mark,full])?;
                }
            }
            tx.commit()?;
            Ok(())
        })).await.map_err(|_|ERROR)?.map_err(|_|UNAVAILABLE)?;
        if next.is_null() {
            break;
        }
        before = next;
        sleep(Duration::from_millis(25)).await;
    }
    if full {
        // Reconcile only after an entire consistent pass. A disconnected
        // archive or an interrupted request must not discard prior progress.
        loop {
            let app = a.clone();
            let grant = g.clone();
            let removed = tokio::task::spawn_blocking(move || {
                app.host.vision.with(&app, |db| {
                    if !grant.valid(&app) {
                        return err("revoked");
                    }
                    let tx = db.unchecked_transaction()?;
                    let keys = tx
                        .prepare("SELECT clip FROM clip_index WHERE mark<?1 LIMIT 256")?
                        .query_map([mark], |r| r.get::<_, String>(0))?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    for clip in &keys {
                        tx.execute(
                            "DELETE FROM observations WHERE clip!='' AND clip=?1",
                            [clip],
                        )?;
                        tx.execute("DELETE FROM clip_index WHERE clip=?1", [clip])?;
                    }
                    tx.commit()?;
                    Ok(keys.len())
                })
            })
            .await
            .map_err(|_| ERROR)?
            .map_err(|_| UNAVAILABLE)?;
            if removed < 256 {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
    }
    let paused = engine.with(a, mask).map_err(|_| ERROR)?;
    engine.queue.paused.store(paused, Ordering::Release);
    Ok(())
}

pub(super) struct Clip {
    pub(super) id: String,
    pub(super) camera: String,
    pub(super) remote: bool,
    detail: Option<i64>,
}
fn next(a: &App, g: &Grant, prefer_archive: bool, detail: bool) -> Result<Option<Clip>> {
    let engine = &a.host.vision;
    engine.with(a, |db| {
        let cameras = serde_json::to_string(&g.selection.cameras)?;
        let scopes = [prefer_archive, !prefer_archive];
        let permitted =
            |remote| engine.queue.allowed(remote) && (!remote || g.selection.archive == Some(true));
        for remote in scopes {
            if !permitted(remote) {
                continue;
            }
            let item = db
                .query_row(
                    "SELECT clip,camera FROM clip_index WHERE remote=?1 AND state=0 AND due<=?2
                 AND camera IN (SELECT value FROM json_each(?3)) ORDER BY created DESC LIMIT 1",
                    params![remote, frames::now_ms(), cameras],
                    |r| {
                        Ok(Clip {
                            id: r.get(0)?,
                            camera: r.get(1)?,
                            remote,
                            detail: None,
                        })
                    },
                )
                .optional()?;
            if item.is_some() {
                return Ok(item);
            }
        }
        if detail {
            for remote in scopes {
                if permitted(remote)
                    && let Some((id, camera, token)) =
                        detail::next(db, remote, &g.selection.cameras)?
                {
                    return Ok(Some(Clip {
                        id,
                        camera,
                        remote,
                        detail: Some(token),
                    }));
                }
            }
        }
        Ok(None)
    })
}

pub(super) fn commit(
    db: &Connection,
    clip: &str,
    camera: &str,
    remote: bool,
    end: i64,
    entries: &[Value],
) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM observations WHERE clip!='' AND clip=?1",
        [clip],
    )?;
    for row in entries {
        index::store(&tx, row)?
    }
    tx.execute(
        "INSERT INTO clip_index(clip,camera,created,remote,mark,state,samples)
        VALUES(?1,?2,?3,?4,?5,1,?6) ON CONFLICT(clip) DO UPDATE SET
        state=1,samples=excluded.samples,due=0,attempts=0,remote=excluded.remote",
        params![
            clip,
            camera,
            end / 1000,
            remote,
            frames::now_ms(),
            entries.len()
        ],
    )?;
    detail::schedule(&tx, clip, entries)?;
    tx.commit()?;
    Ok(())
}

async fn process(a: &Shared, g: &Grant, clip: &Clip) -> Http<()> {
    let engine = &a.host.vision;
    let current = || {
        g.valid(a) && engine.queue.allowed(clip.remote) && !a.host.closing.load(Ordering::Acquire)
    };
    let (meta, bytes) =
        recording::analysis_clip(a, &clip.camera, &clip.id, clip.remote, current).await?;
    let start = meta["startMs"].as_i64().ok_or(BAD)?;
    let end = meta["endMs"].as_i64().ok_or(BAD)?;
    if end <= start || end - start > 86_400_000 {
        return Err(BAD);
    }
    if let Some(token) = clip.detail {
        return detail::process(a, g, clip, token, bytes, start, end).await;
    }
    let step = ((end - start + 59999) / 60000).max(4);
    let frames = exports::index_frames(bytes, step as u64).await?;
    let job = random();
    let mut entries = vec![];
    let areas = engine
        .with(a, |db| {
            index::regions(db, std::slice::from_ref(&clip.camera))
        })
        .map_err(|_| ERROR)?
        .into_iter()
        .filter_map(|v| index::rect(&v["box"]))
        .collect::<Vec<_>>();
    for (i, jpeg) in frames.into_iter().enumerate() {
        if !current() {
            return Err(CONFLICT);
        }
        let stamp = start + i as i64 * step * 1000;
        if stamp >= end {
            break;
        }
        let response=g.call(a,json!({"op":"replay","camera":clip.camera,"stamp":stamp,"jpeg":STANDARD.encode(&jpeg),"job":job})).await?;
        let mut row = observation(response, &clip.camera, stamp, Some(&clip.id))?;
        area_features(a, g, &clip.camera, &jpeg, &areas, &mut row).await;
        entries.push(row);
    }
    if entries.is_empty() {
        return Err(UNAVAILABLE);
    }
    if !engine
        .with(a, |db| {
            if !current() {
                return err("revoked");
            }
            // A more detailed manual analysis, expiry or an archive move can
            // finish while the low-priority decoder is sampling this clip.
            let pending:bool=db.query_row(
                "SELECT EXISTS(SELECT 1 FROM clip_index WHERE clip=?1 AND camera=?2 AND state=0 AND remote=?3)",
                params![clip.id,clip.camera,clip.remote], |r| r.get(0))?;
            if pending{
                commit(db, &clip.id, &clip.camera, clip.remote, end, &entries)?;
            }
            Ok(pending)
        })
        .map_err(|_| UNAVAILABLE)? {
        return Ok(());
    }
    log(
        "intelligence.clip.indexed",
        &format!(
            "{} samples={} archive={}",
            clip.camera,
            entries.len(),
            clip.remote
        ),
    );
    Ok(())
}

pub fn start(app: &Shared) {
    let weak = Arc::downgrade(app);
    tokio::spawn(async move {
        let mut revision = String::new();
        let mut full = None::<Instant>;
        let mut recent = None::<Instant>;
        let mut since = 0;
        let mut turn = 0u32;
        let mut detail = false;
        let mut probed = None::<Instant>;
        let mut wait = 200;
        loop {
            sleep(Duration::from_millis(wait)).await;
            wait = 1000;
            let Some(a) = weak.upgrade() else { break };
            if a.host.closing.load(Ordering::Acquire) {
                break;
            }
            let Ok(g) = a.host.grant(ID, Some("recordings.analyze"), None) else {
                continue;
            };
            let engine = &a.host.vision;
            let queue = &engine.queue;
            if revision != g.revision {
                revision = g.revision.clone();
                detail = false;
                probed = None;
                *queue.view.lock().unwrap() = View {
                    revision: revision.clone(),
                    ..Default::default()
                };
                full = None;
            }
            // A transient worker restart or busy reply must not disable
            // closer checks for the lifetime of a grant.
            if probed.is_none_or(|v| v.elapsed() >= Duration::from_secs(60)) {
                probed = Some(Instant::now());
                if let Ok(info) = g.call(&a, json!({"op":"engine"})).await {
                    detail = info["motionDetail"] == true;
                    queue.view.lock().unwrap().detail = detail;
                }
            }
            // A request arriving during inventory needs its own pass. Never
            // answer it with a completed percentage from the previous pass.
            let requested = queue.requested.load(Ordering::Acquire);
            let rescan = requested != queue.view.lock().unwrap().complete
                || full.is_none_or(|v| v.elapsed() >= Duration::from_secs(1800));
            let interval = if queue.recent.load(Ordering::Acquire) {
                2
            } else {
                15
            };
            if rescan || recent.is_none_or(|v| v.elapsed() >= Duration::from_secs(interval)) {
                queue.recent.store(false, Ordering::Release);
                let first = frames::now_ms() / 1000;
                queue.view.lock().unwrap().scanning = true;
                let result = inventory(&a, &g, rescan, since).await;
                let mut view = queue.view.lock().unwrap();
                view.scanning = false;
                if let Err(status) = result {
                    let issue = match status {
                        StatusCode::NOT_FOUND => "noRecording",
                        StatusCode::TOO_MANY_REQUESTS => "busy",
                        _ => "catalogue",
                    };
                    if view.issue != issue {
                        log("intelligence.inventory.deferred", issue)
                    }
                    view.issue = issue;
                    wait = if status == CONFLICT { 200 } else { 5000 };
                    continue;
                }
                view.issue = "";
                view.scanned = Some(frames::now_ms());
                if rescan {
                    view.complete = requested;
                    full = Some(Instant::now());
                    log("intelligence.inventory", "complete")
                }
                recent = Some(Instant::now());
                since = first - 300;
            }
            if !g.valid(&a) {
                continue;
            }
            let item = match next(&a, &g, turn % 5 == 4, detail) {
                Ok(Some(item)) => item,
                Ok(None) => continue,
                Err(_) => {
                    queue.view.lock().unwrap().issue = "index";
                    continue;
                }
            };
            turn = turn.wrapping_add(1);
            queue.view.lock().unwrap().working = Some(item.remote);
            let result = process(&a, &g, &item).await;
            queue.view.lock().unwrap().working = None;
            wait = 150;
            if let Err(status) = result {
                if !g.valid(&a) || !queue.allowed(item.remote) {
                    continue;
                }
                if status == StatusCode::TOO_MANY_REQUESTS {
                    wait = 900;
                    continue;
                }
                let saved = engine.with(&a, |db| {
                    if !g.valid(&a) {
                        return Ok(());
                    }
                    let due = frames::now_ms() + 15000;
                    if let Some(token) = item.detail {
                        db.execute(
                            "UPDATE clip_detail SET attempts=attempts+1,state=CASE WHEN attempts>=2 THEN 2 ELSE 0 END,
                             due=?2 WHERE clip=?1 AND token=?3 AND state=0",
                            params![item.id, due, token],
                        )?;
                    } else {
                        db.execute(
                            "UPDATE clip_index SET attempts=attempts+1,state=CASE WHEN attempts>=2 THEN 2 ELSE 0 END,
                             due=?2 WHERE clip=?1 AND state=0",
                            params![item.id, due],
                        )?;
                    }
                    Ok(())
                });
                if saved.is_err() {
                    queue.view.lock().unwrap().issue = "index"
                }
                log(
                    "intelligence.clip.deferred",
                    &format!(
                        "{} archive={} status={}",
                        item.camera,
                        item.remote,
                        status.as_u16()
                    ),
                );
                wait = 1000;
            }
        }
    });
}
