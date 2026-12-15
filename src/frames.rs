//! Demand-driven, shared decoding. Keep only the latest frame of a profile.
//! Neither a slow consumer nor this decoder can stall the recording branch.
use crate::*;
use gstreamer::{self as gst, prelude::*};
use gstreamer_app::{AppSink, AppSinkCallbacks, AppSrc};
use std::sync::{Weak, atomic::AtomicU64};
use tokio::sync::watch;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub struct Picture {
    pub stamp: i64,
    pub taken: Instant,
    pub serial: u64,
    pub jpeg: Vec<u8>,
}
pub type Receiver = watch::Receiver<Option<Arc<Picture>>>;
struct Source {
    frames: watch::Sender<Option<Arc<Picture>>>,
    stopped: AtomicBool,
    orientation: Orientation,
    count: AtomicU64,
    dropped: AtomicU64,
}
impl Source {
    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.frames.send_replace(None);
    }
}

type Sources = HashMap<(String, u8), Weak<Source>>;
#[derive(Default)]
pub struct Pool(Mutex<Sources>);
impl Pool {
    pub fn subscribe(&self, a: &Shared, c: &Camera, profile: u8) -> Result<Receiver> {
        if !(1..=2).contains(&profile) || usize::from(profile) > c.formats.len() {
            return err("profile");
        }
        let key = (c.id.clone(), profile);
        let mut map = self.0.lock().unwrap();
        if !lookup(a, &c.id)
            .is_ok_and(|current| current.orientation == c.orientation && current.login == c.login)
        {
            return err("stale camera");
        }
        map.retain(|_, s| s.strong_count() > 0);
        if let Some(source) = map.get(&key).and_then(Weak::upgrade)
            && source.orientation == c.orientation
            && !source.stopped.load(Ordering::Acquire)
            && source.frames.receiver_count() > 0
        {
            return Ok(source.frames.subscribe());
        }
        if map.len() >= 36 {
            return err("too many decoders");
        }
        let (frames, rx) = watch::channel(None);
        let source = Arc::new(Source {
            frames,
            orientation: c.orientation,
            stopped: AtomicBool::new(false),
            count: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        });
        map.insert(key, Arc::downgrade(&source));
        let feed = a.streams.feed(c, profile);
        tokio::spawn(decode(feed, source, format!("{} profile={profile}", c.id)));
        Ok(rx)
    }
    pub fn invalidate(&self, id: &str) {
        self.0.lock().unwrap().retain(|(name, _), s| {
            if id != name {
                return true;
            }
            if let Some(source) = s.upgrade() {
                source.stop()
            }
            false
        })
    }
    pub fn stats(&self) -> Value {
        let map = self.0.lock().unwrap();
        let (mut jobs, mut clients, mut frames, mut drops) = (0, 0, 0u64, 0u64);
        for source in map.values().filter_map(Weak::upgrade) {
            jobs += 1;
            clients += source.frames.receiver_count();
            frames += source.count.load(Ordering::Relaxed);
            drops += source.dropped.load(Ordering::Relaxed);
        }
        json!({"decoders":jobs,"clients":clients,"frames":frames,"missed":drops})
    }
}

