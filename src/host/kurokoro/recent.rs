//! Restrict history to complete segments since the eye was added. Re-list
//! before opening. A game cannot submit a raw library identifier.
use super::*;

static JOBS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

struct Segment {
    key: String,
    handle: String,
    start: i64,
    end: i64,
}
impl Live {
    fn check_history(&self, a: &App, g: &Grant) -> Http<()> {
        self.check(a, g)?;
        let v = &self.view;
        if !v.recent
            || !has(g, "eyes.recent")
            || !a.recording.recent_enabled(&v.camera)
            || (v.archive && !has(g, "eyes.archive"))
            || (v.audio && !has(g, "eyes.audio"))
        {
            return Err(FORBIDDEN);
        }
        Ok(())
    }
    async fn segments(&self, a: &Shared, g: &Grant) -> Http<Vec<Segment>> {
        self.check_history(a, g)?;
        let now = frames::now_ms();
        let since = self.since.max(now - 600_000);
        let v = &self.view;
        let raw = a.recording.recent(&v.camera, since).await?;
        let mut result = vec![];
        let camera = v.camera.replace('-', "");
        for row in raw["clips"].as_array().ok_or(UNAVAILABLE)? {
            let start = row["startMs"].as_i64().ok_or(UNAVAILABLE)?;
            let end = row["endMs"].as_i64().ok_or(UNAVAILABLE)?;
            if row["camera"] != camera
                || start < since
                || end > now
                || end <= start
                || end - start > 60_000
                || (row["state"] == "archive" && !v.archive)
            {
                continue;
            }
            let key = row["id"].as_str().ok_or(UNAVAILABLE)?.to_owned();
            let handle = bundle::hash(format!("{}.{key}", self.actor.id).as_bytes());
            result.push(Segment {
                key,
                handle,
                start,
                end,
            });
        }
        self.check_history(a, g)?;
        Ok(result)
    }
    pub(super) async fn recent(&self, a: &Shared, g: &Grant) -> Http<Value> {
        let clips = self
            .segments(a, g)
            .await?
            .into_iter()
            .map(|s| json!({"clip":s.handle,"startMs":s.start,"endMs":s.end}))
            .collect::<Vec<_>>();
        log("game.recent", &self.view.camera);
        Ok(json!({"clips":clips}))
    }
    pub(super) async fn footage(&self, a: &Shared, g: &Grant, clip: &str) -> Http<Vec<u8>> {
        let _permit = JOBS.try_acquire().map_err(|_| LIMIT)?;
        let s = self
            .segments(a, g)
            .await?
            .into_iter()
            .find(|s| s.handle == clip)
            .ok_or(FORBIDDEN)?;
        let v = &self.view;
        let (meta, bytes, grant) =
            recording::read_scoped(a, &self.actor, &s.key, false, v.archive).await?;
        self.check_history(a, g)?;
        if meta["startMs"] != s.start
            || meta["endMs"] != s.end
            || (!v.archive && meta["remote"] == true)
        {
            return Err(FORBIDDEN);
        }
        let result = exports::game_clip(
            bytes,
            images::bounds(v.crop)?,
            v.fps,
            v.audio && grant.listen,
        )
        .await?;
        self.check_history(a, g)?;
        log(
            "game.footage",
            &format!(
                "{} audio={} remote={}",
                v.camera,
                v.audio,
                meta["remote"] == true
            ),
        );
        Ok(result)
    }
}
