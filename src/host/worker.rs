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
            && m.id == super::intelligence::ID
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

struct Instance {
    tx: mpsc::Sender<Job>,
    stats: Arc<Mutex<Report>>,
    task: JoinHandle<()>,
}
impl Drop for Instance {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Instance {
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

// One signed Intelligence installation controls independent sandboxes. The
// visual runtimes do not share a queue, so a backlog cannot block live frames.
struct Role {
    name: &'static str,
    modules: &'static [&'static str],
    caps: &'static [&'static str],
    fields: &'static [&'static str],
    memory: u32,
    cpu: u32,
}
const VISUAL: &[&str] = &["visual.py", "detector.py", "features.py"];
const FEATURES: &[&str] = &[
    "confidence",
    "detector",
    "sensitivity",
    "interval",
    "sampling",
    "days",
];
const ROLES: [Role; 4] = [
    Role {
        name: "search",
        modules: &["conversation.py", "language.py"],
        caps: &[
            "observations.read",
            "rules.propose",
            "model.prompt",
            "frames.still",
        ],
        fields: &["hours", "similarity", "results"],
        memory: 96,
        cpu: 10,
    },
    Role {
        name: "live",
        modules: VISUAL,
        caps: &["frames.sample", "observations.write", "models.local"],
        fields: FEATURES,
        memory: 656,
        cpu: 48,
    },
    Role {
        name: "rules",
        modules: &["rules.py", "conditions.py"],
        caps: &[
            "camera.status",
            "rules.run",
            "recordings.trigger",
            "events.notify",
            "observations.read",
        ],
        fields: &["history", "grace"],
        memory: 128,
        cpu: 12,
    },
    Role {
        name: "index",
        modules: VISUAL,
        caps: &["recordings.analyze", "models.local", "observations.write"],
        fields: FEATURES,
        memory: 656,
        cpu: 30,
    },
];

pub(super) fn validate_roles(
    m: &extensions::Manifest,
    files: &std::collections::BTreeMap<String, String>,
) -> Result<()> {
    if ROLES.iter().any(|r| {
        r.modules.iter().any(|key| !files.contains_key(*key))
            || r.caps
                .iter()
                .any(|key| !m.capabilities.iter().any(|item| item == key))
            || r.fields
                .iter()
                .any(|key| m.configuration.get(*key).is_none())
    }) || m.resources.memory_mib < ROLES.iter().map(|r| r.memory).sum::<u32>()
        || m.resources.cpu_percent < ROLES.iter().map(|r| r.cpu).sum::<u32>()
    {
        return err("incomplete Intelligence package");
    }
    Ok(())
}

impl Role {
    fn project(&self, pkg: &Bundle, selection: &Selection) -> Result<(Arc<Bundle>, Selection)> {
        let mut m = pkg.manifest.clone();
        m.resources.memory_mib = self.memory;
        m.resources.cpu_percent = self.cpu;
        m.capabilities.retain(|c| self.caps.contains(&c.as_str()));
        m.configuration
            .as_object_mut()
            .ok_or("schema")?
            .retain(|k, _| self.fields.contains(&k.as_str()));
        let mut sel = selection.clone();
        sel.config
            .as_object_mut()
            .ok_or("configuration")?
            .retain(|k, _| self.fields.contains(&k.as_str()));
        let mut files: std::collections::BTreeMap<String, String> =
            serde_json::from_slice(&pkg.sources)?;
        files.retain(|key, _| key == "worker.py" || self.modules.contains(&key.as_str()));
        files.insert("kamirucho.json".into(), serde_json::to_string(&m)?);
        let mut sources = serde_json::to_vec(&files)?;
        sources.push(b'\n');
        let group = Bundle {
            manifest: m,
            digest: pkg.digest.clone(),
            official: pkg.official,
            fingerprint: pkg.fingerprint.clone(),
            sources,
            raw: String::new(),
        };
        Ok((Arc::new(group), sel))
    }
}

pub struct Worker(Vec<Instance>);
impl Worker {
    pub async fn start(pkg: Arc<Bundle>, sel: Selection, probe: bool) -> Result<Self> {
        if pkg.manifest.id != super::intelligence::ID {
            return Ok(Self(vec![Instance::start(pkg, sel, probe).await?]));
        }
        let mut jobs = Vec::with_capacity(ROLES.len());
        for role in &ROLES {
            let (package, selection) = role.project(&pkg, &sel)?;
            jobs.push(Instance::start(package, selection, probe).await?);
        }
        Ok(Self(jobs))
    }
    pub fn info(&self) -> Value {
        let mut info = self.0[0].info();
        if self.0.len() > 1 {
            let mut roles = json!({});
            let mut online = true;
            let mut calls = 0;
            let mut failures = 0;
            for (role, worker) in ROLES.iter().zip(&self.0) {
                let state = worker.info();
                online &= state["online"] == true;
                calls += state["calls"].as_u64().unwrap_or(0);
                failures += state["failures"].as_u64().unwrap_or(0);
                roles[role.name] = state;
            }
            info["roles"] = roles;
            info["online"] = json!(online);
            info["calls"] = json!(calls);
            info["failures"] = json!(failures);
        }
        info
    }
    pub fn client(&self, cap: Option<&str>) -> Option<Client> {
        let position = if self.0.len() == 1 || cap.is_none() {
            0
        } else {
            ROLES
                .iter()
                .position(|r| r.caps.contains(&cap.unwrap_or_default()))?
        };
        let worker = self.0.get(position)?;
        (worker.info()["online"] == true).then(|| worker.client())
    }
}
