//! Camera management never returns stored login details or ONVIF service addresses.
use crate::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    action: String,
    name: Option<String>,
    confirm: Option<bool>,
    orientation: Option<Orientation>,
    expected: Option<Orientation>,
}

pub async fn save(a: &Shared, c: &Camera) -> std::result::Result<(), StatusCode> {
    let changed = lookup(a, &c.id).is_ok_and(|before| {
        before.urls != c.urls
            || before.login.ip != c.login.ip
            || before.login.port != c.login.port
            || before.login.user != c.login.user
            || before.login.secret != c.login.secret
            || before.token != c.token
    });
    if changed {
        host::kamiru_api::forget_camera(a, &c.id)?;
    }
    a.db.lock().unwrap().save(c).map_err(|_| ERROR)?;
    if changed {
        a.frames.invalidate(&c.id);
        a.controls.clear(&c.id).await;
        recording::device_changed(a, &c.id, false).await?;
    }
    Ok(())
}

pub async fn manage(
    State(a): State<Shared>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(edit): Json<Edit>,
) -> Reply {
    session(&a, &h)?.require_admin()?;
    tokio::spawn(async move {
        let _guard = a.camera_ops.lock().await;
        let mut c = lookup(&a, &id)?;
        match edit.action.as_str() {
            "rename" => {
                let name = edit.name.ok_or(BAD)?.trim().to_owned();
                if name.is_empty() || name.len() > 160 || name.chars().any(char::is_control) {
                    return Err(BAD);
                }
                c.login.name = name;
                a.db.lock().unwrap().save(&c).map_err(|_| ERROR)?;
            }
            "orientation" => {
                let next = edit.orientation.ok_or(BAD)?;
                if edit.expected != Some(c.orientation) {
                    return Err(StatusCode::CONFLICT);
                }
                if next != c.orientation {
                    c.orientation = next;
                    let paused = recording::reorient(&a, &c).await?;
                    log(
                        "camera.orientation.applied",
                        &format!("{id} paused_rules={paused}"),
                    );
                }
            }
            "refresh" => {
                log("credential.use", &format!("{id} purpose=refresh"));
                let mut updated = onvif::inspect(c.login.clone())
                    .await
                    .map_err(|_| StatusCode::BAD_GATEWAY)?;
                if updated.identity != c.identity {
                    return Err(StatusCode::CONFLICT);
                }
                updated.inherit(&c);
                save(&a, &updated).await?;
                c = updated;
            }
            "remove" if edit.confirm == Some(true) => {
                preferences::remember(&a, &c).map_err(|_| ERROR)?;
                a.frames.invalidate(&id);
                a.controls.clear(&id).await;
                host::remove_camera(&a, &id).await?;
                recording::device_changed(&a, &id, true).await?;
                a.notify();
                log("camera.removed", &id);
                return Ok(Json(json!({"removed":id})));
            }
            _ => return Err(BAD),
        }
        a.notify();
        log(&format!("camera.{}", edit.action), &id);
        Ok(Json(overview(&c)))
    })
    .await
    .map_err(|_| ERROR)?
}
pub async fn source(
    State(a): State<Shared>,
    h: HeaderMap,
    Path((id, profile)): Path<(String, u8)>,
) -> Reply {
    let s = session(&a, &h)?;
    if !s.permissions(&id).view {
        return Err(StatusCode::FORBIDDEN);
    }
    let (fault, waiting) = a.streams.state(&id, profile);
    Ok(Json(json!({
        "fault": fault,
        "waiting": waiting,
        "ready": a.streams.ready(&id, profile),
        "lowReady": profile == 1 && a.streams.ready(&id, 2)
    })))
}

/// A new local identity check and a short sample of each profile. Leave
/// registration, saved credentials, motor position and recordings alone.
pub async fn local(State(a): State<Shared>, h: HeaderMap, Path(id): Path<String>) -> Reply {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
    let s = session(&a, &h)?;
    s.require_admin()?;
    let _slot = SLOTS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let c = lookup(&a, &id)?;
    let check = || {
        if !s.valid() {
            return Err(DENIED);
        }
        let now = lookup(&a, &id)?;
        if now.identity != c.identity
            || now.login != c.login
            || now.urls != c.urls
            || now.firmware != c.firmware
        {
            return Err(StatusCode::CONFLICT);
        }
        Ok(())
    };
    log("credential.use", &format!("{id} purpose=local_check"));
    let result = tokio::time::timeout(Duration::from_secs(14), async {
        let firmware_matches = match onvif::verify_firmware(&c).await {
            Ok(matches) => matches,
            Err(reason) => {
                check()?;
                let state = match reason {
                    onvif::Verification::Credentials => "account",
                    onvif::Verification::Identity => "identity",
                    onvif::Verification::Unavailable => "offline",
                };
                log("camera.local.failed", &format!("{id} reason={state}"));
                return Ok(Json(json!({"status":state})));
            }
        };
        check()?;
        let mut samples = a.streams.sample(&c);
        let streams = async {
            let mut tick = 0;
            loop {
                tick += 1;
                tokio::time::sleep(Duration::from_millis(250)).await;
                check()?;
                let report = samples
                    .iter_mut()
                    .map(media::Sample::report)
                    .collect::<Vec<_>>();
                if tick >= 32 || (tick >= 8 && report.iter().all(|v| v["fresh"] == true)) {
                    return Ok::<_, StatusCode>(report);
                }
            }
        };
        let feedback = async {
            c.capabilities.feedback && !c.token.is_empty() && onvif::feedback(&c).await.is_ok()
        };
        let (sources, clock, position) = tokio::join!(streams, onvif::clock(&c.login), feedback);
        let sources = sources?;
        check()?;
        let fresh = sources.iter().filter(|v| v["fresh"] == true).count();
        let state = if !sources.is_empty() && fresh == sources.len() {
            "ready"
        } else {
            "partial"
        };
        log(
            "camera.local.checked",
            &format!("{id} state={state} fresh={fresh} feedback={position}"),
        );
        Ok(Json(
            json!({"status":state,"sources":sources,"clockDelta":clock,"feedback":position,
            "firmwareChanged":!firmware_matches}),
        ))
    })
    .await
    .unwrap_or(Err(StatusCode::GATEWAY_TIMEOUT));
    if let Err(code) = result.as_ref() {
        log(
            "camera.local.failed",
            &format!("{id} status={}", code.as_u16()),
        );
    }
    result
}
