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
    db.execute_batch(super::library::SCHEMA)?;
    db.execute_batch("PRAGMA recursive_triggers=ON;")?;
    // Keep sparse object keys separate from the observation documents. The
    // camera/time index covers sample-count queries without reading pixels or
    // parsing every document in a multi-day window.
    if !db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='trigger' AND name='observation_insert')",[],|row|row.get::<_,bool>(0))? {
        let tx=db.unchecked_transaction()?;
        tx.execute_batch("
            -- Only keep observations that have known local or archive scope.
            -- The catalogue pass will resample any eligible older clips.
            DELETE FROM observations WHERE clip!='' AND NOT EXISTS (
                SELECT 1 FROM clip_index i WHERE i.clip=observations.clip AND i.camera=observations.camera);
            CREATE INDEX IF NOT EXISTS obs_coverage ON observations(camera,stamp);
            CREATE TABLE IF NOT EXISTS object_keys (
               tag TEXT NOT NULL, stamp INTEGER NOT NULL, sample INTEGER NOT NULL,
               PRIMARY KEY(tag,stamp,sample)
            ) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS object_source ON object_keys(sample);
            CREATE TABLE IF NOT EXISTS object_classes (name TEXT PRIMARY KEY) WITHOUT ROWID;
            CREATE TRIGGER IF NOT EXISTS observation_delete AFTER DELETE ON observations BEGIN
                DELETE FROM object_keys WHERE sample=old.rowid;
            END;
            CREATE TRIGGER IF NOT EXISTS observation_insert AFTER INSERT ON observations BEGIN
                INSERT OR IGNORE INTO object_keys
                SELECT 'o:',new.stamp,new.rowid WHERE json_array_length(new.body,'$.objects')>0;
                INSERT OR IGNORE INTO object_keys
                SELECT DISTINCT substr(k.key,1,1) || ':' || lower(k.value),new.stamp,new.rowid
                FROM json_each(new.body,'$.objects') obj JOIN json_each(obj.value) k
                WHERE k.key IN ('label','color','state','track') AND k.type='text' AND length(k.value) BETWEEN 1 AND 80;
                INSERT OR IGNORE INTO object_classes
                SELECT DISTINCT lower(obj.value->>'label') FROM json_each(new.body,'$.objects') obj
                WHERE length(obj.value->>'label') BETWEEN 1 AND 80;
            END;
            INSERT OR IGNORE INTO object_keys
                SELECT 'o:',stamp,rowid FROM observations WHERE json_array_length(body,'$.objects')>0;
            INSERT OR IGNORE INTO object_keys
                SELECT substr(k.key,1,1) || ':' || lower(k.value),o.stamp,o.rowid
                FROM observations o JOIN json_each(o.body,'$.objects') obj JOIN json_each(obj.value) k
                WHERE k.key IN ('label','color','state','track') AND k.type='text' AND length(k.value) BETWEEN 1 AND 80;
            INSERT OR IGNORE INTO object_classes
                SELECT substr(tag,3) FROM object_keys WHERE tag>='l:' AND tag<'l;';
        ")?;
        tx.commit()?;
    }
    add_signals(&db)?;
    Ok(db)
}
// The sparse key is an inexpensive candidate set. Verify support for the
// exact box in Rust so another object cannot lend it confidence or motion.
const STRONG: f64 = 0.75;
const MOVING: f64 = 0.45;
const MAX_LOCAL: f64 = 0.30;
fn add_signals(db: &Connection) -> Result<()> {
    if db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='trigger' AND name='observation_signals')", [], |r| r.get::<_,bool>(0))? {
        return Ok(());
    }
    let tx = db.unchecked_transaction()?;
    tx.execute_batch(super::detail::SCHEMA)?;
    let candidates = |source: &str| {
        format!("
        SELECT DISTINCT 'e:' || lower(obj.value->>'label'),{source}.stamp,{source}.rowid
        FROM {}json_each({source}.body,'$.objects') obj
        WHERE length(obj.value->>'label') BETWEEN 1 AND 80 AND (
          obj.value->>'score'>={STRONG} OR
          (obj.value->>'score'>={MOVING} AND {source}.body->>'motion'>0 AND {source}.body->>'motion'<={MAX_LOCAL})
        )",if source=="new" {""} else {"observations o JOIN "})
    };
    // The covering index holds just the existing scene signature and its
    // scope keys. Neither migration nor a light search opens any media.
    tx.execute_batch(&format!("
        CREATE INDEX IF NOT EXISTS obs_scene ON observations(stamp,camera,clip,body->>'$.scene.signature') WHERE clip!='' AND body->>'detail' IS NULL;
        CREATE TRIGGER IF NOT EXISTS observation_signals AFTER INSERT ON observations BEGIN
            INSERT OR IGNORE INTO object_keys {};
        END;
        INSERT OR IGNORE INTO object_keys {};",
        candidates("new"), candidates("o")))?;
    tx.commit()?;
    Ok(())
}

