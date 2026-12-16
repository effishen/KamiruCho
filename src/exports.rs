//! Evidence signing keys belong to this installation, independent of publisher keys.
use crate::*;
use openssl::{
    pkey::{Id, KeyType, PKey},
    sign::{Signer, Verifier},
};
use std::process::Stdio;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::Semaphore,
    time::timeout,
};
const UNAVAILABLE: StatusCode = StatusCode::SERVICE_UNAVAILABLE;
const MAX: usize = 192 * 1024 * 1024;
static JOBS: Semaphore = Semaphore::const_new(1);
static FILTERS: Semaphore = Semaphore::const_new(3);
type Http<T> = std::result::Result<T, StatusCode>;

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    x: u16,
    y: u16,
    w: u16,
    h: u16,
}
impl Region {
    fn valid(&self) -> bool {
        self.w > 0
            && self.h > 0
            && self.x.saturating_add(self.w) <= 1000
            && self.y.saturating_add(self.h) <= 1000
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
#[derive(Default)]
pub struct Request {
    ids: Vec<String>,
    mute: bool,
    redact: Option<Region>,
    evidence: bool,
    note: String,
}

pub fn digest(data: &[u8]) -> String {
    openssl::sha::sha256(data)
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect()
}
fn sandbox() -> Command {
    let mut c = Command::new("/usr/bin/bwrap");
    c.env_clear().args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
        "--setenv",
        "HOME",
        "/tmp",
        "--setenv",
        "OPENBLAS_NUM_THREADS",
        "1",
        "--chdir",
        "/tmp",
        "/usr/bin/prlimit",
        "--as=1610612736",
        "--core=0",
        "--cpu=75",
        "--nofile=128",
    ]);
    c.kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    c
}
async fn transform(mut c: Command, input: Vec<Vec<u8>>, limit: usize) -> Http<Vec<u8>> {
    let mut child = c.spawn().map_err(|_| UNAVAILABLE)?;
    let mut stdin = child.stdin.take().ok_or(ERROR)?;
    let mut stdout = child.stdout.take().ok_or(ERROR)?.take(limit as u64 + 1);
    let mut bytes = vec![];
    let send = async move {
        for part in input {
            stdin.write_all(&part).await?
        }
        drop(stdin);
        Ok::<_, std::io::Error>(())
    };
    let read = async {
        stdout.read_to_end(&mut bytes).await?;
        if bytes.len() > limit {
            return Err(std::io::Error::other("size"));
        }
        Ok::<_, std::io::Error>(())
    };
    timeout(Duration::from_secs(80), async {
        tokio::try_join!(send, read)?;
        child.wait().await
    })
    .await
    .map_err(|_| UNAVAILABLE)?
    .map_err(|_| UNAVAILABLE)?
    .success()
    .then_some(())
    .ok_or(UNAVAILABLE)?;
    if bytes.is_empty() {
        return Err(UNAVAILABLE);
    }
    Ok(bytes)
}

// The recorder writes the movie metadata ahead of the first fragment.
// Search that box only. Never guess the codec from arbitrary picture data.
fn hevc(mut bytes: &[u8]) -> bool {
    while let Some(header) = bytes.get(..8) {
        let length = u32::from_be_bytes(header[0..4].try_into().unwrap()) as usize;
        if length < 8 || length > bytes.len() {
            break;
        }
        if &header[4..8] == b"moov" {
            return bytes[8..length].windows(4).any(|tag| tag == b"hvcC");
        }
        bytes = &bytes[length..];
    }
    false
}

#[derive(Clone, Copy, PartialEq)]
pub enum Playback {
    Original,
    Compatible,
    FastTimeline,
}

// Only private, short-lived HEVC timeline conversions. A hit still requires
// reading and hashing the original, checking the current camera permissions
// and auditing the request. Keep separate audio and silent results.
#[derive(Default)]
pub struct FastPreviews(Mutex<std::collections::VecDeque<Preview>>);

