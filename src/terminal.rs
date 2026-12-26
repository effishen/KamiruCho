//! Interactive SSH to the local machine only. The camera process never
//! starts a shell or accepts a destination, SSH options or a command line.
use crate::*;
use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    http::Uri,
};
use std::{
    ffi::{CStr, OsStr},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawFd},
    path::Path as FilePath,
};
use tokio::{
    io::{Interest, unix::AsyncFd},
    process::{Child, Command},
    sync::Semaphore,
    time::{interval, timeout},
};

const IDLE: Duration = Duration::from_secs(900);
const SSH: &str = "/usr/bin/ssh";
const HOST_KEY: &str = "/etc/ssh/ssh_host_ed25519_key.pub";
static SLOTS: Semaphore = Semaphore::const_new(4);

#[derive(Default)]
pub struct Gate {
    pending: Mutex<HashMap<String, Ticket>>,
    attempts: Mutex<Vec<Instant>>,
}

struct Ticket {
    issued: Instant,
    token: String,
    user: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginName {
    user: String,
}

pub(crate) fn same_origin(h: &HeaderMap, uri: &Uri) -> std::result::Result<(), StatusCode> {
    let host = uri
        .authority()
        .map(|v| v.as_str())
        .or_else(|| h.get(header::HOST)?.to_str().ok())
        .ok_or(StatusCode::FORBIDDEN)?;
    let origin = h.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if host.is_empty()
        || h.get_all(header::ORIGIN).iter().count() != 1
        || origin.and_then(|v| v.strip_prefix("https://")) != Some(host)
        || h.get("sec-fetch-site").is_some_and(|v| v != "same-origin")
    {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

fn login_allowed(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 32
        || matches!(name, "root" | "kamirucho" | "nobody")
        || !name.bytes().enumerate().all(|(i, b)| {
            b.is_ascii_lowercase() || b == b'_' || (i > 0 && (b.is_ascii_digit() || b == b'-'))
        })
    {
        return false;
    }
    // Restrict the terminal to local, non-system Linux accounts. SSH still
    // authenticates the user and enforces the server's own login policy.
    std::fs::read_to_string("/etc/passwd").is_ok_and(|accounts| {
        accounts.lines().any(|row| {
            let mut fields = row.split(':');
            fields.next() == Some(name)
                && fields.nth(1).and_then(|s| s.parse::<u32>().ok()).is_some_and(|id| id >= 1000)
                && fields.last().is_some_and(|s| !s.ends_with("/nologin") && !s.ends_with("/false"))
        })
    })
}

pub async fn prepare(
    State(a): State<Shared>,
    uri: Uri,
    h: HeaderMap,
    Json(input): Json<LoginName>,
) -> Reply {
    same_origin(&h, &uri)?;
    let s = session(&a, &h)?;
    s.require_admin()?;
    if !login_allowed(&input.user) {
        return Err(BAD);
    }
    if !FilePath::new(SSH).is_file() || !FilePath::new(HOST_KEY).is_file() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let now = Instant::now();
    let mut attempts = a.terminals.attempts.lock().unwrap();
    attempts.retain(|t| t.elapsed() < Duration::from_secs(60));
    if attempts.len() >= 6 || SLOTS.available_permits() == 0 {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    attempts.push(now);
    let mut pending = a.terminals.pending.lock().unwrap();
    pending.retain(|_, t| t.issued.elapsed() < Duration::from_secs(20));
    let token = random();
    pending.insert(s.id, Ticket { issued: now, token: token.clone(), user: input.user });
    Ok(Json(json!({"ticket": token})))
}

pub async fn connect(
    State(a): State<Shared>,
    uri: Uri,
    h: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> std::result::Result<Response, StatusCode> {
    same_origin(&h, &uri)?;
    let s = cookie_session(&a, &h)?;
    s.require_admin()?;
    let slot = SLOTS.try_acquire().map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    Ok(upgrade.max_message_size(16384).max_frame_size(16384).on_upgrade(move |mut ws| async move {
        let _slot = slot;
        let Ok(Some(Ok(Message::Text(raw)))) = timeout(Duration::from_secs(8), ws.recv()).await else {
            return;
        };
        let Ok(first) = serde_json::from_str::<Start>(&raw) else { return };
        let Some(ticket) = a.terminals.pending.lock().unwrap().remove(&s.id) else { return };
        if !s.valid() || ticket.token != first.ticket || ticket.issued.elapsed() >= Duration::from_secs(20) {
            return;
        }
        let Ok((terminal, mut ssh)) = open_ssh(&ticket.user, first.cols, first.rows) else {
            log("terminal.unavailable", "admin");
            let _ = ws.send(Message::Text("unavailable".into())).await;
            return;
        };
        log("terminal.open", "admin");
        let reason = interact(&a, &s, &terminal, &mut ws).await.unwrap_or("disconnected");
        drop(terminal);
        let reason = match timeout(Duration::from_millis(300), ssh.wait()).await {
            Ok(Ok(status)) if reason == "closed" && status.code() == Some(255) => "ssh_failed",
            Ok(Ok(_)) => reason,
            _ => {
                let _ = ssh.kill().await;
                reason
            }
        };
        log("terminal.close", reason);
        let _ = timeout(Duration::from_secs(1), async {
            let _ = ws.send(Message::Text(reason.into())).await;
            let _ = ws.send(Message::Close(None)).await;
        }).await;
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    ticket: String,
    cols: u16,
    rows: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "type", rename_all = "lowercase")]
enum Control {
    Resize { cols: u16, rows: u16 },
    Ack { bytes: usize },
}

fn resize(master: &File, cols: u16, rows: u16) -> io::Result<()> {
    let size = libc::winsize {
        ws_row: rows.clamp(2, 250),
        ws_col: cols.clamp(10, 500),
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: master is an open PTY and the ioctl reads one winsize.
    if unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, &size) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn open_ssh(user: &str, cols: u16, rows: u16) -> io::Result<(AsyncFd<File>, Child)> {
    // Use close-on-exec files. Only the slave goes to the SSH process.
    let master = OpenOptions::new().read(true).write(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK).open("/dev/ptmx")?;
    let fd = master.as_raw_fd();
    let mut name = [0u8; 128];
    // SAFETY: fd is the live master. ptsname_r writes at most name.len() bytes.
    unsafe {
        if libc::grantpt(fd) != 0 || libc::unlockpt(fd) != 0 {
            return Err(io::Error::last_os_error());
        }
        let rc = libc::ptsname_r(fd, name.as_mut_ptr().cast(), name.len());
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
    }
    let path = CStr::from_bytes_until_nul(&name).map_err(io::Error::other)?;
    let slave = OpenOptions::new().read(true).write(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NOFOLLOW)
        .open(OsStr::from_bytes(path.to_bytes()))?;
    resize(&master, cols, rows)?;
    // SAFETY: the owned File keeps this descriptor open and unchanged for
    // the lifetime of AsyncFd. All later PTY operations borrow it.
    let master = unsafe { AsyncFd::register(master) }.map_err(io::Error::other)?;
    // Read the machine's public host key on every connection. No trust-on-
    // first-use prompt, known_hosts file, agent, config, local escapes or tunnels.
    let mut cmd = Command::new(SSH);
    cmd.current_dir("/").env_clear()
        .env("TERM", "xterm-256color").env("LANG", "C.UTF-8")
        .env("PATH", "/usr/bin:/bin")
        .stdin(slave.try_clone()?).stdout(slave.try_clone()?).stderr(slave)
        .kill_on_drop(true)
        .args([
            "-4", "-F", "/dev/null", "-tt", "-a", "-x", "-e", "none",
            "-oClearAllForwardings=yes", "-oPermitLocalCommand=no",
            "-oStrictHostKeyChecking=yes", "-oUserKnownHostsFile=/dev/null",
            "-oGlobalKnownHostsFile=/dev/null", "-oUpdateHostKeys=no",
            "-oHostKeyAlgorithms=ssh-ed25519", "-oIdentityAgent=none",
            "-oPubkeyAuthentication=no", "-oPreferredAuthentications=keyboard-interactive,password",
            "-oNumberOfPasswordPrompts=1", "-oConnectTimeout=8", "-oServerAliveInterval=15",
            "-oServerAliveCountMax=2", "-oLogLevel=ERROR",
        ])
        .arg(format!("-oKnownHostsCommand=/usr/bin/sed 's/^/127.0.0.1 /' {HOST_KEY}"))
        .args(["-p", "22", "-l", user, "127.0.0.1"]);
    // SAFETY: the child only makes async-signal-safe system calls before exec.
    // Its standard input is the slave and becomes its controlling terminal.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 || libc::ioctl(0, libc::TIOCSCTTY, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok((master, cmd.spawn()?))
}

async fn write_input(pty: &AsyncFd<File>, mut data: &[u8]) -> io::Result<()> {
    while !data.is_empty() {
        let n = pty.async_io(Interest::WRITABLE, |mut file| file.write(data)).await?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        data = &data[n..];
    }
    Ok(())
}

async fn interact(
    app: &App,
    s: &Session,
    pty: &AsyncFd<File>,
    ws: &mut WebSocket,
) -> Result<&'static str> {
    let mut tick = interval(Duration::from_secs(1));
    let mut last_input = Instant::now();
    let mut last_pong = last_input;
    let mut last_ping = last_input;
    let mut buffer = [0u8; 8192];
    let mut pending = 0usize;
    let limit = Duration::from_secs(3);
    timeout(limit, ws.send(Message::Text("started".into()))).await??;
    loop {
        if !s.valid() || *app.revision.borrow() == 0 {
            return Ok("revoked");
        }
        tokio::select! {
            _ = tick.tick() => {
                if last_input.elapsed() >= IDLE {
                    return Ok("idle");
                }
                if last_pong.elapsed() > Duration::from_secs(35) {
                    return Ok("disconnected");
                }
                if last_ping.elapsed() >= Duration::from_secs(10) {
                    timeout(limit, ws.send(Message::Ping(Default::default()))).await??;
                    last_ping = Instant::now();
                }
            }
            msg = ws.recv() => {
                if !s.valid() {
                    return Ok("revoked");
                }
                match msg {
                    Some(Ok(Message::Binary(data))) if !data.is_empty() => {
                        timeout(limit, write_input(pty, &data)).await??;
                        last_input = Instant::now();
                    }
                    Some(Ok(Message::Text(text))) => match serde_json::from_str::<Control>(&text)? {
                        Control::Resize { cols, rows } => resize(pty.get_ref(), cols, rows)?,
                        Control::Ack { bytes } => pending = pending.checked_sub(bytes).ok_or("ack")?,
                    },
                    Some(Ok(Message::Pong(_))) => last_pong = Instant::now(),
                    Some(Ok(Message::Ping(_))) => (),
                    _ => return Ok("disconnected"),
                }
            }
            // Apply backpressure until the browser has rendered the pending bytes.
            read = pty.async_io(Interest::READABLE, |mut file| file.read(&mut buffer)), if pending < 131072 => {
                let n = match read {
                    Ok(0) => return Ok("closed"),
                    Err(e) if e.raw_os_error() == Some(libc::EIO) => return Ok("closed"),
                    other => other?,
                };
                pending += n;
                timeout(limit, ws.send(Message::Binary(buffer[..n].to_vec().into()))).await??;
            }
        }
    }
}
