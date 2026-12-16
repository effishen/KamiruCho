//! Retrospective light changes from recorded whole-scene descriptors.
//! Keep one short chronological window per camera, even on newest-first pages.
use super::*;
use std::collections::VecDeque;

#[derive(Clone, Copy, Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Brighter,
    Darker,
    Either,
}

const MAX_STEP_MS: i64 = 7_000;
const CONTEXT: i64 = MAX_STEP_MS * 3;
const SCAN_LIMIT: usize = 2_000_000;
type Key = (i64, i64);

#[derive(Clone, Copy)]
struct Point {
    key: Key,
    end: i64,
    // Mean of the eight value bins, coloured, dark and bright area.
    levels: [i32; 4],
}

fn levels(encoded: &str) -> Option<[i32; 4]> {
    if encoded.len() != 36 {
        return None;
    }
    let bytes: [u8; 27] = STANDARD.decode(encoded).ok()?.try_into().ok()?;
    let values = &bytes[11..19];
    let total = values.iter().map(|&v| i32::from(v)).sum::<i32>();
    let colors = bytes[..11].iter().map(|&v| i32::from(v)).sum::<i32>();
    if !(250..=260).contains(&total) || !(249..=261).contains(&colors) {
        return None;
    }
    let brightness = values
        .iter()
        .enumerate()
        .map(|(i, &v)| (16 + i as i32 * 32) * i32::from(v))
        .sum::<i32>();
    let pct = |v: i32| (v * 100 + colors / 2) / colors;
    Some([
        (brightness + total / 2) / total,
        pct(bytes[3..11].iter().map(|&v| i32::from(v)).sum()),
        pct(bytes[0].into()),
        pct(bytes[2].into()),
    ])
}

fn median(points: &[Point]) -> [i32; 4] {
    std::array::from_fn(|i| {
        let mut v = [
            points[0].levels[i],
            points[1].levels[i],
            points[2].levels[i],
        ];
        v.sort_unstable();
        v[1]
    })
}

fn shifted(a: [i32; 4], b: [i32; 4]) -> bool {
    a.iter().zip(b).any(|(x, y)| (x - y).abs() >= 8)
}

struct Event {
    key: Key,
    direction: Direction,
    before: i32,
    after: i32,
}

fn transition(window: &VecDeque<Point>) -> Option<Event> {
    if window.len() != 7 {
        return None;
    }
    let before = median(&[window[0], window[1], window[2]]);
    // Require a stable baseline and a distinct step. The first changed
    // exposure may briefly overshoot in either direction as the camera adapts.
    if !shifted(window[3].levels, before)
        || window.iter().take(3).any(|p| shifted(p.levels, before))
    {
        return None;
    }
    let after = median(&[window[4], window[5], window[6]]);
    let last = window[6].levels;
    let [a, c, _, w] = before;
    let [b, d, _, v] = after;
    // Sustained brightness or a monochrome/colour transition corroborated by
    // brightness or bright area. A single flash or colour change is insufficient.
    let direction = if (b - a >= 20 && last[0] - a >= 12)
        || (c <= 3 && d - c >= 10 && last[1] - c >= 8 && (b - a >= 5 || v - w >= 4))
    {
        Direction::Brighter
    } else if (a - b >= 20 && a - last[0] >= 12)
        || (d <= 3 && c - d >= 10 && c - last[1] >= 8 && (a - b >= 5 || w - v >= 4))
    {
        Direction::Darker
    } else {
        return None;
    };
    Some(Event {
        key: window[3].key,
        direction,
        before: a,
        after: b,
    })
}

fn contiguous(a: Point, b: Point) -> bool {
    b.key.0 > a.key.0 && b.key.0 - a.key.0 <= MAX_STEP_MS && a.end >= b.key.0 / 1000
}

