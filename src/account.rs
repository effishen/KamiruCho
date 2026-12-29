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
const POLICY: &str = "auth.session-policy.v1";
const DAY: u64 = 86_400;
const MAX_SESSIONS: usize = 256;
type ResponseResult = std::result::Result<Response, StatusCode>;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    hours: u32,
    trusted_days: u32,
}

impl Policy {
    fn valid(&self) -> bool {
        matches!(self.hours, 1 | 4 | 8 | 12 | 24 | 48 | 72)
            && matches!(self.trusted_days, 0 | 7 | 30 | 90)
    }
    fn read(db: &store::Store) -> std::result::Result<Self, StatusCode> {
        let row: Option<String> = db
            .db
            .query_row("SELECT v FROM settings WHERE k=?1", [POLICY], |r| r.get(0))
            .optional()
            .map_err(|_| ERROR)?;
        match row {
            None => Ok(Self {
                hours: 8,
                trusted_days: 30,
            }),
            Some(value) => serde_json::from_str::<Self>(&value)
                .ok()
                .filter(Self::valid)
                .ok_or(ERROR),
        }
    }
}

// Only the two durations are public. The login page needs them before sign-in.
pub async fn policy(State(a): State<Shared>) -> Reply {
    Ok(Json(json!(Policy::read(&a.db.lock().unwrap())?)))
}

