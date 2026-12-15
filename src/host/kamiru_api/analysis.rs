//! Simple colour and motion summaries operate on a small sample of the
//! authorised area. Object recognition still requires the Vision extension.
use super::*;

const WIDTH: usize = 40;
const HEIGHT: usize = 24;
const CELLS: usize = WIDTH * HEIGHT;

fn colour(rgb: &[u8]) -> &'static str {
    let [r, g, b] = [rgb[0], rgb[1], rgb[2]];
    let high = r.max(g).max(b);
    let range = high - r.min(g).min(b);
    if high < 49 {
        return "black";
    }
    if u32::from(range) * 100 < u32::from(high) * 19 {
        return if high > 188 { "white" } else { "gray" };
    }
    let diff = |x, y| (f32::from(x) - f32::from(y)) / f32::from(range);
    let sector = if high == r {
        diff(g, b)
    } else if high == g {
        2.0 + diff(b, r)
    } else {
        4.0 + diff(r, g)
    };
    match (60.0 * sector).rem_euclid(360.0) as u16 {
        13..=35 => "orange",
        36..=64 => "yellow",
        65..=151 => "green",
        152..=185 => "cyan",
        186..=246 => "blue",
        247..=291 => "purple",
        292..=339 => "pink",
        _ => "red",
    }
}

pub(super) fn changes(
    pixels: &[u8],
    previous: Option<&[u8]>,
    threshold: u8,
    stamp: i64,
) -> Http<Value> {
    if pixels.len() != CELLS * 3 || previous.is_some_and(|v| v.len() != pixels.len()) {
        return Err(UNAVAILABLE);
    }
    let mut colours = BTreeMap::new();
    let mut count = 0usize;
    let (mut left, mut top, mut right, mut bottom) = (WIDTH, HEIGHT, 0, 0);
    for (i, rgb) in pixels.chunks_exact(3).enumerate() {
        *colours.entry(colour(rgb)).or_insert(0usize) += 1;
        if let Some(before) = previous
            && (0..3).any(|c| rgb[c].abs_diff(before[3 * i + c]) >= 36)
        {
            count += 1;
            let (x, y) = (i % WIDTH, i / WIDTH);
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    let dominant = *colours.iter().max_by_key(|(_, n)| *n).ok_or(UNAVAILABLE)?.0;
    let shares = colours
        .into_iter()
        .map(|(key, n)| (key, (1000.0 * n as f64 / CELLS as f64).round() / 10.0))
        .collect::<BTreeMap<_, _>>();
    let rect = (count > 0).then(|| {
        [
            left * 1000 / WIDTH,
            top * 1000 / HEIGHT,
            (right * 1000).div_ceil(WIDTH),
            (bottom * 1000).div_ceil(HEIGHT),
        ]
    });
    Ok(
        json!({"stamp":stamp, "colour":dominant, "colours":shares, "box":rect,
        "changed":previous.map(|_|count*100>=usize::from(threshold)*CELLS),
        "percent":previous.map(|_|(10_000.0*count as f64/CELLS as f64).round()/100.0)}),
    )
}

pub(super) fn objects(data: Value, query: Option<&str>, find: bool, stamp: i64) -> Http<Value> {
    let items = data
        .as_array()
        .filter(|v| v.len() <= 64)
        .ok_or(UNAVAILABLE)?;
    let mut matches = Vec::new();
    for item in items {
        let name = item["label"]
            .as_str()
            .filter(|v| label(v))
            .ok_or(UNAVAILABLE)?;
        if item["state"] == "lost"
            || name == "change"
            || query.is_some_and(|q| !q.eq_ignore_ascii_case(name))
        {
            continue;
        }
        let [l, t, r, b]: Rect =
            serde_json::from_value(item["box"].clone()).map_err(|_| UNAVAILABLE)?;
        if l >= r || t >= b || r > 1000 || b > 1000 {
            return Err(UNAVAILABLE);
        }
        let score = item["score"]
            .as_f64()
            .filter(|v| (0.0..=1.0).contains(v))
            .ok_or(UNAVAILABLE)?;
        let color = item["color"]
            .as_str()
            .filter(|v| label(v))
            .ok_or(UNAVAILABLE)?;
        matches.push(json!({"label":name,"box":[l,t,r,b],"score":score,"color":color}));
    }
    let mut result = json!({"stamp":stamp,"count":matches.len()});
    if find {
        result["matches"] = Value::Array(matches);
    }
    Ok(result)
}