struct Preview {
    session: std::sync::Weak<AtomicBool>,
    deadline: Instant,
    clip: String,
    digest: String,
    mute: bool,
    media: axum::body::Bytes,
}

impl Preview {
    fn valid(&self) -> bool {
        Instant::now() < self.deadline
            && self
                .session
                .upgrade()
                .is_some_and(|s| s.load(Ordering::Acquire))
    }
}

impl FastPreviews {
    const CAPACITY: usize = 48 * 1024 * 1024;
    pub fn expire(&self) {
        self.0.lock().unwrap().retain(Preview::valid);
    }
    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
    pub fn remove(&self, id: &str) {
        self.0.lock().unwrap().retain(|p| p.clip != id);
    }

    pub async fn get(
        &self,
        s: &Session,
        id: &str,
        digest: &str,
        mute: bool,
        bytes: Vec<u8>,
    ) -> Http<axum::body::Bytes> {
        if !hevc(&bytes) {
            return render(bytes, mute, None, Playback::Original)
                .await
                .map(Into::into);
        }
        let session = Arc::downgrade(&s.alive);
        let matches = |p: &Preview| {
            p.session.ptr_eq(&session) && p.clip == id && p.digest == digest && p.mute == mute
        };
        let hit = self
            .0
            .lock()
            .unwrap()
            .iter()
            .find(|p| matches(p) && p.valid())
            .map(|p| p.media.clone());
        if let Some(media) = hit {
            log("recording.preview_reused", &s.actor());
            return Ok(media);
        }
        let result = render(bytes, mute, None, Playback::FastTimeline).await?;
        if !s.valid() {
            return Err(DENIED);
        }
        // Reserve only the finished length, not the decoder's spare capacity.
        let media = axum::body::Bytes::from(result.into_boxed_slice());
        if media.len() <= Self::CAPACITY {
            let mut entries = self.0.lock().unwrap();
            entries.retain(|p| p.valid() && !matches(p));
            let mut used = entries.iter().map(|p| p.media.len()).sum::<usize>() + media.len();
            while entries.len() >= 24 || used > Self::CAPACITY {
                let Some(first) = entries.pop_front() else {
                    break;
                };
                used -= first.media.len();
            }
            let deadline = Instant::now() + Duration::from_secs(60);
            entries.push_back(Preview {
                session,
                deadline: s.until.map_or(deadline, |t| t.min(deadline)),
                clip: id.to_owned(),
                digest: digest.to_owned(),
                mute,
                media: media.clone(),
            });
        }
        Ok(media)
    }
}

