//! The selector changes sources only at a recording boundary. A trial
//! observes existing media clocks, never forwards pictures to the writer.
use super::*;
use crate::media::{Feed, Monitor};
use tokio::sync::OwnedSemaphorePermit;

const RETRY: Duration = Duration::from_secs(90);
const MAX_RETRY: Duration = Duration::from_secs(900);
const TRIAL_LIMIT: Duration = Duration::from_secs(30);
const STABLE: Duration = Duration::from_secs(12);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Mode {
    #[default]
    Main,
    Adaptive,
    Low,
}

impl Policy {
    pub(super) fn mode(&self, c: &Camera) -> Mode {
        if c.formats.len() < 2 {
            return Mode::Main;
        }
        self.quality.get(&c.id).copied().unwrap_or_default()
    }
}

struct Trial {
    _slot: OwnedSemaphorePermit,
    source: Monitor,
    started: Instant,
    // Source generation, first timestamp, last timestamp, first sample.
    progress: Option<(u64, u64, u64, Instant)>,
}

impl Trial {
    fn stable(&mut self) -> bool {
        let Some((generation, pts)) = self.source.video_clock() else {
            self.progress = None;
            return false;
        };
        if let Some((epoch, first, last, since)) = self.progress
            && epoch == generation
            && pts > last
        {
            self.progress = Some((epoch, first, pts, since));
            return since.elapsed() >= STABLE && pts - first >= 10_000;
        }
        self.progress = Some((generation, pts, pts, Instant::now()));
        false
    }
}

pub(super) struct Selector {
    mode: Mode,
    pub(super) profile: u8,
    since: Instant,
    delay: Duration,
    trial: Option<Trial>,
}

impl Selector {
    pub(super) fn new(mode: Mode) -> Self {
        Self {
            mode,
            profile: if mode == Mode::Low { 2 } else { 1 },
            since: Instant::now(),
            delay: RETRY,
            trial: None,
        }
    }

    pub(super) fn open(&mut self, a: &App, c: &Camera) -> Feed {
        let feed = a.streams.feed(c, self.profile);
        // Hold the trial subscription until the writer has joined the
        // same verified main stream, even during finalisation of the low clip.
        self.trial = None;
        feed
    }

    pub(super) fn startup(&self) -> Duration {
        if self.mode == Mode::Adaptive && self.profile == 1 {
            Duration::from_secs(16)
        } else {
            // Allow identity verification, RTSP setup and a key frame.
            Duration::from_secs(45)
        }
    }

    pub(super) fn interrupted(&mut self) {
        let trial = self.trial.take().is_some();
        if self.mode != Mode::Adaptive {
            return;
        }
        if trial && self.profile == 2 {
            self.delay = (self.delay * 2).min(MAX_RETRY);
            self.since = Instant::now();
            return;
        }
        if self.profile == 1 {
            // A brief return to HD on an overloaded link should not create
            // a continuous cycle of high-bandwidth probes.
            if self.since.elapsed() >= MAX_RETRY {
                self.delay = RETRY;
            }
            self.profile = 2;
        } else if self.since.elapsed() >= Duration::from_secs(45) {
            // The secondary source can fail independently of the main one.
            self.profile = 1;
        } else {
            return;
        }
        self.since = Instant::now();
    }

    pub(super) fn probing(&self) -> bool {
        self.profile == 2 && self.mode == Mode::Adaptive
    }

    pub(super) fn promote(&mut self, a: &App, c: &Camera, receiving: bool) -> bool {
        if !receiving {
            // Stop the extra load immediately if the low stream suffers.
            if self.trial.take().is_some() {
                self.defer(&c.id);
            }
            return false;
        }
        if self.since.elapsed() < self.delay {
            return false;
        }
        if self.trial.is_none() {
            // One trial at a time across the entire installation.
            let Ok(slot) = a.recording.trials.clone().try_acquire_owned() else {
                return false;
            };
            self.trial = Some(Trial {
                _slot: slot,
                source: a.streams.monitor_profile(c, 1),
                started: Instant::now(),
                progress: None,
            });
            log("recording.main_probe", &c.id);
        }
        let trial = self.trial.as_mut().unwrap();
        if trial.stable() {
            self.profile = 1;
            self.since = Instant::now();
            self.delay = (self.delay * 2).min(MAX_RETRY);
            return true;
        }
        if trial.started.elapsed() >= TRIAL_LIMIT || trial.source.closed() {
            self.trial = None;
            self.defer(&c.id);
        }
        false
    }

    fn defer(&mut self, id: &str) {
        self.since = Instant::now();
        self.delay = (self.delay * 2).min(MAX_RETRY);
        log("recording.main_deferred", id);
    }
}

impl Manager {
    pub(crate) fn low_sources(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap()
            .jobs
            .iter()
            .filter(|(_, job)| job.profile == 2)
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub(super) fn selected(&self, id: &str, profile: u8) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(job) = state.jobs.get_mut(id) else {
            return false;
        };
        if job.profile == profile {
            return false;
        }
        job.profile = profile;
        log("recording.source", &format!("{id} profile={profile}"));
        true
    }
}
