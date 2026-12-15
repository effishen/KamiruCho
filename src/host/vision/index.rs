//! Bounded metadata only. Frames and reference images do not enter the index.
use super::*;
use rusqlite::{Connection, params};
use std::path::Path as Dir;

pub fn open(root: &Dir) -> Result<Connection> {
    let path = root.join("extensions");
    std::fs::create_dir_all(&path)?;
    if !path.symlink_metadata()?.is_dir() {
        return err("directory");
    }
    let db = Connection::open(path.join("observations.sqlite"))?;
    db.busy_timeout(Duration::from_millis(800))?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA secure_delete=ON;
        CREATE TABLE IF NOT EXISTS observations(
            camera TEXT NOT NULL, stamp INTEGER NOT NULL, clip TEXT NOT NULL,
            version TEXT NOT NULL, body TEXT NOT NULL, indexed INTEGER NOT NULL,
            UNIQUE(camera,stamp,clip,version));
        CREATE INDEX IF NOT EXISTS obs_by_time ON observations(stamp);
        CREATE INDEX IF NOT EXISTS obs_by_write ON observations(indexed);
        CREATE TABLE IF NOT EXISTS floor(id INTEGER PRIMARY KEY, body TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS reviews(id TEXT PRIMARY KEY,modified INTEGER NOT NULL,body TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS regions(camera TEXT,name TEXT,rect TEXT,PRIMARY KEY(camera,name));")?;
    Ok(db)
}
pub fn store(db: &Connection, row: &Value) -> Result<()> {
    let data = serde_json::to_string(row)?;
    if data.len() > 49152 || row["objects"].as_array().is_none_or(|v| v.len() > 64) {
        return err("observation");
    }
    db.execute(
        "INSERT OR REPLACE INTO observations VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            row["camera"].as_str(),
            row["stamp"].as_i64(),
            row["clip"].as_str().unwrap_or(""),
            format!("{}.{}", row["version"], row["model"]),
            data,
            frames::now_ms()
        ],
    )?;
    Ok(())
}
pub fn expire(db: &Connection, days: i64) -> Result<usize> {
    let oldest = frames::now_ms() - days.clamp(1, 90) * 86_400_000;
    let n = db.execute("DELETE FROM observations WHERE indexed<?1", [oldest])?;
    let extra = (db.query_row("SELECT count(*) FROM observations", [], |r| {
        r.get::<_, i64>(0)
    })? - 300000)
        .max(0);
    let n = n
        + if extra > 0 {
            db.execute("DELETE FROM observations WHERE rowid IN (SELECT rowid FROM observations ORDER BY indexed LIMIT ?1)",[extra])?
        } else {
            0
        };
    Ok(n)
}
pub fn erase(db: &Connection) -> Result<()> {
    db.execute_batch("BEGIN IMMEDIATE; DELETE FROM observations; DELETE FROM regions; DELETE FROM floor; DELETE FROM reviews; COMMIT; PRAGMA wal_checkpoint(TRUNCATE);")?;
    Ok(())
}

pub type Rect = [u16; 4];
pub fn rect(value: &Value) -> Option<Rect> {
    let b: Rect = serde_json::from_value(value.clone()).ok()?;
    (b[0] < b[2] && b[1] < b[3] && b[2] <= 1000 && b[3] <= 1000).then_some(b)
}
fn intersects(b: &[u16; 4], z: &[u16; 4]) -> bool {
    b[2] > z[0] && b[3] > z[1] && b[0] < z[2] && b[1] < z[3]
}

pub fn regions(db: &Connection, cameras: &[String]) -> Result<Vec<Value>> {
    let mut query = db.prepare("SELECT camera,name,rect FROM regions ORDER BY name")?;
    let mut rows = query.query([])?;
    let mut result = vec![];
    while let Some(r) = rows.next()? {
        let camera = r.get::<_, String>(0)?;
        if cameras.contains(&camera) {
            result.push(json!({"camera":camera,"name":r.get::<_,String>(1)?,"box":serde_json::from_str::<Rect>(&r.get::<_,String>(2)?)?}))
        }
    }
    Ok(result)
}
pub fn region(db: &Connection, camera: &str, name: &str, value: &Value) -> Result<()> {
    let name = name.trim();
    if name.is_empty() || name.len() > 60 || name.chars().any(char::is_control) {
        return err("name");
    }
    if value.is_null() {
        db.execute(
            "DELETE FROM regions WHERE camera=?1 AND name=?2",
            [camera, name],
        )?;
    } else {
        let b = rect(value).ok_or("region")?;
        if db.query_row(
            "SELECT count(*) FROM regions WHERE camera=?1 AND name<>?2",
            [camera, name],
            |r| r.get::<_, u32>(0),
        )? >= 20
        {
            return err("limit");
        }
        db.execute(
            "INSERT OR REPLACE INTO regions VALUES(?1,?2,?3)",
            [camera, name, &serde_json::to_string(&b)?],
        )?;
    }
    Ok(())
}

pub fn descriptor(v: &Value) -> Option<[u8; 27]> {
    let s = v.as_str()?;
    if s.len() != 36 {
        return None;
    }
    STANDARD.decode(s).ok()?.try_into().ok()
}

/// Colour and luminance distribution plus a coarse gradient hash. Only a
/// similarity score. This does not identify a person or establish continuity.
pub fn similarity(a: &[u8; 27], b: &[u8; 27]) -> u64 {
    let intersection = |start: usize, end: usize| {
        (start..end)
            .map(|i| u64::from(a[i].min(b[i])))
            .sum::<u64>()
            .min(255)
    };
    let hamming = (19..27)
        .map(|i| u64::from((a[i] ^ b[i]).count_ones()))
        .sum::<u64>();
    (intersection(0, 11) * 55 + intersection(11, 19) * 20) / 255 + (64 - hamming) * 25 / 64
}

#[derive(Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Filter {
    pub camera: Option<String>,
    pub since: i64,
    pub until: Option<i64>,
    pub region: Option<Rect>,
    pub color: String,
    pub label: String,
    pub state: String,
    pub reference: Option<String>,
    pub similarity: Option<u64>,
    pub track: String,
    pub clip: String,
    pub limit: Option<usize>,
    pub observations: bool,
    pub omit_lost: bool,
    pub cursor: Option<(i64, i64)>,
}

