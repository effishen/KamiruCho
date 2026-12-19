//! One RTSP pipeline per active device/profile. Slow viewers drop old RTP.
use crate::{Camera, Result, err, log};
use gstreamer::{self as gst, prelude::*};
use gstreamer_app::{AppSink, AppSinkCallbacks};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::broadcast;
use webrtc::{
    api::{
        APIBuilder, interceptor_registry::register_default_interceptors, media_engine::MediaEngine,
    },
    interceptor::registry::Registry,
    peer_connection::{
        RTCPeerConnection, peer_connection_state::RTCPeerConnectionState as State,
        sdp::session_description::RTCSessionDescription as Description,
    },
    rtp_transceiver::rtp_codec::RTCRtpCodecCapability,
    track::track_local::{TrackLocalWriter, track_local_static_rtp::TrackLocalStaticRTP},
};

mod hevc;

type Packet = (bool, Arc<[u8]>);
type Bus = broadcast::Sender<Packet>;
/// H.264 NAL (0), PCMA RTP (1), source discontinuity (2), HEVC access unit (3).
pub type Frame = (u8, u64, gst::Buffer);
pub struct Monitor(broadcast::Receiver<Packet>, Arc<StreamStats>);
impl Monitor {
    pub fn closed(&self) -> bool {
        self.0.is_closed()
    }
    /// Source epoch and advancing video time in milliseconds. Sound and
    /// keep-alives cannot qualify a stalled stream for recording.
    pub fn video_clock(&self) -> Option<(u64, u64)> {
        let s = &self.1;
        if self.closed()
            || !s.fault.lock().unwrap().is_empty()
            || s.last
                .lock()
                .unwrap()
                .is_none_or(|t| t.elapsed() > Duration::from_millis(1200))
        {
            return None;
        }
        Some((
            s.generation.load(Ordering::Acquire),
            s.video_pts.load(Ordering::Relaxed),
        ))
    }
}
/// Observe timestamps on the existing receiver. No image or audio data
/// is copied into the local connection report.
pub struct Sample {
    _subscription: Monitor,
    stats: Arc<StreamStats>,
    video: u64,
    audio: u64,
    generation: u64,
    profile: u8,
}
impl Sample {
    pub fn report(&mut self) -> serde_json::Value {
        let s = &self.stats;
        let generation = s.generation.load(Ordering::Acquire);
        let video = s.video_pts.load(Ordering::Relaxed);
        let audio = s.audio_pts.load(Ordering::Relaxed);
        if generation != self.generation {
            self.generation = generation;
            self.video = video;
            self.audio = audio;
        }
        if video < self.video {
            self.video = video;
        }
        if audio < self.audio {
            self.audio = audio;
        }
        let age = s
            .last
            .lock()
            .unwrap()
            .map(|last| last.elapsed().as_millis());
        let codec = s.codec.load(Ordering::Relaxed);
        let fresh = video.saturating_sub(self.video) >= 250
            && matches!(codec, 264 | 265)
            && age.is_some_and(|ms| ms <= 1000)
            && s.fault.lock().unwrap().is_empty();
        serde_json::json!({
            "profile":self.profile,"codec":codec,"fresh":fresh,
            "ageMs":age,"audio":audio>self.audio,
            "bitrateKbps":s.bytes.load(Ordering::Relaxed)*8/(s.opened.elapsed().as_millis() as u64).max(1)
        })
    }
}
pub struct Feed {
    _keep_alive: broadcast::Receiver<Packet>,
    pub frames: broadcast::Receiver<Frame>,
}
#[derive(Default)]
struct Intervals {
    count: AtomicU64,
    longest: AtomicU64,
}

impl Intervals {
    fn observe(&self, ms: u64, id: &str, profile: u8, stage: &str) {
        if ms <= 500 {
            return;
        }
        let n = 1 + self.count.fetch_add(1, Ordering::Relaxed);
        let previous = self.longest.fetch_max(ms, Ordering::Relaxed);
        if n <= 4 || n.is_multiple_of(128) || ms > previous + 500 {
            log(
                "stream.video_interval",
                &format!("{id} profile={profile} stage={stage} duration_ms={ms} count={n}"),
            );
        }
    }
}

