//! Human judgements reference times, never a cross-camera identity.
use super::*;
use rusqlite::{OptionalExtension, params};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sight {
    camera: String,
    stamp: i64,
    clip: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    first: Sight,
    second: Sight,
    decision: String,
    note: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Arrow {
    x: u16,
    y: u16,
    bearing: u16,
    angle: u16,
}
#[derive(Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    walls: Vec<[u16; 4]>,
    points: BTreeMap<String, Arrow>,
}

fn permitted(a: &[String], s: &Sight) -> bool {
    a.contains(&s.camera)
        && s.stamp > 0
        && s.clip
            .as_ref()
            .is_none_or(|id| id.len() == 64 && id.bytes().all(|v| v.is_ascii_hexdigit()))
}
fn exists(db: &Connection, s: &Sight) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM observations WHERE camera=?1 AND stamp=?2 AND clip=?3)",
        params![s.camera, s.stamp, s.clip.as_deref().unwrap_or("")],
        |r| r.get(0),
    )?)
}
fn load_plan(db: &Connection) -> Result<Plan> {
    let data: Option<String> = db
        .query_row("SELECT body FROM floor WHERE id=1", [], |r| r.get(0))
        .optional()?;
    Ok(data
        .map(|s| serde_json::from_str(&s))
        .transpose()?
        .unwrap_or_default())
}
pub fn edit(db: &Connection, req: Command, cams: &[String]) -> Result<Value> {
    match req.op.as_str() {
        "plan" => {
            let mut data = req.plan.ok_or("plan")?;
            if data.walls.len() > 150
                || !data.walls.iter().flatten().all(|&n| n <= 1000)
                || !data.points.iter().all(|(id, p)| {
                    cams.contains(id)
                        && p.x <= 1000
                        && p.y <= 1000
                        && p.bearing <= 359
                        && (10..=170).contains(&p.angle)
                })
            {
                return err("plan");
            }
            for (k, v) in load_plan(db)?.points {
                if !cams.contains(&k) {
                    data.points.insert(k, v);
                }
            }
            db.execute(
                "INSERT OR REPLACE INTO floor VALUES(1,?1)",
                [serde_json::to_string(&data)?],
            )?;
            log("vision.plan", "admin");
        }
        "review" => {
            let data = req.pair.ok_or("pair")?;
            if !permitted(cams, &data.first)
                || !permitted(cams, &data.second)
                || data.first.camera == data.second.camera
                || data.note.len() > 512
                || data.note.chars().any(char::is_control)
                || !matches!(
                    data.decision.as_str(),
                    "possible" | "confirmed" | "different" | "remove"
                )
            {
                return err("pair");
            }
            let mut times = [
                serde_json::to_string(&data.first)?,
                serde_json::to_string(&data.second)?,
            ];
            times.sort();
            let id = bundle::hash(times.join("\n").as_bytes());
            if data.decision == "remove" {
                db.execute("DELETE FROM reviews WHERE id=?1", [&id])?;
            } else {
                if !exists(db, &data.first)? || !exists(db, &data.second)? {
                    return err("missing sighting");
                }
                if db.query_row("SELECT COUNT(*) FROM reviews WHERE id<>?1", [&id], |r| {
                    r.get::<_, usize>(0)
                })? >= 250
                {
                    return err("limit");
                }
                db.execute(
                    "INSERT OR REPLACE INTO reviews VALUES(?1,?2,?3)",
                    params![id, frames::now_ms(), serde_json::to_string(&data)?],
                )?;
            }
            log(
                "vision.review",
                &format!(
                    "{} {} decision={}",
                    data.first.camera, data.second.camera, data.decision
                ),
            );
        }
        "reviews" => {}
        _ => return err("request"),
    }
    let mut plan = load_plan(db)?;
    plan.points.retain(|k, _| cams.contains(k));
    let mut query = db.prepare("SELECT modified,body FROM reviews ORDER BY modified DESC")?;
    let mut rows = query.query([])?;
    let mut matches = vec![];
    while let Some(row) = rows.next()? {
        let data: Pair = serde_json::from_str(&row.get::<_, String>(1)?)?;
        if permitted(cams, &data.first) && permitted(cams, &data.second) {
            let available = exists(db, &data.first)? && exists(db, &data.second)?;
            matches
                .push(json!({"pair":data,"modified":row.get::<_,i64>(0)?,"available":available}));
        }
    }
    Ok(json!({"plan":plan,"reviews":matches}))
}
