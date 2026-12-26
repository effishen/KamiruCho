//! Web controls for the local launcher. The browser cannot provide an executable,
//! source URL, path or version. The launcher checks the archive against Git.
use crate::*;
use axum::http::Uri;
use semver::Version;
use std::{os::unix::fs::MetadataExt, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::Semaphore,
};

static BUSY: Semaphore = Semaphore::const_new(1);
const TTL: Duration = Duration::from_secs(1800);

#[derive(Default)]
pub struct Manager(Mutex<Progress>);

#[derive(Default)]
struct Progress {
    phase: &'static str,
    release: Option<Release>,
    prepared: Option<String>,
    automatic_restart: bool,
}

#[derive(Clone)]
struct Release {
    version: String,
    digest: String,
    newer: bool,
    checked: u64,
    issued: Instant,
    owner: String,
    token: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    ticket: String,
    action: Action,
}
#[derive(Deserialize, Copy, Clone)]
#[serde(rename_all = "lowercase")]
enum Action {
    Prepare,
    Restart,
}

fn mode() -> &'static str {
    match std::env::var("KAMIRU_SERVICE").as_deref() {
        Ok("operator") => "user",
        Ok(_) => "system",
        Err(_) => "manual",
    }
}
// Use the same checks for the explanation and for each update request.
// Only a reason code goes to the administrator, never a host path or OS error.
fn launcher_path() -> std::result::Result<PathBuf, &'static str> {
    if mode() == "system" {
        return Err("service_account");
    }
    let uid = fs_uid();
    if uid == 0 {
        return Err("root");
    }
    let path = PathBuf::from(std::env::var_os("KAMIRU_UPDATE_LAUNCHER").ok_or("no_launcher")?);
    if !path.is_absolute() || path.file_name().is_none_or(|name| name != "kamirucho.sh") {
        return Err("invalid_path");
    }
    let unavailable = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => "missing",
        std::io::ErrorKind::PermissionDenied => "access",
        _ => "unavailable",
    };
    if path.canonicalize().map_err(unavailable)? != path {
        return Err("invalid_path");
    }
    let file = path.metadata().map_err(unavailable)?;
    if !file.is_file() {
        return Err("invalid_path");
    }
    let folder = path
        .parent()
        .ok_or("invalid_path")?
        .metadata()
        .map_err(unavailable)?;
    if folder.uid() != uid {
        return Err("folder_owner");
    }
    if file.uid() != uid {
        return Err("file_owner");
    }
    match (folder.mode() & 0o022 != 0, file.mode() & 0o022 != 0) {
        (true, true) => return Err("both_writable"),
        (true, false) => return Err("folder_writable"),
        (false, true) => return Err("file_writable"),
        _ => {}
    }
    if file.mode() & 0o100 == 0 {
        return Err("not_executable");
    }
    Ok(path)
}

fn fs_uid() -> u32 {
    // SAFETY: geteuid has no arguments or preconditions.
    unsafe { libc::geteuid() }
}

fn details(a: &App, user: &Session) -> Json<Value> {
    let sessions = a
        .sessions
        .lock()
        .unwrap()
        .values()
        .filter(|s| s.valid())
        .count();
    let recording = a.recording.activity().recording;
    let launcher = launcher_path();
    let data = a.updates.0.lock().unwrap();
    let r = data.release.as_ref();
    let ticket = r.filter(|r| {
        r.newer && r.owner == user.id && r.issued.elapsed() < TTL && !r.token.is_empty()
    });
    Json(json!({
        "version":env!("CARGO_PKG_VERSION"), "mode":mode(), "enabled":launcher.is_ok(),
        "blocked":launcher.err(), "automaticRestart":data.automatic_restart,
        "phase":data.phase, "available":r.map(|r| &r.version), "newer":r.is_some_and(|r|r.newer),
        "checked":r.map(|r|r.checked), "ticket":ticket.map(|r|&r.token),
        "prepared":data.prepared, "sessions":sessions, "recordings":recording
    }))
}

pub async fn status(State(a): State<Shared>, h: HeaderMap) -> Reply {
    let user = session(&a, &h)?;
    user.require_admin()?;
    Ok(details(&a, &user))
}

fn select(data: &[u8], owner: &str) -> Result<Release> {
    let rows: Vec<Value> = serde_json::from_slice(data)?;
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let (v, digest) = rows
        .iter()
        .filter_map(|item| {
            if item["draft"] != false {
                return None;
            }
            let tag = item["tag_name"].as_str()?.strip_prefix('v')?;
            if tag.len() > 64 {
                return None;
            }
            let v = Version::parse(tag).ok()?;
            if !v.build.is_empty() || (!v.pre.is_empty() && current.pre.is_empty()) {
                return None;
            }
            let name = format!("KamiruCho-{tag}.tar.gz");
            let asset = item["assets"]
                .as_array()?
                .iter()
                .find(|e| e["name"] == name && e["state"] == "uploaded")?;
            let digest = asset["digest"].as_str()?.strip_prefix("sha256:")?;
            (digest.len() == 64 && digest.bytes().all(|c| c.is_ascii_hexdigit()))
                .then_some((v, digest))
        })
        .max_by(|x, y| x.0.cmp(&y.0))
        .ok_or("no release")?;
    Ok(Release {
        version: v.to_string(),
        digest: digest.to_ascii_lowercase(),
        newer: v > current,
        checked: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
        issued: Instant::now(),
        owner: owner.into(),
        token: random(),
    })
}

