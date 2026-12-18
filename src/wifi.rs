//! An administrator reviews one network for one registered camera. The
//! passphrase exists only during the final request. Neither the controller,
//! a device reconnect nor a page refresh can replay that request.
use crate::*;
use host::tapo::wireless as tapo;
use tokio::time::timeout;

#[path = "wifi_onvif.rs"]
mod standard;

const TTL: Duration = Duration::from_secs(300);
const REVIEW_TTL: Duration = Duration::from_secs(90);
const STALE: StatusCode = StatusCode::CONFLICT;
const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Mirror {
    name: String,
    at: i64,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Fault {
    Identity,
    Account,
    Firmware,
    Unavailable,
    Unsupported,
    Unlisted,
    NoTls,
    Certificate,
    Interfaces,
    Profiles,
    Name,
    Invalid,
    Changed,
    Rejected,
    TapoAccess,
    TapoAccount,
    TapoPrivacy,
    TapoNetwork,
    TapoKey,
    TapoScan,
    TapoRefused,
}

pub(crate) type Outcome<T> = std::result::Result<T, Fault>;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Operation {
    Check,
    TapoScan {
        confirm: bool,
    },
    Trust {
        ticket: String,
        fingerprint: String,
        confirm: bool,
    },
    Scan {
        ticket: String,
    },
    Review {
        ticket: String,
        ssid: String,
    },
    Switch {
        ticket: String,
        review: String,
        ssid: String,
        passphrase: String,
        confirm: bool,
    },
    Verify {
        ticket: String,
    },
    Cancel {
        ticket: String,
    },
}
impl Operation {
    fn label(&self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::TapoScan { .. } => "tapo_scan",
            Self::Trust { .. } => "trust",
            Self::Scan { .. } => "scan",
            Self::Review { .. } => "review",
            Self::Switch { .. } => "switch",
            Self::Verify { .. } => "verify",
            Self::Cancel { .. } => "cancel",
        }
    }
}

// Explicit selection only. Reject controls and invisible text direction
// overrides so a nearby network cannot disguise the confirmation prompt.
pub(crate) fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len()<=32 && !name.chars().any(|v|v.is_control() ||
        matches!(v,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'))
}

fn valid_phrase(v: &str) -> bool {
    (8..=63).contains(&v.len()) && v.bytes().all(|b| (32..=126).contains(&b))
}

/// Check once more after the TLS handshake, immediately before dispatch.
/// A delayed connection may outlive the approval or administrator session.
pub(crate) struct Submission<'a> {
    user: &'a Session,
    reviewed: Instant,
    sent: &'a AtomicBool,
}
impl Submission<'_> {
    pub(crate) fn begin(&self) -> bool {
        self.user.valid()
            && self.reviewed.elapsed() < REVIEW_TTL
            && !self.sent.swap(true, Ordering::AcqRel)
    }
}

struct Review {
    token: String,
    target: String,
    started: Instant,
}

enum Link {
    Standard(standard::Radio),
    Tapo(tapo::Survey),
}

impl Link {
    fn current(&self) -> &str {
        match self {
            Self::Standard(r) => &r.current,
            Self::Tapo(r) => r.current(),
        }
    }
    fn accepts(&self, name: &str) -> bool {
        valid_name(name)
            && name != self.current()
            && match self {
                Self::Standard(_) => true,
                Self::Tapo(r) => r.contains(name),
            }
    }
}

enum Stage {
    Inspect(standard::Pin),
    Ready(Link, Option<Review>),
    Sent(Link, String),
}

struct Ticket {
    session: String,
    registered: [u8; 32],
    code: String,
    created: Instant,
    stage: Stage,
}

#[derive(Default)]
pub(crate) struct Pending {
    tickets: Mutex<HashMap<String, Ticket>>,
    active: Mutex<std::collections::HashSet<String>>,
}

impl Pending {
    pub(crate) fn expire(&self) {
        self.tickets
            .lock()
            .unwrap()
            .retain(|_, entry| entry.created.elapsed() < TTL);
    }
}

struct Working<'a>(&'a Pending, &'a str);
impl Drop for Working<'_> {
    fn drop(&mut self) {
        self.0.active.lock().unwrap().remove(self.1);
    }
}

struct Flow<'a> {
    app: &'a App,
    user: &'a Session,
    camera: &'a Camera,
    registration: [u8; 32],
}

fn binding(c: &Camera) -> std::result::Result<[u8; 32], StatusCode> {
    let data =
        serde_json::to_vec(&(&c.login, &c.identity, &c.model, &c.firmware)).map_err(|_| ERROR)?;
    Ok(openssl::sha::sha256(&data))
}

