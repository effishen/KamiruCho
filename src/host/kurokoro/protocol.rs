//! Versioned, cookie-free HTTPS protocol. Pull one fresh frame per watch
//! request. A slow client accumulates no queue or durable media.
use super::*;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum Request {
    Pair {},
    Eyes {},
    Capabilities {
        eye: String,
    },
    Add {
        eye: String,
    },
    Remove {
        eye: String,
    },
    Disconnect {},
    Look {
        eyes: Vec<String>,
    },
    Watch {
        eye: String,
    },
    Observe {
        eye: String,
        zone: Option<Rect>,
    },
    Change {
        eye: String,
        zone: Option<Rect>,
    },
    Count {
        eye: String,
        zone: Option<Rect>,
        label: Option<String>,
    },
    Find {
        eye: String,
        zone: Option<Rect>,
        label: String,
    },
    Ask {
        eye: String,
        zone: Option<Rect>,
        text: String,
    },
    Recent {
        eye: String,
    },
    Footage {
        eye: String,
        clip: String,
    },
    Move {
        eye: String,
        preset: String,
    },
    Renew {
        eye: String,
    },
    Stop {
        eye: String,
    },
}
enum Work {
    Done(Value),
    Capabilities(String, String, Arc<View>),
    Action(Vec<Arc<Live>>),
}
fn bearer(h: &HeaderMap) -> Http<[u8; 32]> {
    if h.contains_key(header::COOKIE) || h.get_all(header::AUTHORIZATION).iter().count() != 1 {
        return Err(DENIED);
    }
    let key = h
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or(DENIED)?;
    if key.len() != 43 {
        return Err(DENIED);
    }
    Ok(sha256(key.as_bytes()))
}
fn dispatch(a: &Shared, digest: &[u8; 32], req: &Request) -> Http<Work> {
    use Request::*;
    let mut games = a.host.kurokoro.0.lock().unwrap();
    let (id, game) = games
        .iter_mut()
        .find(|(_, v)| memcmp::eq(&v.digest, digest))
        .ok_or(DENIED)?;
    game.authorize(Instant::now())?;
    let left = game
        .until
        .saturating_duration_since(Instant::now())
        .as_secs();
    if !game.paired {
        if !matches!(req, Pair {}) {
            return Err(DENIED);
        }
        let token = secret()?;
        game.digest = sha256(token.as_bytes());
        game.paired = true;
        log("game.paired", id);
        return Ok(Work::Done(
            json!({"token":token,"version":1,"remaining":left}),
        ));
    }
    let live = |id: &str| {
        game.eyes
            .get(id)
            .and_then(|e| e.active.clone())
            .filter(|l| l.valid())
            .ok_or(FORBIDDEN)
    };
    Ok(match req {
        Pair {} => return Err(DENIED),
        Eyes {} => {
            let eyes=game.eyes.iter().map(|(eye,e)|json!({"eye":eye,"name":e.view.alias,"fps":e.view.fps,"added":e.active.is_some()})).collect::<Vec<_>>();
            Work::Done(json!({"eyes":eyes,"remaining":left}))
        }
        Capabilities { eye } => Work::Capabilities(
            id.clone(),
            eye.clone(),
            game.eyes.get(eye).ok_or(FORBIDDEN)?.view.clone(),
        ),
        Add { eye } | Remove { eye } => {
            let e = game.eyes.get_mut(eye).ok_or(FORBIDDEN)?;
            let add = matches!(req, Add { .. });
            if add {
                e.add(id, eye.to_owned(), game.until)
            } else {
                e.remove(a)
            }
            log(
                if add { "game.add" } else { "game.remove" },
                &format!("game={id} camera={}", e.view.camera),
            );
            Work::Done(json!({"added":add}))
        }
        Disconnect {} => {
            for e in game.eyes.values_mut() {
                e.remove(a)
            }
            log("game.disconnect", id);
            let key = id.clone();
            games.remove(&key);
            Work::Done(json!({"disconnected":true}))
        }
        Look { eyes } => {
            if eyes.is_empty()
                || eyes.len() > 4
                || eyes.iter().collect::<BTreeSet<_>>().len() != eyes.len()
            {
                return Err(BAD);
            }
            Work::Action(eyes.iter().map(|e| live(e)).collect::<Http<Vec<_>>>()?)
        }
        Watch { eye }
        | Observe { eye, .. }
        | Change { eye, .. }
        | Count { eye, .. }
        | Find { eye, .. }
        | Ask { eye, .. }
        | Recent { eye }
        | Footage { eye, .. }
        | Move { eye, .. }
        | Renew { eye }
        | Stop { eye } => Work::Action(vec![live(eye)?]),
    })
}

