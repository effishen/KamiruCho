//! Crop the oriented shared frame in Core before returning a still or asking
//! another worker to inspect it. All edges round towards the permitted area.
use super::*;
use gstreamer::{self as gst, prelude::*};
use gstreamer_app::{AppSink, AppSrc};
use tokio::sync::Semaphore;

static ENCODERS: Semaphore = Semaphore::const_new(4);

pub(super) fn subscribe(a: &Shared, c: &Camera) -> Http<frames::Receiver> {
    a.frames
        .subscribe(a, c, if c.formats.len() > 1 { 2 } else { 1 })
        .map_err(|_| UNAVAILABLE)
}
pub(super) async fn fresh(rx: &mut frames::Receiver, since: Instant) -> Http<Arc<frames::Picture>> {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(p) = rx
                .borrow_and_update()
                .clone()
                .filter(|p| p.taken >= since && p.taken.elapsed() <= Duration::from_millis(750))
            {
                return Ok(p);
            }
            rx.changed().await.map_err(|_| UNAVAILABLE)?;
        }
    })
    .await
    .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
}

pub(super) fn valid([l, t, r, b]: Rect) -> bool {
    l < r && t < b && r <= 1000 && b <= 1000 && r - l >= 50 && b - t >= 50
}
fn inner([l, t, r, b]: Rect, [x, y, right, bottom]: Rect) -> Http<Rect> {
    if !valid([x, y, right, bottom]) {
        return Err(BAD);
    }
    let edge = |base, end, pos, round| {
        let n = u32::from(end - base) * u32::from(pos);
        base + 2 * (if round { n.div_ceil(2000) } else { n / 2000 }) as u16
    };
    let rect = [
        edge(l, r, x, true),
        edge(t, b, y, true),
        edge(l, r, right, false),
        edge(t, b, bottom, false),
    ];
    if rect[2].saturating_sub(rect[0]) < 8 || rect[3].saturating_sub(rect[1]) < 8 {
        return Err(BAD);
    }
    Ok(rect)
}
pub(super) fn bounds(crop: Rect) -> Http<Rect> {
    inner([0, 0, 640, 360], crop)
}

struct Pipe(gst::Pipeline);
impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Output {
    Jpeg,
    Watch,
    Sample,
}
fn crop(p: &frames::Picture, [l, t, r, b]: Rect, mode: Output) -> Result<Vec<u8>> {
    if mode != Output::Sample && [l, t, r, b] == [0, 0, 640, 360] {
        return Ok(p.jpeg.clone());
    }
    let (sink, width, height) = match mode {
        Output::Sample => (
            "videoconvert ! video/x-raw,format=RGB ! videoscale add-borders=false ! video/x-raw,format=RGB,width=40,height=24,pixel-aspect-ratio=1/1",
            40,
            24,
        ),
        _ => ("jpegenc quality=86", i32::from(r - l), i32::from(b - t)),
    };
    let line = format!(
        "appsrc name=input caps=image/jpeg format=time ! jpegdec ! video/x-raw,width=640,height=360 ! videocrop left={l} top={t} right={} bottom={} ! {sink} ! appsink name=output sync=false async=false max-buffers=1",
        640 - r,
        360 - b
    );
    let pipe = Pipe(
        gst::parse::launch(&line)?
            .downcast::<gst::Pipeline>()
            .map_err(|_| "pipeline")?,
    );
    let input = pipe
        .0
        .by_name("input")
        .ok_or("input")?
        .downcast::<AppSrc>()
        .map_err(|_| "source")?;
    let output = pipe
        .0
        .by_name("output")
        .ok_or("output")?
        .downcast::<AppSink>()
        .map_err(|_| "sink")?;
    pipe.0.set_state(gst::State::Playing)?;
    input.push_buffer(gst::Buffer::from_slice(p.jpeg.clone()))?;
    input.end_of_stream()?;
    let sample = output
        .try_pull_sample(gst::ClockTime::from_mseconds(600))
        .ok_or("no picture")?;
    let structure = sample.caps().and_then(|s| s.structure(0)).ok_or("format")?;
    if structure.get::<i32>("width")? != width || structure.get::<i32>("height")? != height {
        return err("unexpected dimensions");
    }
    Ok(sample
        .buffer()
        .ok_or("buffer")?
        .map_readable()?
        .as_slice()
        .to_owned())
}
pub(super) struct Frame {
    pub stamp: i64,
    pub elapsed_ms: u128,
    pub pixels: Vec<u8>,
    pub width: u16,
    pub height: u16,
}
impl Live {
    pub(super) async fn picture(&self, a: &Shared, zone: Rect, mode: Output) -> Http<Frame> {
        self.check(a)?;
        let rect = inner(bounds(self.view.crop)?, zone)?;
        let interval = Duration::from_nanos(1_000_000_000u64.div_ceil(u64::from(self.view.fps)));
        let next = *self.gate.lock().unwrap();
        if next > Instant::now() {
            if mode != Output::Watch {
                return Err(LIMIT);
            }
            tokio::time::sleep_until(next.into()).await;
        }
        self.check(a)?;
        let start = Instant::now();
        {
            let mut gate = self.gate.lock().unwrap();
            if *gate > start {
                return Err(LIMIT);
            }
            *gate = start + interval;
        }
        let c = lookup(a, &self.view.camera)?;
        if c.orientation != self.view.orientation {
            return Err(CONFLICT);
        }
        let mut rx = {
            let mut feed = self.feed.lock().unwrap();
            if !self.valid() {
                return Err(FORBIDDEN);
            }
            if let Some((rx, used)) = feed.as_mut()
                && rx.has_changed().is_ok()
            {
                *used = start;
                rx.clone()
            } else {
                let rx = subscribe(a, &c)?;
                *feed = Some((rx.clone(), start));
                rx
            }
        };
        // The shared decoder keeps running during the rate limit. Use its
        // latest picture when it is new to this app and still fresh. A
        // subscription never sees a pre-activation or duplicate picture.
        let oldest = start
            .checked_sub(Duration::from_millis(220))
            .unwrap_or(start);
        let since = oldest
            .max(self.activated)
            .max(next.checked_sub(interval).unwrap_or(start));
        let p = fresh(&mut rx, since).await?;
        let stamp = p.stamp;
        let permit = ENCODERS.try_acquire().map_err(|_| LIMIT)?;
        let pixels = tokio::task::spawn_blocking(move || {
            let _hold = permit;
            crop(&p, rect, mode)
        })
        .await
        .map_err(|_| ERROR)?
        .map_err(|_| UNAVAILABLE)?;
        self.check(a)?;
        // Space deliveries, even when capture timestamps jitter.
        let issued = Instant::now();
        *self.gate.lock().unwrap() = issued + interval;
        Ok(Frame {
            stamp,
            elapsed_ms: issued.duration_since(self.activated).as_millis(),
            pixels,
            width: rect[2] - rect[0],
            height: rect[3] - rect[1],
        })
    }
}
