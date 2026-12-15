//! ONVIF Imaging 2.0. Edit one advertised control, then read its value back.
use super::{call, escape, field, services, verify};
use crate::*;
use roxmltree::Document;

const FIELDS: [&str; 4] = ["Brightness", "Contrast", "ColorSaturation", "Sharpness"];
const FAIL: StatusCode = StatusCode::BAD_GATEWAY;
const STALE: StatusCode = StatusCode::CONFLICT;
const UNSUPPORTED: StatusCode = StatusCode::UNPROCESSABLE_ENTITY;
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "lowercase")]
pub enum Change {
    Read,
    Set {
        name: String,
        previous: f64,
        value: f64,
        confirm: bool,
    },
}

#[derive(Serialize)]
struct Field {
    name: &'static str,
    value: f64,
    min: f64,
    max: f64,
}

fn settings(raw: &str, options: &str) -> Result<Vec<Field>> {
    let view = Document::parse(raw)?;
    let settings = view
        .descendants()
        .find(|n| n.has_tag_name("ImagingSettings"))
        .ok_or("imaging")?;
    let limits = Document::parse(options)?;
    let mut result = vec![];
    for name in FIELDS {
        let Some(span) = limits.descendants().find(|n| n.has_tag_name(name)) else {
            continue;
        };
        let (Ok(value), Ok(min), Ok(max)) = (
            field(settings, name).parse::<f64>(),
            field(span, "Min").parse::<f64>(),
            field(span, "Max").parse::<f64>(),
        ) else {
            continue;
        };
        if (-100000.0..=100000.0).contains(&min)
            && (min..=100000.0).contains(&max)
            && min < max
            && (min..=max).contains(&value)
        {
            result.push(Field {
                name,
                min,
                max,
                value,
            })
        }
    }
    Ok(result)
}

async fn token(login: &Login) -> Result<String> {
    let raw = call(login, "media", "GetProfiles", "").await?;
    let doc = Document::parse(&raw)?;
    let token = doc
        .descendants()
        .filter(|n| n.has_tag_name("VideoSourceConfiguration"))
        .map(|n| field(n, "SourceToken"))
        .find(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        .ok_or("source")?;
    Ok(format!(
        "<t:VideoSourceToken>{}</t:VideoSourceToken>",
        escape(&token)
    ))
}

async fn controls(login: &Login, source: &str, range: &str) -> Result<Vec<Field>> {
    settings(
        &call(login, "imaging", "GetImagingSettings", source).await?,
        range,
    )
}

async fn apply(a: &Shared, s: &Session, id: &str, change: Change) -> Reply {
    let _slot = SLOTS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let c = lookup(a, id)?;
    verify(&c).await.map_err(|_| FAIL)?;
    let mut login = c.login.clone();
    login.services = services(&login).await.map_err(|_| FAIL)?;
    if login.services.imaging.is_none() {
        return Err(UNSUPPORTED);
    }
    let source = token(&login).await.map_err(|_| UNSUPPORTED)?;
    let range = call(&login, "imaging", "GetOptions", &source)
        .await
        .map_err(|_| UNSUPPORTED)?;
    let mut fields = controls(&login, &source, &range)
        .await
        .map_err(|_| UNSUPPORTED)?;
    if fields.is_empty() {
        return Err(UNSUPPORTED);
    }
    let current = || {
        if !s.alive.load(Ordering::Acquire) || s.until <= Instant::now() {
            return Err(DENIED);
        }
        let now = lookup(a, id)?;
        if now.login != c.login || now.identity != c.identity {
            return Err(STALE);
        }
        Ok(())
    };
    if let Change::Set {
        name,
        value,
        previous,
        confirm,
    } = change
    {
        let f = fields.iter().find(|r| r.name == name).ok_or(BAD)?;
        if !confirm || !(f.min..=f.max).contains(&value) || value.fract() != 0.0 {
            return Err(BAD);
        }
        if f.value != previous {
            return Err(STALE);
        }
        let _guard = a.camera_ops.try_lock().map_err(|_| STALE)?;
        current()?;
        let body = format!(
            "{source}<t:ImagingSettings><x:{0}>{1}</x:{0}></t:ImagingSettings><t:ForcePersistence>true</t:ForcePersistence>",
            f.name, value as i32
        );
        log("camera.imaging.request", &format!("{id} field={name}"));
        call(&login, "imaging", "SetImagingSettings", &body)
            .await
            .map_err(|_| FAIL)?;
        fields = controls(&login, &source, &range).await.map_err(|_| FAIL)?;
        if !fields.iter().any(|f| f.name == name && f.value == value) {
            return Err(STALE);
        }
        log("camera.imaging.confirmed", &format!("{id} field={name}"));
    }
    current()?;
    Ok(Json(json!({"fields":fields})))
}
pub async fn handle(
    State(a): State<Shared>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(change): Json<Change>,
) -> Reply {
    let user = session(&a, &h)?;
    user.require_admin()?;
    let cam = lookup(&a, &id)?;
    log("camera.imaging.read", &cam.id);
    let result = tokio::time::timeout(Duration::from_secs(14), apply(&a, &user, &cam.id, change))
        .await
        .unwrap_or(Err(StatusCode::GATEWAY_TIMEOUT));
    if let Err(status) = &result {
        log(
            "camera.imaging.failed",
            &format!("{} status={}", cam.id, status.as_u16()),
        )
    }
    result
}
