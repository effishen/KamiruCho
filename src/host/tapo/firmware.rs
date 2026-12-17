//! Administrator-initiated release checks. Local ONVIF and anonymous HTTPS
//! are separate. The worker parses public tables and never chooses a host.
use super::*;
use axum::body::{Body, to_bytes};
use hyper::Request;
use hyper_util::rt::TokioIo;
use openssl::ssl::{SslConnector, SslMethod, SslVersion};
use std::pin::Pin;
use tokio::net::{TcpStream, lookup_host};
use tokio_openssl::SslStream;

const CATALOGUE: &str = "www.tp-link.com";
const FILES: &str = "static.tp-link.com";
const PAGE_LIMIT: usize = 768 * 1024;
const FILE_LIMIT: usize = 64 * 1024 * 1024;
const PERMISSION: &str = "tapo.releases";
static DOWNLOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
type Http<T> = std::result::Result<T, StatusCode>;

pub(super) fn key(id: &str) -> String {
    format!("tapo.release.{id}")
}

fn model(c: &Camera) -> Option<(&'static str, &'static str)> {
    let label = c.model.trim().to_ascii_uppercase();
    let name = label.strip_prefix("TAPO ").unwrap_or(&label);
    match name.split('(').next()?.trim_end() {
        "C210" => Some(("C210", "tapo-c210")),
        "C225" => Some(("C225", "tapo-c225")),
        "C260" => Some(("C260", "tapo-c260")),
        "TC70" => Some(("TC70", "tc70")),
        _ => None,
    }
}

pub(super) fn available(g: &Grant, c: &Camera, profile: &Value) -> bool {
    g.pkg.manifest.capabilities.iter().any(|v| v == PERMISSION)
        && model(c).is_some_and(|(name, _)| profile["releaseModel"] == name)
}

// Regions can be absent. A suffix on a build, a timezone or the VM's
// location cannot substitute for an explicit sales variant.
fn region(values: &[&str]) -> Http<Option<String>> {
    let mut found = None;
    for value in values {
        for code in value
            .split('(')
            .skip(1)
            .filter_map(|s| s.split_once(')').map(|p| p.0))
        {
            if code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()) {
                let marker = code.to_ascii_uppercase();
                if found.as_ref().is_some_and(|v| v != &marker) {
                    return Err(STALE);
                }
                found = Some(marker);
            }
        }
    }
    Ok(found)
}

// Accept a short numeric revision only. Some ONVIF devices use a unique
// identifier here. Discard it entirely unless it matches this narrow form.
fn revision(hardware: &str, name: &str, region: Option<&str>) -> Option<String> {
    let mut text = hardware.to_ascii_uppercase();
    if let Some(label) = region {
        text = text.replace(&format!("({label})"), " ");
    }
    let mut part = text.trim();
    for prefix in ["TAPO ", name, "HARDWARE", "HW", "VER", "REV", "V"] {
        if let Some(rest) = part.strip_prefix(prefix) {
            part = rest.trim_start_matches([' ', ':', '.', '_', '-']);
        }
    }
    let (major, minor) = part.split_once('.').unwrap_or((part, "0"));
    if major.len() != 1
        || !matches!(major.as_bytes()[0], b'1'..=b'9')
        || !(1..=2).contains(&minor.len())
        || !minor.bytes().all(|v| v.is_ascii_digit())
    {
        return None;
    }
    Some(if minor == "0" || minor == "00" {
        major.to_owned()
    } else {
        format!("{major}.{minor}")
    })
}

fn installed(raw: &str) -> Option<String> {
    let mut iter = raw.split_ascii_whitespace();
    let version = iter.next()?;
    let fields = version.split('.').collect::<Vec<_>>();
    if fields.len() != 3
        || fields
            .iter()
            .any(|v| v.is_empty() || v.len() > 5 || !v.bytes().all(|c| c.is_ascii_digit()))
        || !iter.next()?.eq_ignore_ascii_case("build")
    {
        return None;
    }
    let build = iter.next()?;
    if build.len() != 6 || !build.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if let Some(extra) = iter.next()
        && !extra.to_ascii_lowercase().starts_with("rel.")
        && !(extra.len() == 4 && extra.starts_with('(') && extra.ends_with(')'))
    {
        return None;
    }
    Some(format!("{version} Build {build}"))
}

