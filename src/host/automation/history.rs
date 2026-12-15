//! Map only granted observations to counts. Worker input has no images.
use super::*;
use rusqlite::params;
const LIMIT: usize = 60000;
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
fn availability(
    db: &store::Store,
    camera: &str,
    since: i64,
    until: i64,
) -> Result<(Vec<Value>, bool)> {
    let mut entries = vec![];
    for span in spans(db)?
        .iter()
        .rev()
        .filter(|s| s.camera == camera && s.first < until && s.last >= since)
    {
        let mut stamp = span.last.min(until - 1);
        while stamp >= since.max(span.first) && entries.len() <= LIMIT {
            entries.push(sample(stamp, usize::from(span.down), false));
            stamp -= 1000;
        }
        if entries.len() > LIMIT {
            break;
        }
    }
    let partial = entries.len() > LIMIT;
    entries.truncate(LIMIT);
    entries.reverse();
    Ok((entries, partial))
}

fn observations(
    root: &std::path::Path,
    plan: &Plan,
    since: i64,
    until: i64,
) -> Result<(Vec<Value>, bool)> {
    let db = index::open(root)?;
    let mut query=db.prepare("SELECT stamp,body FROM observations WHERE camera=?1 AND stamp>=?2 AND stamp<?3 ORDER BY stamp DESC,rowid DESC LIMIT ?4")?;
    let mut rows = query.query(params![plan.camera, since, until, LIMIT + 1])?;
    let mut samples = Vec::new();
    let mut scanned = 0;
    let matcher = Matcher::new(plan);
    let mut last = 0;
    while let Some(r) = rows.next()? {
        scanned += 1;
        if scanned > LIMIT {
            break;
        }
        let stamp = r.get::<_, i64>(0)?;
        if stamp == last {
            continue;
        }
        let row: Value = serde_json::from_str(&r.get::<_, String>(1)?)?;
        let Some(count) = matcher.count(&row) else {
            continue;
        };
        last = stamp;
        samples.push(sample(
            stamp,
            count,
            row["gap"] == true && row["clip"].is_null(),
        ));
    }
    samples.reverse();
    Ok((samples, scanned > LIMIT))
}

pub(super) async fn test(a: &Shared, g: &Grant, user: &Session, r: Request) -> Http<Value> {
    let _slot = TESTS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let plan = r.plan.ok_or(BAD)?;
    plan.verify(g)?;
    let now = frames::now_ms();
    let end = r.until.unwrap_or(now).min(now + 1);
    let start = r.since.unwrap_or(end.saturating_sub(86400000));
    if start < 0 || start >= end || end - start > 604800000 {
        return Err(BAD);
    }
    let vision = vision_grant(a, Some(&plan.camera));
    let mut clock = vec![];
    let kind = plan.trigger.as_str();
    log("automation.replay", &plan.camera);
    let (samples, partial) = match kind {
        "schedule" => {
            for t in (start / 60000 * 60000..end).step_by(60000) {
                let (day, minute) = schedule::local_at(t / 1000);
                clock.push(json!([t, day, minute]));
            }
            (vec![], false)
        }
        "offline" => {
            availability(&a.db.lock().unwrap(), &plan.camera, start, end).map_err(|_| ERROR)?
        }
        _ => {
            if vision.is_none() {
                return Err(UNAVAILABLE);
            }
            let root = a.state.clone();
            let p = plan.clone();
            tokio::task::spawn_blocking(move || observations(&root, &p, start, end))
                .await
                .map_err(|_| ERROR)?
                .map_err(|_| UNAVAILABLE)?
        }
    };
    if !g.valid(a) || plan.visual() && vision.as_ref().is_none_or(|v| !v.valid(a)) {
        return Err(CONFLICT);
    }
    let result = g
        .call(
            a,
            json!({"op":"test","rule":plan,"samples":samples,"clock":clock,"since":start,
        "until":end,"gap":plan.gap(vision.as_ref())}),
        )
        .await?;
    if plan.visual() && vision.as_ref().is_none_or(|v| !v.valid(a)) {
        return Err(CONFLICT);
    }
    let mut permits = a.host.automation.tests.lock().unwrap();
    permits.retain(|_, p| p.at.elapsed() < Duration::from_secs(900) && p.session != user.id);
    if permits.len() >= 32 {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    let receipt = random();
    let data = json!({"report":result["report"],"partial":partial,"since":start,"until":end,"receipt":receipt});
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