struct StreamStats {
    recorder: broadcast::Sender<Frame>,
    bus: Weak<Bus>,
    last: Mutex<Option<Instant>>,
    generation: AtomicU64,
    viewers: AtomicU64,
    codec: AtomicU64,
    retries: AtomicU64,
    dropped: AtomicU64,
    input_gaps: AtomicU64,
    input_intervals: Intervals,
    video_intervals: Intervals,
    packets: AtomicU64,
    bytes: AtomicU64,
    opened: Instant,
    stop: AtomicBool,
    fault: Mutex<&'static str>,
    drift_ms: std::sync::atomic::AtomicI64,
    rtp: [Mutex<crate::rtp::Clock>; 2],
    video_pts: AtomicU64,
    audio_pts: AtomicU64,
}
impl StreamStats {
    fn send(&self, tx: &Bus, video: bool, epoch: u64, data: &[u8]) {
        let packet = self.rtp[usize::from(!video)].lock().unwrap().packet(
            data,
            epoch,
            if video { 90000 } else { 8000 },
            Instant::now(),
        );
        let _ = tx.send((video, packet));
    }
}
// Closing a browser peer does not always send a timely DTLS alert. Release
// the exact subscription when a tile changes, with ICE as a fallback.
#[derive(Clone, Default)]
pub struct Viewers(Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<()>>>>);
impl Viewers {
    pub fn release(&self, key: &str) {
        if let Some(stop) = self.0.lock().unwrap().remove(key) {
            let _ = stop.send(());
        }
    }
}
struct Viewer {
    stats: Arc<StreamStats>,
    owner: Viewers,
    key: String,
}
impl Drop for Viewer {
    fn drop(&mut self) {
        self.stats.viewers.fetch_sub(1, Ordering::Release);
        self.owner.0.lock().unwrap().remove(&self.key);
    }
}
#[derive(Default)]
pub struct Streams(Mutex<HashMap<(String, u8), Arc<StreamStats>>>);

