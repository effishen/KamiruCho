//! Assigned, administrator-only Tapo controls. Keep network credentials,
//! approved certificates and wire protocol state out of the worker.
mod firmware;
mod transport;
pub(crate) mod wireless;
use super::*;
pub use firmware::download;
pub(super) use firmware::retire_downloads;
use tokio::time::timeout;
use transport::{Channel, Fault};

pub const ID: &str = "effishen.tapo";
const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
const BAD_GATEWAY: StatusCode = StatusCode::BAD_GATEWAY;
const STALE: StatusCode = StatusCode::PRECONDITION_FAILED;
static REQUESTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

#[derive(Default)]
pub struct Engine {
    pages: firmware::Pages,
    devices: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Option<Instant>>>>>,
    blocked: Mutex<HashMap<String, Automatic>>,
}
#[derive(Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Automatic {
    tracking: bool,
    privacy: bool,
}
impl Engine {
    pub(super) fn forget_camera(&self, id: &str) {
        self.blocked.lock().unwrap().remove(id);
        self.devices.lock().unwrap().remove(id);
    }
    fn remember(&self, id: &str, auto: Automatic) {
        let mut map = self.blocked.lock().unwrap();
        if auto.tracking || auto.privacy {
            map.insert(id.into(), auto);
        } else {
            map.remove(id);
        }
    }
    pub(super) fn restore(&self, db: &store::Store, cameras: &[String]) -> Result<()> {
        let mut map = HashMap::new();
        for id in cameras {
            if let Some(raw) = db.unseal(&key(id))? {
                let trust: Trust = serde_json::from_slice(&raw)?;
                if trust.auto.tracking || trust.auto.privacy {
                    map.insert(id.clone(), trust.auto);
                }
            }
        }
        *self.blocked.lock().unwrap() = map;
        Ok(())
    }
}
pub(crate) fn automatic(a: &App, id: &str) -> bool {
    if !a.host.tapo.blocked.lock().unwrap().contains_key(id) {
        return false;
    }
    a.host
        .slots
        .lock()
        .unwrap()
        .get(ID)
        .is_some_and(|s| s.worker.is_some() && s.install.selection.cameras.iter().any(|v| v == id))
}
pub(crate) fn observed(a: &App) -> Vec<String> {
    a.host
        .tapo
        .blocked
        .lock()
        .unwrap()
        .keys()
        .cloned()
        .collect()
}
fn note(a: &App, g: &Grant, c: &Camera, settings: &Value) -> std::result::Result<(), StatusCode> {
    // An omitted field cannot clear an observed physical movement conflict.
    let db = a.db.lock().unwrap();
    if !g.valid(a) {
        return Err(CONFLICT);
    }
    let name = key(&c.id);
    let raw = db.unseal(&name).map_err(|_| ERROR)?.ok_or(STALE)?;
    let mut trust: Trust = serde_json::from_slice(&raw).map_err(|_| ERROR)?;
    let old = trust.auto;
    if let Some(v) = settings["tracking"].as_str() {
        trust.auto.tracking = v == "on";
    }
    if let Some(v) = settings["privacy"].as_str() {
        trust.auto.privacy = v == "on";
    }
    if old != trust.auto {
        db.seal(&name, &serde_json::to_vec(&trust).map_err(|_| ERROR)?)
            .map_err(|_| ERROR)?;
    }
    a.host.tapo.remember(&c.id, trust.auto);
    Ok(())
}
fn key(id: &str) -> String {
    format!("tapo.identity.{id}")
}
const PAUSE: i64 = 15 * 60;
#[derive(Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    #[default]
    Unchecked,
    Type3,
    Verified,
    Unknown,
    Tpap,
    Unsupported,
    Paused,
    Challenge,
    Denied,
}
#[derive(Default, Serialize, Deserialize)]
struct Access {
    firmware: String,
    mode: Mode,
    checked: i64,
    next: i64,
}
impl Access {
    fn mode(&self, c: &Camera) -> Mode {
        if self.firmware == c.firmware {
            self.mode
        } else {
            Mode::Unchecked
        }
    }
    fn remaining(&self) -> i64 {
        self.next
            .saturating_sub(frames::now_ms() / 1000)
            .clamp(0, PAUSE)
    }
}
#[derive(Serialize, Deserialize)]
struct Trust {
    #[serde(default)]
    auto: Automatic,
    #[serde(default)]
    access: Access,
    identity: String,
    hash: String,
}
fn trusted(a: &App, c: &Camera) -> Result<Option<Trust>> {
    let Some(raw) = a.db.lock().unwrap().unseal(&key(&c.id))? else {
        return Ok(None);
    };
    let pin: Trust = serde_json::from_slice(&raw)?;
    if pin.identity != c.identity
        || pin.hash.len() != 64
        || !pin.hash.bytes().all(|v| v.is_ascii_hexdigit())
    {
        return err("identity");
    }
    Ok(Some(pin))
}
fn record_access(
    a: &App,
    g: &Grant,
    c: &Camera,
    pin: &str,
    mode: Mode,
    delay: bool,
) -> std::result::Result<(), StatusCode> {
    let db = a.db.lock().unwrap();
    if !g.valid(a) {
        return Err(CONFLICT);
    }
    let name = key(&c.id);
    let raw = db.unseal(&name).map_err(|_| ERROR)?.ok_or(STALE)?;
    let mut trust: Trust = serde_json::from_slice(&raw).map_err(|_| ERROR)?;
    if trust.hash != pin || trust.identity != c.identity {
        return Err(STALE);
    }
    let now = frames::now_ms() / 1000;
    trust.access = Access {
        firmware: c.firmware.clone(),
        mode,
        checked: now,
        next: if delay {
            now + PAUSE
        } else {
            trust.access.next
        },
    };
    db.seal(&name, &serde_json::to_vec(&trust).map_err(|_| ERROR)?)
        .map_err(|_| ERROR)?;
    Ok(())
}
pub(super) fn prune(db: &store::Store, keep: &[String]) -> Result<()> {
    let mut query = db
        .db
        .prepare("SELECT k FROM vault WHERE k GLOB 'tapo.identity.*' OR k GLOB 'tapo.release.*'")?;
    let keys = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for k in keys {
        if !keep.iter().any(|id| key(id) == k || firmware::key(id) == k) {
            db.db.execute("DELETE FROM vault WHERE k=?1", [k])?;
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum Operation {
    Status,
    Firmware {
        confirm: bool,
    },
    Probe,
    Inspect,
    Compatibility,
    Trust {
        fingerprint: String,
    },
    Forget {
        fingerprint: String,
    },
    Read,
    Write {
        field: String,
        previous: String,
        value: String,
        confirm: bool,
    },
}
fn check(a: &App, user: &Session, g: &Grant, c: &Camera) -> std::result::Result<(), StatusCode> {
    if !user.valid() {
        return Err(DENIED);
    }
    if !g.valid(a) || a.host.closing.load(Ordering::Acquire) {
        return Err(CONFLICT);
    }
    let current = lookup(a, &c.id)?;
    if current.login != c.login || current.identity != c.identity || current.firmware != c.firmware
    {
        return Err(CONFLICT);
    }
    Ok(())
}
fn failed(c: &Camera, fault: Fault, cooldown: &mut Option<Instant>) -> StatusCode {
    let (code, label) = match fault {
        Fault::Certificate => (STALE, "certificate"),
        Fault::Account | Fault::Challenge => {
            *cooldown = Some(Instant::now() + Duration::from_secs(PAUSE as u64));
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                if matches!(fault, Fault::Account) {
                    "account"
                } else {
                    "challenge"
                },
            )
        }
        Fault::NewProtocol => (StatusCode::NOT_IMPLEMENTED, "login_protocol"),
        Fault::Network => (BAD_GATEWAY, "connection"),
        Fault::Rejected => (StatusCode::NOT_IMPLEMENTED, "refused"),
        Fault::Protocol => (StatusCode::NOT_IMPLEMENTED, "protocol"),
    };
    log("tapo.exchange.failed", &format!("{} reason={label}", c.id));
    code
}
fn exchange_error(
    a: &App,
    g: &Grant,
    c: &Camera,
    pin: &str,
    fault: Fault,
    cooldown: &mut Option<Instant>,
) -> StatusCode {
    let code = failed(c, fault, cooldown);
    let state = match fault {
        Fault::Account => Mode::Denied,
        Fault::Challenge => Mode::Challenge,
        Fault::NewProtocol => Mode::Unsupported,
        _ => return code,
    };
    match record_access(a, g, c, pin, state, true) {
        Ok(()) => code,
        Err(status) => status,
    }
}

fn payload(c: &Camera, op: &str) -> Value {
    json!({"op":op,"camera":c.id,"model":c.model,"firmware":c.firmware})
}
async fn run(a: &App, s: &Session, c: &Camera, op: Operation, replay: Option<&str>) -> Reply {
    let id = &c.id;
    let g = a.host.grant(ID, Some("tapo.read"), Some(id))?;
    if g.pkg.manifest.id != ID || g.pkg.manifest.package_type != "driver" {
        return Err(FORBIDDEN);
    }
    let writable = g.selection.config["allowChanges"] == true
        && g.pkg
            .manifest
            .capabilities
            .iter()
            .any(|cap| cap == "tapo.control");
    if let Operation::Write {
        field,
        previous,
        value,
        confirm,
    } = &op
    {
        if !*confirm || !writable || field == "privacy" {
            return Err(FORBIDDEN);
        }
        if !transport::valid(field, value)
            || !transport::valid(field, previous)
            || value == previous
        {
            return Err(BAD);
        }
    }
    let profile = g.call(a, payload(c, "profile")).await?;
    if let Operation::Firmware { confirm } = op {
        if !confirm || !firmware::available(&g, c, &profile) {
            return Err(FORBIDDEN);
        }
        return firmware::compare(a, s, &g, c).await;
    }
    if matches!(op, Operation::Status | Operation::Probe) {
        let probe = matches!(op, Operation::Probe);
        let _permit = if probe {
            Some(
                REQUESTS
                    .try_acquire()
                    .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?,
            )
        } else {
            None
        };
        let sources = if probe {
            if profile["supported"] != true
                || !g
                    .pkg
                    .manifest
                    .capabilities
                    .iter()
                    .any(|cap| cap == "camera.status")
            {
                return Err(FORBIDDEN);
            }
            log("credential.use", &format!("{id} purpose=tapo_profiles"));
            onvif::verify(c).await.map_err(|_| BAD_GATEWAY)?;
            check(a, s, &g, c)?;
            let mut samples = a.streams.sample(c);
            let mut tick = 0;
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                check(a, s, &g, c)?;
                tick += 1;
                let report = samples
                    .iter_mut()
                    .map(media::Sample::report)
                    .collect::<Vec<_>>();
                if tick >= 32 || (tick >= 12 && report.iter().all(|v| v["fresh"] == true)) {
                    break report;
                }
            }
        } else {
            a.streams
                .metrics(std::slice::from_ref(c))
                .iter()
                .filter(|v| v["viewers"].as_u64().is_some_and(|n| n > 0))
                .map(|v| {
                    json!({"profile":v["profile"],"codec":v["codec"],"ageMs":v["ageMs"],
                    "bitrateKbps":v["bitrateKbps"],"audio":!v["avDeltaMs"].is_null()})
                })
                .collect()
        };
        let assessment = if profile["supported"] == true {
            let mut request = payload(c, "assess");
            request["sources"] = json!(
                sources
                    .iter()
                    .filter(|v| v["fresh"] != false)
                    .collect::<Vec<_>>()
            );
            g.call(a, request).await?
        } else {
            Value::Null
        };
        check(a, s, &g, c)?;
        let trust = trusted(a, c).map_err(|_| ERROR)?;
        let pin = trust.as_ref().map(|t| &t.hash);
        let access = trust.as_ref().map(|v| &v.access);
        let mode = access.map(|v| v.mode(c)).unwrap_or_default();
        let checked = access
            .filter(|_| mode != Mode::Unchecked)
            .map_or(0, |v| v.checked);
        let remaining = access.map_or(0, Access::remaining);
        if probe {
            log("tapo.profiles.checked", id);
        }
        let releases = firmware::available(&g, c, &profile);
        let last = if releases {
            firmware::last(a, &g, c)?
        } else {
            Value::Null
        };
        check(a, s, &g, c)?;
        return Ok(Json(
            json!({"releases":releases, "lastRelease":last, "advice":assessment["advice"],"dailyGB":assessment["dailyGB"],"probed":probe,"supported":profile["supported"]==true,"variant":profile["variant"],
            "quality":profile["quality"],"version":profile["version"],"fingerprint":pin,"weeklyGB":assessment["weeklyGB"],
            "access":mode, "checkedAt":checked, "nextCheck":remaining,
            "wifi":g.selection.config["allowWifi"]==true && g.pkg.manifest.capabilities.iter().any(|cap|cap=="tapo.wifi"),
            "writable":writable&&profile["variant"]!="TC70","sources":sources,"automatic":automatic(a,id)}),
        ));
    }
    let _permit = REQUESTS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let entry = a
        .host
        .tapo
        .devices
        .lock()
        .unwrap()
        .entry(id.clone())
        .or_default()
        .clone();
    let mut cooldown = entry.try_lock().map_err(|_| CONFLICT)?;
    // A competing request may have changed trust or recorded a refusal
    // while this request was waiting for the worker's profile.
    check(a, s, &g, c)?;
    let trust = trusted(a, c).map_err(|_| ERROR)?;
    let pin = trust.as_ref().map(|t| t.hash.clone());
    let access = trust.map(|v| v.access).unwrap_or_default();
    let mode = access.mode(c);
    if let Operation::Forget { fingerprint } = op {
        let _hold = a.host.operations.try_lock().map_err(|_| CONFLICT)?;
        check(a, s, &g, c)?;
        if pin.as_ref() != Some(&fingerprint) {
            return Err(STALE);
        }
        a.db.lock()
            .unwrap()
            .db
            .execute("DELETE FROM vault WHERE k=?1", [key(id)])
            .map_err(|_| ERROR)?;
        a.host.tapo.blocked.lock().unwrap().remove(id);
        log("tapo.certificate.forgotten", id);
        return Ok(Json(json!({})));
    }
    if profile["supported"] != true {
        return Err(StatusCode::NOT_IMPLEMENTED);
    }
    let discover = matches!(op, Operation::Compatibility);
    let exchange = discover || matches!(op, Operation::Read | Operation::Write { .. });
    if exchange && pin.is_none() {
        return Err(STALE);
    }
    if exchange && cooldown.is_some_and(|t| t > Instant::now()) {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    if exchange
        && access.remaining() > 0
        && (discover || !matches!(mode, Mode::Type3 | Mode::Verified))
    {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    if exchange
        && !discover
        && (!matches!(mode, Mode::Type3 | Mode::Verified)
            || matches!(op, Operation::Write { .. }) && mode != Mode::Verified)
    {
        return Err(StatusCode::PRECONDITION_REQUIRED);
    }
    log("credential.use", &format!("{id} purpose=tapo_identity"));
    if !onvif::verify_firmware(c).await.map_err(|_| BAD_GATEWAY)? {
        log("tapo.firmware.changed", id);
        return Err(StatusCode::UPGRADE_REQUIRED);
    }
    check(a, s, &g, c)?;
    if !exchange {
        let (hash, tls) = transport::inspect(c).await.map_err(|_| BAD_GATEWAY)?;
        check(a, s, &g, c)?;
        if let Operation::Trust { fingerprint } = op {
            let _hold = a.host.operations.try_lock().map_err(|_| CONFLICT)?;
            check(a, s, &g, c)?;
            if pin.is_some() || hash != fingerprint {
                return Err(STALE);
            }
            let value = serde_json::to_vec(&Trust {
                auto: Automatic::default(),
                access: Access::default(),
                identity: c.identity.clone(),
                hash: hash.clone(),
            })
            .map_err(|_| ERROR)?;
            a.db.lock()
                .unwrap()
                .seal(&key(id), &value)
                .map_err(|_| ERROR)?;
            a.host.tapo.remember(id, Automatic::default());
            log("tapo.certificate.trusted", id);
        }
        return Ok(Json(json!({"fingerprint":hash,"protocol":tls})));
    }
    let pin = pin.ok_or(STALE)?;
    if trusted(a, c).map_err(|_| ERROR)?.map(|t| t.hash).as_ref() != Some(&pin) {
        return Err(STALE);
    }
    if discover {
        // A cancelled check must not trigger another probe on page reload.
        record_access(a, &g, c, &pin, Mode::Unknown, true)?;
        let mode = transport::discover(c, &pin)
            .await
            .map_err(|e| failed(c, e, &mut cooldown))?;
        check(a, s, &g, c)?;
        record_access(a, &g, c, &pin, mode, true)?;
        log(
            "tapo.compatibility",
            &format!("{id} result={}", json!(mode).as_str().unwrap_or("unknown")),
        );
        return Ok(Json(json!({"access":mode})));
    }
    log("credential.use", &format!("{id} purpose=tapo_local"));
    let mut on_fault = |fault| exchange_error(a, &g, c, &pin, fault, &mut cooldown);
    let mut channel = Channel::open(c, &pin).await.map_err(&mut on_fault)?;
    check(a, s, &g, c)?;
    let privacy_only = profile["variant"] == "TC70";
    let mut values = channel
        .read(c, &pin, privacy_only)
        .await
        .map_err(&mut on_fault)?;
    check(a, s, &g, c)?;
    note(a, &g, c, &values)?;
    if mode != Mode::Verified {
        record_access(a, &g, c, &pin, Mode::Verified, false)?;
    }
    if let Operation::Write {
        field,
        previous,
        value,
        ..
    } = op
    {
        if privacy_only || values[&field] != previous || values["privacy"] != "off" {
            return Err(CONFLICT);
        }
        let mut req = payload(c, "plan");
        req["values"] = values;
        req["field"] = json!(field);
        req["previous"] = json!(previous);
        req["value"] = json!(value);
        let plan = g.call(a, req).await?;
        if plan["field"] != field || plan["value"] != value {
            return Err(FORBIDDEN);
        }
        let _cam = a.camera_ops.try_lock().map_err(|_| CONFLICT)?;
        let _ext = a.host.operations.try_lock().map_err(|_| CONFLICT)?;
        let _head = a.controls.reserve_idle(id)?;
        check(a, s, &g, c)?;
        if trusted(a, c).map_err(|_| ERROR)?.map(|t| t.hash).as_ref() != Some(&pin) {
            return Err(STALE);
        }
        preferences::intend(a, c, &format!("tapo.{field}"), json!(value), replay)?;
        log("tapo.setting.request", &format!("{id} field={field}"));
        if field == "tracking" && value == "on" {
            note(a, &g, c, &json!({"tracking":"on"}))?;
        }
        channel
            .write(c, &pin, &field, &value)
            .await
            .map_err(&mut on_fault)?;
        values = channel
            .read(c, &pin, privacy_only)
            .await
            .map_err(on_fault)?;
        check(a, s, &g, c)?;
        note(a, &g, c, &values)?;
        if values[&field] != value {
            return Err(BAD_GATEWAY);
        }
        log("tapo.setting.verified", &format!("{id} field={field}"));
    }
    let mut req = payload(c, "review");
    req["values"] = values.clone();
    let reviewed = g.call(a, req).await?;
    check(a, s, &g, c)?;
    if reviewed["values"] != values {
        return Err(BAD_GATEWAY);
    }
    preferences::observe(a, c, "tapo.", &values)?;
    let editable = if writable && values["privacy"] == "off" {
        &reviewed["editable"]
    } else {
        &json!([])
    };
    log("tapo.settings.read", id);
    Ok(Json(json!({"values":values,"editable":editable})))
}

pub(crate) async fn restore_setting(
    a: &App,
    s: &Session,
    c: &Camera,
    field: &str,
    desired: &Value,
    revision: &str,
) -> std::result::Result<(), StatusCode> {
    if field == "privacy" {
        return Err(FORBIDDEN);
    }
    let profile = run(a, s, c, Operation::Status, None).await?.0;
    if profile["writable"] != true {
        return Err(FORBIDDEN);
    }
    if profile["access"] != "verified" {
        return Err(STALE);
    }
    let report = run(a, s, c, Operation::Read, None).await?.0;
    let current = report["values"][field]
        .as_str()
        .ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    let wanted = desired.as_str().ok_or(BAD)?;
    if current != wanted {
        if report["values"]["privacy"] != "off" {
            return Err(CONFLICT);
        }
        let _ = run(
            a,
            s,
            c,
            Operation::Write {
                field: field.into(),
                previous: current.into(),
                value: wanted.into(),
                confirm: true,
            },
            Some(revision),
        )
        .await?;
    }
    Ok(())
}

pub async fn handle(
    State(a): State<Shared>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(op): Json<Operation>,
) -> Reply {
    let s = session(&a, &h)?;
    s.require_admin()?;
    let c = lookup(&a, &id)?;
    let label = match op {
        Operation::Status => "profile",
        Operation::Probe => "probe",
        Operation::Firmware { .. } => "firmware",
        Operation::Inspect => "inspect",
        Operation::Compatibility => "compatibility",
        Operation::Trust { .. } => "trust",
        Operation::Forget { .. } => "forget",
        Operation::Read => "read",
        Operation::Write { .. } => "write",
    };
    log(
        "tapo.request",
        &format!("{id} actor={} action={label}", s.actor()),
    );
    // Finish verification even if the browser closes after confirmation.
    tokio::spawn(async move {
        let limit = if matches!(op, Operation::Firmware { .. }) {
            22
        } else {
            12
        };
        let result = timeout(Duration::from_secs(limit), run(&a, &s, &c, op, None))
            .await
            .unwrap_or(Err(StatusCode::GATEWAY_TIMEOUT));
        if let Err(code) = &result {
            log(
                "tapo.failed",
                &format!("{id} action={label} status={}", code.as_u16()),
            );
        }
        result
    })
    .await
    .map_err(|_| ERROR)?
}
