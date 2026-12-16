//! Map only granted observations to counts. Worker input has no images.
use super::*;
use rusqlite::params;
const BATCH: usize = 8192;
static TESTS: Semaphore = Semaphore::const_new(1);

pub(super) struct Matcher {
    filter: index::Filter,
    feature: Option<[u8; 27]>,
    changes: bool,
}
impl Matcher {
    pub(super) fn new(plan: &Plan) -> Self {
        let feature = index::descriptor(&json!(plan.reference));
        Self {
            changes: plan.trigger == "change",
            filter: index::Filter {
                label: if feature.is_none() {
                    plan.label.clone()
                } else {
                    String::new()
                },
                color: if feature.is_none() {
                    plan.color.clone()
                } else {
                    String::new()
                },
                region: plan.region,
                similarity: Some(plan.similarity.into()),
                omit_lost: true,
                ..Default::default()
            },
            feature,
        }
    }
    pub(super) fn count(&self, row: &Value) -> Option<usize> {
        if let (Some(zone), Some(target)) = (&self.filter.region, &self.feature) {
            let feature = row["areas"]
                .as_array()?
                .iter()
                .find(|item| index::rect(&item["box"]).as_ref() == Some(zone))?;
            let data = index::descriptor(&feature["signature"])?;
            return Some(usize::from(
                index::similarity(&data, target) >= self.filter.similarity?,
            ));
        }
        if !self.changes && row["sampled"] != true && self.feature.is_none() {
            return None;
        }
        Some(
            row["objects"]
                .as_array()?
                .iter()
                .filter(|v| {
                    (if self.changes {
                        v["state"] == "changed"
                    } else {
                        self.feature.is_some() || v["state"] != "changed"
                    }) && (self.filter.label.is_empty()
                        || v["label"]
                            .as_str()
                            .is_some_and(|s| s.eq_ignore_ascii_case(&self.filter.label)))
                        && index::retain(v, &self.filter, self.feature.as_ref()).is_some()
                })
                .count(),
        )
    }
}
pub(super) fn sample(stamp: i64, count: usize, reset: bool) -> Value {
    let (d, m) = schedule::local_at(stamp / 1000);
    json!([stamp, d, m, count, reset])
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Span {
    pub camera: String,
    pub first: i64,
    pub last: i64,
    pub down: bool,
}
pub(super) fn spans(db: &store::Store) -> Result<VecDeque<Span>> {
    Ok(match db.unseal(MONITORS)? {
        Some(v) => serde_json::from_slice(&v)?,
        None => VecDeque::new(),
    })
}
pub(super) fn cutoff(g: &Grant, now: i64) -> i64 {
    now - g.selection.config["days"]
        .as_i64()
        .unwrap_or(7)
        .clamp(1, 14)
        * 86_400_000
}
pub(super) fn trim(stored: &mut VecDeque<Span>, oldest: i64) -> bool {
    let original = stored.len();
    stored.retain(|s| s.last >= oldest);
    let mut changed = stored.len() != original;
    for s in stored.iter_mut() {
        if s.first < oldest {
            s.first = oldest;
            changed = true;
        }
    }
    changed
}

// Replay in timestamp order using one WAL snapshot. The bounded channel lets
// the worker and the database reader make progress without retaining a day of
// per-frame values. Dropping the request closes the channel.
type Page = tokio::sync::mpsc::Sender<Vec<Value>>;

struct Batch {
    sink: Page,
    values: Vec<Value>,
}
impl Batch {
    fn push(&mut self, stamp: i64, count: usize, reset: bool) -> Result<()> {
        self.values.push(sample(stamp, count, reset));
        if self.values.len() == BATCH {
            let page = std::mem::replace(&mut self.values, Vec::with_capacity(BATCH));
            self.sink.blocking_send(page).map_err(|_| "cancelled")?;
        }
        Ok(())
    }
}

fn availability(
    stored: VecDeque<Span>,
    camera: &str,
    since: i64,
    until: i64,
    output: &mut Batch,
) -> Result<()> {
    for span in stored
        .into_iter()
        .filter(|s| s.camera == camera && s.first < until && s.last >= since)
    {
        let last = span.last.min(until - 1);
        let first = last - (last - since.max(span.first)) / 1000 * 1000;
        for stamp in (first..=last).step_by(1000) {
            output.push(stamp, usize::from(span.down), false)?;
        }
    }
    Ok(())
}

fn observations(
    root: &std::path::Path,
    plan: &Plan,
    since: i64,
    until: i64,
    archives: bool,
    output: &mut Batch,
) -> Result<()> {
    let db = index::open(root)?;
    let mut query = db.prepare(
        "SELECT stamp,body FROM observations o
        WHERE camera=?1 AND stamp>=?2 AND stamp<?3 AND o.body->>'detail' IS NULL
        AND (?4 OR clip='' OR EXISTS(SELECT 1 FROM clip_index i WHERE i.clip=o.clip AND remote=0))
        ORDER BY stamp,rowid",
    )?;
    let mut rows = query.query(params![plan.camera, since, until, archives])?;
    let matcher = Matcher::new(plan);
    let mut pending: Option<(i64, usize, bool)> = None;
    while let Some(r) = rows.next()? {
        if output.sink.is_closed() {
            return err("cancelled");
        }
        let stamp = r.get::<_, i64>(0)?;
        let row: Value = serde_json::from_str(r.get_ref(1)?.as_str()?)?;
        let Some(count) = matcher.count(&row) else {
            continue;
        };
        // Prefer the most recent usable row at each timestamp even when
        // overlapping live and recorded samples straddle a batch boundary.
        if let Some((time, n, gap)) = pending
            && stamp != time
        {
            output.push(time, n, gap)?;
        }
        pending = Some((stamp, count, row["gap"] == true && row["clip"].is_null()));
    }
    if let Some((time, n, gap)) = pending {
        output.push(time, n, gap)?
    }
    Ok(())
}

async fn stream(
    a: &Shared,
    g: &Grant,
    user: &Session,
    plan: &Plan,
    start: i64,
    end: i64,
    gap: i64,
) -> Http<Value> {
    let (sender, mut rx) = tokio::sync::mpsc::channel(1);
    let root = a.state.clone();
    let p = plan.clone();
    let archives = g.selection.archive == Some(true);
    let stored = if plan.trigger == "offline" {
        let mut records = spans(&a.db.lock().unwrap()).map_err(|_| ERROR)?;
        trim(&mut records, cutoff(g, frames::now_ms()));
        Some(records)
    } else {
        None
    };
    let mut producer = tokio::task::spawn_blocking(move || -> Result<Vec<Value>> {
        let mut page = Batch {
            sink: sender,
            values: Vec::with_capacity(BATCH),
        };
        if let Some(stored) = stored {
            availability(stored, &p.camera, start, end, &mut page)?;
        } else {
            observations(&root, &p, start, end, archives, &mut page)?;
        }
        Ok(page.values)
    });
    let job = random();
    let mut sequence = 0;
    loop {
        let page = rx.recv().await;
        let done = page.is_none();
        let samples = match page {
            Some(samples) => samples,
            None => (&mut producer)
                .await
                .map_err(|_| ERROR)?
                .map_err(|_| UNAVAILABLE)?,
        };
        if !g.valid(a) || a.host.closing.load(Ordering::Acquire) {
            return Err(CONFLICT);
        }
        if !user.valid() {
            return Err(DENIED);
        }
        let mut input =
            json!({"op":"test","rule":plan,"job":job,"sequence":sequence,"done":done,"gap":gap});
        input["samples"] = Value::Array(samples);
        let reply = g.call(a, input).await;
        // Revocation may stop the worker in the middle of the exchange.
        if !g.valid(a) {
            return Err(CONFLICT);
        }
        let result = reply?;
        if done {
            return Ok(result);
        }
        sequence += 1;
        if result["next"] != sequence {
            return Err(UNAVAILABLE);
        }
    }
}

pub(super) async fn test(a: &Shared, g: &Grant, user: &Session, r: Request) -> Http<Value> {
    let _slot = TESTS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let plan = r.plan.ok_or(BAD)?;
    plan.verify(g)?;
    let now = frames::now_ms();
    let end = r.until.unwrap_or(now).min(now + 1);
    let start = r.since.unwrap_or(end.saturating_sub(604_800_000));
    if start < 0 || start >= end || end - start > 1_209_600_000 {
        return Err(BAD);
    }
    let vision = vision_grant(a, Some(&plan.camera));
    let mut clock = vec![];
    let kind = plan.trigger.as_str();
    log("automation.replay", &plan.camera);
    let result = if kind == "schedule" {
        for t in (start / 60000 * 60000..end).step_by(60000) {
            let (day, minute) = schedule::local_at(t / 1000);
            clock.push(json!([t, day, minute]));
        }
        g.call(
            a,
            json!({"op":"test","rule":plan,"clock":clock,"since":start,"until":end}),
        )
        .await?
    } else {
        if plan.visual() && vision.is_none() {
            return Err(UNAVAILABLE);
        }
        stream(a, g, user, &plan, start, end, plan.gap(vision.as_ref())).await?
    };
    if plan.visual() && vision.as_ref().is_none_or(|v| !v.valid(a)) {
        return Err(CONFLICT);
    }
    let mut permits = a.host.automation.tests.lock().unwrap();
    permits.retain(|_, p| p.at.elapsed() < Duration::from_secs(900) && p.session != user.id);
    if permits.len() >= 32 {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    let receipt = random();
    let data = json!({"report":result["report"],"partial":false,"since":start,"until":end,"receipt":receipt});
    log(
        "automation.replayed",
        &format!(
            "{} samples={} alerts={}",
            plan.camera, result["report"]["samples"], result["report"]["alerts"]
        ),
    );
    permits.insert(
        receipt,
        Receipt {
            at: Instant::now(),
            session: user.id.clone(),
            revision: g.revision.clone(),
            vision: vision.map(|v| v.revision),
            plan,
        },
    );
    Ok(data)
}
