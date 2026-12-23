//! Local session and credential changes. A rotated credential supersedes bootstrap.
use crate::*;
use rusqlite::OptionalExtension;

pub const KEY: &str = "auth.admin.v2";
pub fn admin_hash(a: &App, db: &store::Store) -> std::result::Result<String, StatusCode> {
    let current: Option<String> = db
        .db
        .query_row("SELECT v FROM settings WHERE k=?1", [KEY], |r| r.get(0))
        .optional()
        .map_err(|_| ERROR)?;
    Ok(current.unwrap_or_else(|| a.hash.clone()))
}
impl Session {
    pub fn actor(&self) -> String {
        if self.admin() {
            "admin".into()
        } else if self.id.starts_with("external:") {
            format!("external-{}", &exports::digest(self.id.as_bytes())[..12])
        } else {
            format!("viewer-{}", &exports::digest(self.name.as_bytes())[..12])
        }
    }
}
pub async fn list(State(a): State<Shared>, h: HeaderMap) -> Reply {
    let s = session(&a, &h)?;
    let now = Instant::now();
    let sessions:Vec<_>=a.sessions.lock().unwrap().values()
        .filter(|other|other.name==s.name && other.valid())
        .map(|other|json!({"id":other.id,"current":other.id==s.id,"remaining":other.until.map(|t| t.saturating_duration_since(now).as_secs())})).collect();
    Ok(Json(json!({"sessions":sessions})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    revoke: Option<String>,
    current: Option<String>,
    next: Option<String>,
}
pub async fn change(State(a): State<Shared>, h: HeaderMap, Json(mut input): Json<Change>) -> Reply {
    let s = session(&a, &h)?;
    if let Some(id) = input.revoke {
        let mut found = false;
        a.sessions.lock().unwrap().retain(|_, other| {
            if other.name == s.name && other.id == id && s.id != id {
                other.alive.store(false, Ordering::Release);
                found = true;
                return false;
            }
            true
        });
        if !found {
            return Err(BAD);
        }
        a.controls.stop(Some(&id)).await;
        log("session.revoked", &s.actor());
        return Ok(Json(json!({})));
    }
    let current = input.current.take().ok_or(BAD)?;
    let next = input.next.take().ok_or(BAD)?;
    if current == next || !(12..=256).contains(&next.len()) || current.len() > 256 {
        return Err(BAD);
    }
    let ticket = attempt(&a)?;
    let hash = |db: &store::Store| {
        if s.admin() {
            admin_hash(&a, db)
        } else {
            db.login_record(&s.name).map(|r| r.0).map_err(|_| DENIED)
        }
    };
    let original = hash(&a.db.lock().unwrap())?;
    let expected = original.clone();
    let new = tokio::task::spawn_blocking(move || {
        if !PasswordHash::new(&expected).is_ok_and(|stored| {
            Argon2::default()
                .verify_password(current.as_bytes(), &stored)
                .is_ok()
        }) {
            return Err(StatusCode::FORBIDDEN);
        }
        Argon2::default()
            .hash_password(next.as_bytes(), &SaltString::generate(&mut OsRng))
            .map(|h| h.to_string())
            .map_err(|_| ERROR)
    })
    .await
    .map_err(|_| ERROR)?
    .inspect_err(|_| log("credential.change_denied", &s.actor()))?;
    let mut owners = vec![];
    {
        let db = a.db.lock().unwrap();
        if !s.alive.load(Ordering::Acquire) || hash(&db)? != original {
            return Err(DENIED);
        }
        if s.admin() {
            db.save_layout(KEY, &new).map_err(|_| ERROR)?;
        } else {
            db.db
                .execute(
                    "UPDATE viewers SET hash=?1 WHERE name=?2",
                    [new, s.name.clone()],
                )
                .map_err(|_| ERROR)?;
        }
        a.sessions.lock().unwrap().retain(|_, other| {
            if other.name == s.name {
                other.alive.store(false, Ordering::Release);
                owners.push(other.id.clone());
                return false;
            }
            true
        });
    }
    accepted(&a, ticket);
    for owner in owners {
        a.controls.stop(Some(&owner)).await;
    }
    log("credential.rotated", &s.actor());
    Ok(Json(json!({"signIn":true})))
}
pub fn attempt(a: &App) -> std::result::Result<Instant, StatusCode> {
    let mut times = a.throttle.lock().unwrap();
    times.retain(|t| t.elapsed() < Duration::from_secs(60));
    if times.len() >= 10 {
        log("login.throttled", "local");
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    let now = Instant::now();
    times.push(now);
    Ok(now)
}
pub fn accepted(a: &App, ticket: Instant) {
    a.throttle.lock().unwrap().retain(|t| *t != ticket);
}

pub async fn theme(State(a): State<Shared>, h: HeaderMap, Json(value): Json<String>) -> Reply {
    let s = session(&a, &h)?;
    if !matches!(value.as_str(), "light" | "dark") {
        return Err(BAD);
    }
    a.db.lock()
        .unwrap()
        .save_layout(&format!("theme.{}", s.layout_key()), &value)
        .map_err(|_| ERROR)?;
    Ok(Json(json!({})))
}
