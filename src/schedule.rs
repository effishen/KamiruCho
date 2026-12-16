//! Weekday bits start with Monday. An overnight interval belongs to its first day.
use crate::*;
#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Continuous,
    Scheduled,
    Event,
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Rule {
    pub mode: Mode,
    days: u8,
    start: u16,
    end: u16,
    pub seconds: u32,
    hours: u32,
    quota_bytes: u64,
}
impl Default for Rule {
    fn default() -> Self {
        Self {
            mode: Mode::Continuous,
            days: 127,
            start: 480,
            end: 1080,
            seconds: 60,
            hours: 0,
            quota_bytes: 0,
        }
    }
}
pub fn local() -> (u8, u16) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as libc::time_t;
    local_at(now)
}
pub fn local_at(now: libc::time_t) -> (u8, u16) {
    let mut info = std::mem::MaybeUninit::<libc::tm>::uninit();
    // The C library supplies the host time zone, including daylight transitions.
    let t = unsafe {
        if libc::localtime_r(&now, info.as_mut_ptr()).is_null() {
            return (7, 0);
        }
        info.assume_init()
    };
    (
        ((t.tm_wday + 6) % 7) as u8,
        (t.tm_hour * 60 + t.tm_min) as u16,
    )
}
impl Rule {
    pub fn valid(&self) -> bool {
        (1..=127).contains(&self.days)
            && self.start < 1440
            && self.end < 1440
            && (self.mode != Mode::Scheduled || self.start != self.end)
            && (5..=86400).contains(&self.seconds)
            && matches!(self.hours, 0 | 24 | 72 | 168 | 336)
            && (self.quota_bytes == 0 || (1024 * 1024..=1 << 53).contains(&self.quota_bytes))
    }
    pub fn active(&self, clock: (u8, u16), triggered: bool) -> bool {
        let (day, minute) = clock;
        match self.mode {
            Mode::Continuous => true,
            Mode::Event => triggered,
            Mode::Scheduled => {
                if day > 6 {
                    return false;
                }
                let today = self.days & (1 << day) != 0;
                if self.start < self.end {
                    today && minute >= self.start && minute < self.end
                } else {
                    (today && minute >= self.start)
                        || (self.days & (1 << ((day + 6) % 7)) != 0 && minute < self.end)
                }
            }
        }
    }
}