impl Streams {
    pub fn disconnect(&self, id: &str) {
        self.0.lock().unwrap().retain(|(key, _), s| {
            if key == id {
                s.stop.store(true, Ordering::Release);
                return false;
            }
            true
        })
    }
    pub fn last_video(&self, id: &str) -> Option<Instant> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|((key, _), _)| key == id)
            .filter_map(|(_, s)| *s.last.lock().unwrap())
            .max()
    }
    pub fn fresh(&self, id: &str) -> bool {
        self.last_video(id)
            .is_some_and(|t| t.elapsed() < Duration::from_secs(3))
    }
    pub fn ready(&self, id: &str, profile: u8) -> bool {
        self.0
            .lock()
            .unwrap()
            .get(&(id.to_owned(), profile))
            .is_some_and(|s| {
                !s.stop.load(Ordering::Acquire)
                    && s.bus.upgrade().is_some_and(|bus| bus.receiver_count() > 0)
                    && s.last
                        .lock()
                        .unwrap()
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
                    && s.fault.lock().unwrap().is_empty()
            })
    }
    pub fn state(&self, id: &str, profile: u8) -> (&'static str, bool) {
        let streams = self.0.lock().unwrap();
        let Some(s) = streams.get(&(id.to_owned(), profile)) else {
            return ("", false);
        };
        let waiting = !s.stop.load(Ordering::Acquire)
            && s.bus.upgrade().is_some_and(|bus| bus.receiver_count() > 0)
            && s.last
                .lock()
                .unwrap()
                .is_none_or(|last| last.elapsed() > Duration::from_secs(2));
        (*s.fault.lock().unwrap(), waiting)
    }
    pub fn monitor(&self, c: &Camera) -> Monitor {
        self.monitor_profile(c, if c.formats.len() > 1 { 2 } else { 1 })
    }
    pub fn monitor_profile(&self, c: &Camera, profile: u8) -> Monitor {
        let (rx, stats) = self.subscribe(c, profile);
        Monitor(rx, stats)
    }
    pub fn sample(&self, c: &Camera) -> Vec<Sample> {
        (1..=c.formats.len().min(2) as u8)
            .map(|profile| {
                let (rx, stats) = self.subscribe(c, profile);
                Sample {
                    _subscription: Monitor(rx, stats.clone()),
                    generation: stats.generation.load(Ordering::Acquire),
                    video: stats.video_pts.load(Ordering::Relaxed),
                    audio: stats.audio_pts.load(Ordering::Relaxed),
                    stats,
                    profile,
                }
            })
            .collect()
    }
    pub fn feed(&self, c: &Camera, profile: u8) -> Feed {
        let (rx, stats) = self.subscribe(c, profile);
        Feed {
            _keep_alive: rx,
            frames: stats.recorder.subscribe(),
        }
    }
    pub fn metrics(&self, cameras: &[Camera]) -> Vec<serde_json::Value> {
        let map = self.0.lock().unwrap();
        let mut streams = vec![];
        for (index, camera) in cameras.iter().enumerate() {
            for profile in 1..=2 {
                if let Some(stats) = map.get(&(camera.id.clone(), profile)) {
                    let subscribers = stats.bus.upgrade().map_or(0, |b| b.receiver_count());
                    let age = stats
                        .last
                        .lock()
                        .unwrap()
                        .as_ref()
                        .map(|last| last.elapsed().as_millis());
                    streams.push(serde_json::json!({"camera":index,"profile":profile,"viewers":subscribers,
                        "codec":stats.codec.load(Ordering::Relaxed),"browserViewers":stats.viewers.load(Ordering::Relaxed),"ageMs":age,"retries":stats.retries.load(Ordering::Relaxed),
                        "dropped":stats.dropped.load(Ordering::Relaxed),"inputGaps":stats.input_gaps.load(Ordering::Relaxed),"packets":stats.packets.load(Ordering::Relaxed),
                        "inputIntervals":stats.input_intervals.count.load(Ordering::Relaxed),
                        "inputIntervalMaxMs":stats.input_intervals.longest.load(Ordering::Relaxed),
                        "videoIntervals":stats.video_intervals.count.load(Ordering::Relaxed),
                        "videoIntervalMaxMs":stats.video_intervals.longest.load(Ordering::Relaxed),
                        "bitrateKbps":stats.bytes.load(Ordering::Relaxed)*8/(stats.opened.elapsed().as_millis() as u64).max(1),
                        "avDeltaMs":(stats.audio_pts.load(Ordering::Relaxed)>0).then(||stats.drift_ms.load(Ordering::Relaxed)),
                        "sourceClockSeconds":camera.capabilities.clock_delta, "fault":u8::from(!stats.fault.lock().unwrap().is_empty())}));
                }
            }
        }
        streams
    }
    fn subscribe(
        &self,
        c: &Camera,
        profile: u8,
    ) -> (broadcast::Receiver<Packet>, Arc<StreamStats>) {
        let mut map = self.0.lock().unwrap();
        let key = (c.id.clone(), profile);
        map.retain(|_, s| s.bus.strong_count() > 0);
        if let Some(stats) = map.get(&key)
            && let Some(bus) = stats.bus.upgrade()
        {
            return (bus.subscribe(), stats.clone());
        }
        let (tx, rx) = broadcast::channel(512);
        let bus = Arc::new(tx);
        let stats = Arc::new(StreamStats {
            bus: Arc::downgrade(&bus),
            recorder: broadcast::channel(256).0,
            last: Default::default(),
            generation: Default::default(),
            viewers: Default::default(),
            codec: Default::default(),
            retries: Default::default(),
            dropped: Default::default(),
            input_gaps: Default::default(),
            input_intervals: Default::default(),
            video_intervals: Default::default(),
            packets: Default::default(),
            bytes: Default::default(),
            opened: Instant::now(),
            stop: Default::default(),
            fault: Mutex::new(""),
            drift_ms: Default::default(),
            rtp: Default::default(),
            video_pts: Default::default(),
            audio_pts: Default::default(),
        });
        map.insert(key, stats.clone());
        let capture = stats.clone();
        let c = c.clone();
        let runtime = tokio::runtime::Handle::current();
        std::thread::spawn(move || {
            let id = format!("{} profile={profile}", c.id);
            let mut delay = 1;
            loop {
                log("stream.open", &id);
                let start = Instant::now();
                if capture.stop.load(Ordering::Acquire) {
                    break;
                }
                log("credential.use", &format!("{id} purpose=stream"));
                let before = capture.packets.load(Ordering::Relaxed);
                // An abandoned preview or a cancelled quality probe must not
                // finish opening an RTSP session in the background.
                let identity = runtime.block_on(async {
                    let check = crate::onvif::verify_stream(&c);
                    tokio::pin!(check);
                    loop {
                        tokio::select! {
                            result = &mut check => break Some(result),
                            _ = tokio::time::sleep(Duration::from_millis(250)) => {
                                if capture.stop.load(Ordering::Acquire) || bus.receiver_count() == 0 {
                                    break None;
                                }
                            }
                        }
                    }
                });
                let result = match identity {
                    Some(Ok(()))
                        if !capture.stop.load(Ordering::Acquire) && bus.receiver_count() > 0 =>
                    {
                        pump(&c, profile, &bus, capture.clone())
                    }
                    None | Some(Ok(())) => break,
                    Some(Err(fault)) => {
                        let reason = fault.label();
                        *capture.fault.lock().unwrap() = reason;
                        log("stream.verify_failed", &format!("{id} reason={reason}"));
                        err("device")
                    }
                };
                if capture.stop.load(Ordering::Acquire)
                    || result.is_ok()
                    || bus.receiver_count() == 0
                {
                    break;
                }
                if capture.packets.load(Ordering::Relaxed) > before
                    && start.elapsed() > Duration::from_secs(30)
                {
                    delay = 1
                }
                if capture.packets.load(Ordering::Relaxed) > before
                    && capture.recorder.receiver_count() > 0
                {
                    let _ = capture.recorder.send((2, 0, gst::Buffer::new()));
                }
                capture.retries.fetch_add(1, Ordering::Relaxed);
                log("stream.retry", &format!("{id} wait_s={delay}"));
                // Stagger simultaneous reconnects after an access point stalls.
                let offset =
                    c.id.bytes()
                        .fold(u64::from(profile), |a, b| (a + u64::from(b)) % 5);
                for _ in 0..delay * 5 + offset {
                    if capture.stop.load(Ordering::Acquire) || bus.receiver_count() == 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
                if bus.receiver_count() == 0 {
                    break;
                }
                delay = (delay * 2).min(8);
            }
            log("stream.closed", &id);
        });
        (rx, stats)
    }
}
fn pump(c: &Camera, profile: u8, tx: &Bus, stats: Arc<StreamStats>) -> Result<()> {
    // TCP can deliver a burst after a stall. Follow the RTP media clock
    // and bound reordering without stretching frame times to packet arrival.
    // A returning microphone can change RTCP's video alignment. Spread a
    // clock correction over pictures instead of introducing a jump in one.
    let pipeline=gst::parse::launch("rtspsrc name=src protocols=tcp buffer-mode=none max-ts-offset-adjustment=2000000 latency=480 tcp-timeout=12000000 drop-on-latency=true \
        src. ! application/x-rtp,media=video,encoding-name=H264 ! queue name=avc-in ! rtph264depay ! h264parse ! video/x-h264,stream-format=byte-stream,alignment=nal ! identity name=nal ! rtph264pay config-interval=-1 mtu=1150 pt=96 ! appsink name=video sync=false async=false \
        src. ! application/x-rtp,media=video,encoding-name=H265 ! queue name=hevc-in ! rtph265depay ! h265parse config-interval=-1 ! video/x-h265,stream-format=byte-stream,alignment=au ! appsink name=hevc sync=false async=false \
        src. ! application/x-rtp,media=audio,encoding-name=PCMA ! queue name=audio-in ! appsink name=audio sync=false async=false")?.downcast::<gst::Pipeline>().map_err(|_|"pipeline")?;
    // Look at the original sequence numbers. Preview drop counters record
    // a later stage and cannot detect a missing input packet.
    for track in ["avc-in", "hevc-in", "audio-in"] {
        let input = pipeline
            .by_name(track)
            .and_then(|q| q.static_pad("src"))
            .ok_or("input")?;
        let progress = Mutex::new((
            crate::rtp::Sequence::default(),
            crate::rtp::VideoTime::default(),
        ));
        let stats = stats.clone();
        let id = c.id.clone();
        input.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            if let Some(b) = info.buffer()
                && let Ok(map) = b.map_readable()
            {
                let mut sample = progress.lock().unwrap();
                let packet = map.as_slice();
                if track != "audio-in" {
                    stats
                        .input_intervals
                        .observe(sample.1.input(packet), &id, profile, "input");
                }
                if sample.0.gap(packet) {
                    let n = 1 + stats.input_gaps.fetch_add(1, Ordering::Relaxed);
                    if n == 1 || n.is_multiple_of(128) {
                        log(
                            "stream.input_gap",
                            &format!("{id} profile={profile} track={track} count={n}"),
                        );
                    }
                }
            }
            gst::PadProbeReturn::Ok
        });
    }
    // Some cameras mark a standalone SEI after an already complete IDR. Browsers
    // can treat this as a second picture and then reject dependent frames.
    // Filter supplemental data and access unit delimiters on the browser path only, before RTP numbering.
    let pad = pipeline
        .by_name("nal")
        .and_then(|n| n.static_pad("src"))
        .ok_or("nal")?;
    let recorder = stats.recorder.clone();
    // Some encoders timestamp the access unit delimiter and leave all slices
    // unstamped. Keep that presentation time on the browser path when the
    // delimiter is removed. The recorder receives the untouched input.
    let presentation = Mutex::new(None);
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        if recorder.receiver_count() > 0
            && let Some(buf) = info.buffer()
        {
            let _ = recorder.send((0, buf.pts().map_or(u64::MAX, |t| t.nseconds()), buf.clone()));
        }
        if let Some(buf) = info.buffer_mut() {
            if let Some(stamp) = buf.pts() {
                *presentation.lock().unwrap() = Some(stamp);
            } else if let Some(stamp) = *presentation.lock().unwrap() {
                buf.make_mut().set_pts(stamp);
            }
        }
        if let Some(b) = info.buffer()
            && let Ok(map) = b.map_readable()
        {
            let data = map.as_slice();
            let payload = data
                .strip_prefix(&[0, 0, 0, 1])
                .or_else(|| data.strip_prefix(&[0, 0, 1]));
            if payload
                .and_then(|p| p.first())
                .is_some_and(|x| matches!(x & 31, 6 | 9))
            {
                return gst::PadProbeReturn::Drop;
            }
        }
        gst::PadProbeReturn::Ok
    });
    let src = pipeline.by_name("src").ok_or("source")?;
    src.set_property(
        "location",
        c.urls
            .get(profile as usize - 1)
            .cloned()
            .unwrap_or_else(|| format!("rtsp://{}:554/stream{profile}", c.login.ip)),
    );
    src.set_property("user-id", &c.login.user);
    src.set_property("user-pw", &c.login.secret);
    let fresh = Arc::new(AtomicBool::new(false));
    let epoch = stats.generation.fetch_add(1, Ordering::Relaxed);
    let mut preview = hevc::Preview::default();
    for name in ["video", "audio", "hevc"] {
        let seen = preview.seen.clone();
        let input = preview.input.clone();
        let sink = pipeline
            .by_name(name)
            .ok_or("sink")?
            .downcast::<AppSink>()
            .map_err(|_| "sink")?;
        let tx = tx.clone();
        let fresh = fresh.clone();
        let stats = stats.clone();
        let mut timing = crate::rtp::VideoTime::default();
        let id = c.id.clone();
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if name != "video"
                        && stats.recorder.receiver_count() > 0
                        && let Some(buf) = sample.buffer()
                    {
                        let _ = stats.recorder.send((
                            if name == "audio" { 1 } else { 3 },
                            buf.pts().map_or(u64::MAX, |t| t.nseconds()),
                            buf.to_owned(),
                        ));
                    }
                    let data = sample
                        .buffer()
                        .ok_or(gst::FlowError::Error)?
                        .map_readable()
                        .map_err(|_| gst::FlowError::Error)?;
                    stats.bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
                    if let Some(pts) = sample.buffer().and_then(|b| b.pts()).map(|v| v.mseconds()) {
                        if name != "audio" {
                            stats.video_intervals.observe(
                                timing.parsed(pts),
                                &id,
                                profile,
                                "parsed",
                            );
                            stats.video_pts.store(pts, Ordering::Relaxed);
                        } else {
                            stats.audio_pts.store(pts, Ordering::Relaxed);
                        }
                        let v = stats.video_pts.load(Ordering::Relaxed);
                        let a = stats.audio_pts.load(Ordering::Relaxed);
                        if a > 0 && v > 0 {
                            stats.drift_ms.store(v as i64 - a as i64, Ordering::Relaxed);
                        }
                    }
                    if name != "audio" {
                        stats
                            .codec
                            .store(if name == "hevc" { 265 } else { 264 }, Ordering::Relaxed);
                        *stats.fault.lock().unwrap() = "";
                        *stats.last.lock().unwrap() = Some(Instant::now());
                        stats.packets.fetch_add(1, Ordering::Relaxed);
                        fresh.store(true, Ordering::Relaxed)
                    }
                    if name == "hevc" {
                        seen.store(true, Ordering::Release);
                        input
                            .lock()
                            .unwrap()
                            .offer(sample.buffer().ok_or(gst::FlowError::Error)?, &stats);
                    } else {
                        stats.send(&tx, name == "video", epoch, data.as_slice());
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
    }
    let bus = pipeline.bus().ok_or("bus")?;
    // RTSP setup includes several round trips. Apply the short stall
    // deadline only after video arrives, independently of audio.
    let mut until = Instant::now() + Duration::from_secs(25);
    if pipeline.set_state(gst::State::Playing).is_ok() {
        while tx.receiver_count() > 0 && !stats.stop.load(Ordering::Acquire) {
            if bus
                .timed_pop_filtered(
                    gst::ClockTime::from_mseconds(400),
                    &[gst::MessageType::Error, gst::MessageType::Eos],
                )
                .is_some()
            {
                break;
            }
            preview.tick(&c.id, &stats, tx);
            if fresh.swap(false, Ordering::Relaxed) {
                until = Instant::now() + Duration::from_secs(6);
            }
            if Instant::now() >= until {
                break;
            }
        }
    }
    let _ = pipeline.set_state(gst::State::Null);
    if tx.receiver_count() > 0 && !stats.stop.load(Ordering::Acquire) {
        *stats.fault.lock().unwrap() = "Stream unavailable";
        return err("stream interrupted");
    }
    Ok(())
}

