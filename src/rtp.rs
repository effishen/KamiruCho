//! Keep the browser's RTP clock continuous across independent RTSP sessions.
//! The recorder and other compressed-media subscribers use the original input.
use std::{sync::Arc, time::Instant};

/// Count discontinuities after RTSP reordering, before repacketisation.
/// A different SSRC starts a new sequence. A hole can span many packets.
#[derive(Default)]
pub struct Sequence(Option<(u32, u16)>);
impl Sequence {
    pub fn gap(&mut self, bytes: &[u8]) -> bool {
        if bytes.len() < 12 || bytes[0] >> 6 != 2 {
            return false;
        }
        let n = u16::from_be_bytes([bytes[2], bytes[3]]);
        let ssrc = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        if let Some((old, last)) = self.0
            && ssrc == old
        {
            let step = n.wrapping_sub(last);
            // Do not turn a duplicate or late arrival into an extra gap.
            // Resynchronise on a large backward jump from the same source.
            if last.wrapping_sub(n) < 100 {
                return false;
            }
            self.0 = Some((ssrc, n));
            return step > 1;
        }
        self.0 = Some((ssrc, n));
        false
    }
}

/// Advance only on a new presentation time. Both supported video payloads
/// use a 90 kHz clock. A stall can leave every packet number consecutive.
#[derive(Default)]
pub struct VideoTime(Option<(u32, u32)>);

impl VideoTime {
    pub fn input(&mut self, packet: &[u8]) -> u64 {
        if packet.len() < 12 || packet[0] >> 6 != 2 {
            return 0;
        }
        let read =
            |i: usize| u32::from_be_bytes([packet[i], packet[i + 1], packet[i + 2], packet[i + 3]]);
        self.advance(read(8), read(4))
    }

    pub fn parsed(&mut self, ms: u64) -> u64 {
        self.advance(0, (ms as u32).wrapping_mul(90))
    }

    fn advance(&mut self, id: u32, stamp: u32) -> u64 {
        let mut elapsed = 0;
        if let Some((source, last)) = self.0
            && id == source
        {
            // Ignore slices of the same picture and small reordering. A much
            // larger jump indicates a clock reset, not an interval to report.
            if last.wrapping_sub(stamp) <= 90_000 {
                return 0;
            }
            let ticks = stamp.wrapping_sub(last);
            if ticks <= 90_000 * 60 {
                elapsed = u64::from(ticks) / 90
            }
        }
        self.0 = Some((id, stamp));
        elapsed
    }
}

#[derive(Default)]
pub struct Clock {
    last: Option<(u64, u16, u32, Instant)>,
    add_seq: u16,
    add_time: u32,
}
impl Clock {
    pub fn packet(&mut self, bytes: &[u8], epoch: u64, rate: u32, now: Instant) -> Arc<[u8]> {
        let mut packet = Arc::<[u8]>::from(bytes);
        if bytes.len() < 12 || bytes[0] >> 6 != 2 {
            return packet;
        }
        let seq = u16::from_be_bytes([bytes[2], bytes[3]]);
        let stamp = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if let Some((previous, number, ts, when)) = self.last
            && epoch != previous
        {
            // Start a sequence immediately after the last forwarded packet.
            // Carry the actual interruption into media time without a clock reset.
            let ticks = (now.saturating_duration_since(when).as_nanos() * u128::from(rate)
                / 1_000_000_000)
                .max(1) as u32;
            self.add_seq = number.wrapping_add(1).wrapping_sub(seq);
            self.add_time = ts.wrapping_add(ticks).wrapping_sub(stamp);
        }
        let n = seq.wrapping_add(self.add_seq);
        let t = stamp.wrapping_add(self.add_time);
        self.last = Some((epoch, n, t, now));
        if (self.add_time != 0 || self.add_seq != 0)
            && let Some(out) = Arc::get_mut(&mut packet)
        {
            out[2..4].copy_from_slice(&n.to_be_bytes());
            out[4..8].copy_from_slice(&t.to_be_bytes());
        }
        packet
    }
}
