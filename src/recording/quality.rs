//! The selector changes sources only at a recording boundary. A trial
//! observes existing media clocks, never forwards pictures to the writer.
use super::*;
use crate::media::{Feed, Monitor};
use tokio::sync::OwnedSemaphorePermit;

const RETRY: Duration = Duration::from_secs(90);
const MAX_RETRY: Duration = Duration::from_secs(900);
const TRIAL_LIMIT: Duration = Duration::from_secs(30);
const STABLE: Duration = Duration::from_secs(12);
const LOW_STABLE: Duration = Duration::from_secs(30);
const LOW_MISSING: Duration = Duration::from_secs(45);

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
    protect_low: bool,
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
    low_flowing: bool,
    low_since: Instant,
    trial: Option<Trial>,
}

impl Selector {
    pub(super) fn new(mode: Mode) -> Self {
        Self {
            mode,
            profile: if mode == Mode::Low { 2 } else { 1 },
            since: Instant::now(),
            delay: RETRY,
            low_flowing: false,
            low_since: Instant::now(),
            trial: None,
        }
    }

    pub(super) fn open(&mut self, a: &App, c: &Camera) -> Feed {
        let feed = a.streams.feed(c, self.profile);
        // Hold the trial subscription until the writer has joined the
        // same verified main stream, even during finalisation of the low clip.
        if self.profile == 1 {
            self.trial = None;
        }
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
        if self.mode != Mode::Adaptive || self.profile != 1 {
            return;
        }
        // A brief return to HD on an overloaded link should not create
        // a continuous cycle of high-bandwidth probes.
        if self.since.elapsed() >= MAX_RETRY {
            self.delay = RETRY;
        }
        self.profile = 2;
        self.since = Instant::now();
        self.low_since = self.since;
        self.low_flowing = false;
    }

    pub(super) fn probing(&self) -> bool {
        self.profile == 2 && self.mode == Mode::Adaptive
    }

    // A worker can end on an error, a timeout or a clean source restart.
    // A trial looking for a way out of a complete outage may outlive that
    // worker. Its original deadline still applies.
    pub(super) fn reconnecting(&mut self, id: &str) {
        if self.probing() {
            self.observe_low(id, false);
            if let Some(trial) = self.trial.as_mut() {
                trial.progress = None;
            }
        } else {
            // A failure to launch the new worker can precede open(). Never
            // reserve the shared slot while waiting to retry that launch.
            self.trial = None;
        }
    }

    fn observe_low(&mut self, id: &str, receiving: bool) {
        if self.low_flowing != receiving {
            self.low_since = Instant::now();
            self.low_flowing = receiving;
        }
        if let Some(trial) = self.trial.as_mut() {
            // Never risk an existing low recording to test HD.
            trial.protect_low |= receiving;
            if (trial.protect_low && !receiving)
                || trial.started.elapsed() >= TRIAL_LIMIT
                || trial.source.closed()
            {
                self.defer(id);
            }
        }
    }

    pub(super) fn promote(&mut self, a: &App, c: &Camera, receiving: bool) -> bool {
        self.observe_low(&c.id, receiving);
        if self.trial.is_none() {
            // An intermittent secondary is evidence of congestion, not a
            // reason to start HD. If that source stays completely unavailable,
            // check whether the primary still works, using the same slot.
            let ready = if receiving {
                self.low_since.elapsed() >= LOW_STABLE && self.since.elapsed() >= self.delay
            } else {
                self.low_since.elapsed() >= LOW_MISSING && self.since.elapsed() >= LOW_MISSING
            };
            if !ready {
                return false;
            }
            let Ok(slot) = a.recording.trials.clone().try_acquire_owned() else {
                return false;
            };
            self.trial = Some(Trial {
                _slot: slot,
                source: a.streams.monitor_profile(c, 1),
                started: Instant::now(),
                protect_low: receiving,
                progress: None,
            });
            log("recording.main_probe", &c.id);
        }
        if !self.trial.as_mut().unwrap().stable() {
            return false;
        }
        self.profile = 1;
        self.since = Instant::now();
        self.delay = (self.delay * 2).min(MAX_RETRY);
        true
    }

    fn defer(&mut self, id: &str) {
        self.trial = None;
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