pub async fn playback(bytes: Vec<u8>, mute: bool, mode: Playback) -> Http<Vec<u8>> {
    let profile = if mode != Playback::Original && hevc(&bytes) {
        mode
    } else {
        Playback::Original
    };
    render(bytes, mute, None, profile).await
}
pub async fn filter(bytes: Vec<u8>, mute: bool, region: Option<Region>) -> Http<Vec<u8>> {
    render(bytes, mute, region, Playback::Original).await
}
async fn render(
    bytes: Vec<u8>,
    mute: bool,
    region: Option<Region>,
    profile: Playback,
) -> Http<Vec<u8>> {
    if !mute && region.is_none() && profile == Playback::Original {
        return Ok(bytes);
    }
    let _permit = FILTERS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let mut cmd = sandbox();
    cmd.args([
        "/usr/bin/ffmpeg",
        "-nostdin",
        "-v",
        "error",
        "-xerror",
        "-protocol_whitelist",
        "pipe",
        "-filter_threads",
        "1",
        "-threads",
        "2",
        "-f",
        "mov",
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-map_metadata",
        "-1",
        "-map_chapters",
        "-1",
        "-sn",
        "-dn",
    ]);
    if let Some(r) = region {
        if !r.valid() {
            return Err(BAD);
        }
        cmd.args(["-vf",&format!("drawbox=x=iw*{}/1000:y=ih*{}/1000:w=ceil(iw*{}/1000):h=ceil(ih*{}/1000):color=black:t=fill",r.x,r.y,r.w,r.h),
            "-c:v","libx264","-preset","veryfast","-tune","zerolatency","-crf","20","-threads","2"]);
    } else if profile == Playback::FastTimeline {
        // A fast multi-camera timeline needs a new set of clips every few
        // seconds. Keep frame timing and audio policy. Short groups limit
        // the dependencies a decoder has to reconstruct on each rapid seek.
        cmd.args(["-vf","scale=w='min(iw,960)':h='min(ih,540)':force_original_aspect_ratio=decrease:force_divisible_by=2:flags=fast_bilinear,format=yuv420p",
            "-c:v","libx264","-preset","ultrafast","-crf","27","-g","4","-threads","1"]);
    } else if profile == Playback::Compatible {
        // A clip opened at normal speed can also be scrubbed or reversed
        // without a reload. Keep the same bound on dependent frames.
        cmd.args(["-vf","scale=w='min(iw,1920)':h='min(ih,1080)':force_original_aspect_ratio=decrease:force_divisible_by=2:flags=fast_bilinear,format=yuv420p",
            "-c:v","libx264","-preset","ultrafast","-crf","25","-g","4","-threads","2"]);
    } else {
        cmd.args(["-c:v", "copy"]);
    }
    if mute {
        cmd.arg("-an");
    } else {
        cmd.args(["-map", "0:a:0?", "-c:a", "copy"]);
    }
    cmd.args([
        "-movflags",
        "frag_keyframe+empty_moov+default_base_moof",
        "-f",
        "mp4",
        "pipe:1",
    ]);
    transform(cmd, vec![bytes], MAX).await
}

const ZIP: &str = r#"import sys,zipfile,json
source=sys.stdin.buffer
items=json.loads(source.readline())
with zipfile.ZipFile(sys.stdout.buffer,'w',allowZip64=False) as output:
    for name,size in items:
        with output.open(name,'w') as f:
            while size:
                data=source.read(min(size,1024**2))
                if not data:raise ValueError
                size-=len(data)
                f.write(data)
"#;
type Items = Vec<(String, Vec<u8>)>;

fn signing_keys(db: &store::Store) -> Result<Vec<u8>> {
    const NAME: &str = "evidence.v1";
    let keys = if let Some(keys) = db.unseal(NAME)? {
        keys
    } else {
        let mut keys = vec![0u8; 64];
        openssl::rand::rand_bytes(&mut keys)?;
        db.seal(NAME, &keys)?;
        keys
    };
    if keys.len() != 64 {
        return err("signing key");
    }
    log("evidence.key", "accessed");
    Ok(keys)
}

fn sign(mut seeds: Vec<u8>, mut manifest: Value) -> Result<Items> {
    let ed = PKey::private_key_from_raw_bytes(&seeds[..32], Id::ED25519)?;
    let ml = PKey::private_key_from_seed(None, KeyType::ML_DSA_65, None, &seeds[32..])?;
    seeds.fill(0);
    let mut items = vec![];
    let keys = [("ed25519", ed), ("mldsa65", ml)];
    for (name, key) in &keys {
        let der = key.public_key_to_der()?;
        manifest["keySha256"][name] = json!(digest(&der));
        items.push((format!("{name}.der"), der));
    }
    let data = serde_json::to_vec_pretty(&manifest)?;
    for (name, key) in keys {
        let signature = Signer::new_without_digest(&key)?.sign_oneshot_to_vec(&data)?;
        if !Verifier::new_without_digest(&key)?.verify_oneshot(&signature, &data)? {
            return err("signature");
        }
        items.push((format!("manifest.{name}.sig"), signature));
    }
    items.push(("manifest.json".into(), data));
    Ok(items)
}