pub(super) fn search(
    db: &Connection,
    allowed: &[String],
    f: &index::Filter,
    direction: Direction,
    until: i64,
    archives: bool,
    maximum: usize,
) -> Result<Value> {
    let asc = f.oldest_first;
    let order = if asc { "ASC" } else { "DESC" };
    let mut low = f.since;
    let mut high = until;
    if let Some((stamp, _)) = f.cursor {
        if asc {
            low = low.max(stamp.saturating_sub(CONTEXT));
        } else {
            high = high.min(stamp.saturating_add(CONTEXT + 1));
        }
    }
    let scope = f.camera.as_ref().map_or(allowed, std::slice::from_ref);
    // Read only completed, authorised recordings, including the comparison
    // samples. Never form a transition through a missing or private clip.
    let sql=format!("SELECT o.camera,o.stamp,o.rowid,o.body->>'$.scene.signature',i.created
        FROM observations o INDEXED BY obs_scene CROSS JOIN clip_index i ON i.clip=o.clip
        WHERE o.clip!='' AND o.body->>'detail' IS NULL AND o.stamp>=?1 AND o.stamp<?2 AND o.camera IN (SELECT value FROM json_each(?3))
        AND i.camera=o.camera AND i.state=1 AND (?4 OR i.remote=0)
        ORDER BY o.stamp {order} LIMIT ?5");
    let mut stmt = db.prepare(&sql)?;
    let mut rows = stmt.query(rusqlite::params![
        low,
        high,
        serde_json::to_string(scope)?,
        archives,
        SCAN_LIMIT + 1
    ])?;
    let mut windows = BTreeMap::<String, VecDeque<Point>>::new();
    let mut coverage = BTreeMap::<String, (i64, i64, usize)>::new();
    let mut events = BTreeMap::<Key, Event>::new();
    let mut through = None;
    let mut scanned = 0usize;
    let mut stop: Option<i64> = None;
    let in_page = |key: Key| f.cursor.is_none_or(|k| if asc { key > k } else { key < k });
    while let Some(row) = rows.next()? {
        let stamp: i64 = row.get(1)?;
        let key = (stamp, row.get(2)?);
        if stop.is_some_and(|t| stamp.abs_diff(t) > CONTEXT as u64) {
            break;
        }
        scanned += 1;
        if scanned > SCAN_LIMIT {
            // Reserve the last three neighbours for the next page as well.
            let cutoff = if asc {
                (stamp.saturating_sub(CONTEXT), i64::MIN)
            } else {
                (stamp.saturating_add(CONTEXT), i64::MAX)
            };
            if !in_page(cutoff) {
                return err("lighting density");
            }
            events.retain(|&k, _| if asc { k < cutoff } else { k > cutoff });
            through = Some(cutoff);
            break;
        }
        let camera: String = row.get(0)?;
        if in_page(key) {
            let c = coverage.entry(camera.clone()).or_insert((stamp, stamp, 0));
            c.0 = c.0.min(stamp);
            c.1 = c.1.max(stamp);
            c.2 += 1;
        }
        let queue = windows.entry(camera).or_default();
        let Some(levels) = row.get_ref(3)?.as_str().ok().and_then(levels) else {
            queue.clear();
            continue;
        };
        let p = Point {
            key,
            end: row.get(4)?,
            levels,
        };
        if asc {
            if queue.back().is_some_and(|&prev| !contiguous(prev, p)) {
                queue.clear();
            }
            if queue.len() == 7 {
                queue.pop_front();
            }
            queue.push_back(p);
        } else {
            if queue.front().is_some_and(|&next| !contiguous(p, next)) {
                queue.clear();
            }
            if queue.len() == 7 {
                queue.pop_back();
            }
            queue.push_front(p);
        }
        if let Some(event) = transition(queue)
            && in_page(event.key)
            && (direction == Direction::Either || direction == event.direction)
        {
            events.insert(event.key, event);
            // A camera with denser samples can report a later change first.
            // Finish the full comparison horizon before sorting ties.
            if events.len() > maximum {
                stop.get_or_insert(stamp);
                if events.len() > maximum + 1 {
                    if asc {
                        events.pop_last();
                    } else {
                        events.pop_first();
                    }
                }
            }
        }
    }
    let mut found = events.into_values().collect::<Vec<_>>();
    if !asc {
        found.reverse();
    }
    if found.len() > maximum {
        found.truncate(maximum);
        through = found.last().map(|r| r.key);
    }
    let mut result = Vec::new();
    let mut fetch = db.prepare("SELECT body FROM observations WHERE rowid=?1")?;
    for event in found {
        let mut body: Value =
            serde_json::from_str(&fetch.query_row([event.key.1], |r| r.get::<_, String>(0))?)?;
        body["objects"] = json!([]);
        body["lighting"] =
            json!({"direction":event.direction,"before":event.before,"after":event.after});
        result.push(body);
    }
    Ok(json!({"results":result,"coverage":coverage,"more":through.is_some(),"cursor":through}))
}