fn public(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !(ip.is_private()
        || ip.is_link_local()
        || ip.is_loopback()
        || ip.is_documentation()
        || a == 0
        || a >= 224
        || (a == 100 && (64..=127).contains(&b))
        || (a == 198 && matches!(b, 18 | 19))
        || (a == 192 && b == 0))
}

// Use the system CA store, hostname verification and the resolved public
// address on this one connection. No cookies, proxies or redirects.
async fn fetch(host: &'static str, path: &str) -> Result<Vec<u8>> {
    let file = host == FILES;
    let limit = if file { FILE_LIMIT } else { PAGE_LIMIT };
    let target = lookup_host((host, 443))
        .await?
        .find(|addr| match addr {
            SocketAddr::V4(v) => public(*v.ip()),
            _ => false,
        })
        .ok_or("address")?;
    let tcp = TcpStream::connect(target).await?;
    let mut ctx = SslConnector::builder(SslMethod::tls_client())?;
    ctx.set_min_proto_version(Some(SslVersion::TLS1_2))?;
    ctx.set_groups_list("X25519MLKEM768:X25519:P-256:P-384")?;
    let ssl = ctx.build().configure()?.into_ssl(host)?;
    let mut socket = SslStream::new(ssl, tcp)?;
    Pin::new(&mut socket).connect().await?;
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(socket)).await?;
    let request = Request::get(path)
        .header("Host", host)
        .header("User-Agent", "KamiruCho")
        .header(
            "Accept",
            if file {
                "application/zip, application/octet-stream"
            } else {
                "text/html"
            },
        )
        .header("Connection", "close")
        .body(Body::empty())?;
    let (result, _) = tokio::join!(
        async {
            let response = sender.send_request(request).await?;
            drop(sender);
            let kind = response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .and_then(|text| text.split(';').next())
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            if response.status() != StatusCode::OK
                || response.headers().contains_key("content-encoding")
                || if file {
                    !matches!(
                        kind.as_str(),
                        "application/zip"
                            | "application/octet-stream"
                            | "application/x-zip-compressed"
                    )
                } else {
                    kind != "text/html"
                }
            {
                return err("response");
            }
            let body = to_bytes(Body::new(response.into_body()), limit).await?;
            Ok(body.to_vec())
        },
        connection
    );
    result
}

#[derive(Default)]
pub(super) struct Pages(tokio::sync::Mutex<HashMap<String, (Instant, String)>>);

// Adjacent cameras often use the same release table. Cache only public HTML
// for a short batch, never an ONVIF reply or a camera-specific decision.
async fn page(a: &App, user: &Session, g: &Grant, c: &Camera, path: &str) -> Http<String> {
    let mut pages = a.host.tapo.pages.0.lock().await;
    check(a, user, g, c)?;
    pages.retain(|_, (when, _)| when.elapsed() < Duration::from_secs(60));
    if let Some((_, text)) = pages.get(path) {
        return Ok(text.clone());
    }
    let data = timeout(Duration::from_secs(9), fetch(CATALOGUE, path))
        .await
        .map_err(|_| StatusCode::FAILED_DEPENDENCY)?
        .map_err(|_| StatusCode::FAILED_DEPENDENCY)?;
    let html = String::from_utf8(data).map_err(|_| StatusCode::FAILED_DEPENDENCY)?;
    if pages.len() >= 8 {
        pages.clear();
    }
    pages.insert(path.into(), (Instant::now(), html.clone()));
    Ok(html)
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    identity: String,
    registered: String,
    driver: String,
    report: Value,
    archive: Option<String>,
}

impl Receipt {
    fn expire_download(&mut self) -> bool {
        if self.archive.take().is_none() {
            return false;
        }
        self.report["ticket"] = Value::Null;
        self.report["expired"] = json!(true);
        true
    }
}