async fn track(pc: &RTCPeerConnection, mime: &str, clock: u32) -> Result<Arc<TrackLocalStaticRTP>> {
    let video = clock == 90000;
    let codec = RTCRtpCodecCapability {
        mime_type: mime.into(),
        clock_rate: clock,
        channels: if video { 0 } else { 1 },
        sdp_fmtp_line: if video {
            "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f".into()
        } else {
            String::new()
        },
        ..Default::default()
    };
    let track = Arc::new(TrackLocalStaticRTP::new(
        codec,
        if video { "image" } else { "sound" }.into(),
        "live".into(),
    ));
    let sender = pc.add_track(track.clone()).await?;
    tokio::spawn(async move {
        let mut buf = [0; 1500];
        while sender.read(&mut buf).await.is_ok() {}
    });
    Ok(track)
}
pub async fn answer(
    streams: &Streams,
    c: &Camera,
    profile: u8,
    offer: Description,
    session: &crate::Session,
    listen: bool,
) -> Result<(Description, String)> {
    if !matches!(profile, 1 | 2) || profile as usize > c.formats.len() {
        return err("profile");
    }
    let mut engine = MediaEngine::default();
    engine.register_default_codecs()?;
    let registry = register_default_interceptors(Registry::new(), &mut engine)?;
    let api = APIBuilder::new()
        .with_media_engine(engine)
        .with_interceptor_registry(registry)
        .build();
    let pc = Arc::new(api.new_peer_connection(Default::default()).await?);
    let negotiated = async {
        let video = track(&pc, "video/H264", 90000).await?;
        let audio = if listen {
            Some(track(&pc, "audio/PCMA", 8000).await?)
        } else {
            None
        };
        pc.set_remote_description(offer).await?;
        let answer = pc.create_answer(None).await?;
        let mut gathering = pc.gathering_complete_promise().await;
        pc.set_local_description(answer).await?;
        tokio::time::timeout(Duration::from_secs(5), gathering.recv()).await?;
        let desc = pc.local_description().await.ok_or("missing SDP")?;
        Result::Ok((video, audio, desc))
    }
    .await;
    let (video, audio, desc) = match negotiated {
        Ok(v) => v,
        Err(e) => {
            let _ = pc.close().await;
            return Err(e);
        }
    };
    let (mut rx, stats) = streams.subscribe(c, profile);
    let id = c.id.clone();
    let expires = session.until.ok_or("browser session")?;
    let alive = session.alive.clone();
    let key = crate::random();
    let (stop, closed) = tokio::sync::oneshot::channel();
    session.viewers.0.lock().unwrap().insert(key.clone(), stop);
    stats.viewers.fetch_add(1, Ordering::Release);
    let watch = Viewer {
        stats: stats.clone(),
        owner: session.viewers.clone(),
        key: key.clone(),
    };
    tokio::spawn(async move {
        let started = Instant::now();
        log("viewer.open", &id);
        let forward = async {
            while Instant::now() < expires
                && alive.load(Ordering::Relaxed)
                && !stats.stop.load(Ordering::Acquire)
            {
                let connected = match pc.connection_state() {
                    State::Connected => true,
                    State::New | State::Connecting
                        if started.elapsed() < Duration::from_secs(15) =>
                    {
                        false
                    }
                    _ => break,
                };
                match tokio::time::timeout(Duration::from_secs(1), rx.recv()).await {
                    Ok(Ok((is_video, packet))) if connected => {
                        let track = if is_video {
                            &video
                        } else if let Some(audio) = &audio {
                            audio
                        } else {
                            continue;
                        };
                        if track.write(&packet).await.is_err() {
                            break;
                        }
                    }
                    Ok(Err(broadcast::error::RecvError::Closed)) => break,
                    Ok(Err(broadcast::error::RecvError::Lagged(n))) => {
                        stats.dropped.fetch_add(n, Ordering::Relaxed);
                        log("viewer.dropped", &format!("{id} packets={n}"))
                    }
                    _ => {}
                }
            }
        };
        tokio::select! {
            _ = closed => {},
            _ = forward => {},
        }
        // The recorder and other tabs keep their independent subscriptions.
        drop(rx);
        drop(watch);
        let _ = pc.close().await;
        log("viewer.closed", &id);
    });
    Ok((desc, key))
}
