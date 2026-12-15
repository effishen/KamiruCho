mod access;
mod archive;
mod exports;
mod extensions;
mod health;
mod media;
mod onvif;
mod package;
mod recording;
mod schedule;
mod store;
use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{SaltString, rand_core::OsRng},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
fn err<T>(msg: &'static str) -> Result<T> {
    Err(msg.into())
}
fn log(action: &str, id: &str) {
    println!(
        "[{}] {action} {id}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    );
}
#[derive(Clone, Serialize, Deserialize)]
struct Login {
    name: String,
    ip: Ipv4Addr,
    user: String,
    secret: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Camera {
    id: String,
    login: Login,
    identity: String,
    model: String,
    firmware: String,
    formats: Vec<String>,
    token: String,
}
#[derive(Clone)]
struct Session {
    name: String,
    grants: access::Grants,
    until: Instant,
    alive: Arc<AtomicBool>,
    id: String,
}
mod controls;
use controls::Controls;
struct App {
    started: Instant,
    state: PathBuf,
    previews: Mutex<HashMap<String, (Instant, Camera)>>,
    db: Mutex<store::Store>,
    streams: media::Streams,
    recording: recording::Manager,
    sessions: Mutex<HashMap<String, Session>>,
    controls: Controls,
    hash: String,
    throttle: Mutex<Vec<Instant>>,
    web: PathBuf,
}
type Shared = Arc<App>;
type Reply = std::result::Result<Json<Value>, StatusCode>;
const BAD: StatusCode = StatusCode::BAD_REQUEST;
const DENIED: StatusCode = StatusCode::UNAUTHORIZED;
const ERROR: StatusCode = StatusCode::INTERNAL_SERVER_ERROR;
fn random() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
fn session(a: &App, h: &HeaderMap) -> std::result::Result<Session, StatusCode> {
    if h.get("x-kamiru").and_then(|v| v.to_str().ok()) != Some("1") {
        return Err(DENIED);
    }
    let key = h
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| {
            s.split(';')
                .find_map(|t| t.trim().strip_prefix("__Host-kamiru="))
        })
        .ok_or(DENIED)?;
    let mut sessions = a.sessions.lock().unwrap();
    a.previews
        .lock()
        .unwrap()
        .retain(|_, (t, _)| t.elapsed() < Duration::from_secs(120));
    sessions.retain(|_, s| s.until > Instant::now() && s.alive.load(Ordering::Relaxed));
    sessions.get(key).cloned().ok_or(DENIED)
}
#[derive(Deserialize)]
struct Password {
    #[serde(default)]
    username: String,
    password: String,
}
async fn signin(
    State(a): State<Shared>,
    h: HeaderMap,
    Json(p): Json<Password>,
) -> std::result::Result<Response, StatusCode> {
    if !h.contains_key("x-kamiru") {
        return Err(DENIED);
    }
    {
        let mut times = a.throttle.lock().unwrap();
        times.retain(|t| t.elapsed() < Duration::from_secs(60));
        if times.len() >= 10 {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        times.push(Instant::now());
    }
    let name = if p.username.trim().is_empty() {
        String::from("admin")
    } else {
        p.username.trim().to_ascii_lowercase()
    };
    let record = if name == "admin" {
        Some((a.hash.clone(), access::Grants::new()))
    } else {
        a.db.lock().unwrap().login_record(&name).ok()
    };
    let hash = record
        .as_ref()
        .map(|r| r.0.clone())
        .unwrap_or_else(|| a.hash.clone());
    if !tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash).is_ok_and(|h| {
            Argon2::default()
                .verify_password(p.password.as_bytes(), &h)
                .is_ok()
        })
    })
    .await
    .map_err(|_| ERROR)?
    {
        log("login.denied", "local");
        return Err(DENIED);
    }
    let (checked_hash, _) = record.ok_or(DENIED)?;
    // Serialize the final grant read and session insertion against revocation.
    let db = a.db.lock().unwrap();
    let grants = if name == "admin" {
        Default::default()
    } else {
        let (current, grants) = db.login_record(&name).map_err(|_| DENIED)?;
        if current != checked_hash {
            return Err(DENIED);
        }
        grants
    };
    let key = random();
    a.sessions.lock().unwrap().insert(
        key.clone(),
        Session {
            name: name.clone(),
            grants,
            until: Instant::now() + Duration::from_secs(28800),
            alive: Arc::new(AtomicBool::new(true)),
            id: random(),
        },
    );
    log("login.ok", if name == "admin" { "admin" } else { "viewer" });
    Ok((
        [(
            header::SET_COOKIE,
            format!(
                "__Host-kamiru={key}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=28800"
            ),
        )],
        Json(json!({})),
    )
        .into_response())
}
async fn logout(State(a): State<Shared>, h: HeaderMap) -> Reply {
    let s = session(&a, &h)?;
    s.alive.store(false, Ordering::Relaxed);
    a.controls.stop(Some(&s.id)).await;
    log("logout", if s.admin() { "admin" } else { "viewer" });
    Ok(Json(json!({})))
}
fn overview(c: &Camera) -> Value {
    json!({"id":c.id,"name":c.login.name,"model":c.model,"firmware":c.firmware,"profiles":c.formats,"ptz":!c.token.is_empty()})
}
async fn list(State(a): State<Shared>, h: HeaderMap) -> Reply {
    let user = session(&a, &h)?;
    let db = a.db.lock().unwrap();
    let cameras = db.cameras().map_err(|_| ERROR)?;
    let visible = cameras
        .iter()
        .filter_map(|cam| {
            let grant = user.permissions(&cam.id);
            if !grant.view {
                return None;
            }
            let mut item = overview(cam);
            item["ptz"] = json!(grant.pan && !cam.token.is_empty());
            item["listen"] = json!(grant.listen);
            Some(item)
        })
        .collect::<Vec<_>>();
    let historical=cameras.iter().filter_map(|cam|{
        let g=user.permissions(&cam.id);
        g.history.then(||json!({"id":cam.id,"name":cam.login.name,"listen":g.listen,"export":g.export,"delete":g.delete}))
    }).collect::<Vec<_>>();
    let mut layout = serde_json::from_str::<Layout>(&db.layout(&user.layout_key())).ok();
    if let Some(ref mut layout) = layout {
        for slot in &mut layout.slots {
            if !user.permissions(slot).view {
                slot.clear();
            }
        }
    }
    Ok(Json(
        json!({"admin":user.admin(),"username":user.name,"history":historical,"cameras":visible,"layout":layout,"version":env!("CARGO_PKG_VERSION")}),
    ))
}
#[derive(Deserialize)]
struct Register {
    #[serde(flatten)]
    login: Login,
    save: bool,
    expected: Option<String>,
}
async fn register(State(a): State<Shared>, h: HeaderMap, Json(input): Json<Register>) -> Reply {
    let s = session(&a, &h)?;
    s.require_admin()?;
    log("camera.inspect", "admin");
    let mut c = onvif::inspect(input.login).await.map_err(|_| {
        log("camera.inspect.failed", "admin");
        StatusCode::BAD_GATEWAY
    })?;
    let db = a.db.lock().unwrap();
    let existing = db.cameras().map_err(|_| ERROR)?;
    for other in &existing {
        if other.identity == c.identity {
            c.id = other.id.clone()
        } else if other.login.ip == c.login.ip {
            return Err(StatusCode::CONFLICT);
        }
    }
    if input.expected.as_ref().is_some_and(|id| id != &c.id) {
        return Err(StatusCode::CONFLICT);
    }
    if input.save {
        db.save(&c).map_err(|_| ERROR)?;
        a.previews.lock().unwrap().remove(&s.id);
        log("camera.saved", &c.id);
    } else {
        c.id = random();
        a.previews
            .lock()
            .unwrap()
            .insert(s.id, (Instant::now(), c.clone()));
        log("camera.inspect.ok", "admin")
    }
    Ok(Json(overview(&c)))
}
#[derive(Serialize, Deserialize)]
struct WindowRect {
    // Ten-thousandths of the live workspace. Never store client pixels.
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    z: u8,
}
impl WindowRect {
    fn valid(&self) -> bool {
        self.w >= 500
            && self.h >= 500
            && self.x.saturating_add(self.w) <= 10_000
            && self.y.saturating_add(self.h) <= 10_000
            && self.z < 4
    }
}