// Run in the package transaction so rolling the driver back cannot revive
// a link issued before the upgrade. Leave comparisons without links intact.
pub(in crate::host) fn retire_downloads(db: &store::Store, cameras: &[String]) -> Result<()> {
    for id in cameras {
        let name = key(id);
        if let Some(raw) = db.unseal(&name)? {
            let mut receipt: Receipt = serde_json::from_slice(&raw)?;
            if receipt.expire_download() {
                db.seal(&name, &serde_json::to_vec(&receipt)?)?;
            }
        }
    }
    Ok(())
}

fn now() -> i64 {
    frames::now_ms() / 1000
}

fn read(a: &App, g: &Grant, c: &Camera) -> Http<Option<Receipt>> {
    let Some(bytes) =
        a.db.lock()
            .unwrap()
            .unseal(&key(&c.id))
            .map_err(|_| ERROR)?
    else {
        return Ok(None);
    };
    let mut receipt: Receipt = serde_json::from_slice(&bytes).map_err(|_| ERROR)?;
    if receipt.identity != c.identity || receipt.registered != c.firmware {
        return Ok(None);
    }
    let age = now().saturating_sub(receipt.report["checkedAt"].as_i64().unwrap_or_default());
    if receipt.driver != g.pkg.digest {
        receipt.expire_download();
        receipt.report["previousDriver"] = json!(true);
    } else if !(0..3600).contains(&age) {
        receipt.expire_download();
    }
    Ok(Some(receipt))
}

pub(super) fn last(a: &App, g: &Grant, c: &Camera) -> Http<Value> {
    Ok(read(a, g, c)?.map_or(Value::Null, |v| v.report))
}

fn file_path(
    url: &str,
    model: &str,
    revision: &str,
    variant: &str,
    latest: &str,
) -> Option<String> {
    let path = url.strip_prefix("https://static.tp-link.com")?;
    let parts = path
        .strip_prefix("/upload/firmware/")?
        .split('/')
        .collect::<Vec<_>>();
    let (&name, dates) = parts.split_last()?;
    if !(1..=4).contains(&dates.len())
        || dates
            .iter()
            .any(|s| !(4..=8).contains(&s.len()) || !s.bytes().all(|b| b.is_ascii_digit()))
        || variant.len() != 2
        || !variant.bytes().all(|c| c.is_ascii_uppercase())
        || installed(latest).as_deref() != Some(latest)
    {
        return None;
    }
    let prefix = format!(
        "{model}({variant})_V{revision}_{}",
        latest.replace(' ', "_")
    );
    let rest = name
        .strip_prefix("Tapo_")
        .unwrap_or(name)
        .strip_prefix(&prefix)?
        .strip_suffix(".zip")?;
    if !rest.is_empty() {
        let tag = rest.strip_prefix("_Rel.")?;
        if !(1..=9).contains(&tag.len()) || !tag.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
    }
    Some(path.to_owned())
}

fn file_for(path: &str, c: &Camera, report: &Value) -> Option<String> {
    if report["result"] != "newer" || report["region"].as_str()? != report["variant"].as_str()? {
        return None;
    }
    file_path(
        path,
        model(c)?.0,
        report["hardware"].as_str()?,
        report["variant"].as_str()?,
        report["latest"].as_str()?,
    )
}

fn save(a: &App, s: &Session, g: &Grant, c: &Camera, receipt: &Receipt) -> Http<()> {
    let _guard = a.host.operations.try_lock().map_err(|_| CONFLICT)?;
    let _camera = a.camera_ops.try_lock().map_err(|_| CONFLICT)?;
    check(a, s, g, c)?;
    let bytes = serde_json::to_vec(receipt).map_err(|_| ERROR)?;
    a.db.lock()
        .unwrap()
        .seal(&key(&c.id), &bytes)
        .map_err(|_| ERROR)
}