impl Flow<'_> {
    fn live(&self) -> std::result::Result<Camera, StatusCode> {
        if !self.user.valid() {
            return Err(DENIED);
        }
        let cam = lookup(self.app, &self.camera.id)?;
        if binding(&cam)? != self.registration || *self.app.revision.borrow() == 0 {
            return Err(STALE);
        }
        Ok(cam)
    }
    fn save(&self, stage: Stage, mut reply: Value) -> Reply {
        self.live()?;
        let code = random();
        reply["ticket"] = json!(code);
        let mut list = self.app.wifi.tickets.lock().unwrap();
        list.retain(|_, v| v.created.elapsed() < TTL);
        if list.len() >= 64 && !list.contains_key(&self.camera.id) {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        list.insert(
            self.camera.id.clone(),
            Ticket {
                session: self.user.id.clone(),
                registered: self.registration,
                code,
                created: Instant::now(),
                stage,
            },
        );
        Ok(Json(reply))
    }
    fn take(&self, code: &str) -> std::result::Result<Stage, StatusCode> {
        let mut list = self.app.wifi.tickets.lock().unwrap();
        list.retain(|_, v| v.created.elapsed() < TTL);
        let entry = list
            .get(&self.camera.id)
            .filter(|v| {
                v.code == code && v.session == self.user.id && v.registered == self.registration
            })
            .ok_or(STALE)?;
        if !self.user.valid() || entry.created.elapsed() >= TTL {
            return Err(STALE);
        }
        Ok(list.remove(&self.camera.id).ok_or(STALE)?.stage)
    }
    fn fault(&self, f: Fault) -> Reply {
        self.live()?;
        log(
            "wifi.stopped",
            &format!(
                "{} reason={}",
                self.camera.id,
                json!(f).as_str().unwrap_or("unknown")
            ),
        );
        let vendor = if matches!(
            f,
            Fault::Unsupported
                | Fault::Unlisted
                | Fault::NoTls
                | Fault::Interfaces
                | Fault::Profiles
        ) {
            tapo::availability(self.app, self.camera)
        } else {
            None
        };
        Ok(Json(
            json!({"state":"blocked","reason":f,"last":self.camera.wifi,"tapo":vendor}),
        ))
    }
    fn ready(&self, radio: standard::Radio, choices: Option<Vec<String>>) -> Reply {
        let data = json!({"state":"ready","current":radio.current,"canScan":radio.scans,"networks":choices,
                        "manual":true,"last":self.camera.wifi});
        self.save(Stage::Ready(Link::Standard(radio), None), data)
    }

    async fn run(&self, op: Operation, sent: &AtomicBool) -> Reply {
        let c = self.camera;
        let id = &c.id;
        let a = self.app;
        self.live()?;
        match op {
            Operation::Check => {
                a.wifi.tickets.lock().unwrap().remove(id);
                log("credential.use", &format!("{id} purpose=wifi_check"));
                match onvif::verify_firmware(c).await {
                    Ok(true) => (),
                    Ok(false) => return self.fault(Fault::Firmware),
                    Err(e) => {
                        return self.fault(match e {
                            onvif::Verification::Identity => Fault::Identity,
                            onvif::Verification::Credentials => Fault::Account,
                            onvif::Verification::Unavailable => Fault::Unavailable,
                        });
                    }
                }
                self.live()?;
                let pin = match standard::inspect(c).await {
                    Ok(pin) => pin,
                    Err(f) => return self.fault(f),
                };
                let data = json!({"state":"certificate","fingerprint":pin.digest,"last":c.wifi});
                self.save(Stage::Inspect(pin), data)
            }
            Operation::TapoScan { confirm } => {
                if !confirm {
                    return Err(FORBIDDEN);
                }
                a.wifi.tickets.lock().unwrap().remove(id);
                let survey = match tapo::scan(a, self.user, c).await {
                    Ok(v) => v,
                    Err(f) => return self.fault(f),
                };
                let data = json!({"state":"ready","current":survey.current(),"manual":false,"networks":survey.names(),"tapo":"survey","last":c.wifi});
                self.save(Stage::Ready(Link::Tapo(survey), None), data)
            }
            Operation::Trust {
                ticket,
                fingerprint,
                confirm,
            } => {
                if !confirm {
                    return Err(FORBIDDEN);
                }
                let Stage::Inspect(pin) = self.take(&ticket)? else {
                    return Err(STALE);
                };
                if pin.digest != fingerprint {
                    return Err(STALE);
                }
                log("credential.use", &format!("{id} purpose=wifi_read"));
                match pin.read(c).await {
                    Ok(radio) => self.ready(radio, None),
                    Err(f) => self.fault(f),
                }
            }
            Operation::Scan { ticket } => {
                let Stage::Ready(Link::Standard(radio), _) = self.take(&ticket)? else {
                    return Err(STALE);
                };
                if !radio.scans {
                    return Err(BAD);
                }
                log("credential.use", &format!("{id} purpose=wifi_scan"));
                match radio.scan(c).await {
                    Ok(list) => self.ready(radio, Some(list)),
                    Err(f) => self.fault(f),
                }
            }
            Operation::Review { ticket, ssid } => {
                let Stage::Ready(radio, _) = self.take(&ticket)? else {
                    return Err(STALE);
                };
                if !radio.accepts(&ssid) {
                    return Err(BAD);
                }
                let review = Review {
                    token: random(),
                    target: ssid,
                    started: Instant::now(),
                };
                let reply = json!({"state":"review","review":review.token,"ssid":review.target,"current":radio.current(),"camera":c.login.name});
                self.save(Stage::Ready(radio, Some(review)), reply)
            }
            Operation::Switch {
                ticket,
                review,
                ssid,
                passphrase,
                confirm,
            } => {
                if !confirm {
                    return Err(FORBIDDEN);
                }
                let Stage::Ready(radio, Some(intent)) = self.take(&ticket)? else {
                    return Err(STALE);
                };
                if intent.token != review
                    || intent.target != ssid
                    || intent.started.elapsed() >= REVIEW_TTL
                {
                    return Err(STALE);
                }
                if !valid_phrase(&passphrase) {
                    return Err(BAD);
                }
                log("credential.use", &format!("{id} purpose=wifi_switch"));
                let submission = Submission {
                    user: self.user,
                    reviewed: intent.started,
                    sent,
                };
                let outcome = match &radio {
                    Link::Standard(standard) => {
                        if let Err(f) = standard.recheck(c).await {
                            return self.fault(f);
                        }
                        let _lock = a.camera_ops.try_lock().map_err(|_| STALE)?;
                        let _idle = a.controls.reserve_idle(id)?;
                        self.live()?;
                        timeout(
                            Duration::from_secs(6),
                            standard.apply(c, &ssid, &passphrase, &submission),
                        )
                        .await
                        .unwrap_or(Err(Fault::Unavailable))
                    }
                    Link::Tapo(survey) => {
                        survey
                            .apply(a, self.user, c, &ssid, &passphrase, &submission)
                            .await
                    }
                };
                drop(passphrase);
                let state = match outcome {
                    Ok(false) => "sent",
                    Ok(true) => "reboot",
                    Err(f)
                        if !sent.load(Ordering::Acquire)
                            || matches!(
                                f,
                                Fault::Account | Fault::Rejected | Fault::TapoRefused
                            ) =>
                    {
                        return self.fault(f);
                    }
                    Err(_) => "unknown",
                };
                log("wifi.command", &format!("{id} result={state}"));
                let reply = json!({"state":state,"ssid":ssid});
                self.save(Stage::Sent(radio, ssid), reply)
            }
            Operation::Verify { ticket } => {
                let Stage::Sent(radio, target) = self.take(&ticket)? else {
                    return Err(STALE);
                };
                log("credential.use", &format!("{id} purpose=wifi_verify"));
                let reported = match &radio {
                    Link::Standard(standard) => standard.verify(c).await,
                    Link::Tapo(survey) => survey.verify(a, self.user, c).await,
                };
                if reported.as_ref().ok() == Some(&target) {
                    let _lock = a.camera_ops.try_lock().map_err(|_| STALE)?;
                    let mut cam = self.live()?;
                    cam.wifi = Some(Mirror {
                        name: target,
                        at: frames::now_ms(),
                    });
                    a.db.lock().unwrap().save(&cam).map_err(|_| ERROR)?;
                    log("wifi.verified", id);
                    return Ok(Json(json!({"state":"verified","last":cam.wifi})));
                }
                let response = match reported {
                    Ok(name) => json!({"state":"pending","current":name,"ssid":target}),
                    Err(Fault::Unavailable) => json!({"state":"pending","ssid":target}),
                    Err(f) => return self.fault(f),
                };
                self.save(Stage::Sent(radio, target), response)
            }
            Operation::Cancel { ticket } => {
                self.take(&ticket)?;
                Ok(Json(json!({"state":"closed"})))
            }
        }
    }
}