fn supported(item: &Value, motion: f64, changes: &[Rect]) -> bool {
    let score = item["score"].as_f64().unwrap_or_default();
    if (STRONG..=1.0).contains(&score) {
        return true;
    }
    if !(MOVING..=1.0).contains(&score)
        || motion <= 0.
        || motion > MAX_LOCAL
        || item["state"] == "lost"
    {
        return false;
    }
    let Some([x, y, r, b]) = rect(&item["box"]) else {
        return false;
    };
    let area = u32::from(r - x) * u32::from(b - y);
    changes.iter().any(|&[a, d, e, f]| {
        let width = r.min(e).saturating_sub(x.max(a));
        let height = b.min(f).saturating_sub(y.max(d));
        // A global exposure change or an isolated pixel touching a box
        // provides little evidence of an object moving through that box.
        u32::from(e - a) * u32::from(f - d) < 600_000
            && u32::from(width) * u32::from(height) * 10 >= area
    })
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
    // Recording observations live exactly as long as the indexed clip.
    // The selected window controls independent live observations.
    let oldest = frames::now_ms() - days.clamp(1, 14) * 86_400_000;
    Ok(db.execute(
        "DELETE FROM observations WHERE indexed<?1 AND clip=''",
        [oldest],
    )?)
}
pub fn erase(db: &Connection) -> Result<()> {
    db.execute_batch("BEGIN IMMEDIATE; DELETE FROM observations; DELETE FROM object_keys; DELETE FROM object_classes; DELETE FROM clip_index; DELETE FROM indexing; DELETE FROM regions; DELETE FROM floor; DELETE FROM reviews; COMMIT; PRAGMA wal_checkpoint(TRUNCATE);")?;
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
    pub exact_label: bool,
    pub state: String,
    pub reference: Option<String>,
    pub similarity: Option<u64>,
    pub track: String,
    pub clip: String,
    pub limit: Option<usize>,
    pub observations: bool,
    pub omit_lost: bool,
    pub oldest_first: bool,
    pub recorded_only: bool,
    pub likely_only: bool,
    pub lighting: Option<super::illumination::Direction>,
    pub cursor: Option<(i64, i64)>,
    #[serde(skip)]
    pub archives: bool,
}

