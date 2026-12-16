//! Versioned, cookie-free HTTPS protocol. Pull one fresh frame per watch
//! request. A slow client accumulates no queue or durable media.
use super::*;
use images::Output;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum Request {
    Pair {},
    Cameras {},
    Capabilities {
        camera: String,
    },
    Open {
        camera: String,
    },
    Release {
        camera: String,
    },
    Suspend {},
    Disconnect {},
    Snapshot {
        cameras: Vec<String>,
    },
    Watch {
        camera: String,
    },
    Observe {
        camera: String,
        zone: Option<Rect>,
    },
    Change {
        camera: String,
        zone: Option<Rect>,
    },
    Count {
        camera: String,
        zone: Option<Rect>,
        label: Option<String>,
    },
    Find {
        camera: String,
        zone: Option<Rect>,
        label: String,
    },
    Ask {
        camera: String,
        zone: Option<Rect>,
        text: String,
    },
    Recent {
        camera: String,
    },
    Footage {
        camera: String,
        clip: String,
    },
    Move {
        camera: String,
        preset: String,
    },
    Renew {
        camera: String,
    },
    Stop {
        camera: String,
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
    if key.len() != 43
        || !key
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || matches!(v, b'-' | b'_'))
    {
        return Err(DENIED);
    }
    Ok(sha256(key.as_bytes()))
}
fn dispatch(a: &Shared, digest: &[u8; 32], req: &Request) -> Http<Work> {
    use Request::*;
    let mut registry = a.host.kamiru_api.0.lock().unwrap();
    if !registry.enabled {
        return Err(DENIED);
    }
    let apps = &mut registry.apps;
    let (id, client) = apps
        .iter_mut()
        .find(|(_, v)| memcmp::eq(&v.digest, digest))
        .ok_or(DENIED)?;
    client.authorize(Instant::now())?;
    let left = client
        .remaining(Instant::now())
        .map(|s| s.as_secs_f64().ceil() as u64);
    if !client.paired {
        if !matches!(req, Pair {}) {
            return Err(DENIED);
        }
        let token = secret()?;
        client.digest = sha256(token.as_bytes());
        client.paired = true;
        let key = id.clone();
        if let Err(e) = registry.save(a, true, |_, _| true) {
            // No token may escape before its digest is durably saved.
            registry.apps.remove(&key);
            return Err(e);
        }
        log("api.paired", &key);
        return Ok(Work::Done(
            json!({"token":token,"version":1,"remaining":left}),
        ));
    }
    let live = |id: &str| {
        client
            .channels
            .get(id)
            .and_then(|e| e.active.clone())
            .filter(|l| l.valid())
            .ok_or(FORBIDDEN)
    };
    Ok(match req {
        Pair {} => return Err(DENIED),
        Cameras {} => {
            let cameras = client
                .channels
                .iter()
                .map(|(camera, channel)| {
                    json!({
                        "camera": camera,
                        "name": channel.view.alias,
                        "fps": channel.view.fps,
                        "active": channel.active.is_some()
                    })
                })
                .collect::<Vec<_>>();
            Work::Done(json!({"cameras":cameras,"remaining":left}))
        }
        Capabilities { camera } => Work::Capabilities(
            id.clone(),
            camera.clone(),
            client.channels.get(camera).ok_or(FORBIDDEN)?.view.clone(),
        ),
        Open { camera } | Release { camera } => {
            let e = client.channels.get_mut(camera).ok_or(FORBIDDEN)?;
            let opening = matches!(req, Open { .. });
            if opening {
                e.open(id, camera.to_owned(), client.until)
            } else {
                e.release(a)
            }
            log(
                if opening { "api.open" } else { "api.release" },
                &format!("client={id} camera={}", e.view.camera),
            );
            Work::Done(json!({"active":opening}))
        }
        Suspend {} => {
            for e in client.channels.values_mut() {
                e.release(a);
            }
            log("api.suspend", id);
            Work::Done(json!({"suspended":true}))
        }
        Disconnect {} => {
            let key = id.clone();
            registry.revoke(a, |id, _| id != key)?;
            log("api.disconnect", &key);
            Work::Done(json!({"disconnected":true}))
        }
        Snapshot { cameras } => {
            if cameras.is_empty()
                || cameras.len() > 4
                || cameras.iter().collect::<BTreeSet<_>>().len() != cameras.len()
            {
                return Err(BAD);
            }
            Work::Action(cameras.iter().map(|e| live(e)).collect::<Http<Vec<_>>>()?)
        }
        Watch { camera }
        | Observe { camera, .. }
        | Change { camera, .. }
        | Count { camera, .. }
        | Find { camera, .. }
        | Ask { camera, .. }
        | Recent { camera }
        | Footage { camera, .. }
        | Move { camera, .. }
        | Renew { camera }
        | Stop { camera } => Work::Action(vec![live(camera)?]),
    })
}

async fn capabilities(a: &Shared, id: &str, camera: &str, v: &View) -> Http<Value> {
    let c = lookup(a, &v.camera)?;
    let positions = if !v.presets.is_empty() && !tapo::automatic(a, &v.camera) {
        controls::list(&c, &v.presets)
    } else {
        vec![]
    };
    let clips = v.recent && a.recording.recent_enabled(&v.camera);
    let questions = v
        .provider
        .as_ref()
        .is_some_and(|m| intelligence::app_model(a, &v.camera, &m.id, &m.revision).is_ok());
    let vision = v.objects && vision::app_ready(a, &v.camera).await;
    let mut features = vec!["snapshot", "watch", "observe", "change"];
    if vision {
        features.extend(["count", "find"]);
    }
    if questions {
        features.push("ask");
    }
    if clips {
        features.extend(["recent", "footage"]);
    }
    if !positions.is_empty() {
        features.extend(["move", "renew", "stop"]);
    }
    let [l, t, r, b] = images::bounds(v.crop)?;
    ready(a)?;
    if !a
        .host
        .kamiru_api
        .0
        .lock()
        .unwrap()
        .apps
        .get(id)
        .is_some_and(|app| app.channels.contains_key(camera) && !app.expired(Instant::now()))
    {
        return Err(FORBIDDEN);
    }
    Ok(json!({
        "camera": camera, "width": r-l, "height": b-t,
        "features": features, "fps": v.fps, "presets": positions,
        "audio": clips && v.audio, "archive": clips && v.archive, "speaker": false
    }))
}