async fn capabilities(a: &Shared, g: &Grant, id: &str, eye: &str, v: &View) -> Http<Value> {
    let c = lookup(a, &v.camera)?;
    let positions =
        if !v.presets.is_empty() && has(g, "eyes.preset") && !tapo::automatic(a, &v.camera) {
            controls::list(&c, &v.presets)
        } else {
            vec![]
        };
    let clips = v.recent && a.recording.recent_enabled(&v.camera) && has(g, "eyes.recent");
    let questions = has(g, "eyes.question")
        && v.provider
            .as_ref()
            .is_some_and(|m| intelligence::game_model(a, &v.camera, &m.id, &m.revision).is_ok());
    let vision = has(g, "eyes.objects") && vision::game_ready(a, &v.camera).await;
    let reply=g.call(a,json!({"op":"capabilities","camera":v.camera,"clips":clips,"questions":questions,"vision":vision,"movement":!positions.is_empty()})).await?;
    let [l, t, r, b] = images::bounds(v.crop)?;
    if !a
        .host
        .kurokoro
        .0
        .lock()
        .unwrap()
        .get(id)
        .is_some_and(|game| game.eyes.contains_key(eye) && game.until > Instant::now())
    {
        return Err(FORBIDDEN);
    }
    Ok(
        json!({"eye":eye,"width":r-l,"height":b-t,"features":reply["features"],"fps":v.fps,"presets":positions,
        "audio":clips && v.audio && has(g,"eyes.audio"),"archive":clips && v.archive && has(g,"eyes.archive"),"speaker":false}),
    )
}

async fn look(a: &Shared, g: &Grant, channels: &[Arc<Live>], wait: bool) -> Http<Value> {
    let mut tasks = tokio::task::JoinSet::new();
    for (index, l) in channels.iter().enumerate() {
        let (a, g, l) = (a.clone(), g.clone(), l.clone());
        tasks.spawn(async move {
            let _lock=l.busy.try_lock().map_err(|_|LIMIT)?;
            let p=l.picture(&a,&g,WHOLE,wait).await?;
            Ok::<_,StatusCode>((index,json!({"eye":l.eye,"stamp":p.stamp,"elapsedMs":p.elapsed_ms,"jpeg":STANDARD.encode(p.pixels),"width":p.width,"height":p.height})))
        });
    }
    let mut out = vec![Value::Null; channels.len()];
    while let Some(result) = tasks.join_next().await {
        let (i, data) = result.map_err(|_| ERROR)??;
        out[i] = data;
    }
    Ok(json!({"frames":out}))
}

impl Live {
    async fn analyze(&self, a: &Shared, g: &Grant, zone: Rect) -> Http<Value> {
        if !has(g, "eyes.observe") {
            return Err(FORBIDDEN);
        }
        let p = self.picture(a, g, zone, false).await?;
        let prior = self
            .prior
            .lock()
            .unwrap()
            .take()
            .filter(|(z, time, _)| *z == zone && time.elapsed() <= IDLE)
            .map(|(_, _, sample)| sample);
        let r=g.call(a,json!({"op":"analyze","camera":self.view.camera,"jpeg":STANDARD.encode(&p.pixels),"prior":prior})).await?;
        self.check(a, g)?;
        *self.prior.lock().unwrap() = Some((
            zone,
            Instant::now(),
            r["sample"].as_str().ok_or(UNAVAILABLE)?.to_owned(),
        ));
        Ok(
            json!({"stamp":p.stamp,"colour":r["colour"],"colours":r["colours"],"changed":r["changed"],"percent":r["percent"],"box":r["box"]}),
        )
    }
    async fn objects(
        &self,
        a: &Shared,
        g: &Grant,
        zone: Rect,
        query: Option<&str>,
        find: bool,
    ) -> Http<Value> {
        if !has(g, "eyes.objects") {
            return Err(FORBIDDEN);
        }
        if query.is_some_and(|s| !label(s)) {
            return Err(BAD);
        }
        let p = self.picture(a, g, zone, false).await?;
        let (worker, objects) =
            vision::game_objects(a, &self.view.camera, &p.pixels, p.stamp).await?;
        self.check(a, g)?;
        let result=g.call(a,json!({"op":"objects","camera":self.view.camera,"objects":objects,"label":query.unwrap_or("")})).await?;
        if !worker.valid(a) {
            return Err(CONFLICT);
        }
        let mut response = json!({"stamp":p.stamp,"count":result["count"]});
        if find {
            response["matches"] = result["matches"].clone()
        }
        Ok(response)
    }
}

