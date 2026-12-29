//! Local viewer accounts. Camera grants are checked at the resource boundary.
use crate::{BAD, ERROR, Reply, Result, Shared, log, session, store::Store};
use argon2::{
    Argon2, PasswordHasher,
    password_hash::{SaltString, rand_core::OsRng},
};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::BTreeMap, sync::atomic::Ordering};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Grant {
    pub view: bool,
    pub listen: bool,
    pub pan: bool,
    pub pan_until: Option<u64>,
    pub preset_ids: Vec<String>,
    pub speak: bool,
    pub history: bool,
    pub export: bool,
    pub delete: bool,
}
impl Grant {
    pub fn moves(&self) -> bool {
        self.pan
            && self.pan_until.is_none_or(|t| {
                t > std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
            })
    }
    pub fn historical(&mut self) {
        self.view = false;
        self.pan = false;
        self.pan_until = None;
        self.preset_ids.clear();
        self.speak = false;
        self.listen &= self.history;
    }
}
pub type Grants = BTreeMap<String, Grant>;

#[derive(Serialize, Deserialize)]
pub struct Viewer {
    pub name: String,
    pub grants: Grants,
}
#[derive(Deserialize)]
pub struct Edit {
    name: String,
    #[serde(default)]
    secret: String,
    #[serde(default)]
    grants: Grants,
    #[serde(default)]
    remove: bool,
    #[serde(default)]
    create: bool,
}
impl Store {
    pub fn login_record(&self, name: &str) -> Result<(String, Grants)> {
        let (hash, data): (String, String) = self.db.query_row(
            "SELECT hash,grants FROM viewers WHERE name=?1",
            [name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((hash, serde_json::from_str(&data)?))
    }
    pub fn viewers(&self) -> Result<Vec<Viewer>> {
        let mut rows = self
            .db
            .prepare("SELECT name,grants FROM viewers ORDER BY name")?;
        let mut cursor = rows.query([])?;
        let mut list = Vec::new();
        while let Some(r) = cursor.next()? {
            list.push(Viewer {
                name: r.get(0)?,
                grants: serde_json::from_str(&r.get::<_, String>(1)?)?,
            });
        }
        Ok(list)
    }
    fn update(&mut self, edit: &Edit, hash: Option<String>) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM trusted_sessions WHERE name=?1", [&edit.name])?;
        let grants = serde_json::to_string(&edit.grants)?;
        if edit.remove {
            tx.execute("DELETE FROM views WHERE owner=?1", [&edit.name])?;
            tx.execute("DELETE FROM viewers WHERE name=?1", [&edit.name])?;
        } else if let Some(hash) = hash {
            tx.execute("INSERT INTO viewers(name,hash,grants) VALUES(?1,?2,?3) ON CONFLICT(name) DO UPDATE SET hash=excluded.hash,grants=excluded.grants",rusqlite::params![edit.name,hash,grants])?;
        } else if tx.execute(
            "UPDATE viewers SET grants=?2 WHERE name=?1",
            rusqlite::params![edit.name, grants],
        )? == 0
        {
            return Err("missing viewer".into());
        }
        if edit.remove {
            tx.execute(
                "DELETE FROM settings WHERE k=?1",
                [format!("layout.{}", edit.name)],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}
pub async fn accounts(State(a): State<Shared>, h: HeaderMap) -> Reply {
    session(&a, &h)?.require_admin()?;
    let viewers = a.db.lock().unwrap().viewers().map_err(|_| ERROR)?;
    Ok(Json(json!(viewers)))
}
pub async fn edit(State(a): State<Shared>, h: HeaderMap, Json(mut change): Json<Edit>) -> Reply {
    let caller = session(&a, &h)?;
    caller.require_admin()?;
    change.name = change.name.trim().to_ascii_lowercase();
    if change.name == "admin"
        || change.name.is_empty()
        || change.name.len() > 48
        || !change
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
    {
        return Err(BAD);
    }
    let hash = if change.secret.is_empty() || change.remove {
        None
    } else {
        if !(12..=256).contains(&change.secret.len()) {
            return Err(BAD);
        }
        let secret = std::mem::take(&mut change.secret);
        Some(
            tokio::task::spawn_blocking(move || {
                Argon2::default()
                    .hash_password(secret.as_bytes(), &SaltString::generate(&mut OsRng))
                    .map(|v| v.to_string())
                    .map_err(|_| ERROR)
            })
            .await
            .map_err(|_| ERROR)??,
        )
    };
    let revoked = {
        let mut db = a.db.lock().unwrap();
        if !change.remove && change.create == db.login_record(&change.name).is_ok() {
            return Err(StatusCode::CONFLICT);
        }
        let cams = db.cameras().map_err(|_| ERROR)?;
        let past = db.removed().map_err(|_| ERROR)?;
        if change.grants.iter().any(|(id, g)| {
            (!cams.iter().any(|c| c.id == *id) && (g.view || !past.iter().any(|(k, _)| id == k)))
                || (!g.view && (g.pan || g.speak))
                || (!g.pan && (!g.preset_ids.is_empty() || g.pan_until.is_some()))
                || g.preset_ids.len() > 128
                || g.preset_ids
                    .iter()
                    .any(|id| id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
                || (!g.history && (g.export || g.delete))
                || (!g.history && !g.view && g.listen)
        }) {
            return Err(BAD);
        }
        db.update(&change, hash).map_err(|_| BAD)?;
        let mut sessions = a.sessions.lock().unwrap();
        let mut ids = vec![];
        sessions.retain(|_, s| {
            if s.name == change.name {
                s.alive.store(false, Ordering::Release);
                ids.push(s.id.clone());
                false
            } else {
                true
            }
        });
        ids
    };
    for id in revoked {
        a.controls.stop(Some(&id)).await;
    }
    log(
        if change.remove {
            "viewer.removed"
        } else {
            "viewer.updated"
        },
        "admin",
    );
    Ok(Json(json!({})))
}
impl crate::Session {
    pub fn require_admin(&self) -> std::result::Result<(), StatusCode> {
        if self.admin() {
            Ok(())
        } else {
            Err(StatusCode::FORBIDDEN)
        }
    }
    pub fn admin(&self) -> bool {
        self.name == "admin"
    }
    pub fn permissions(&self, id: &str) -> Grant {
        if self.admin() {
            Grant {
                view: true,
                listen: true,
                pan: true,
                pan_until: None,
                preset_ids: vec![],
                speak: true,
                history: true,
                export: true,
                delete: true,
            }
        } else {
            self.grants.get(id).cloned().unwrap_or_default()
        }
    }
    pub fn layout_key(&self) -> String {
        if self.admin() {
            "layout".into()
        } else {
            format!("layout.{}", self.name)
        }
    }
}