#[derive(Serialize, Deserialize)]
struct Layout {
    count: usize,
    slots: Vec<String>,
    #[serde(default)]
    floating: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    windows: Option<[WindowRect; 4]>,
}
async fn layout(State(a): State<Shared>, h: HeaderMap, Json(l): Json<Layout>) -> Reply {
    let user = session(&a, &h)?;
    let db = a.db.lock().unwrap();
    let cameras = db.cameras().map_err(|_| ERROR)?;
    if !matches!(l.count, 1 | 2 | 4)
        || l.slots.len() != 4
        || (l.floating && l.windows.is_none())
        || l.windows.as_ref().is_some_and(|windows| {
            windows.iter().any(|w| !w.valid())
                || windows
                    .each_ref()
                    .map(|r| 1u8 << r.z)
                    .into_iter()
                    .fold(0, |a, b| a | b)
                    != 15
        })
        || l.slots.iter().any(|id| {
            !id.is_empty() && (!user.permissions(id).view || !cameras.iter().any(|c| c.id == *id))
        })
    {
        return Err(BAD);
    }
    db.save_layout(
        &user.layout_key(),
        &serde_json::to_string(&l).map_err(|_| BAD)?,
    )
    .map_err(|_| ERROR)?;
    log(
        "layout.saved",
        if user.admin() { "admin" } else { "viewer" },
    );
    Ok(Json(json!({})))
}
fn lookup(a: &App, id: &str) -> std::result::Result<Camera, StatusCode> {
    a.db.lock()
        .unwrap()
        .cameras()
        .map_err(|_| ERROR)?
        .into_iter()
        .find(|c| c.id == id)
        .ok_or(StatusCode::NOT_FOUND)
}
async fn offer(
    State(a): State<Shared>,
    h: HeaderMap,
    Path((id, profile)): Path<(String, u8)>,
    Json(offer): Json<webrtc::peer_connection::sdp::session_description::RTCSessionDescription>,
) -> Reply {
    let s = session(&a, &h)?;
    let grant = s.permissions(&id);
    if !grant.view {
        return Err(StatusCode::FORBIDDEN);
    }
    let c = match lookup(&a, &id) {
        Err(StatusCode::NOT_FOUND) => a
            .previews
            .lock()
            .unwrap()
            .get(&s.id)
            .filter(|(t, c)| t.elapsed() < Duration::from_secs(120) && c.id == id)
            .map(|(_, c)| c.clone())
            .ok_or(StatusCode::NOT_FOUND)?,
        other => other?,
    };
    let response = media::answer(
        &a.streams,
        &c,
        profile,
        offer,
        s.until,
        s.alive,
        grant.listen,
    )
    .await
    .map_err(|_| {
        log("viewer.failed", &c.id);
        BAD
    })?;
    Ok(Json(json!(response)))
}