async fn snapshot(a: &Shared, channels: &[Arc<Live>], wait: bool) -> Http<Value> {
    let mut tasks = tokio::task::JoinSet::new();
    for (index, l) in channels.iter().enumerate() {
        let (a, l) = (a.clone(), l.clone());
        tasks.spawn(async move {
            let _lock = l.busy.try_lock().map_err(|_| LIMIT)?;
            let output = if wait { Output::Watch } else { Output::Jpeg };
            let p = l.picture(&a, WHOLE, output).await?;
            let frame = json!({
                "camera": l.handle, "stamp": p.stamp, "elapsedMs": p.elapsed_ms,
                "jpeg": STANDARD.encode(p.pixels), "width": p.width, "height": p.height
            });
            Ok::<_, StatusCode>((index, frame))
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
    async fn analyze(&self, a: &Shared, zone: Rect) -> Http<Value> {
        let p = self.picture(a, zone, Output::Sample).await?;
        let mut previous = self.prior.lock().unwrap();
        self.check(a)?;
        let prior = previous
            .take()
            .filter(|(area, when, _)| *area == zone && when.elapsed() <= IDLE);
        let result = analysis::changes(
            &p.pixels,
            prior.as_ref().map(|v| v.2.as_slice()),
            self.view.change,
            p.stamp,
        )?;
        *previous = Some((zone, Instant::now(), p.pixels));
        Ok(result)
    }
    async fn objects(
        &self,
        a: &Shared,
        zone: Rect,
        query: Option<&str>,
        find: bool,
    ) -> Http<Value> {
        if !self.view.objects {
            return Err(FORBIDDEN);
        }
        if query.is_some_and(|s| !label(s)) {
            return Err(BAD);
        }
        let p = self.picture(a, zone, Output::Jpeg).await?;
        let (worker, objects) =
            vision::app_objects(a, &self.view.camera, &p.pixels, p.stamp).await?;
        self.check(a)?;
        if !worker.valid(a) {
            return Err(CONFLICT);
        }
        analysis::objects(objects, query, find, p.stamp)
    }
}

async fn execute(a: &Shared, req: Request, channels: &[Arc<Live>]) -> Http<Response> {
    use Request::*;
    let l = &channels[0];
    let v = &l.view;
    if matches!(req, Snapshot { .. } | Watch { .. }) {
        return Ok(Json(snapshot(a, channels, matches!(req, Watch { .. })).await?).into_response());
    }
    if matches!(req, Move { .. } | Renew { .. } | Stop { .. }) {
        if v.presets.is_empty() {
            return Err(FORBIDDEN);
        }
        let (action, preset) = match req {
            Move { preset, .. } if v.presets.contains(&preset) => ("preset", preset),
            Renew { .. } => ("renew", String::new()),
            Stop { .. } => ("stop", String::new()),
            _ => return Err(FORBIDDEN),
        };
        controls::external(a, &l.actor, &v.camera, action, preset).await?;
        return Ok(Json(json!({"acknowledged":true})).into_response());
    }
    let _busy = l.busy.try_lock().map_err(|_| LIMIT)?;
    let result = match req {
        Observe { zone, .. } | Change { zone, .. } => l.analyze(a, zone.unwrap_or(WHOLE)).await?,
        Count { zone, label, .. } => {
            l.objects(a, zone.unwrap_or(WHOLE), label.as_deref(), false)
                .await?
        }
        Find { zone, label, .. } => {
            l.objects(a, zone.unwrap_or(WHOLE), Some(&label), true)
                .await?
        }
        Ask { zone, text, .. } => {
            let m = v.provider.as_ref().ok_or(FORBIDDEN)?;
            let p = l.picture(a, zone.unwrap_or(WHOLE), Output::Jpeg).await?;
            let answer =
                intelligence::app_ask(a, &v.camera, &m.id, &m.revision, &text, &p.pixels).await?;
            json!({"stamp":p.stamp,"reply":answer})
        }
        Recent { .. } => l.recent(a).await?,
        Footage { clip, .. } => {
            let bytes = l.footage(a, &clip).await?;
            return Ok(([(header::CONTENT_TYPE, "video/mp4")], bytes).into_response());
        }
        _ => return Err(BAD),
    };
    Ok(Json(result).into_response())
}

pub async fn client(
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
                "api.request_failed",
                &format!("status={} total={n}", status.as_u16()),
            );
        }
    }
    result
}
async fn serve(a: &Shared, h: &HeaderMap, req: Request) -> Http<Response> {
    let digest = bearer(h)?;
    ready(a)?;
    match dispatch(a, &digest, &req)? {
        Work::Done(data) => Ok(Json(data).into_response()),
        Work::Capabilities(id, camera, v) => {
            Ok(Json(capabilities(a, &id, &camera, &v).await?).into_response())
        }
        Work::Action(channels) => {
            use Request::*;
            let op = match &req {
                Snapshot { .. } => "snapshot",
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
            let verify = || channels.iter().try_for_each(|l| l.check(a));
            verify()?;
            let call = execute(a, req, &channels);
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
