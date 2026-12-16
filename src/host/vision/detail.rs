//! Supplemental person samples for short passages between routine samples.
//! Enqueue only completed clips with localized motion. A failed or cancelled
//! pass never makes an already indexed recording unavailable.
use super::*;
use rusqlite::{OptionalExtension, params};

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS clip_detail(
        clip TEXT PRIMARY KEY, token INTEGER NOT NULL DEFAULT(random()),
        state INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0,
        due INTEGER NOT NULL DEFAULT 0);
    CREATE INDEX IF NOT EXISTS detail_pending ON clip_detail(state,due);
    CREATE TRIGGER IF NOT EXISTS detail_removed AFTER DELETE ON clip_index BEGIN
        DELETE FROM clip_detail WHERE clip=old.clip;
    END;
    INSERT OR IGNORE INTO clip_detail(clip)
        SELECT o.clip FROM object_keys k CROSS JOIN observations o ON o.rowid=k.sample
        JOIN clip_index i ON i.clip=o.clip AND i.camera=o.camera
        WHERE k.tag='l:change' AND o.clip!='' AND i.state=1
            AND o.body->>'engine'='ready' AND o.body->>'detail' IS NULL
            AND o.body->>'motion' BETWEEN 0.005 AND 0.30;
";

pub(super) fn schedule(db: &Connection, clip: &str, rows: &[Value]) -> Result<()> {
    db.execute("DELETE FROM clip_detail WHERE clip=?1", [clip])?;
    if rows.iter().any(|r| {
        r["engine"] == "ready"
            && r["motion"]
                .as_f64()
                .is_some_and(|n| (0.005..=0.30).contains(&n))
    }) {
        db.execute("INSERT INTO clip_detail(clip) VALUES(?1)", [clip])?;
    }
    Ok(())
}

pub(super) fn progress(db: &Connection, cameras: &[String], remote: bool) -> Result<Value> {
    let (total, indexed, failed) = db.query_row(
        "SELECT count(*),count(*) FILTER (WHERE d.state=1),count(*) FILTER (WHERE d.state=2)
        FROM clip_detail d CROSS JOIN clip_index i ON i.clip=d.clip
        WHERE i.remote=?1 AND i.state=1 AND i.camera IN (SELECT value FROM json_each(?2))",
        params![remote, serde_json::to_string(cameras)?],
        |r| {
            Ok((
                r.get::<_, u64>(0)?,
                r.get::<_, u64>(1)?,
                r.get::<_, u64>(2)?,
            ))
        },
    )?;
    Ok(
        json!({"total":total,"indexed":indexed,"failed":failed,"percent":(indexed*100).checked_div(total)}),
    )
}

pub(super) fn next(
    db: &Connection,
    remote: bool,
    cameras: &[String],
) -> Result<Option<(String, String, i64)>> {
    let entry = db
        .query_row(
            "SELECT i.clip,i.camera,d.token FROM clip_detail d CROSS JOIN clip_index i ON d.clip=i.clip
             WHERE d.state=0 AND d.due<=?1 AND i.remote=?2 AND i.state=1
             AND i.camera IN (SELECT value FROM json_each(?3)) ORDER BY i.created,i.clip LIMIT 1",
            params![frames::now_ms(), remote, serde_json::to_string(cameras)?],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(entry)
}

pub(super) async fn process(
    a: &Shared,
    g: &Grant,
    clip: &library::Clip,
    token: i64,
    bytes: Vec<u8>,
    start: i64,
    end: i64,
) -> Http<()> {
    let engine = &a.host.vision;
    let current = || {
        g.valid(a) && engine.queue.allowed(clip.remote) && !a.host.closing.load(Ordering::Acquire)
    };
    let images = exports::detail_frames(bytes).await?;
    let job = random();
    let mut entries = vec![];
    for (i, jpeg) in images.into_iter().enumerate() {
        if !current() {
            return Err(CONFLICT);
        }
        // The nearest-rounding FPS filter selects the frame just before
        // the middle of each half-second bin. Never reuse a primary timestamp.
        let stamp = start + i as i64 * 500 + 250;
        if stamp >= end {
            break;
        }
        let reply = g
            .call(
                a,
                json!({
                    "op": "replay", "camera": clip.camera, "job": job, "stamp": stamp,
                    "detail": true, "jpeg": STANDARD.encode(jpeg)
                }),
            )
            .await?;
        if reply["engine"] != "ready" || reply["detail"] != true {
            return Err(UNAVAILABLE);
        }
        if reply["objects"].as_array().is_some_and(|v| v.is_empty()) {
            continue;
        }
        let mut row = observation(reply, &clip.camera, stamp, Some(&clip.id))?;
        row["detail"] = json!(true);
        entries.push(row);
    }
    let saved = engine
        .with(a, |db| {
            let tx = db.unchecked_transaction()?;
            if !current() {
                return err("revoked");
            }
            // A fresh manual pass replaces the job token. An archive move,
            // deletion or camera opt-out also invalidates this result.
            let n = tx.execute(
                "UPDATE clip_detail SET state=1 WHERE clip=?1 AND token=?2 AND state=0
                 AND EXISTS (SELECT 1 FROM clip_index WHERE clip=?1 AND camera=?3 AND remote=?4 AND state=1)",
                params![clip.id, token, clip.camera, clip.remote],
            )?;
            if n == 0 {
                return Ok(false);
            }
            for entry in &entries {
                index::store(&tx, entry)?;
            }
            tx.execute(
                "UPDATE clip_index SET samples=samples+?2 WHERE clip=?1",
                params![clip.id, entries.len()],
            )?;
            tx.commit()?;
            Ok(true)
        })
        .map_err(|_| UNAVAILABLE)?;
    if saved {
        log(
            "intelligence.motion.indexed",
            &format!(
                "{} samples={} archive={}",
                clip.camera,
                entries.len(),
                clip.remote
            ),
        );
    }
    Ok(())
}