pub fn retain(item: &Value, f: &Filter, signature: Option<&[u8; 27]>) -> Option<u64> {
    if f.omit_lost && item["state"] == "lost"
        || !f.label.is_empty()
            && !item["label"]
                .as_str()?
                .to_ascii_lowercase()
                .contains(&f.label.to_ascii_lowercase())
        || !f.color.is_empty() && item["color"] != f.color
        || !f.state.is_empty() && item["state"] != f.state
        || !f.track.is_empty() && item["track"] != f.track
        || f.region
            .as_ref()
            .is_some_and(|z| rect(&item["box"]).is_none_or(|b| !intersects(&b, z)))
    {
        return None;
    }
    if let Some(target) = signature {
        let score = similarity(target, &descriptor(&item["signature"])?);
        return (score >= f.similarity.unwrap_or(70)).then_some(score);
    }
    Some(0)
}

pub fn search(db: &Connection, allowed: &[String], f: &Filter) -> Result<Value> {
    let until = f.until.unwrap_or_else(|| frames::now_ms() + 1000);
    if f.since < 0
        || until <= f.since
        || f.camera.as_ref().is_some_and(|c| !allowed.contains(c))
        || f.region.is_some_and(|b| rect(&json!(b)).is_none())
        || f.similarity.is_some_and(|v| v > 100)
        || [&f.track, &f.clip, &f.label, &f.color, &f.state]
            .iter()
            .any(|v| v.len() > 80)
    {
        return err("filter");
    }
    let signature = match &f.reference {
        None => None,
        Some(s) => Some(descriptor(&json!(s)).ok_or("feature")?),
    };
    let maximum = f.limit.unwrap_or(50).clamp(1, 120);
    let targeted = f.region.is_some()
        || !f.color.is_empty()
        || !f.label.is_empty()
        || !f.state.is_empty()
        || !f.track.is_empty()
        || signature.is_some();
    let mut result = vec![];
    let mut windows = BTreeMap::<String, (i64, i64, usize)>::new();
    let mut cursor = None;
    let (end, row) = f.cursor.unwrap_or((until, i64::MAX));
    let mut stmt = db.prepare(
        "SELECT camera,stamp,rowid,body FROM observations
        WHERE stamp>=?1 AND stamp<?2 AND (stamp,rowid)<(?3,?4)
        AND (?5 IS NULL OR camera=?5) AND (?6='' OR clip=?6)
        ORDER BY stamp DESC,rowid DESC LIMIT 12001",
    )?;
    let mut rows = stmt.query(params![f.since, until, end, row, f.camera, f.clip])?;
    let mut checked = 0;
    let mut more = false;
    while let Some(r) = rows.next()? {
        if checked >= 12000 || result.len() >= maximum {
            more = true;
            break;
        }
        checked += 1;
        let cam = r.get::<_, String>(0)?;
        let stamp = r.get::<_, i64>(1)?;
        cursor = Some((stamp, r.get::<_, i64>(2)?));
        if !allowed.contains(&cam) {
            continue;
        }
        let window = windows.entry(cam).or_insert((stamp, stamp, 0));
        window.0 = stamp;
        window.2 += 1;
        let mut body: Value = serde_json::from_str(&r.get::<_, String>(3)?)?;
        let entries = body["objects"].as_array_mut().ok_or("objects")?;
        entries.retain_mut(|object| {
            let Some(score) = retain(object, f, signature.as_ref()) else {
                return false;
            };
            if signature.is_some() {
                object["similarity"] = json!(score)
            }
            true
        });
        if entries.is_empty() && (targeted || !f.observations) {
            continue;
        }
        result.push(body);
    }
    Ok(json!({"results":result,"coverage":windows,"more":more,"cursor":if more{cursor}else{None}}))
}
