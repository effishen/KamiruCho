//! A bounded pipe per instance. A blocked or failed worker loses its queue.
use super::{Selection, bundle::Bundle};
use crate::*;
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};

const MAX_REPLY: u64 = 262144;
const DEADLINE: Duration = Duration::from_secs(5);

struct Process {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}
impl Process {
    async fn open(pkg: &Bundle, sel: &Selection) -> Result<Self> {
        let m = &pkg.manifest;
        let mut cmd = Command::new("/usr/bin/bwrap");
        cmd.env_clear().args([
            "--unshare-all",
            "--unshare-user",
            // The bootstrap denies unshare, clone and setns before any package
            // runs. ProtectKernelTunables keeps /proc/sys read-only in service mode.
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
            "--size",
            "1048576",
            "--tmpfs",
            "/package",
            "--chdir",
            "/package",
            "--setenv",
            "HOME",
            "/package",
            "--setenv",
            "PATH",
            "/usr/bin",
            "--setenv",
            "OPENBLAS_NUM_THREADS",
            "1",
            "--setenv",
            "OMP_NUM_THREADS",
            "1",
        ]);
        if pkg.official
            && m.id == super::vision::ID
            && m.capabilities.iter().any(|v| v == "models.local")
        {
            let triplet = format!("{}-linux-gnu", std::env::consts::ARCH);
            let libs = format!("/usr/lib/{triplet}/blas:/usr/lib/{triplet}/lapack");
            cmd.args(["--setenv", "LD_LIBRARY_PATH", &libs]);
            if sel.config["detector"] == "Automatic"
                && let Some(path) = std::env::var_os("KAMIRU_MODELS")
                    .map(|root| PathBuf::from(root).join("yolox_nano.onnx"))
                && path.symlink_metadata().is_ok_and(|v| v.is_file())
            {
                // CPU topology is needed by the runtime. No process tree.
                cmd.args(["--ro-bind", "/proc/cpuinfo", "/proc/cpuinfo", "--ro-bind"])
                    .arg(path)
                    .arg("/models/yolox_nano.onnx");
            }
        }
        let mut child = cmd
            .args([
                "--",
                "/usr/bin/prlimit",
                "--core=0",
                "--nofile=64",
                &format!("--as={}", u64::from(m.resources.memory_mib) * 1048576),
                "/usr/bin/python3",
                "-I",
                "-B",
                "-u",
                "-c",
                include_str!("sandbox.py"),
                &m.resources.cpu_percent.to_string(),
            ])
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take().ok_or("input")?;
        let output = BufReader::new(child.stdout.take().ok_or("output")?);
        let mut p = Self {
            child,
            input,
            output,
        };
        p.input.write_all(&pkg.sources).await?;
        let value=p.exchange(json!({"op":"describe","config":sel.config,"cameras":sel.cameras,"grants":m.capabilities})).await?;
        if value["id"] != m.id || value["version"] != m.version || value["ok"] != true {
            return err("handshake");
        }
        Ok(p)
    }
    async fn exchange(&mut self, mut request: Value) -> Result<Value> {
        let nonce = random();
        request["api"] = json!(1);
        request["ticket"] = json!(&nonce);
        let mut data = serde_json::to_vec(&request)?;
        if data.len() > 4 * 1024 * 1024 {
            return err("request");
        }
        data.push(b'\n');
        self.input.write_all(&data).await?;
        let mut raw = vec![];
        (&mut self.output)
            .take(MAX_REPLY)
            .read_until(b'\n', &mut raw)
            .await?;
        if raw.last() != Some(&b'\n') {
            return err("reply limit");
        }
        let reply: Value = serde_json::from_slice(&raw)?;
        if reply["api"] != 1 || reply["ticket"] != nonce || !reply["ok"].is_boolean() {
            return err("reply");
        }
        Ok(reply)
    }
}
struct Job {
    req: Value,
    tx: oneshot::Sender<Value>,
}
#[derive(Default)]
struct Report {
    online: bool,
    failures: u64,
    calls: u64,
    latency: u128,
    start: Option<Instant>,
}

