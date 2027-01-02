mod access;
mod account;
mod archive;
mod audit;
mod camera_tls;
mod cameras;
mod discovery;
mod exports;
mod extensions;
mod frames;
mod health;
mod host;
mod launcher;
mod layout;
mod media;
mod onvif;
mod package;
mod portable;
mod preferences;
mod recording;
mod rtp;
mod schedule;
mod store;
mod terminal;
mod updates;
mod wifi;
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
use audit::record as log;
#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Login {
    name: String,
    ip: Ipv4Addr,
    #[serde(default = "onvif::default_port")]
    port: u16,
    #[serde(default)]
    services: onvif::Services,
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
    #[serde(default)]
    urls: Vec<String>,
    #[serde(default)]
    capabilities: onvif::Capabilities,
    token: String,
    #[serde(default)]
    position_space: Option<onvif::PositionSpace>,
    #[serde(default)]
    positions: Vec<controls::Position>,
    #[serde(default)]
    orientation: Orientation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wifi: Option<wifi::Mirror>,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Orientation {
    #[default]
    Normal,
    Rotate180,
    Mirror,
    Vertical,
}
impl Orientation {
    fn direction(self, x: f32, y: f32) -> (f32, f32) {
        match self {
            Self::Normal => (x, y),
            Self::Rotate180 => (-x, -y),
            Self::Mirror => (-x, y),
            Self::Vertical => (x, -y),
        }
    }
}
impl Camera {
    fn inherit(&mut self, other: &Self) {
        self.id = other.id.clone();
        self.positions.clone_from(&other.positions);
        self.orientation = other.orientation;
        self.wifi.clone_from(&other.wifi);
    }
}
#[derive(Clone)]
struct Session {
    name: String,
    trusted: bool,
    issued: u64,
    grants: access::Grants,
    viewers: media::Viewers,
    until: Option<Instant>,
    alive: Arc<AtomicBool>,
    id: String,
}
impl Session {
    fn valid(&self) -> bool {
        self.alive.load(Ordering::Acquire)
            && match self.until {
                Some(t) => Instant::now() < t,
                None => self.id.starts_with("external:"),
            }
    }
}
mod controls;
use controls::Controls;
struct App {
    started: Instant,
    state: PathBuf,
    revision: tokio::sync::watch::Sender<u64>,
    camera_ops: controls::CameraOps,
    wifi: wifi::Pending,
    previews: Mutex<HashMap<String, (Instant, Camera)>>,
    db: Mutex<store::Store>,
    streams: media::Streams,
    frames: frames::Pool,
    recording: recording::Manager,
    host: host::Host,
    public_cert: String,
    sessions: Mutex<HashMap<String, Session>>,
    controls: Controls,
    hash: String,
    throttle: Mutex<Vec<Instant>>,
    terminals: terminal::Gate,
    updates: updates::Manager,
    web_restart: tokio::sync::Notify,
    web: PathBuf,
}
impl App {
    fn notify(&self) {
        self.revision.send_modify(|v| {
            if *v != 0 {
                *v = v.saturating_add(1)
            }
        })
    }
}
async fn transition(State(a): State<Shared>, h: HeaderMap, Path(known): Path<u64>) -> Reply {
    session(&a, &h)?;
    let mut rx = a.revision.subscribe();
    if *rx.borrow_and_update() == known && known > 0 {
        let _ = tokio::time::timeout(Duration::from_secs(15), rx.changed()).await;
    }
    let revision = *rx.borrow();
    Ok(Json(json!({"revision":revision,"shutdown":revision==0})))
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
    cookie_session(a, h)
}

