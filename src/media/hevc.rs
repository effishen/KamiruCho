//! A single on-demand compatibility encoder per HEVC profile. Keep it in
//! its own pipeline so a decoder fault never tears down the original stream.
use super::*;
use gstreamer_app::AppSrc;

#[derive(Default)]
pub(super) struct Preview {
    pub seen: Arc<AtomicBool>,
    pub input: Arc<Mutex<Ingress>>,
    running: Option<Encoder>,
    retry: Option<Instant>,
}

/// Keep only the start of the current GOP while the preview spins up.
/// A key frame can arrive just before the pipeline thread sees the codec.
#[derive(Default)]
pub(super) struct Ingress {
    active: Option<Input>,
    pending: Vec<gst::Buffer>,
}
impl Ingress {
    pub fn offer(&mut self, buf: &gst::BufferRef, stats: &StreamStats) {
        if stats.viewers.load(Ordering::Acquire) == 0 {
            self.pending.clear();
            return;
        }
        if let Some(active) = &mut self.active {
            active.offer(buf, stats);
            return;
        }
        if !buf.flags().contains(gst::BufferFlags::DELTA_UNIT) {
            self.pending.clear();
        } else if self.pending.is_empty() {
            return;
        }
        if self.pending.len() >= 10
            || self.pending.iter().map(|b| b.size()).sum::<usize>() + buf.size() > 8 * 1024 * 1024
        {
            self.pending.clear();
            return;
        }
        self.pending.push(buf.to_owned());
    }
    fn connect(&mut self, mut next: Input, stats: &StreamStats) {
        for packet in self.pending.drain(..) {
            next.offer(&packet, stats);
        }
        self.active = Some(next);
    }
}
struct Input {
    source: AppSrc,
    wait_key: bool,
    started: bool,
}
impl Input {
    pub fn offer(&mut self, buf: &gst::BufferRef, stats: &StreamStats) {
        if self.source.property::<u64>("current-level-buffers") >= 10
            || self.source.current_level_bytes() >= 12 * 1024 * 1024
        {
            self.wait_key = true;
        }
        if self.wait_key && buf.flags().contains(gst::BufferFlags::DELTA_UNIT) {
            if self.started {
                stats.dropped.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        let mut b = buf.to_owned();
        if self.wait_key {
            b.make_mut().set_flags(gst::BufferFlags::DISCONT);
        }
        self.wait_key = self.source.push_buffer(b).is_err();
        self.started |= !self.wait_key;
    }
}

struct Encoder(gst::Pipeline);
impl Drop for Encoder {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}
impl Encoder {
    fn start(stats: Arc<StreamStats>, tx: Bus) -> Result<(Self, Input)> {
        let pipeline=gst::parse::launch(
            "appsrc name=input format=time is-live=true block=false leaky-type=downstream max-buffers=12 max-bytes=16777216 \
             ! h265parse ! avdec_h265 max-threads=2 output-corrupt=false \
             ! videorate drop-only=true max-rate=20 ! videoscale add-borders=true method=bilinear \
             ! videoconvert ! video/x-raw,width=(int)[1,1920],height=(int)[1,1080],pixel-aspect-ratio=1/1,format=I420 \
             ! x264enc tune=zerolatency speed-preset=ultrafast bitrate=4400 threads=2 key-int-max=20 aud=false \
             ! video/x-h264,profile=constrained-baseline,stream-format=byte-stream,alignment=au \
             ! rtph264pay config-interval=-1 pt=96 mtu=1150 \
             ! appsink name=output sync=false async=false")?.downcast::<gst::Pipeline>().map_err(|_|"preview")?;
        let source = pipeline
            .by_name("input")
            .ok_or("input")?
            .downcast::<AppSrc>()
            .map_err(|_| "input")?;
        source.set_caps(Some(
            &gst::Caps::builder("video/x-h265")
                .field("stream-format", "byte-stream")
                .field("alignment", "au")
                .build(),
        ));
        let sink = pipeline
            .by_name("output")
            .ok_or("output")?
            .downcast::<AppSink>()
            .map_err(|_| "output")?;
        let epoch = stats.generation.fetch_add(1, Ordering::Relaxed);
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let data = sample
                        .buffer()
                        .ok_or(gst::FlowError::Error)?
                        .map_readable()
                        .map_err(|_| gst::FlowError::Error)?;
                    stats.send(&tx, true, epoch, data.as_slice());
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        let result = Self(pipeline);
        result.0.set_state(gst::State::Playing)?;
        Ok((
            result,
            Input {
                source,
                wait_key: true,
                started: false,
            },
        ))
    }
}

impl Preview {
    pub fn tick(&mut self, id: &str, stats: &Arc<StreamStats>, tx: &Bus) {
        if !self.seen.load(Ordering::Acquire) {
            return;
        }
        let needed = stats.viewers.load(Ordering::Acquire) > 0;
        if let Some(p) = &self.running {
            let fault = p.0.bus().is_none_or(|bus| {
                bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos])
                    .is_some()
            });
            if !needed || fault {
                *self.input.lock().unwrap() = Ingress::default();
                self.running = None;
                log(
                    if fault {
                        "preview.fault"
                    } else {
                        "preview.close"
                    },
                    id,
                );
                if fault {
                    self.retry = Some(Instant::now() + Duration::from_secs(2));
                }
            }
        }
        if needed && self.running.is_none() && self.retry.is_none_or(|t| t <= Instant::now()) {
            match Encoder::start(stats.clone(), tx.clone()) {
                Ok((encoder, input)) => {
                    self.input.lock().unwrap().connect(input, stats);
                    self.running = Some(encoder);
                    log("preview.open", id);
                }
                Err(_) => {
                    log("preview.unavailable", id);
                    self.retry = Some(Instant::now() + Duration::from_secs(8));
                }
            }
        }
    }
}
