//! The owner's intended values are independent of the last device report.
//! Neither discovering a device nor reading its factory defaults adopts them.
use crate::*;
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
struct Entry {
    desired: Value,
    observed: Option<Value>,
    checked: Option<i64>,
    state: String,
    revision: String,
}

#[derive(Serialize, Deserialize)]
struct Profile {
    identity: String,
    model: String,
    fields: BTreeMap<String, Entry>,
}

fn key(id: &str) -> String {
    format!("camera.preferences.{id}")
}

fn read(db: &store::Store, c: &Camera) -> Result<Profile> {
    let Some(raw) = db.unseal(&key(&c.id))? else {
        return Ok(Profile {
            identity: c.identity.clone(),
            model: c.model.clone(),
            fields: BTreeMap::new(),
        });
    };
    let p: Profile = serde_json::from_slice(&raw)?;
    if p.identity != c.identity || p.model != c.model {
        return err("camera identity");
    }
    Ok(p)
}

fn save(db: &store::Store, c: &Camera, p: &Profile) -> Result<()> {
    db.seal(&key(&c.id), &serde_json::to_vec(p)?)
}

fn current(db: &store::Store, c: &Camera) -> std::result::Result<Profile, StatusCode> {
    if !db.cameras().map_err(|_| ERROR)?.iter().any(|v| {
        v.id == c.id
            && v.login == c.login
            && v.identity == c.identity
            && v.model == c.model
            && v.firmware == c.firmware
    }) {
        return Err(StatusCode::CONFLICT);
    }
    read(db, c).map_err(|_| ERROR)
}

// Called only with validated fields, after checking device and administrator
// authority. Replays compare the revision immediately before each write.
pub fn intend(
    a: &App,
    c: &Camera,
    field: &str,
    value: Value,
    replay: Option<&str>,
) -> std::result::Result<(), StatusCode> {
    let db = a.db.lock().unwrap();
    let mut p = current(&db, c)?;
    let revision = if let Some(token) = replay {
        if !p
            .fields
            .get(field)
            .is_some_and(|v| v.revision == token && v.desired == value)
        {
            return Err(StatusCode::CONFLICT);
        }
        token.to_owned()
    } else {
        random()
    };
    p.fields.insert(
        field.into(),
        Entry {
            desired: value,
            observed: None,
            checked: None,
            state: "pending".into(),
            revision,
        },
    );
    save(&db, c, &p).map_err(|_| ERROR)?;
    log(
        "camera.preference.saved",
        &format!("{} field={field}", c.id),
    );
    Ok(())
}

pub fn observe(
    a: &App,
    c: &Camera,
    source: &str,
    values: &Value,
) -> std::result::Result<(), StatusCode> {
    let db = a.db.lock().unwrap();
    let mut p = current(&db, c)?;
    let mut updated = false;
    for (key, entry) in &mut p.fields {
        let Some(field) = key.strip_prefix(source) else {
            continue;
        };
        entry.observed = values.get(field).filter(|v| !v.is_null()).cloned();
        entry.checked = Some(frames::now_ms());
        entry.state = match &entry.observed {
            None => "unavailable",
            Some(v) if v == &entry.desired => "synced",
            _ => "different",
        }
        .into();
        updated = true;
    }
    if updated {
        save(&db, c, &p).map_err(|_| ERROR)?
    }
    Ok(())
}

// On removal retain settings, never the camera credentials, endpoints, PTZ
// tokens, certificate trust or a user's live/control permissions.
#[derive(Serialize, Deserialize)]
struct Detached {
    identity: String,
    model: String,
    name: String,
    positions: Vec<controls::Position>,
    orientation: Orientation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wifi: Option<wifi::Mirror>,
    excluded: bool,
}
fn detached(id: &str) -> String {
    format!("camera.detached.{id}")
}
pub fn remember(a: &App, c: &Camera) -> Result<()> {
    let excluded = a.host.excluded(&c.id);
    let p = Detached {
        identity: c.identity.clone(),
        model: c.model.clone(),
        name: c.login.name.clone(),
        positions: c.positions.clone(),
        orientation: c.orientation,
        wifi: c.wifi.clone(),
        excluded,
    };
    a.db.lock()
        .unwrap()
        .seal(&detached(&c.id), &serde_json::to_vec(&p)?)
}

pub fn recognize(db: &store::Store, c: &mut Camera) -> Result<Option<bool>> {
    let mut found = None;
    for (id, _) in db.removed()? {
        let Some(raw) = db.unseal(&detached(&id))? else {
            continue;
        };
        let p: Detached = serde_json::from_slice(&raw)?;
        if p.identity != c.identity {
            continue;
        }
        if found.is_some() || p.model != c.model || p.model.trim().is_empty() {
            return err("ambiguous device");
        }
        c.id = id;
        c.positions = p.positions;
        c.orientation = p.orientation;
        c.wifi = p.wifi;
        c.login.name = p.name;
        found = Some(p.excluded);
    }
    Ok(found)
}

// A corrupt or mismatched profile must fail preflight before a restart,
// including settings for a camera that is currently detached.
pub fn check(db: &store::Store) -> Result<()> {
    for c in db.cameras()? {
        read(db, &c)?;
    }
    for (id, _) in db.removed()? {
        let Some(bytes) = db.unseal(&detached(&id))? else {
            continue;
        };
        let detached: Detached = serde_json::from_slice(&bytes)?;
        if let Some(raw) = db.unseal(&key(&id))? {
            let profile: Profile = serde_json::from_slice(&raw)?;
            if profile.identity != detached.identity || profile.model != detached.model {
                return err("detached camera identity");
            }
        }
    }
    Ok(())
}