struct Pipeline(gst::Pipeline, AppSrc);
impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}
impl Pipeline {
    fn start(source: Arc<Source>, kind: u8) -> Result<Self> {
        let (codec, alignment) = match kind {
            0 => ("h264", "nal"),
            3 => ("h265", "au"),
            _ => return err("not video"),
        };
        let transform = match source.orientation {
            Orientation::Normal => "",
            Orientation::Rotate180 => "! videoflip video-direction=180",
            Orientation::Mirror => "! videoflip video-direction=horiz",
            Orientation::Vertical => "! videoflip video-direction=vert",
        };
        let pipeline=gst::parse::launch(&format!(
            "appsrc name=input is-live=true format=time block=false max-buffers=96 max-bytes=4194304 leaky-type=downstream \
             ! {codec}parse ! video/x-{codec},stream-format=byte-stream,alignment=au \
             ! avdec_{codec} max-threads=1 output-corrupt=false ! videorate drop-only=true max-rate=6 \
             ! videoscale add-borders=false ! videoconvert ! video/x-raw,format=I420,width=640,height=360,pixel-aspect-ratio=1/1 \
             {transform} ! jpegenc quality=84 ! appsink name=frames sync=false async=false max-buffers=1 drop=true")
        )?.downcast::<gst::Pipeline>().map_err(|_|"pipeline")?;
        let input = pipeline
            .by_name("input")
            .ok_or("input")?
            .downcast::<AppSrc>()
            .map_err(|_| "source")?;
        input.set_caps(Some(
            &gst::Caps::builder(format!("video/x-{codec}"))
                .field("stream-format", "byte-stream")
                .field("alignment", alignment)
                .build(),
        ));
        let sink = pipeline
            .by_name("frames")
            .ok_or("frames")?
            .downcast::<AppSink>()
            .map_err(|_| "sink")?;
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                    if buffer.size() > 384 * 1024 {
                        return Err(gst::FlowError::Error);
                    }
                    let jpeg = buffer
                        .map_readable()
                        .map_err(|_| gst::FlowError::Error)?
                        .to_vec();
                    if source.stopped.load(Ordering::Acquire) {
                        return Err(gst::FlowError::Flushing);
                    }
                    let serial = source.count.fetch_add(1, Ordering::Relaxed) + 1;
                    source.frames.send_replace(Some(Arc::new(Picture {
                        stamp: now_ms(),
                        taken: Instant::now(),
                        serial,
                        jpeg,
                    })));
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        let p = Self(pipeline, input);
        p.0.set_state(gst::State::Playing)?;
        Ok(p)
    }
    fn push(&self, b: gst::Buffer) -> Result<()> {
        self.1.push_buffer(b)?;
        if self
            .0
            .bus()
            .ok_or("bus")?
            .pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos])
            .is_some()
        {
            return err("decode");
        }
        Ok(())
    }
}

async fn decode(mut feed: media::Feed, source: Arc<Source>, label: String) {
    log("frames.open", &label);
    let mut retry = 1;
    'outer: while !source.stopped.load(Ordering::Acquire) && source.frames.receiver_count() > 0 {
        let before = source.count.load(Ordering::Relaxed);
        {
            let mut decoder: Option<(u8, Pipeline)> = None;
            let start = Instant::now();
            loop {
                let item = tokio::select! {
                    biased;
                    _=source.frames.closed()=>break 'outer,
                    item=tokio::time::timeout(Duration::from_secs(2),feed.frames.recv())=>item,
                };
                if source.stopped.load(Ordering::Acquire) {
                    break 'outer;
                }
                match item {
                    Ok(Ok((kind @ (0 | 3), _, buf))) => {
                        if decoder.is_none() {
                            let Ok(p) = Pipeline::start(source.clone(), kind) else {
                                break;
                            };
                            decoder = Some((kind, p));
                        }
                        if decoder
                            .as_ref()
                            .is_none_or(|(current, p)| *current != kind || p.push(buf).is_err())
                        {
                            break;
                        }
                    }
                    Ok(Ok((2, _, _))) => break,
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => break 'outer,
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(n))) => {
                        source.dropped.fetch_add(n, Ordering::Relaxed);
                        break;
                    }
                    _ => {}
                }
                if start.elapsed() > Duration::from_secs(7)
                    && source
                        .frames
                        .borrow()
                        .as_ref()
                        .is_none_or(|f| f.taken.elapsed() > Duration::from_secs(6))
                {
                    break;
                }
            }
        }
        source.frames.send_replace(None);
        if source.count.load(Ordering::Relaxed) > before {
            retry = 1
        }
        log("frames.retry", &format!("{label} delay={retry}"));
        tokio::select! {_=source.frames.closed()=>break,_=tokio::time::sleep(Duration::from_secs(retry))=>{}}
        retry = (retry * 2).min(8);
        while feed.frames.try_recv().is_ok() {}
    }
    source.stop();
    log("frames.closed", &label);
}