async fn pack(files: Items) -> Http<Vec<u8>> {
    let index = files
        .iter()
        .map(|(name, data)| (name, data.len()))
        .collect::<Vec<_>>();
    let mut header = serde_json::to_vec(&index).map_err(|_| ERROR)?;
    header.push(b'\n');
    let mut parts = vec![header];
    parts.extend(files.into_iter().map(|(_, bytes)| bytes));
    let mut cmd = sandbox();
    cmd.args(["/usr/bin/python3", "-I", "-B", "-c", ZIP]);
    transform(cmd, parts, MAX + 1024 * 1024).await
}

pub async fn download(
    State(a): State<Shared>,
    h: HeaderMap,
    Json(req): Json<Request>,
) -> Http<Response> {
    let s = session(&a, &h)?;
    let _slot = JOBS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    if req.ids.is_empty()
        || req.ids.len() > 32
        || (!req.evidence && req.ids.len() != 1)
        || req.note.len() > 16384
        || req.redact.is_some_and(|r| !r.valid())
    {
        return Err(BAD);
    }
    let mut files = vec![];
    let mut records = vec![];
    let mut total = 0;
    for (i, id) in req.ids.iter().enumerate() {
        if req.ids[..i].contains(id) {
            return Err(BAD);
        }
        let (meta, source, perms) = recording::read(&a, &s, id, true).await?;
        let mute = req.mute || !perms.listen;
        let media = filter(source, mute, req.redact).await?;
        total += media.len();
        if total > MAX {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        let name = format!("clip-{:02}.mp4", i + 1);
        records.push(json!({"file":name,"id":id,"camera":meta["camera"],"start":meta["start"],"end":meta["end"],
            "startMs":meta["startMs"],"endMs":meta["endMs"],"fps":meta["fps"],"sourceSha256":meta["digest"],"sha256":digest(&media),"bytes":media.len(),"muted":mute,"redactionPermille":req.redact}));
        files.push((name, media));
    }
    let (kind, filename, data) = if req.evidence {
        let manifest = json!({"format":"kamirucho-evidence-1","created":SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_|ERROR)?.as_secs(),"clips":records,"note":req.note});
        let keys = signing_keys(&a.db.lock().unwrap()).map_err(|_| ERROR)?;
        files.extend(
            tokio::task::spawn_blocking(move || sign(keys, manifest))
                .await
                .map_err(|_| ERROR)?
                .map_err(|_| ERROR)?,
        );
        (
            "application/zip",
            "attachment; filename=KamiruCho-evidence.zip",
            pack(files).await?,
        )
    } else {
        (
            "video/mp4",
            "attachment; filename=KamiruCho-clip.mp4",
            files.remove(0).1,
        )
    };
    if !s.valid() {
        return Err(DENIED);
    }
    log(
        "evidence.export",
        &format!(
            "actor={} count={} signed={} redacted={}",
            s.actor(),
            req.ids.len(),
            req.evidence,
            req.redact.is_some()
        ),
    );
    Ok((
        [
            (header::CONTENT_TYPE, kind),
            (header::CONTENT_DISPOSITION, filename),
        ],
        data,
    )
        .into_response())
}

/// Decode an immutable segment in the same isolated media environment used
/// for exports. Sound, data tracks and the original metadata are excluded.
pub async fn sampled_frames(data: Vec<u8>, max_frames: usize) -> Http<Vec<Vec<u8>>> {
    extract(data, max_frames, Sampling::Manual).await
}

pub async fn index_frames(data: Vec<u8>, step: u64) -> Http<Vec<Vec<u8>>> {
    extract(data, 60, Sampling::Index(step)).await
}

pub async fn detail_frames(data: Vec<u8>) -> Http<Vec<Vec<u8>>> {
    extract(data, 60, Sampling::Motion).await
}

#[derive(Clone, Copy)]
enum Sampling {
    Manual,
    Index(u64),
    Motion,
}