pub(super) async fn compare(a: &App, s: &Session, g: &Grant, c: &Camera) -> Reply {
    let _permit = REQUESTS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let entry = a
        .host
        .tapo
        .devices
        .lock()
        .unwrap()
        .entry(c.id.clone())
        .or_default()
        .clone();
    let _lock = entry.try_lock().map_err(|_| CONFLICT)?;
    let (name, slug) = model(c).ok_or(FORBIDDEN)?;
    check(a, s, g, c)?;
    // A new request retires the previous link even if the camera has
    // changed identity or we cannot reach its release page this time.
    if let Some(mut prior) = read(a, g, c)?
        && prior.archive.take().is_some()
    {
        prior.report["ticket"] = Value::Null;
        save(a, s, g, c, &prior)?;
    }
    log("credential.use", &format!("{} purpose=tapo_firmware", c.id));
    let info = onvif::verified_version(c).await.map_err(|e| match e {
        onvif::Verification::Credentials => StatusCode::UNPROCESSABLE_ENTITY,
        onvif::Verification::Identity => STALE,
        onvif::Verification::Unavailable => BAD_GATEWAY,
    })?;
    check(a, s, g, c)?;
    let market = region(&[&c.model, &info.firmware, &info.hardware])?;
    let hardware = revision(&info.hardware, name, market.as_deref());
    let running = installed(&info.firmware);
    let mut report = json!({
        "checkedAt":now(), "installed":running, "changed":info.firmware != c.firmware,
        "hardware":hardware, "region":market, "result":"hardware"
    });
    let mut archive = None;
    if let Some(ref revision) = hardware {
        let path = format!("/en/support/download/{slug}/v{revision}/");
        let html = page(a, s, g, c, &path).await?;
        check(a, s, g, c)?;
        let answer = g.call(a, json!({
            "camera":c.id, "op":"releases", "model":name, "firmware":running.as_deref().unwrap_or(""),
            "revision":revision, "region":market, "page":html
        })).await?;
        let result = answer["result"].as_str().ok_or(BAD_GATEWAY)?;
        if !matches!(
            result,
            "match" | "newer" | "ahead" | "unverified" | "region" | "ambiguous"
        ) {
            return Err(BAD_GATEWAY);
        }
        report["source"] = json!(format!("https://{CATALOGUE}{path}"));
        report["result"] = json!(result);
        if !matches!(result, "ambiguous" | "region") {
            let variant = answer["variant"].as_str().ok_or(BAD_GATEWAY)?;
            let latest = answer["latest"].as_str().ok_or(BAD_GATEWAY)?;
            let date = answer["published"].as_str().ok_or(BAD_GATEWAY)?;
            if variant.len() != 2
                || !variant.bytes().all(|v| v.is_ascii_uppercase())
                || market.as_ref().is_some_and(|v| v != variant)
                || installed(latest).as_deref() != Some(latest)
                || date.len() != 10
                || !date.bytes().all(|b| b.is_ascii_digit() || b == b'-')
            {
                return Err(BAD_GATEWAY);
            }
            report["latest"] = json!(latest);
            report["variant"] = json!(variant);
            report["published"] = json!(date);
            if let Some(url) = answer["archive"].as_str()
                && file_for(url, c, &report).is_some()
                && html.contains(url)
            {
                archive = Some(url.to_owned());
                report["ticket"] = json!(random());
            }
        }
    }
    let receipt = Receipt {
        identity: c.identity.clone(),
        registered: c.firmware.clone(),
        driver: g.pkg.digest.clone(),
        report,
        archive,
    };
    save(a, s, g, c, &receipt)?;
    log(
        "tapo.firmware.checked",
        &format!(
            "{} result={} file={}",
            c.id,
            receipt.report["result"].as_str().unwrap_or_default(),
            receipt.archive.is_some()
        ),
    );
    Ok(Json(receipt.report))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    ticket: String,
    confirm: bool,
}