pub fn retain(item: &Value, f: &Filter, signature: Option<&[u8; 27]>) -> Option<u64> {
    if f.omit_lost && item["state"] == "lost"
        || !f.label.is_empty() && {
            let label = item["label"].as_str()?;
            if f.exact_label {
                !label.eq_ignore_ascii_case(&f.label)
            } else {
                !label
                    .to_ascii_lowercase()
                    .contains(&f.label.to_ascii_lowercase())
            }
        }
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

// Select a necessary predicate. Keep the full per-object match below so
// colour, location and appearance must refer to the same detection.
fn object_keys(db: &Connection, f: &Filter) -> Result<Vec<String>> {
    if !f.clip.is_empty() {
        return Ok(vec![]);
    }
    if f.likely_only {
        return Ok(vec![format!("e:{}", f.label.to_ascii_lowercase())]);
    }
    if !f.track.is_empty() {
        return Ok(vec![format!("t:{}", f.track.to_ascii_lowercase())]);
    }
    if !f.label.is_empty() {
        if f.exact_label {
            return Ok(vec![format!("l:{}", f.label.to_ascii_lowercase())]);
        }
        let mut query =
            db.prepare("SELECT name FROM object_classes WHERE instr(name,lower(?1))>0 LIMIT 17")?;
        let mut keys = query
            .query_map([&f.label], |r| {
                r.get::<_, String>(0).map(|name| format!("l:{name}"))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if keys.is_empty() {
            keys.push("l:".to_owned());
        }
        if keys.len() <= 16 {
            return Ok(keys);
        }
    }
    for (name, term) in [("c", &f.color), ("s", &f.state)] {
        if !term.is_empty() {
            return Ok(vec![format!("{name}:{}", term.to_ascii_lowercase())]);
        }
    }
    // Unlabelled image and area searches can skip samples without
    // detections. A request for all observations must still include them.
    if !f.observations || f.region.is_some() || f.reference.is_some() || !f.label.is_empty() {
        return Ok(vec!["o:".to_owned()]);
    }
    Ok(vec![])
}

pub fn search(db: &Connection, allowed: &[String], f: &Filter) -> Result<Value> {
    let until = f.until.unwrap_or_else(|| frames::now_ms() + 1000);
    if f.likely_only && (!f.exact_label || f.label.is_empty())
        || f.since < 0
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
    // Reverse the entire (timestamp, rowid) key, including both cursor
    // bounds. Ties across cameras must advance exactly once in either order.
    let (order, advance, through, origin) = if f.oldest_first {
        ("ASC", ">", "<=", (f.since, i64::MIN))
    } else {
        ("DESC", "<", ">=", (until, i64::MAX))
    };
    let (boundary, row) = f.cursor.unwrap_or(origin);
    // Hold one read snapshot for the search, its cursor and coverage counts.
    let _snapshot = db.unchecked_transaction()?;
    let archives = f.archives
        || !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM clip_index WHERE remote=1)",
            [],
            |row| row.get::<_, bool>(0),
        )?;
    if let Some(direction) = f.lighting {
        if targeted || !f.recorded_only || !f.clip.is_empty() {
            return err("lighting filter");
        }
        return super::illumination::search(db, allowed, f, direction, until, archives, maximum);
    }
    let mut condition = format!(
        "o.stamp>=?1 AND o.stamp<?2 AND (o.stamp,o.rowid){advance}(?3,?4)
        AND o.camera IN (SELECT value FROM json_each(?5))"
    );
    let mut values = vec![
        rusqlite::types::Value::from(f.since),
        until.into(),
        boundary.into(),
        row.into(),
        serde_json::to_string(allowed)?.into(),
    ];
    if !f.clip.is_empty() {
        condition.push_str(&format!(" AND o.clip!='' AND o.clip=?{}", values.len() + 1));
        values.push(f.clip.clone().into());
    }
    if let Some(camera) = &f.camera {
        condition.push_str(&format!(" AND o.camera=?{}", values.len() + 1));
        values.push(camera.clone().into());
    }
    if f.recorded_only {
        // A live observation can outlast its footage, or have none. Only
        // return samples tied to a completed recording in the granted scope.
        condition.push_str(" AND o.clip!='' AND EXISTS(SELECT 1 FROM clip_index i WHERE i.clip=o.clip AND i.camera=o.camera AND i.state=1");
        if !archives {
            condition.push_str(" AND i.remote=0");
        }
        condition.push(')');
    } else if !archives {
        condition.push_str(" AND (o.clip='' OR NOT EXISTS(SELECT 1 FROM clip_index i WHERE i.clip=o.clip AND remote=1))");
    }
    let mut query_values = values.clone();
    let keys = object_keys(db, f)?;
    let sql = if keys.is_empty() {
        format!(
            "SELECT o.camera,o.stamp,o.rowid,o.body FROM observations o WHERE {condition} ORDER BY o.stamp {order},o.rowid {order} LIMIT 12001"
        )
    } else {
        let mut parts = Vec::new();
        for key in keys {
            query_values.push(key.into());
            let arg = query_values.len();
            parts.push(format!(
                "SELECT o.camera AS camera,k.stamp AS stamp,k.sample AS sample,o.body AS body
                 FROM object_keys k CROSS JOIN observations o ON o.rowid=k.sample WHERE {condition}
                 AND k.tag=?{arg} AND k.stamp>=?1 AND k.stamp<?2 AND (k.stamp,k.sample){advance}(?3,?4)"
            ));
        }
        format!(
            "{} ORDER BY stamp {order},sample {order} LIMIT 12001",
            parts.join(" UNION ")
        )
    };
    let keyed = query_values.len() != values.len();
    let mut stmt = db.prepare(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(query_values))?;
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
        window.0 = window.0.min(stamp);
        window.1 = window.1.max(stamp);
        window.2 += 1;
        let mut body: Value = serde_json::from_str(&r.get::<_, String>(3)?)?;
        let motion = body["motion"].as_f64().unwrap_or_default();
        let entries = body["objects"].as_array_mut().ok_or("objects")?;
        let mut changes = vec![];
        if f.likely_only {
            changes.extend(
                entries
                    .iter()
                    .filter(|v| v["label"] == "change" && v["state"] == "changed")
                    .filter_map(|v| rect(&v["box"])),
            );
        }
        entries.retain_mut(|object| {
            if f.likely_only && !supported(object, motion, &changes) {
                return false;
            }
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
    if keyed {
        // The sparse keys skip non-matching rows. Report all samples in the
        // examined interval, including cameras with no matching class.
        if let Some((stamp, sample)) = cursor.filter(|_| more) {
            condition.push_str(&format!(" AND (o.stamp,o.rowid){through}(?,?)"));
            values.push(stamp.into());
            values.push(sample.into());
        }
        let mut counts=db.prepare(&format!("SELECT camera,min(stamp),max(stamp),count(*) FROM observations o WHERE {condition} GROUP BY camera"))?;
        let mut records = counts.query(rusqlite::params_from_iter(values))?;
        windows.clear();
        while let Some(r) = records.next()? {
            windows.insert(r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?));
        }
    }
    Ok(json!({"results":result,"coverage":windows,"more":more,"cursor":if more{cursor}else{None}}))
}