pub async fn save_policy(
    State(a): State<Shared>,
    uri: axum::http::Uri,
    h: HeaderMap,
    Json(value): Json<Policy>,
) -> ResponseResult {
    let user = session(&a, &h)?;
    user.require_admin()?;
    terminal::same_origin(&h, &uri)?;
    if !value.valid() {
        return Err(BAD);
    }
    let mut revoked = vec![];
    {
        let mut db = a.db.lock().unwrap();
        if !user.valid() {
            return Err(DENIED);
        }
        let tx = db.db.transaction().map_err(|_| ERROR)?;
        tx.execute(
            "INSERT OR REPLACE INTO settings(k,v) VALUES(?1,?2)",
            [POLICY, &serde_json::to_string(&value).map_err(|_| ERROR)?],
        )
        .map_err(|_| ERROR)?;
        if value.trusted_days == 0 {
            tx.execute("DELETE FROM trusted_sessions", [])
                .map_err(|_| ERROR)?;
        }
        tx.commit().map_err(|_| ERROR)?;
        if value.trusted_days == 0 {
            a.sessions.lock().unwrap().retain(|_, s| {
                if s.trusted {
                    s.alive.store(false, Ordering::Release);
                    revoked.push(s.id.clone());
                }
                !s.trusted
            });
        }
    }
    for id in &revoked {
        a.controls.stop(Some(id)).await;
    }
    log(
        "session.policy",
        &format!(
            "hours={} trusted_days={} revoked={}",
            value.hours,
            value.trusted_days,
            revoked.len()
        ),
    );
    if user.trusted && value.trusted_days == 0 {
        return Ok(clear_cookie());
    }
    Ok(Json(json!({})).into_response())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn cookie(token: &str, seconds: u64, result: Value) -> Response {
    let value = format!(
        "__Host-kamiru={token}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={seconds}"
    );
    ([(header::SET_COOKIE, value)], Json(result)).into_response()
}

pub fn clear_cookie() -> Response {
    cookie("", 0, json!({}))
}

fn browser(
    name: String,
    grants: access::Grants,
    id: String,
    trusted: bool,
    issued: u64,
    remaining: u64,
) -> Session {
    Session {
        name,
        grants,
        id,
        trusted,
        issued,
        viewers: Default::default(),
        until: Some(Instant::now() + Duration::from_secs(remaining)),
        alive: Arc::new(AtomicBool::new(true)),
    }
}

// The caller holds the account lock after verifying the password and reading current grants.
// The request can opt in only for the exact duration shown on the login page.
pub fn issue(
    a: &App,
    db: &store::Store,
    name: String,
    grants: access::Grants,
    hash: &str,
    days: u32,
) -> ResponseResult {
    let policy = Policy::read(db)?;
    let trusted = days != 0;
    if trusted && days != policy.trusted_days {
        return Err(StatusCode::CONFLICT);
    }
    let seconds = if trusted {
        u64::from(days) * DAY
    } else {
        u64::from(policy.hours) * 3600
    };
    let mut bytes = [0u8; 32];
    openssl::rand::rand_bytes(&mut bytes).map_err(|_| ERROR)?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let key = exports::digest(token.as_bytes());
    let mut sessions = a.sessions.lock().unwrap();
    sessions.retain(|_, s| s.valid());
    // Saved sessions survive a restart. Leave room for an administrator to
    // sign in normally and clear them even when the session pool fills up.
    if sessions.len() >= MAX_SESSIONS
        || (sessions.len() == MAX_SESSIONS - 1 && (trusted || name != "admin"))
    {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    let issued = now();
    let s = browser(name, grants, random(), trusted, issued, seconds);
    if trusted {
        db.db
            .execute("DELETE FROM trusted_sessions WHERE expires<=?1", [issued])
            .map_err(|_| ERROR)?;
        db.db
            .execute(
                "INSERT INTO trusted_sessions(id,token_hash,name,issued,expires,credential)
            VALUES(?1,?2,?3,?4,?5,?6)",
                rusqlite::params![
                    s.id,
                    key,
                    s.name,
                    issued,
                    issued + seconds,
                    exports::digest(hash.as_bytes())
                ],
            )
            .map_err(|_| ERROR)?;
    }
    log("login.ok", if s.admin() { "admin" } else { "viewer" });
    sessions.insert(key, s);
    Ok(cookie(&token, seconds, json!({})))
}

// Recreate trusted sessions once, before serving requests. Never restore privileges
// from a saved session. Read the account and its grants again on every startup.
pub fn restore(a: &App) -> Result<()> {
    let db = a.db.lock().unwrap();
    let mut sessions = a.sessions.lock().unwrap();
    let current = now();
    if Policy::read(&db)
        .map_err(|_| "invalid session policy")?
        .trusted_days
        == 0
    {
        db.db.execute("DELETE FROM trusted_sessions", [])?;
        return Ok(());
    }
    db.db.execute("DELETE FROM trusted_sessions WHERE expires<=?1 OR issued>?1 OR expires-issued NOT IN (?2,?3,?4)",
        [current, 7*DAY, 30*DAY, 90*DAY])?;
    let mut query = db
        .db
        .prepare("SELECT id,token_hash,name,issued,expires,credential FROM trusted_sessions")?;
    let mut rows = query.query([])?;
    let mut invalid = vec![];
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let key: String = row.get(1)?;
        let name: String = row.get(2)?;
        let issued: u64 = row.get(3)?;
        let expires: u64 = row.get(4)?;
        let credential: String = row.get(5)?;
        let account = if name == "admin" {
            admin_hash(a, &db)
                .ok()
                .map(|hash| (hash, access::Grants::new()))
        } else {
            db.login_record(&name).ok()
        };
        let Some((_, grants)) =
            account.filter(|(hash, _)| exports::digest(hash.as_bytes()) == credential)
        else {
            invalid.push(id);
            continue;
        };
        if sessions.len() >= MAX_SESSIONS {
            return err("too many saved sessions");
        }
        sessions.insert(
            key,
            browser(name, grants, id, true, issued, expires - current),
        );
    }
    for id in invalid {
        db.db
            .execute("DELETE FROM trusted_sessions WHERE id=?1", [id])?;
    }
    Ok(())
}

// Use the same lock order for login, sign-out and all account changes.
pub fn revoke(a: &App, name: &str, id: &str) -> std::result::Result<(), StatusCode> {
    let db = a.db.lock().unwrap();
    let mut sessions = a.sessions.lock().unwrap();
    let Some(s) = sessions.values().find(|s| s.name == name && s.id == id) else {
        return Err(BAD);
    };
    if s.trusted {
        db.db
            .execute(
                "DELETE FROM trusted_sessions WHERE id=?1 AND name=?2",
                [id, name],
            )
            .map_err(|_| ERROR)?;
    }
    s.alive.store(false, Ordering::Release);
    sessions.retain(|_, s| s.valid());
    Ok(())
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
    let instant = Instant::now();
    let wall_time = now();
    let sessions = a.sessions.lock().unwrap();
    let mut visible: Vec<_> = sessions
        .values()
        .filter(|other| other.name == s.name && other.valid())
        .collect();
    visible.sort_by_key(|other| std::cmp::Reverse((other.id == s.id, other.issued)));
    let sessions: Vec<_> = visible
        .into_iter()
        .filter_map(|other| {
            let remaining = other.until?.saturating_duration_since(instant).as_secs();
            Some(json!({
                "id": other.id, "current": other.id == s.id, "trusted": other.trusted,
                "issued": other.issued, "remaining": remaining, "expires": wall_time + remaining
            }))
        })
        .collect();
    Ok(Json(json!({"sessions":sessions})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    revoke: Option<String>,
    current: Option<String>,
    next: Option<String>,
}
pub async fn change(
    State(a): State<Shared>,
    h: HeaderMap,
    Json(mut input): Json<Change>,
) -> ResponseResult {
    let s = session(&a, &h)?;
    if let Some(id) = input.revoke {
        if id == s.id {
            return Err(BAD);
        }
        revoke(&a, &s.name, &id)?;
        a.controls.stop(Some(&id)).await;
        log("session.revoked", &s.actor());
        return Ok(Json(json!({})).into_response());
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
        let mut db = a.db.lock().unwrap();
        if !s.valid() || hash(&db)? != original {
            return Err(DENIED);
        }
        let tx = db.db.transaction().map_err(|_| ERROR)?;
        tx.execute("DELETE FROM trusted_sessions WHERE name=?1", [&s.name])
            .map_err(|_| ERROR)?;
        if s.admin() {
            tx.execute(
                "INSERT OR REPLACE INTO settings(k,v) VALUES(?1,?2)",
                [KEY, &new],
            )
            .map_err(|_| ERROR)?;
        } else {
            tx.execute(
                "UPDATE viewers SET hash=?1 WHERE name=?2",
                [new, s.name.clone()],
            )
            .map_err(|_| ERROR)?;
        }
        tx.commit().map_err(|_| ERROR)?;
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
    Ok(cookie("", 0, json!({"signIn":true})))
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
