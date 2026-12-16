//! A bounded inbox keeps the evaluator off the live media and recording paths.
use super::*;
use history::{Matcher, Span, sample};
pub(super) struct Tap {
    vision: String,
    generation: String,
    areas: Vec<Rect>,
    measured: i64,
    rows: VecDeque<Value>,
    dropped: bool,
}
impl Engine {
    pub(in crate::host) fn areas(&self, id: &str, revision: &str, stamp: i64) -> Vec<Rect> {
        let mut taps = self.taps.lock().unwrap();
        if let Some(t) = taps.get_mut(id)
            && t.vision == revision
            && stamp - t.measured >= 900
            && !t.areas.is_empty()
        {
            t.measured = stamp;
            return t.areas.clone();
        }
        vec![]
    }
    pub(in crate::host) fn accept(&self, id: &str, revision: &str, row: &Value) {
        let mut taps = self.taps.lock().unwrap();
        if let Some(t) = taps.get_mut(id)
            && t.vision == revision
        {
            if t.rows.len() >= 12 {
                t.rows.pop_front();
                t.dropped = true
            }
            t.rows.push_back(row.clone())
        }
    }
    fn transfer(
        &self,
        rules: &[&Rule],
        g: &Grant,
        v: Option<&Grant>,
    ) -> BTreeMap<String, VecDeque<Value>> {
        let mut taps = self.taps.lock().unwrap();
        let mut rows = BTreeMap::new();
        let Some(vision) = v else {
            taps.clear();
            return rows;
        };
        let mut want = BTreeMap::<String, Vec<Rect>>::new();
        for r in rules {
            let id = &r.plan.camera;
            if !r.plan.visual() || !vision.selection.cameras.contains(id) {
                continue;
            }
            let boxes = want.entry(id.clone()).or_default();
            if r.plan.fixed()
                && let Some(area) = r.plan.region
                && !boxes.contains(&area)
            {
                boxes.push(area)
            }
        }
        taps.retain(|id, t| {
            want.contains_key(id) && t.generation == g.revision && t.vision == vision.revision
        });
        for (id, areas) in want {
            let tap = taps.entry(id.clone()).or_insert_with(|| Tap {
                vision: vision.revision.clone(),
                generation: g.revision.clone(),
                areas: vec![],
                measured: 0,
                rows: VecDeque::new(),
                dropped: false,
            });
            tap.areas = areas;
            if tap.dropped
                && let Some(row) = tap.rows.front_mut()
            {
                row["gap"] = json!(true)
            }
            tap.dropped = false;
            rows.insert(id, std::mem::take(&mut tap.rows));
        }
        rows
    }
}
struct Probe {
    stream: media::Monitor,
    last_seen: Instant,
    up: bool,
    state: Option<bool>,
    first: i64,
    saved: i64,
    last: i64,
}
impl Probe {
    fn poll(&mut self, latest: Option<Instant>, grace: u64) -> Option<bool> {
        if let Some(last) = latest
            && last >= self.last_seen
        {
            self.last_seen = last;
            self.up = true;
        }
        if self.last_seen.elapsed() >= Duration::from_secs(grace) {
            Some(true)
        } else if self.up {
            Some(false)
        } else {
            None
        }
    }
    fn observation(&mut self, camera: &str, stamp: i64, down: bool, spans: &mut Vec<Span>) {
        let changed = self.state != Some(down) || stamp - self.last > 3200 || stamp < self.last;
        if changed {
            if let Some(previous) = self.state
                && self.last > self.saved
            {
                spans.push(Span {
                    camera: camera.into(),
                    first: self.first,
                    last: self.last,
                    down: previous,
                });
            }
            self.first = stamp;
            self.state = Some(down)
        }
        self.last = stamp;
        if changed || stamp - self.saved >= 15000 {
            self.saved = stamp;
            spans.push(Span {
                camera: camera.into(),
                first: self.first,
                last: stamp,
                down,
            })
        }
    }
}
#[derive(Default)]
struct Runner {
    generation: String,
    last_trim: i64,
    probes: BTreeMap<String, Probe>,
}
impl Runner {
    fn reset(&mut self, engine: &Engine) {
        self.probes.clear();
        self.generation.clear();
        engine.clear()
    }
    fn monitor(
        &mut self,
        a: &App,
        g: &Grant,
        rules: &[&Rule],
        now: i64,
    ) -> (BTreeMap<String, bool>, Vec<Span>) {
        let wanted = rules
            .iter()
            .filter(|r| r.plan.trigger == "offline")
            .map(|r| r.plan.camera.clone())
            .collect::<BTreeSet<_>>();
        self.probes
            .retain(|id, p| wanted.contains(id) && !p.stream.closed());
        let mut states = BTreeMap::new();
        let mut spans = vec![];
        let grace = g.selection.config["grace"]
            .as_u64()
            .unwrap_or(15)
            .clamp(5, 180);
        for id in wanted {
            if !self.probes.contains_key(&id)
                && let Ok(c) = lookup(a, &id)
            {
                self.probes.insert(
                    id.clone(),
                    Probe {
                        stream: a.streams.monitor(&c),
                        last_seen: Instant::now(),
                        up: false,
                        state: None,
                        first: 0,
                        saved: 0,
                        last: 0,
                    },
                );
            }
            if let Some(probe) = self.probes.get_mut(&id)
                && let Some(down) = probe.poll(a.streams.last_video(&id), grace)
            {
                probe.observation(&id, now, down, &mut spans);
                states.insert(id, down);
            }
        }
        (states, spans)
    }
    async fn run(&mut self, a: &Shared, g: &Grant) -> Result<()> {
        let engine = &a.host.automation;
        if self.generation != g.revision {
            self.probes.clear();
            self.last_trim = 0;
            self.generation = g.revision.clone()
        }
        let now = frames::now_ms();
        let book = {
            let db = a.db.lock().unwrap();
            let mut book = Book::load(&db)?;
            if !g.valid(a) {
                return Ok(());
            }
            if now - self.last_trim >= 120000 {
                let mut saved = history::spans(&db)?;
                if history::trim(&mut saved, history::cutoff(g, now)) {
                    db.seal(MONITORS, &serde_json::to_vec(&saved)?)?;
                }
                self.last_trim = now;
            }
            if book.expire(g, now) {
                book.change();
                book.save(&db)?;
            }
            book
        };
        let rules = book
            .rules
            .iter()
            .filter(|r| {
                r.enabled && g.selection.cameras.contains(&r.plan.camera) && r.plan.valid(g)
            })
            .collect::<Vec<_>>();
        let vision = vision_grant(a, None);
        let rows = engine.transfer(&rules, g, vision.as_ref());
        let (offline, spans) = self.monitor(a, g, &rules, now);
        if rules.is_empty() {
            engine.live.lock().unwrap().clear();
            return Ok(());
        }
        let mut batch = vec![];
        for rule in &rules {
            let p = &rule.plan;
            let id = &p.camera;
            let mut samples = vec![];
            let mut missing = None;
            match p.trigger.as_str() {
                "schedule" => samples.push(sample(now, 1, false)),
                "offline" => {
                    if let Some(&down) = offline.get(id) {
                        samples.push(sample(now, usize::from(down), false))
                    } else {
                        missing = Some("Checking camera")
                    }
                }
                _ => {
                    if let Some(input) = rows.get(id) {
                        let matcher = Matcher::new(p);
                        for row in input {
                            if let Some(value) = matcher.count(row) {
                                let stamp = row["stamp"].as_i64().ok_or("stamp")?;
                                samples.push(sample(stamp, value, row["gap"] == true));
                            } else if !p.fixed()
                                && p.trigger == "object"
                                && row["engine"] != "ready"
                                && p.reference.is_empty()
                            {
                                missing = Some("Detector unavailable")
                            }
                        }
                    } else {
                        missing = Some("Live analysis unavailable")
                    }
                }
            }
            batch.push(json!({"key":rule.key,"now":now,"rule":p,"samples":samples,
                "fired":rule.fired,"gap":p.gap(vision.as_ref()),"unavailable":missing}));
        }
        let response = g
            .call(a, json!({"op":"tick","batch":batch}))
            .await
            .map_err(|_| "worker")?;
        let results = response["results"].as_array().ok_or("response")?;
        if results.len() != rules.len() {
            return err("incomplete");
        }
        let _guard = a.host.operations.lock().await;
        if !g.valid(a) || a.host.closing.load(Ordering::Acquire) {
            return Ok(());
        }
        let mut current = Book::load(&a.db.lock().unwrap())?;
        let mut progress = BTreeMap::new();
        let mut changed = false;
        for (rule, result) in rules.iter().zip(results) {
            if result["key"] != rule.key {
                return err("key");
            }
            if rule.plan.visual() && vision.as_ref().is_some_and(|v| !v.valid(a)) {
                continue;
            }
            let Some(active) = current
                .rules
                .iter_mut()
                .find(|r| r.key == rule.key && r.enabled)
            else {
                continue;
            };
            let fired = result["fired"].as_i64();
            let previous = active.fired;
            if previous != fired {
                active.fired = fired;
                changed = true;
            }
            progress.insert(rule.key.clone(), result.clone());
            let mut prior = previous;
            let times = result["times"].as_array().ok_or("action times")?;
            for moment in times.iter().take(12) {
                let stamp = moment.as_i64().ok_or("action time")?;
                if stamp > now + 1000 || stamp < now - 15000 || prior.is_some_and(|t| stamp <= t) {
                    continue;
                }
                prior = Some(stamp);
                let recorded = if rule.plan.record() {
                    match recording::trigger(a, &rule.plan.camera).await {
                        Ok(_) => "triggered",
                        Err(CONFLICT) => "busy",
                        Err(_) => "not armed",
                    }
                } else {
                    "none"
                };
                let notify = rule.plan.action != "record" || recorded != "triggered";
                current.entries.push_front(Entry {
                    id: random(),
                    rule: rule.id.clone(),
                    title: rule.title.clone(),
                    camera: rule.plan.camera.clone(),
                    stamp,
                    action: rule.plan.action.clone(),
                    recorded: recorded.into(),
                    seen: !notify,
                });
                let cap = g.selection.config["history"]
                    .as_u64()
                    .unwrap_or(150)
                    .clamp(20, 500);
                current.entries.truncate(cap as usize);
                changed = true;
                log(
                    "automation.action",
                    &format!(
                        "{} rule={} notify={notify} recording={recorded}",
                        rule.plan.camera, rule.id
                    ),
                );
            }
        }
        if changed {
            current.save(&a.db.lock().unwrap())?;
        }
        if !spans.is_empty() {
            let db = a.db.lock().unwrap();
            let mut stored = history::spans(&db)?;
            for span in spans {
                if let Some(row) = stored.iter_mut().rev().find(|v| {
                    v.camera == span.camera
                        && v.down == span.down
                        && v.last >= span.first
                        && v.first <= span.last
                }) {
                    *row = span
                } else {
                    stored.push_back(span)
                }
            }
            history::trim(&mut stored, history::cutoff(g, now));
            while stored.len() > 1500 {
                stored.pop_front();
            }
            db.seal(MONITORS, &serde_json::to_vec(&stored)?)?;
        }
        *engine.live.lock().unwrap() = progress;
        Ok(())
    }
}

pub fn start(a: &Shared) {
    let weak = Arc::downgrade(a);
    tokio::spawn(async move {
        let mut runner = Runner::default();
        loop {
            tokio::time::sleep(Duration::from_millis(780)).await;
            let Some(a) = weak.upgrade() else { break };
            if a.host.closing.load(Ordering::Acquire) {
                break;
            }
            let host = &a.host;
            let Ok(g) = host.grant(ID, Some("rules.run"), None) else {
                if !runner.generation.is_empty() {
                    runner.reset(&host.automation)
                }
                continue;
            };
            let failed = runner.run(&a, &g).await.is_err() && g.valid(&a);
            if failed != host.automation.fault.swap(failed, Ordering::AcqRel) {
                log(
                    "automation.evaluation",
                    if failed { "failed" } else { "recovered" },
                );
            }
        }
    });
}