async fn execute(a: &Shared, g: &Grant, req: Request, channels: &[Arc<Live>]) -> Http<Response> {
    use Request::*;
    let l = &channels[0];
    let v = &l.view;
    if matches!(req, Look { .. } | Watch { .. }) {
        return Ok(Json(look(a, g, channels, matches!(req, Watch { .. })).await?).into_response());
    }
    if matches!(req, Move { .. } | Renew { .. } | Stop { .. }) {
        if !has(g, "eyes.preset") || v.presets.is_empty() {
            return Err(FORBIDDEN);
        }
        let (action, preset) = match req {
            Move { preset, .. } if v.presets.contains(&preset) => ("preset", preset),
            Renew { .. } => ("renew", String::new()),
            Stop { .. } => ("stop", String::new()),
            _ => return Err(FORBIDDEN),
        };
        controls::game(a, &l.actor, &v.camera, action, preset).await?;
        return Ok(Json(json!({"acknowledged":true})).into_response());
    }
    let _busy = l.busy.try_lock().map_err(|_| LIMIT)?;
    let result = match req {
        Observe { zone, .. } | Change { zone, .. } => {
            l.analyze(a, g, zone.unwrap_or(WHOLE)).await?
        }
        Count { zone, label, .. } => {
            l.objects(a, g, zone.unwrap_or(WHOLE), label.as_deref(), false)
                .await?
        }
        Find { zone, label, .. } => {
            l.objects(a, g, zone.unwrap_or(WHOLE), Some(&label), true)
                .await?
        }
        Ask { zone, text, .. } => {
            let m = v.provider.as_ref().ok_or(FORBIDDEN)?;
            if !has(g, "eyes.question") {
                return Err(FORBIDDEN);
            }
            let p = l.picture(a, g, zone.unwrap_or(WHOLE), false).await?;
            let answer =
                intelligence::game_ask(a, &v.camera, &m.id, &m.revision, &text, &p.pixels).await?;
            json!({"stamp":p.stamp,"reply":answer})
        }
        Recent { .. } => l.recent(a, g).await?,
        Footage { clip, .. } => {
            let bytes = l.footage(a, g, &clip).await?;
            return Ok(([(header::CONTENT_TYPE, "video/mp4")], bytes).into_response());
        }
        _ => return Err(BAD),
    };
    Ok(Json(result).into_response())
}

pub async fn game(
    State(a): State<Shared>,
    h: HeaderMap,
    Json(req): Json<Request>,
) -> Http<Response> {
    use std::sync::atomic::AtomicU64;
    static REFUSED: AtomicU64 = AtomicU64::new(0);
    let result = serve(&a, &h, req).await;
    if let Err(status) = result {
        let n = REFUSED.fetch_add(1, Ordering::Relaxed) + 1;
        // Bound the audit rate even if a client ignores the retry limit.
        if n.is_power_of_two() || n.is_multiple_of(128) {
            log(
                "game.request_failed",
                &format!("status={} total={n}", status.as_u16()),
            );
        }
    }
    result
}
async fn serve(a: &Shared, h: &HeaderMap, req: Request) -> Http<Response> {
    let digest = bearer(h)?;
    let g = assigned(a, None)?;
    match dispatch(a, &digest, &req)? {
        Work::Done(data) => Ok(Json(data).into_response()),
        Work::Capabilities(id, eye, v) => {
            Ok(Json(capabilities(a, &g, &id, &eye, &v).await?).into_response())
        }
        Work::Action(channels) => {
            use Request::*;
            let op = match &req {
                Look { .. } => "look",
                Watch { .. } => "watch",
                Observe { .. } => "observe",
                Change { .. } => "change",
                Count { .. } => "count",
                Find { .. } => "find",
                Ask { .. } => "ask",
                Recent { .. } => "recent",
                Footage { .. } => "footage",
                Move { .. } => "move",
                Renew { .. } => "renew",
                Stop { .. } => "stop",
                _ => return Err(BAD),
            };
            let verify = || channels.iter().try_for_each(|l| l.check(a, &g));
            verify()?;
            let call = execute(a, &g, req, &channels);
            tokio::pin!(call);
            let result = loop {
                tokio::select! {
                    result=&mut call=>break result,
                    _=tokio::time::sleep(Duration::from_millis(80))=>verify()?
                }
            };
            verify()?;
            if result.is_ok() {
                for channel in channels.iter() {
                    channel.used(op);
                }
            }
            result
        }
    }
}