async fn extract(data: Vec<u8>, max_frames: usize, step: Sampling) -> Http<Vec<Vec<u8>>> {
    let _permit = FILTERS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let mut cmd = sandbox();
    let filter = match step {
        Sampling::Index(sec) => format!(
            "fps=fps=1/{}:start_time=0:round=up:eof_action=pass,scale=640:360:flags=fast_bilinear",
            sec.max(1)
        ),
        Sampling::Manual => "fps=fps=1:start_time=0:round=near,scale=640:360".into(),
        Sampling::Motion => {
            "fps=fps=2:start_time=0:round=near,scale=640:360:flags=fast_bilinear".into()
        }
    };
    if !matches!(step, Sampling::Manual) {
        cmd.args(["/usr/bin/nice", "-n", "12"]);
    }
    cmd.args([
        "/usr/bin/ffmpeg",
        "-nostdin",
        "-v",
        "error",
        "-xerror",
        "-protocol_whitelist",
        "pipe",
        "-filter_threads",
        "1",
        "-threads",
        "1",
    ]);
    // The first pass uses only random access pictures. Motion detail and
    // explicit review need a normal decoder to see between keyframes.
    if matches!(step, Sampling::Index(_)) {
        cmd.args(["-skip_frame", "nokey"]);
    }
    cmd.args([
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-an",
        "-dn",
        "-sn",
        "-map_metadata",
        "-1",
        "-vf",
        &filter,
        "-threads",
        "1",
        "-frames:v",
        &max_frames.clamp(1, 60).to_string(),
        "-c:v",
        "mjpeg",
        "-q:v",
        "4",
        "-f",
        "image2pipe",
        "pipe:1",
    ]);
    let bytes = transform(cmd, vec![data], 12 * 1024 * 1024).await?;
    let mut frames = Vec::new();
    let mut start = 0;
    for (i, pair) in bytes.windows(2).enumerate() {
        if pair == [255, 217] {
            let frame = &bytes[start..i + 2];
            if !frame.starts_with(&[255, 216])
                || frame.len() > 384 * 1024
                || frames.len() >= max_frames
            {
                return Err(UNAVAILABLE);
            }
            frames.push(frame.to_vec());
            start = i + 2;
        }
    }
    if start != bytes.len() || frames.is_empty() {
        return Err(UNAVAILABLE);
    }
    Ok(frames)
}

/// Always produce a separate, bounded copy. The source may have a display
/// matrix. FFmpeg applies it before fitting to the same raster as the live API.
pub(crate) async fn app_clip(
    bytes: Vec<u8>,
    [l, t, r, b]: [u16; 4],
    fps: u8,
    audio: bool,
) -> Http<Vec<u8>> {
    if !(1..=6).contains(&fps) || l >= r || r > 640 || t >= b || b > 360 {
        return Err(BAD);
    }
    let _permit = FILTERS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let filter = format!(
        "fps={fps},scale=640:360:flags=bilinear,format=yuv420p,crop={}:{}:{l}:{t}:exact=1,setsar=1",
        r - l,
        b - t
    );
    let mut cmd = sandbox();
    cmd.args([
        "/usr/bin/ffmpeg",
        "-nostdin",
        "-v",
        "error",
        "-xerror",
        "-protocol_whitelist",
        "pipe",
        "-filter_threads",
        "1",
        "-threads",
        "2",
        "-f",
        "mov",
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-map_metadata",
        "-1",
        "-map_chapters",
        "-1",
        "-sn",
        "-dn",
        "-t",
        "60",
        "-vf",
        &filter,
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-crf",
        "22",
        "-g",
        "12",
        "-threads",
        "1",
    ]);
    if audio {
        cmd.args(["-map", "0:a:0?", "-c:a", "aac", "-ac", "1", "-b:a", "64k"]);
    } else {
        cmd.arg("-an");
    }
    cmd.args([
        "-movflags",
        "frag_keyframe+empty_moov+default_base_moof",
        "-f",
        "mp4",
        "pipe:1",
    ]);
    transform(cmd, vec![bytes], 16 * 1024 * 1024).await
}
