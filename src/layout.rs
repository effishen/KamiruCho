//! Store one startup layout and a bounded set of named views per local account.
use crate::*;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowRect {
    // Ten-thousandths of the live workspace. Never store client pixels.
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    z: u8,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    open: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    minimised: bool,
}
impl WindowRect {
    fn valid(&self, len: usize) -> bool {
        self.w >= 500
            && self.h >= 500
            && self.x.saturating_add(self.w) <= 10_000
            && self.y.saturating_add(self.h) <= 10_000
            && usize::from(self.z) < len
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    count: usize,
    slots: Vec<String>,
    #[serde(default)]
    floating: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    featured: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    windows: Option<Vec<WindowRect>>,
}
impl Layout {
    fn validate(&self, user: &Session, cameras: &[Camera]) -> bool {
        let len = self.slots.len();
        if !matches!(self.count, 1 | 2 | 4 | 6 | 9 | 16 | 25 | 36)
            || self.count > len
            || !(4..=36).contains(&len)
            || self.featured && !matches!(self.count, 6 | 9)
            || self.floating && self.windows.is_none()
        {
            return false;
        }
        if let Some(boxes) = &self.windows
            && (boxes.len() != len
                || boxes.iter().any(|w| !w.valid(len))
                || boxes.iter().fold(0u64, |v, w| v | (1u64 << w.z)) != (1u64 << len) - 1)
        {
            return false;
        }
        self.slots.iter().all(|id| {
            id.is_empty() || user.permissions(id).view && cameras.iter().any(|c| c.id == *id)
        })
    }
    pub fn restore(data: &str, user: &Session, cameras: &[Camera]) -> Option<Self> {
        let mut view = serde_json::from_str::<Self>(data).ok()?;
        for (i, id) in view.slots.iter_mut().enumerate() {
            if !id.is_empty()
                && (!user.permissions(id).view || !cameras.iter().any(|cam| cam.id == *id))
            {
                id.clear();
                if let Some(w) = view.windows.as_mut().and_then(|ws| ws.get_mut(i)) {
                    w.open = false;
                    w.minimised = false;
                }
            }
        }
        view.validate(user, cameras).then_some(view)
    }
}

pub async fn save(State(a): State<Shared>, h: HeaderMap, Json(l): Json<Layout>) -> Reply {
    let user = session(&a, &h)?;
    let db = a.db.lock().unwrap();
    if !l.validate(&user, &db.cameras().map_err(|_| ERROR)?) {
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
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    name: String,
    view: Option<Layout>,
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    remove: bool,
}
pub async fn edit(State(a): State<Shared>, h: HeaderMap, Json(edit): Json<Edit>) -> Reply {
    let user = session(&a, &h)?;
    let db = a.db.lock().unwrap();
    let name = edit.name.trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(BAD);
    }
    if edit.remove {
        if edit.view.is_some() {
            return Err(BAD);
        }
        db.db
            .execute(
                "DELETE FROM views WHERE owner=?1 AND name=?2",
                [&user.name, name],
            )
            .map_err(|_| ERROR)?;
        log("view.removed", &user.actor());
    } else {
        let view = edit.view.ok_or(BAD)?;
        if !view.validate(&user, &db.cameras().map_err(|_| ERROR)?) {
            return Err(BAD);
        }
        let rows: u32 = db
            .db
            .query_row(
                "SELECT count(*) FROM views WHERE owner=?1",
                [&user.name],
                |r| r.get(0),
            )
            .map_err(|_| ERROR)?;
        let value = serde_json::to_string(&view).map_err(|_| BAD)?;
        if !edit.replace && rows >= 64 {
            return Err(StatusCode::CONFLICT);
        }
        let sql = if edit.replace {
            "UPDATE views SET data=?3 WHERE owner=?1 AND name=?2"
        } else {
            "INSERT OR IGNORE INTO views(owner,name,data) VALUES(?1,?2,?3)"
        };
        if db
            .db
            .execute(sql, rusqlite::params![user.name, name, value])
            .map_err(|_| ERROR)?
            == 0
        {
            return Err(StatusCode::CONFLICT);
        }
        log("view.saved", &user.actor());
    }
    Ok(Json(json!({})))
}
pub async fn list(State(a): State<Shared>, h: HeaderMap) -> Reply {
    let user = session(&a, &h)?;
    let db = a.db.lock().unwrap();
    let cameras = db.cameras().map_err(|_| ERROR)?;
    let mut q = db
        .db
        .prepare("SELECT name,data FROM views WHERE owner=?1 ORDER BY name COLLATE NOCASE LIMIT 64")
        .map_err(|_| ERROR)?;
    let mut views = vec![];
    let rows = q
        .query_map([&user.name], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|_| ERROR)?;
    for row in rows {
        let (name, data) = row.map_err(|_| ERROR)?;
        if let Some(view) = Layout::restore(&data, &user, &cameras) {
            views.push(json!({"name":name,"view":view}))
        }
    }
    Ok(Json(json!(views)))
}