async fn asset(
    State(a): State<Shared>,
    Path(name): Path<String>,
) -> std::result::Result<Response, StatusCode> {
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(BAD);
    }
    let mime = if name.ends_with(".js") {
        "text/javascript"
    } else if name.ends_with(".css") {
        "text/css"
    } else {
        return Err(BAD);
    };
    let data = tokio::fs::read(a.web.join("assets").join(name))
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    Ok(([(header::CONTENT_TYPE, mime)], data).into_response())
}
fn admin(conf: &std::path::Path) -> Result<String> {
    let hash = conf.join("admin.hash");
    if !hash.exists() {
        use std::io::Write;
        let pw = random();
        let encoded = Argon2::default()
            .hash_password(pw.as_bytes(), &SaltString::generate(&mut OsRng))
            .map_err(|_| "hash failed")?
            .to_string();
        std::fs::File::create_new(conf.join("admin.initial"))?.write_all(pw.as_bytes())?;
        std::fs::File::create_new(&hash)?.write_all(encoded.as_bytes())?;
        log(
            "admin.created",
            "read admin.initial in the protected configuration directory",
        );
    }
    Ok(std::fs::read_to_string(hash)?)
}
#[tokio::main]
async fn main() {
    std::panic::set_hook(Box::new(|_| log("internal.panic", "core")));
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--inspect-plugins")) {
        let Some(root) = std::env::args_os().nth(2) else {
            std::process::exit(2)
        };
        if extensions::inventory(std::path::Path::new(&root)).is_err()
            || std::env::args_os()
                .nth(3)
                .is_some_and(|p| recording::summary(std::path::Path::new(&p)).is_err())
        {
            log("plugins.failed", "check manifest fields and duplicate IDs");
            std::process::exit(1);
        }
        return;
    }
    if run().await.is_err() {
        log(
            "startup.failed",
            "check files, bind address, certificates and database",
        );
        std::process::exit(1)
    }
}
async fn run() -> Result<()> {
    use axum_server::tls_openssl::OpenSSLConfig;
    use openssl::ssl::{SslAcceptor, SslFiletype, SslMethod, SslVersion};
    let root = PathBuf::from(std::env::var("KAMIRU_STATE")?);
    let conf = PathBuf::from(std::env::var("KAMIRU_CONFIG")?);
    let addr: SocketAddr = std::env::var("KAMIRU_ADDR")?.parse()?;
    if !matches!(addr.ip(),std::net::IpAddr::V4(ip) if ip.is_private() || ip.is_loopback()) {
        return err("nonlocal");
    }
    let lock = std::fs::File::create(root.join("instance.lock"))?;
    lock.try_lock()?;
    gstreamer::init()?;
    let mut tls = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls())?;
    tls.set_min_proto_version(Some(SslVersion::TLS1_3))?;
    tls.set_groups_list("X25519MLKEM768:X25519:P-256")?;
    tls.set_certificate_file(conf.join("tls.crt"), SslFiletype::PEM)?;
    tls.set_private_key_file(conf.join("tls.key"), SslFiletype::PEM)?;
    tls.check_private_key()?;
    let config = OpenSSLConfig::from_acceptor(Arc::new(tls.build()));
    let db = store::Store::open(&root, &conf)?;
    db.cameras()?;
    let app = Arc::new(App {
        started: Instant::now(),
        recording: recording::Manager::load(&db, &root),
        state: root,
        previews: Default::default(),
        db: Mutex::new(db),
        streams: Default::default(),
        controls: Default::default(),
        sessions: Default::default(),
        hash: admin(&conf)?,
        throttle: Default::default(),
        web: PathBuf::from(std::env::var("KAMIRU_WEB")?),
    });
    let index = std::fs::read_to_string(app.web.join("index.html"))?;
    let router=Router::new().route("/",get(move||async{Html(index)})).route("/assets/{name}",get(asset))
        .route("/ready",get(||async{env!("CARGO_PKG_VERSION")}))
        .route("/api/login",post(signin))
        .route("/api/logout",post(logout))
        .route("/api/plugins",get(recording::status).post(recording::edit).layer(DefaultBodyLimit::max(300000)))
        .route("/api/recordings",post(recording::library))
        .route("/api/recordings/{id}",get(recording::file))
        .route("/api/export",post(exports::download))
        .route("/api/health",get(health::report))
        .route("/api/users",get(access::accounts).post(access::edit))
        .route("/api/site",get(list)).route("/api/cameras",post(register))
        .route("/api/layout",post(layout))
        .route("/api/offer/{id}/{profile}",post(offer))
        .route("/api/controllers",get(controls::owners))
        .route("/api/move/{id}/{dir}",post(controls::motion))
        .layer(DefaultBodyLimit::max(65536))
        .layer(axum::middleware::from_fn(|req:axum::extract::Request,next:axum::middleware::Next|async move{
            let mut r=next.run(req).await;
            if r.status().is_client_error() || r.status().is_server_error() {
                r=r.status().into_response();
            }
            for (k,v) in [("cache-control","no-store"),("x-frame-options","DENY"),("x-content-type-options","nosniff"),("referrer-policy","no-referrer"),("content-security-policy","default-src 'self'; media-src 'self' blob:; style-src 'self' 'unsafe-inline'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'")]{
                r.headers_mut().insert(k,axum::http::HeaderValue::from_static(v));
            }
            r
        })).with_state(app.clone());
    let handle = axum_server::Handle::new();
    let shutdown = handle.clone();
    tokio::spawn(async move {
        let mut term =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
        tokio::select! {_=term.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
        log("shutdown.requested", "core");
        shutdown.graceful_shutdown(Some(Duration::from_secs(4)));
    });
    recording::boot(&app);
    log("startup.bind", env!("CARGO_PKG_VERSION"));
    axum_server::bind_openssl(addr, config)
        .handle(handle)
        .serve(router.into_make_service())
        .await?;
    app.controls.stop(None).await;
    app.recording.shutdown().await;
    log("shutdown.complete", "core");
    Ok(())
}