fn approved_file(a: &App, user: &Session, g: &Grant, c: &Camera, ticket: &str) -> Http<String> {
    check(a, user, g, c)?;
    let receipt = read(a, g, c)?.ok_or(STALE)?;
    if receipt.driver != g.pkg.digest || receipt.report["ticket"].as_str() != Some(ticket) {
        return Err(STALE);
    }
    file_for(receipt.archive.as_deref().ok_or(STALE)?, c, &receipt.report).ok_or(STALE)
}

// Limit retrieval to a complete, single-disk ZIP with one regular .bin
// at its root. Check both directory entries without unpacking data. These
// are format checks only and cannot authenticate an embedded device image.
fn binary_archive(bytes: &[u8]) -> bool {
    if bytes.len() <= 1024 || !bytes.starts_with(b"PK\x03\x04") {
        return false;
    }
    let end = &bytes[bytes.len() - 22..];
    if !end.starts_with(b"PK\x05\x06\0\0\0\0\x01\0\x01\0") || end[20..] != [0, 0] {
        return false;
    }
    let size =
        |raw: &[u8], start| u32::from_le_bytes(raw[start..start + 4].try_into().unwrap()) as usize;
    let short =
        |raw: &[u8], start| u16::from_le_bytes(raw[start..start + 2].try_into().unwrap()) as usize;
    let index = size(end, 16);
    if index > bytes.len() - 22 || index < 30 || size(end, 12) != bytes.len() - 22 - index {
        return false;
    }
    let entry = &bytes[index..bytes.len() - 22];
    if entry.len() < 46 || !entry.starts_with(b"PK\x01\x02") {
        return false;
    }
    let n = short(entry, 28);
    if !(5..=240).contains(&n)
        || 46 + n + short(entry, 30) + short(entry, 32) != entry.len()
        || size(entry, 42) != 0
        || short(entry, 34) != 0
        || !matches!(entry[41] >> 4, 0 | 8)
        || short(entry, 8) & !0x806 != 0
        || !matches!(short(entry, 10), 0 | 8)
        || entry[8..28] != bytes[6..26]
        || short(bytes, 26) != n
        || 30 + n + short(bytes, 28) + size(entry, 20) != index
        || size(entry, 20) == 0
        || !(1..=FILE_LIMIT * 2).contains(&size(entry, 24))
    {
        return false;
    }
    let name = &entry[46..46 + n];
    name == &bytes[30..30 + n]
        && name.ends_with(b".bin")
        && name[0] != b'.'
        && name
            .iter()
            .all(|v| v.is_ascii_alphanumeric() || b"_-.() ".contains(v))
}

// An attachment for the administrator. No extraction, host file, camera
// upload, downgrade or updater command is part of this operation.
pub async fn download(
    State(a): State<Shared>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<Download>,
) -> Http<Response> {
    let user = session(&a, &h)?;
    user.require_admin()?;
    let c = lookup(&a, &id)?;
    let g = a.host.grant(ID, Some(PERMISSION), Some(&id))?;
    if !input.confirm || g.pkg.manifest.id != ID || g.pkg.manifest.package_type != "driver" {
        return Err(FORBIDDEN);
    }
    let _permit = DOWNLOADS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let path = approved_file(&a, &user, &g, &c, &input.ticket)?;
    log(
        "tapo.download.request",
        &format!("{id} actor={}", user.actor()),
    );
    let result = timeout(Duration::from_secs(45), fetch(FILES, &path)).await;
    let bytes = match result {
        Ok(Ok(bytes)) if binary_archive(&bytes) => bytes,
        _ => {
            log("tapo.download.failed", &id);
            return Err(StatusCode::FAILED_DEPENDENCY);
        }
    };
    if approved_file(&a, &user, &g, &c, &input.ticket)? != path {
        return Err(STALE);
    }
    let digest = exports::digest(&bytes);
    log(
        "tapo.download.complete",
        &format!("{id} bytes={}", bytes.len()),
    );
    Response::builder()
        .header(header::CONTENT_TYPE, "application/zip")
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"tapo-firmware.zip\"",
        )
        .header("x-content-sha256", digest)
        .body(Body::from(bytes))
        .map_err(|_| ERROR)
}