// WebSocket handshakes cannot send X-Kamiru. The terminal additionally
// requires a matching HTTPS origin and a one-use ticket from an admin POST.
fn cookie_session(a: &App, h: &HeaderMap) -> std::result::Result<Session, StatusCode> {
    let key = h
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| {
            s.split(';')
                .find_map(|t| t.trim().strip_prefix("__Host-kamiru="))
        })
        .ok_or(DENIED)?;
    if key.len() != 64 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(DENIED);
    }
    let token_hash = exports::digest(key.as_bytes());
    let mut sessions = a.sessions.lock().unwrap();
    a.previews
        .lock()
        .unwrap()
        .retain(|_, (t, _)| t.elapsed() < Duration::from_secs(120));
    sessions.retain(|_, s| s.valid());
    a.wifi.expire();
    sessions.get(&token_hash).cloned().ok_or(DENIED)
}
#[derive(Deserialize)]
struct Password {
    #[serde(default)]
    username: String,
    password: String,
    #[serde(default, rename = "trustedDays")]
    trusted_days: u32,
}
async fn signin(
    State(a): State<Shared>,
    h: HeaderMap,
    Json(p): Json<Password>,
) -> std::result::Result<Response, StatusCode> {
    if !h.contains_key("x-kamiru") {
        return Err(DENIED);
    }
    let ticket = account::attempt(&a)?;
    if p.password.len() > 256 || p.username.len() > 64 {
        return Err(DENIED);
    }
    let name = if p.username.trim().is_empty() {
        String::from("admin")
    } else {
        p.username.trim().to_ascii_lowercase()
    };
    let record = if name == "admin" {
        Some((
            account::admin_hash(&a, &a.db.lock().unwrap())?,
            access::Grants::new(),
        ))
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
        if account::admin_hash(&a, &db)? != checked_hash {
            return Err(DENIED);
        }
        Default::default()
    } else {
        let (current, grants) = db.login_record(&name).map_err(|_| DENIED)?;
        if current != checked_hash {
            return Err(DENIED);
        }
        grants
    };
    account::accepted(&a, ticket);
    account::issue(&a, &db, name, grants, &checked_hash, p.trusted_days)
}
async fn logout(
    State(a): State<Shared>,
    h: HeaderMap,
) -> std::result::Result<Response, StatusCode> {
    let s = session(&a, &h)?;
    account::revoke(&a, &s.name, &s.id)?;
    a.controls.stop(Some(&s.id)).await;
    log("logout", if s.admin() { "admin" } else { "viewer" });
    Ok(account::clear_cookie())
}
fn overview(c: &Camera) -> Value {
    let mut caps = json!(c.capabilities);
    caps["presets"] = json!(c.positions.len());
    json!({"id":c.id,"name":c.login.name,"model":c.model,"firmware":c.firmware,"profiles":c.formats,"ptz":!c.token.is_empty(),"capabilities":caps,"orientation":c.orientation})
}
async fn list(State(a): State<Shared>, h: HeaderMap) -> Reply {
    let user = session(&a, &h)?;
    let low = a.recording.low_sources();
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
            if low.contains(&cam.id) {
                item["preferLow"] = json!(true);
            }
            item["ptz"] = json!(grant.moves() && !cam.token.is_empty());
            item["presetOnly"] = json!(!grant.preset_ids.is_empty());
            if !grant.preset_ids.is_empty() || !grant.moves() {
                item["capabilities"]["presets"] = json!(
                    cam.positions
                        .iter()
                        .filter(|p| grant.moves() && grant.preset_ids.contains(&p.id))
                        .count()
                );
            }
            item["listen"] = json!(grant.listen);
            if user.admin() {
                item["extensions"] = json!(a.host.overlays(&cam.id));
            }
            Some(item)
        })
        .collect::<Vec<_>>();
    let mut historical=cameras.iter().filter_map(|cam|{
        let g=user.permissions(&cam.id);
        g.history.then(||json!({"id":cam.id,"name":cam.login.name,"listen":g.listen,"export":g.export,"delete":g.delete}))
    }).collect::<Vec<_>>();
    for (id, name) in db.removed().map_err(|_| ERROR)? {
        let g = user.permissions(&id);
        if g.history {
            historical.push(json!({"id":id,"name":name,"removed":true,"listen":g.listen,"export":g.export,"delete":g.delete}));
        }
    }
    let layout = layout::Layout::restore(&db.layout(&user.layout_key()), &user, &cameras);
    let theme = db.layout(&format!("theme.{}", user.layout_key()));
    Ok(Json(
        json!({"admin":user.admin(),"theme":theme,"dataSetup":user.admin() && portable::pending(),"username":user.name,"history":historical,"cameras":visible,"layout":layout,"version":env!("CARGO_PKG_VERSION")}),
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
    let _guard = a.camera_ops.lock().await;
    let existing = a.db.lock().unwrap().cameras().map_err(|_| ERROR)?;
    let mut recognized = false;
    for other in &existing {
        if other.identity == c.identity {
            if recognized || c.model != other.model || c.model.trim().is_empty() {
                return Err(StatusCode::CONFLICT);
            }
            recognized = true;
            c.inherit(other);
            c.login.name.clone_from(&other.login.name)
        } else if other.login.ip == c.login.ip && other.login.port == c.login.port {
            return Err(StatusCode::CONFLICT);
        }
    }
    let returning = if !recognized {
        preferences::recognize(&a.db.lock().unwrap(), &mut c).map_err(|_| StatusCode::CONFLICT)?
    } else {
        None
    };
    let mut managed = 0;
    if input.expected.as_ref().is_some_and(|id| id != &c.id) {
        return Err(StatusCode::CONFLICT);
    }
    if input.save {
        let preview = a
            .previews
            .lock()
            .unwrap()
            .remove(&s.id)
            .filter(|(t, entry)| {
                t.elapsed() < Duration::from_secs(120)
                    && a.streams.fresh(&entry.id)
                    && c.identity == entry.identity
                    && c.login == entry.login
            })
            .ok_or(StatusCode::CONFLICT)?;
        a.streams.disconnect(&preview.1.id);
        if recognized {
            cameras::save(&a, &c).await?;
        } else {
            host::add_camera(&a, &c, returning.unwrap_or(false)).await?;
        }
        drop(_guard);
        if recognized || returning.is_some() {
            managed = preferences::on_return(&a, &s, &c)?
        }
        a.notify();
        log("camera.saved", &c.id);
    } else {
        c.id = random();
        if let Some((_, previous)) = a
            .previews
            .lock()
            .unwrap()
            .insert(s.id, (Instant::now(), c.clone()))
        {
            a.streams.disconnect(&previous.id)
        }
        log("camera.inspect.ok", "admin");
    }
    let mut response = overview(&c);
    response["recognized"] = json!(recognized || returning.is_some());
    response["managed"] = json!(managed);
    Ok(Json(response))
}
fn lookup(a: &App, id: &str) -> std::result::Result<Camera, StatusCode> {
    lookup_camera(&a.db.lock().unwrap(), id)
}
fn lookup_camera(db: &store::Store, id: &str) -> std::result::Result<Camera, StatusCode> {
    db.cameras()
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
    log("camera.view", &format!("{} actor={}", c.id, s.actor()));
    let (response, viewer) = media::answer(&a.streams, &c, profile, offer, &s, grant.listen)
        .await
        .map_err(|_| {
            log("viewer.failed", &c.id);
            BAD
        })?;
    let mut answer = json!(response);
    answer["viewer"] = json!(viewer);
    Ok(Json(answer))
}

#[derive(Deserialize)]
struct Release {
    viewer: String,
}
async fn release(State(a): State<Shared>, h: HeaderMap, Json(body): Json<Release>) -> Reply {
    let s = session(&a, &h)?;
    s.viewers.release(&body.viewer);
    Ok(Json(json!({})))
}

// Supply the server's name before sign-in, independent of the URL or Host
// header. Read it for each page load so a rename takes effect on refresh.
async fn index_page(index: String) -> Html<String> {
    let Ok(host) = tokio::fs::read_to_string("/proc/sys/kernel/hostname").await else {
        return Html(index);
    };
    let host = host.trim();
    // Only hostname characters can enter the quoted HTML attribute.
    if host.is_empty()
        || host.len() > 64
        || host.eq_ignore_ascii_case("unknown")
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
    {
        return Html(index);
    }
    Html(index.replacen(
        "data-hostname=\"\"",
        &format!("data-hostname=\"{host}\""),
        1,
    ))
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
    } else if name.ends_with(".svg")
        && (name.starts_with("Kamiru-Standard-") || name.starts_with("KamiruCho-Standard-"))
    {
        "image/svg+xml"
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
    match std::env::args().nth(1).as_deref() {
        Some("--check-state") => {
            if launcher::check().is_err() {
                log(
                    "preflight.refused",
                    "check credentials database and installed plugins",
                );
                std::process::exit(1)
            }
            return;
        }
        Some("--window-layout-api") | Some("--local-camera-api") => {
            println!("1");
            return;
        }
        Some("--extension-api") => {
            println!("{}", extensions::API);
            return;
        }
        Some("--version") => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            return;
        }
        None | Some("--inspect-plugins") => {}
        _ => std::process::exit(2),
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--inspect-plugins")) {
        let Some(root) = std::env::args_os().nth(2) else {
            std::process::exit(2)
        };
        let inspect = |path: PathBuf| -> Result<()> {
            if path.exists() {
                let conf = PathBuf::from(std::env::var_os("KAMIRU_CONFIG").ok_or("config")?);
                host::check(&store::Store::inspect(&path, &conf)?)?;
                recording::summary(&path)?;
            }
            Ok(())
        };
        if extensions::inventory(std::path::Path::new(&root)).is_err()
            || std::env::args_os()
                .nth(3)
                .is_some_and(|p| inspect(p.into()).is_err())
        {
            log(
                "plugins.failed",
                "check manifests, stored packages and configuration",
            );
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
    // The saved address is the preferred URL. A LAN installation listens on
    // every IPv4 interface, including VPN interfaces that appear after boot.
    // Never widen a local-only installation or accept an invalid saved URL.
    let preferred: SocketAddr = std::env::var("KAMIRU_ADDR")?.parse()?;
    let addr = match preferred {
        SocketAddr::V4(v4) if v4.ip().is_loopback() => preferred,
        SocketAddr::V4(v4) if v4.ip().is_private() => {
            SocketAddr::from((Ipv4Addr::UNSPECIFIED, v4.port()))
        }
        _ => return err("nonlocal"),
    };
    let lock = std::fs::File::create(root.join("instance.lock"))?;
    lock.try_lock()?;
    gstreamer::init()?;
    let mut tls = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls())?;
    tls.set_min_proto_version(Some(SslVersion::TLS1_3))?;
    tls.set_groups_list("X25519MLKEM768:X25519:P-256")?;
    let leaf = openssl::x509::X509::from_pem(&std::fs::read(conf.join("tls.crt"))?)?;
    tls.set_certificate(&leaf)?;
    tls.set_private_key_file(conf.join("tls.key"), SslFiletype::PEM)?;
    tls.check_private_key()?;
    let config = OpenSSLConfig::from_acceptor(Arc::new(tls.build()));
    let db = store::Store::open(&root, &conf)?;
    db.cameras()?;
    audit::start(&root)?;
    let app = Arc::new(App {
        started: Instant::now(),
        host: Default::default(),
        public_cert: String::from_utf8(leaf.to_pem()?)?,
        recording: recording::Manager::load(&db, &root),
        state: root,
        previews: Default::default(),
        revision: tokio::sync::watch::channel(1).0,
        camera_ops: Default::default(),
        wifi: Default::default(),
        db: Mutex::new(db),
        streams: Default::default(),
        frames: Default::default(),
        controls: Default::default(),
        sessions: Default::default(),
        hash: admin(&conf)?,
        throttle: Default::default(),
        terminals: Default::default(),
        updates: Default::default(),
        web_restart: Default::default(),
        web: PathBuf::from(std::env::var("KAMIRU_WEB")?),
    });
    account::restore(&app)?;
    let index = std::fs::read_to_string(app.web.join("index.html"))?;
    let router=Router::new().route("/",get(move||index_page(index))).route("/assets/{name}",get(asset))
        .route("/ready",get(||async{env!("CARGO_PKG_VERSION")}))
        .route("/api/login",post(signin))
        .route("/api/session-policy",get(account::policy).post(account::save_policy).layer(DefaultBodyLimit::max(512)))
        .route("/api/theme",post(account::theme))
        .route("/api/data-folder",get(portable::info).post(portable::request).layer(DefaultBodyLimit::max(4096)))
        .route("/api/account",get(account::list).post(account::change))
        .route("/api/logout",post(logout))
        .route("/api/terminal",get(terminal::connect).post(terminal::prepare).layer(DefaultBodyLimit::max(512)))
        .route("/api/kamiru",post(host::kamiru_api::admin).layer(DefaultBodyLimit::max(16384)))
        .route("/api/kamiru/v1",post(host::kamiru_api::client).layer(DefaultBodyLimit::max(4096)))
        .route("/api/intelligence",post(host::intelligence::handle).layer(DefaultBodyLimit::max(800000)))
        .route("/api/automation",post(host::automation::handle).get(host::automation::unread).layer(DefaultBodyLimit::max(800000)))
        .route("/api/vision",post(host::vision::handle).layer(DefaultBodyLimit::max(800000)))
        .route("/api/extensions",get(host::status).post(host::edit).layer(DefaultBodyLimit::max(600000)))
        .route("/api/plugins",get(recording::status).post(recording::edit).layer(DefaultBodyLimit::max(300000)))
        .route("/api/recordings",post(recording::library))
        .route("/api/recordings/{id}",get(recording::file))
        .route("/api/export",post(exports::download))
        .route("/api/health",get(health::report))
        .route("/api/updates",get(updates::status).post(updates::check).layer(DefaultBodyLimit::max(512)))
        .route("/api/updates/apply",post(updates::apply).layer(DefaultBodyLimit::max(512)))
        .route("/api/audit",get(audit::list))
        .route("/api/users",get(access::accounts).post(access::edit))
        .route("/api/transition/{known}",get(transition))
        .route("/api/site",get(list)).route("/api/cameras",post(register))
        .route("/api/discover",post(discovery::discover).layer(DefaultBodyLimit::max(2048)))
        .route("/api/discover/subnets",get(discovery::subnets).post(discovery::forget).layer(DefaultBodyLimit::max(256)))
        .route("/api/device/{id}",post(cameras::manage))
        .route("/api/device/{id}/preferences",post(preferences::handle).layer(DefaultBodyLimit::max(2048)))
        .route("/api/device/{id}/wifi",post(wifi::handle).layer(DefaultBodyLimit::max(2048)))
        .route("/api/device/{id}/local",post(cameras::local))
        .route("/api/tapo/{id}",post(host::tapo::handle).layer(DefaultBodyLimit::max(2048)))
        .route("/api/tapo/{id}/firmware",post(host::tapo::download).layer(DefaultBodyLimit::max(512)))
        .route("/api/imaging/{id}",post(onvif::imaging::handle).layer(DefaultBodyLimit::max(2048)))
        .route("/api/source/{id}/{profile}",get(cameras::source))
        .route("/api/layout",post(layout::save))
        .route("/api/views",get(layout::list).post(layout::edit))
        .route("/api/offer/{id}/{profile}",post(offer))
        .route("/api/release",post(release).layer(DefaultBodyLimit::max(256)))
        .route("/api/controllers",get(controls::owners))
        .route("/api/positions/{id}",get(controls::positions).post(controls::edit_position))
        .route("/api/control",post(controls::group))
        .route("/api/move/{id}/{dir}",post(controls::motion))
        .layer(DefaultBodyLimit::max(65536))
        .layer(axum::middleware::from_fn(|req:axum::extract::Request,next:axum::middleware::Next|async move{
            let mut r=next.run(req).await;
            if r.status().is_client_error() || r.status().is_server_error() {
                let issue = r.extensions_mut().remove::<controls::PresetIssue>();
                r=r.status().into_response();
                if let Some(issue) = issue {
                    r.headers_mut().insert("x-kamiru-preset", issue.header());
                }
            }
            for (k,v) in [("cache-control","no-store"),("x-frame-options","DENY"),("x-content-type-options","nosniff"),("referrer-policy","no-referrer"),("content-security-policy","default-src 'self'; media-src 'self' blob:; img-src 'self' blob:; style-src 'self' 'unsafe-inline'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'")]{
                r.headers_mut().insert(k,axum::http::HeaderValue::from_static(v));
            }
            r
        })).with_state(app.clone());
    let handle = axum_server::Handle::new();
    let shutdown = handle.clone();
    let stopping = app.clone();
    let switch = Arc::new(AtomicBool::new(false));
    let switching = switch.clone();
    tokio::spawn(async move {
        let mut term =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
        tokio::select! {
            _=term.recv()=>{},
            _=tokio::signal::ctrl_c()=>{},
            _=stopping.web_restart.notified()=>switching.store(true, Ordering::Release),
        }
        log("shutdown.requested", "core");
        stopping.revision.send_replace(0);
        shutdown.graceful_shutdown(Some(Duration::from_secs(4)));
        stopping.controls.stop(None).await;
    });
    launcher::status(&app)?;
    app.host.boot(&app.db).await?;
    recording::boot(&app);
    host::kamiru_api::start(&app)?;
    host::vision::start(&app);
    host::automation::start(&app);
    let scope = if addr.ip().is_loopback() {
        "loopback"
    } else {
        "all-ipv4"
    };
    log(
        "startup.bind",
        &format!(
            "{} interfaces={scope} port={}",
            env!("CARGO_PKG_VERSION"),
            addr.port()
        ),
    );
    axum_server::bind_openssl(addr, config)
        .handle(handle)
        .serve(router.into_make_service())
        .await?;
    app.controls.stop(None).await;
    app.host.shutdown().await;
    app.recording.shutdown().await;
    launcher::remove(&app.state);
    log("shutdown.complete", "core");
    audit::finish();
    if switch.load(Ordering::Acquire) {
        std::process::exit(75);
    }
    Ok(())
}