pub fn rejoined(db: &store::Store, id: &str) -> Result<()> {
    db.db.execute(
        "DELETE FROM vault WHERE k IN (?1,?2)",
        [detached(id), format!("former.{id}")],
    )?;
    Ok(())
}

fn summary(a: &App, c: &Camera) -> Reply {
    let db = a.db.lock().unwrap();
    Ok(Json(json!({"fields":current(&db,c)?.fields})))
}

pub async fn reapply(a: &Shared, s: &Session, c: &Camera) -> Reply {
    let fields = current(&a.db.lock().unwrap(), c)?.fields;
    for (name, entry) in &fields {
        let rev = &entry.revision;
        let attempt = async {
            if !s.valid() {
                return Err(DENIED);
            }
            if let Some(field) = name.strip_prefix("image.") {
                onvif::imaging::restore(a, s, c, field, &entry.desired, rev).await
            } else if let Some(field) = name.strip_prefix("tapo.") {
                host::tapo::restore_setting(a, s, c, field, &entry.desired, rev).await
            } else {
                Err(BAD)
            }
        };
        let status = tokio::time::timeout(Duration::from_secs(20), attempt)
            .await
            .unwrap_or(Err(StatusCode::GATEWAY_TIMEOUT));
        if let Err(code) = status {
            let db = a.db.lock().unwrap();
            let mut p = current(&db, c)?;
            if let Some(value) = p.fields.get_mut(name)
                && value.revision == *rev
            {
                let state = match code {
                    StatusCode::TOO_MANY_REQUESTS => "busy",
                    StatusCode::PRECONDITION_FAILED | StatusCode::PRECONDITION_REQUIRED => "trust",
                    StatusCode::UNPROCESSABLE_ENTITY | StatusCode::BAD_REQUEST => "unsupported",
                    StatusCode::SERVICE_UNAVAILABLE | StatusCode::FORBIDDEN => "permission",
                    StatusCode::CONFLICT => "changed",
                    StatusCode::UNAUTHORIZED => "access",
                    StatusCode::UPGRADE_REQUIRED => "changed",
                    _ => "unconfirmed",
                };
                value.state = state.into();
                if name.starts_with("tapo.") {
                    // A single failed exchange stops the batch. Never leave the
                    // other settings looking verified against pre-reset values.
                    for (key, skipped) in &mut p.fields {
                        if key.starts_with("tapo.")
                            && key > name
                            && fields
                                .get(key)
                                .is_some_and(|old| old.revision == skipped.revision)
                            && (skipped.state == "pending"
                                || skipped.checked == fields[key].checked)
                        {
                            skipped.state = "deferred".into();
                        }
                    }
                }
                save(&db, c, &p).map_err(|_| ERROR)?;
            }
            log(
                "camera.preference.deferred",
                &format!("{} field={name} status={}", c.id, code.as_u16()),
            );
            // One failed proprietary exchange may start a device lockout.
            if name.starts_with("tapo.") {
                break;
            }
        } else {
            log(
                "camera.preference.verified",
                &format!("{} field={name}", c.id),
            );
        }
    }
    summary(a, c)
}

// Registration is complete before any optional driver I/O. A stale or
// unavailable setting cannot prevent the normal stream from coming back.
pub fn on_return(a: &Shared, s: &Session, c: &Camera) -> std::result::Result<usize, StatusCode> {
    let n = {
        let db = a.db.lock().unwrap();
        let mut p = current(&db, c)?;
        if p.fields.is_empty() {
            return Ok(0);
        }
        for v in p.fields.values_mut() {
            v.observed = None;
            v.checked = None;
            v.state = "pending".into();
            v.revision = random();
        }
        save(&db, c, &p).map_err(|_| ERROR)?;
        p.fields.len()
    };
    let (a, s, c) = (a.clone(), s.clone(), c.clone());
    tokio::spawn(async move {
        if reapply(&a, &s, &c).await.is_err() {
            log("camera.preference.paused", &c.id)
        }
        a.notify();
    });
    Ok(n)
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum Action {
    Status,
    Restore,
    Forget { field: String, revision: String },
}
pub async fn handle(
    State(a): State<Shared>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(action): Json<Action>,
) -> Reply {
    let s = session(&a, &h)?;
    s.require_admin()?;
    let c = lookup(&a, &id)?;
    match action {
        Action::Status => summary(&a, &c),
        Action::Restore => tokio::spawn(async move { reapply(&a, &s, &c).await })
            .await
            .map_err(|_| ERROR)?,
        Action::Forget { field, revision } => {
            let _lock = a.camera_ops.lock().await;
            {
                let db = a.db.lock().unwrap();
                let mut p = current(&db, &c)?;
                if p.fields
                    .remove(&field)
                    .is_none_or(|v| v.revision != revision)
                {
                    return Err(StatusCode::CONFLICT);
                }
                save(&db, &c, &p).map_err(|_| ERROR)?;
            }
            log("camera.preference.removed", &format!("{id} field={field}"));
            summary(&a, &c)
        }
    }
}
