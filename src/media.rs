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

type Packet = (bool, Arc<[u8]>);
type Bus = broadcast::Sender<Packet>;
pub type Frame = (u8, u64, gst::Buffer);
pub struct Feed {
    _keep_alive: broadcast::Receiver<Packet>,
    pub frames: broadcast::Receiver<Frame>,
}
struct StreamStats {
    recorder: broadcast::Sender<Frame>,
    bus: Weak<Bus>,
    last: Mutex<Option<Instant>>,
    retries: AtomicU64,
    dropped: AtomicU64,
    packets: AtomicU64,
}
#[derive(Default)]
pub struct Streams(Mutex<HashMap<(String, u8), Arc<StreamStats>>>);

impl Streams {
    pub fn record(&self, c: &Camera) -> Feed {
        let (rx, stats) = self.subscribe(c, 1);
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
                        "ageMs":age,"retries":stats.retries.load(Ordering::Relaxed),
                        "dropped":stats.dropped.load(Ordering::Relaxed),"packets":stats.packets.load(Ordering::Relaxed)}));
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
            retries: Default::default(),
            dropped: Default::default(),
            packets: Default::default(),
        });
        map.insert(key, stats.clone());
        let capture = stats.clone();
        let c = c.clone();
        std::thread::spawn(move || {
            let id = format!("{} profile={profile}", c.id);
            let mut delay = 1;
            loop {
                log("stream.open", &id);
                let start = Instant::now();
                let result = pump(&c, profile, &bus, capture.clone());
                if result.is_ok() || bus.receiver_count() == 0 {
                    break;
                }
                if start.elapsed() > Duration::from_secs(30) {
                    delay = 1
                }
                capture.retries.fetch_add(1, Ordering::Relaxed);
                log("stream.retry", &format!("{id} wait_s={delay}"));
                std::thread::sleep(Duration::from_secs(delay));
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
    let pipeline=gst::parse::launch("rtspsrc name=src protocols=tcp latency=150 tcp-timeout=5000000 drop-on-latency=true \
        src. ! application/x-rtp,media=video,encoding-name=H264 ! queue ! rtph264depay ! h264parse ! video/x-h264,stream-format=byte-stream,alignment=nal ! identity name=nal ! rtph264pay config-interval=-1 mtu=1150 pt=96 ! appsink name=video sync=false async=false \
        src. ! application/x-rtp,media=audio,encoding-name=PCMA ! queue ! appsink name=audio sync=false async=false")?.downcast::<gst::Pipeline>().map_err(|_|"pipeline")?;
    // Some cameras mark a standalone SEI after an already complete IDR. Browsers
    // can treat this as a second picture and then reject dependent frames.
    // Filter supplemental data and access unit delimiters on the browser path only, before RTP numbering.
    let pad = pipeline
        .by_name("nal")
        .and_then(|n| n.static_pad("src"))
        .ok_or("nal")?;
    let recorder = stats.recorder.clone();
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        if recorder.receiver_count() > 0
            && let Some(buf) = info.buffer()
        {
            let _ = recorder.send((0, buf.pts().map_or(u64::MAX, |t| t.nseconds()), buf.clone()));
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
        format!("rtsp://{}:554/stream{profile}", c.login.ip),
    );
    src.set_property("user-id", &c.login.user);
    src.set_property("user-pw", &c.login.secret);
    let fresh = Arc::new(AtomicBool::new(false));
    for name in ["video", "audio"] {
        let sink = pipeline
            .by_name(name)
            .ok_or("sink")?
            .downcast::<AppSink>()
            .map_err(|_| "sink")?;
        let tx = tx.clone();
        let fresh = fresh.clone();
        let stats = stats.clone();
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if name == "audio"
                        && stats.recorder.receiver_count() > 0
                        && let Some(buf) = sample.buffer()
                    {
                        let _ = stats.recorder.send((
                            1,
                            buf.pts().map_or(u64::MAX, |t| t.nseconds()),
                            buf.to_owned(),
                        ));
                    }
                    let data = sample
                        .buffer()
                        .ok_or(gst::FlowError::Error)?
                        .map_readable()
                        .map_err(|_| gst::FlowError::Error)?;
                    if name == "video" {
                        *stats.last.lock().unwrap() = Some(Instant::now());
                        stats.packets.fetch_add(1, Ordering::Relaxed);
                        fresh.store(true, Ordering::Relaxed)
                    }
                    let _ = tx.send((name == "video", Arc::from(data.as_slice())));
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
    }
    let bus = pipeline.bus().ok_or("bus")?;
    let mut last = Instant::now();
    if pipeline.set_state(gst::State::Playing).is_ok() {
        while tx.receiver_count() > 0 {
            if bus
                .timed_pop_filtered(
                    gst::ClockTime::from_mseconds(400),
                    &[gst::MessageType::Error, gst::MessageType::Eos],
                )
                .is_some()
            {
                break;
            }
            if fresh.swap(false, Ordering::Relaxed) {
                last = Instant::now()
            }
            if last.elapsed() > Duration::from_secs(6) {
                break;
            }
        }
    }
    let _ = pipeline.set_state(gst::State::Null);
    if tx.receiver_count() > 0 {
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
    expires: Instant,
    alive: Arc<AtomicBool>,
    listen: bool,
) -> Result<Description> {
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
    tokio::spawn(async move {
        let started = Instant::now();
        log("viewer.open", &id);
        while Instant::now() < expires && alive.load(Ordering::Relaxed) {
            let connected = match pc.connection_state() {
                State::Connected => true,
                State::New | State::Connecting if started.elapsed() < Duration::from_secs(15) => {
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
        let _ = pc.close().await;
        log("viewer.closed", &id);
    });
    Ok(desc)
}