pub(crate) async fn handle(
    State(a): State<Shared>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(op): Json<Operation>,
) -> Reply {
    let user = session(&a, &h)?;
    user.require_admin()?;
    let cam = lookup(&a, &id)?;
    let registration = binding(&cam)?;
    let label = op.label();
    log(
        "wifi.request",
        &format!("{id} actor={} action={label}", user.actor()),
    );
    // Keep a confirmed, bounded attempt alive if the browser goes away.
    tokio::spawn(async move {
        {
            let mut set = a.wifi.active.lock().unwrap();
            if set.len() >= 4 {
                return Err(StatusCode::TOO_MANY_REQUESTS);
            }
            if !set.insert(id.clone()) {
                return Err(STALE);
            }
        }
        let _working = Working(&a.wifi, &id);
        let flow = Flow {
            app: &a,
            user: &user,
            camera: &cam,
            registration,
        };
        let sent = AtomicBool::new(false);
        let result = match timeout(Duration::from_secs(22), flow.run(op, &sent)).await {
            Ok(reply) => reply,
            Err(_) if sent.load(Ordering::Acquire) => Ok(Json(json!({"state":"unknown"}))),
            Err(_) => flow.fault(Fault::Unavailable),
        };
        if let Err(status) = result {
            log(
                "wifi.failed",
                &format!("{id} action={label} status={}", status.as_u16()),
            );
        }
        result
    })
    .await
    .map_err(|_| ERROR)?
}