pub struct Worker {
    tx: mpsc::Sender<Job>,
    stats: Arc<Mutex<Report>>,
    task: JoinHandle<()>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Worker {
    pub async fn start(pkg: Arc<Bundle>, sel: Selection, probe: bool) -> Result<Self> {
        let process = if probe {
            Some(timeout(DEADLINE, Process::open(&pkg, &sel)).await??)
        } else {
            None
        };
        let (tx, rx) = mpsc::channel(4);
        let stats = Arc::new(Mutex::new(Report {
            online: probe,
            ..Default::default()
        }));
        let task = tokio::spawn(supervise(pkg, sel, process, rx, stats.clone()));
        Ok(Self { task, tx, stats })
    }
    pub fn info(&self) -> Value {
        let s = self.stats.lock().unwrap();
        json!({"online":s.online && !self.task.is_finished(),"failures":s.failures,"calls":s.calls,"latency":s.latency,"queued":4-self.tx.capacity(),"uptime":s.start.map(|t|t.elapsed().as_secs()).unwrap_or_default()})
    }
    pub fn client(&self) -> Client {
        Client(self.tx.clone())
    }
}
#[derive(Clone)]
pub struct Client(mpsc::Sender<Job>);
impl Client {
    pub async fn call(&self, req: Value) -> Result<Value> {
        let (tx, rx) = oneshot::channel();
        self.0.try_send(Job { req, tx }).map_err(|_| "busy")?;
        Ok(timeout(Duration::from_secs(6), rx).await??)
    }
}

async fn supervise(
    pkg: Arc<Bundle>,
    sel: Selection,
    mut process: Option<Process>,
    mut rx: mpsc::Receiver<Job>,
    report: Arc<Mutex<Report>>,
) {
    let id = &pkg.manifest.id;
    let mut attempt = 0u32;
    loop {
        let next = match process.take() {
            Some(p) => Some(p),
            None => timeout(DEADLINE, Process::open(&pkg, &sel))
                .await
                .ok()
                .and_then(|r| r.ok()),
        };
        if let Some(mut p) = next {
            let start = Instant::now();
            {
                let mut s = report.lock().unwrap();
                s.online = true;
                s.start = Some(start);
            }
            log("extension.started", id);
            loop {
                let (req, reply) = tokio::select! {
                    biased;
                    _=p.child.wait()=>break,
                    job=rx.recv()=>match job {
                        None=>return, Some(job) if job.tx.is_closed()=>continue, Some(job)=>(job.req,Some(job.tx))
                    },
                    _=tokio::time::sleep(Duration::from_secs(8))=>(json!({"op":"ping"}),None),
                };
                let t = Instant::now();
                let Ok(Ok(v)) = timeout(DEADLINE, p.exchange(req)).await else {
                    break;
                };
                if let Some(channel) = reply {
                    let _ = channel.send(v);
                } else if v["ok"] != true {
                    break;
                }
                let mut s = report.lock().unwrap();
                s.calls += 1;
                s.latency = t.elapsed().as_millis();
            }
            if start.elapsed() > Duration::from_secs(60) {
                attempt = 0
            }
        }
        {
            let mut s = report.lock().unwrap();
            s.online = false;
            s.start = None;
            s.failures += 1;
        }
        while rx.try_recv().is_ok() {}
        let retry = 1 << attempt.min(5);
        log("extension.retry", &format!("{id} delay={retry}"));
        attempt = attempt.saturating_add(1);
        let delay = tokio::time::sleep(Duration::from_secs(retry));
        tokio::pin!(delay);
        loop {
            tokio::select! {_= &mut delay=>break,job=rx.recv()=>if job.is_none(){return}}
        }
    }
}