pub async fn check(State(a): State<Shared>, uri: Uri, h: HeaderMap) -> Reply {
    let user = session(&a, &h)?;
    user.require_admin()?;
    terminal::same_origin(&h, &uri)?;
    let _permit = BUSY.try_acquire().map_err(|_| StatusCode::CONFLICT)?;
    {
        let mut data = a.updates.0.lock().unwrap();
        data.release = None;
        data.phase = "";
        data.automatic_restart = false;
    }
    log("update.check", "github");
    let bytes = package::public_get(
        "https://api.github.com/repos/effishen/KamiruCho/releases?per_page=20",
        1048576,
    )
    .await
    .map_err(|_| StatusCode::BAD_GATEWAY)?;
    let release = select(&bytes, &user.id).map_err(|_| StatusCode::BAD_GATEWAY)?;
    if !user.valid() {
        return Err(DENIED);
    }
    log("update.checked", &release.version);
    a.updates.0.lock().unwrap().release = Some(release);
    Ok(details(&a, &user))
}

pub async fn apply(
    State(a): State<Shared>,
    uri: Uri,
    h: HeaderMap,
    Json(input): Json<Request>,
) -> Reply {
    let user = session(&a, &h)?;
    user.require_admin()?;
    terminal::same_origin(&h, &uri)?;
    let permit = BUSY.try_acquire().map_err(|_| StatusCode::CONFLICT)?;
    let launcher = launcher_path().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let release = {
        let mut data = a.updates.0.lock().unwrap();
        let r = data
            .release
            .as_mut()
            .filter(|r| {
                r.newer
                    && r.issued.elapsed() < TTL
                    && !r.token.is_empty()
                    && r.owner == user.id
                    && r.token == input.ticket
            })
            .ok_or(StatusCode::CONFLICT)?;
        r.token.clear();
        let release = r.clone();
        data.phase = "starting";
        data.automatic_restart = matches!(input.action, Action::Restart);
        release
    };
    log(
        match input.action {
            Action::Prepare => "update.prepare",
            Action::Restart => "update.install",
        },
        &release.version,
    );
    let response = details(&a, &user);
    tokio::spawn(async move {
        let _permit = permit;
        let phase = execute(&a, launcher, &release, input.action)
            .await
            .unwrap_or("failed");
        let mut data = a.updates.0.lock().unwrap();
        if phase == "prepared" {
            data.prepared = Some(release.version);
            if let Some(r) = data.release.as_mut() {
                r.issued = Instant::now();
                r.token = random();
            }
        }
        data.phase = phase;
        if phase != "restart" {
            data.automatic_restart = false;
        }
        log("update.result", phase);
        if phase == "restart" {
            a.web_restart.notify_one();
        }
    });
    Ok(response)
}

// Keep all untrusted build output out of the web UI, logs and diagnostics.
// Only the launcher writes to this channel. It closes it before stopping Core.
async fn execute(
    a: &App,
    launcher: PathBuf,
    release: &Release,
    action: Action,
) -> Result<&'static str> {
    let op = match action {
        Action::Prepare => "prepare",
        Action::Restart => "restart",
    };
    let mut cmd = Command::new(&launcher);
    cmd.current_dir(launcher.parent().ok_or("checkout")?);
    for (name, _) in std::env::vars_os() {
        if (name.as_encoded_bytes().starts_with(b"KAMIRU_")
            && !name.as_encoded_bytes().starts_with(b"KAMIRU_UPDATE_"))
            || name.as_encoded_bytes().starts_with(b"KIDO_")
        {
            cmd.env_remove(name);
        }
    }
    cmd.args([
        "--web-update",
        op,
        &std::process::id().to_string(),
        &release.version,
        &release.digest,
        mode(),
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .process_group(0);
    let mut process = cmd.spawn()?;
    let mut lines = BufReader::new(process.stdout.take().ok_or("progress")?).lines();
    let mut result = "failed";
    while let Some(line) = lines.next_line().await? {
        let Some(code) = line.strip_prefix("KAMIRU_UPDATE ") else {
            continue;
        };
        let phase = match code {
            "source" => "source",
            "verify" => "verify",
            "build" => "build",
            "web" => "web",
            "test" => "test",
            "restart" => {
                result = "restart";
                "restart"
            }
            "prepared" => {
                result = "prepared";
                continue;
            }
            "busy" => {
                result = "busy";
                continue;
            }
            "checkout" => {
                result = "checkout";
                continue;
            }
            "network" => {
                result = "network";
                continue;
            }
            "dependencies" => {
                result = "dependencies";
                continue;
            }
            "changed" => {
                result = "changed";
                continue;
            }
            "mismatch" => {
                result = "mismatch";
                continue;
            }
            _ => continue,
        };
        a.updates.0.lock().unwrap().phase = phase;
        log("update.step", phase);
    }
    let ok = process.wait().await?.success();
    match (ok, result, action, mode()) {
        (true, "restart", Action::Restart, "user") | (true, "prepared", Action::Prepare, _) => {
            Ok(result)
        }
        (false, "restart" | "prepared", _, _) | (true, _, _, _) => err("launcher result"),
        _ => Ok(result),
    }
}
