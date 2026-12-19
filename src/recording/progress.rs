//! A writer opening its first fragment does not prove a clip was saved.
//! Keep acknowledgements local to the job. No catalogue reads, wall clock
//! comparisons or polling of the recording worker are needed.
use super::*;

const OVERDUE: Duration = Duration::from_secs(60);

pub(super) struct Tracker {
    started: Instant,
    saved: Option<Instant>,
    current: bool,
    warned: bool,
    audio_missing: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Save {
    last_saved_seconds: Option<u64>,
    awaiting: bool,
    overdue: bool,
    audio_missing: bool,
}

impl Tracker {
    pub(super) fn new() -> Self {
        Self {
            started: Instant::now(),
            saved: None,
            current: false,
            warned: false,
            audio_missing: false,
        }
    }

    pub(super) fn reconnecting(&mut self) {
        // Retain the last known save time across retries. A new worker must
        // commit its own clip before its connection can be confirmed.
        self.current = false;
        self.audio_missing = false;
    }

    fn snapshot(&self, now: Instant) -> Save {
        Save {
            last_saved_seconds: self
                .saved
                .map(|t| now.saturating_duration_since(t).as_secs()),
            awaiting: !self.current,
            audio_missing: self.audio_missing,
            overdue: now.saturating_duration_since(self.saved.unwrap_or(self.started)) >= OVERDUE,
        }
    }

    pub(super) fn check(&mut self, id: &str) {
        if !self.warned && self.snapshot(Instant::now()).overdue {
            self.warned = true;
            log("recording.save_overdue", id);
        }
    }
}

impl StateData {
    pub(super) fn progress(&self) -> BTreeMap<&str, Save> {
        let now = Instant::now();
        self.jobs
            .iter()
            .map(|(id, job)| (id.as_str(), job.progress.snapshot(now)))
            .collect()
    }

    pub(super) fn streams(&self, saves: &BTreeMap<&str, Save>) -> BTreeMap<&str, &str> {
        self.status
            .iter()
            .map(|(id, status)| {
                let value =
                    if status == "Recording" && saves.get(id.as_str()).is_some_and(|s| s.overdue) {
                        "Check clips"
                    } else {
                        status.as_str()
                    };
                (id.as_str(), value)
            })
            .collect()
    }
}

#[derive(Default)]
pub(crate) struct Activity {
    pub installed: usize,
    pub jobs: usize,
    pub recording: usize,
    pub faults: usize,
    pub continuous: usize,
    pub confirmed: usize,
    pub overdue: usize,
}

impl Manager {
    pub(super) fn audio_missing(&self, id: &str, missing: bool) {
        let mut state = self.state.lock().unwrap();
        if let Some(job) = state.jobs.get_mut(id)
            && job.progress.audio_missing != missing
        {
            job.progress.audio_missing = missing;
            log(
                if missing {
                    "recording.video_only"
                } else {
                    "recording.audio_restored"
                },
                id,
            );
        }
    }

    pub(super) fn committed(&self, id: &str) {
        let mut s = self.state.lock().unwrap();
        let recording = s.status.get(id).is_some_and(|v| v == "Recording");
        if let Some(job) = s.jobs.get_mut(id) {
            job.progress.saved = Some(Instant::now());
            job.progress.current = recording;
            if std::mem::take(&mut job.progress.warned) {
                log("recording.saves_resumed", id);
            }
        }
        drop(s);
        log("recording.saved", id);
    }

    pub(crate) fn activity(&self) -> Activity {
        let s = self.state.lock().unwrap();
        let saves = s.progress();
        let mut counts = Activity {
            installed: usize::from(s.current.is_some()),
            jobs: s.jobs.len(),
            faults: usize::from(!s.fault.is_empty()),
            ..Default::default()
        };
        if s.policy.enabled {
            for id in &s.policy.cameras {
                let continuous = s
                    .policy
                    .rules
                    .get(id)
                    .is_none_or(|rule| rule.mode == schedule::Mode::Continuous);
                counts.continuous += usize::from(continuous);
                let status = s.status.get(id).map(String::as_str);
                let save = saves.get(id.as_str());
                let overdue = save.is_some_and(|v| v.overdue);
                counts.overdue += usize::from(overdue);
                counts.faults += usize::from(
                    overdue || matches!(status, Some("Retrying" | "Low space" | "Worker error")),
                );
                if status == Some("Recording")
                    && !overdue
                    && let Some(save) = save
                {
                    counts.recording += 1;
                    counts.confirmed += usize::from(continuous && !save.awaiting);
                }
            }
        }
        counts
    }
}
