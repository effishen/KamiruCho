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
    a.db.lock().unwrap().save(c).map_err(|_| ERROR)?;
    if changed {
        host::kurokoro::forget_camera(a, &c.id);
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
    Ok(Json(json!({"fault":a.streams.state(&id,profile)})))
}
