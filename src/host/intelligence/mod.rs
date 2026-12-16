//! Admin-only conversational queries. Restrict every source again in Core.
mod cli;
mod provider;
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::sync::atomic::AtomicU64;
use tokio::sync::Semaphore;

pub const ID: &str = "effishen.intelligence";
const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
type Http<T> = std::result::Result<T, StatusCode>;
struct Preview {
    session: String,
    revision: String,
    camera: String,
    picture: Arc<frames::Picture>,
}
#[derive(Default)]
pub struct Engine {
    stills: Mutex<HashMap<String, Preview>>,
    logins: Mutex<HashMap<cli::Source, cli::LoginFlow>>,
    epoch: AtomicU64,
}
impl Engine {
    pub(super) fn clear(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.stills.lock().unwrap().clear();
        self.logins.lock().unwrap().clear();
    }
}
pub(super) fn forget(db: &store::Store) -> Result<()> {
    provider::erase(db)
}

fn permits(g: &Grant, cap: &str) -> bool {
    g.pkg.manifest.capabilities.iter().any(|s| s == cap)
}
fn text_ok(s: &str, n: usize) -> bool {
    !s.trim().is_empty()
        && s.len() <= n
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Request {
    op: String,
    text: Option<String>,
    camera: Option<String>,
    zone: Option<String>,
    since: Option<i64>,
    until: Option<i64>,
    offset: Option<i32>,
    context: Option<Value>,
    reference: Option<String>,
    jpeg: Option<String>,
    propose: Option<bool>,
    query: Option<Value>,
    source: Option<cli::Source>,
    ticket: Option<String>,
    profile: Option<provider::Profile>,
    activity: Option<provider::Activity>,
    model_revision: Option<String>,
    provider: Option<String>,
    revision: Option<String>,
    still: Option<String>,
}

fn inputs(a: &App, g: &Grant, v: Option<&Grant>) -> Http<(Vec<Value>, Vec<String>, Value)> {
    let ids = &g.selection.cameras;
    let allowed: Vec<_> = ids
        .iter()
        .filter(|c| v.is_some_and(|v| v.selection.cameras.contains(c)))
        .cloned()
        .collect();
    let cams =
        a.db.lock()
            .unwrap()
            .cameras()
            .map_err(|_| ERROR)?
            .into_iter()
            .filter(|c| ids.contains(&c.id))
            .map(|c| json!({"id":c.id,"name":c.login.name}))
            .collect();
    let zones = if allowed.is_empty() {
        json!([])
    } else {
        a.host
            .vision
            .with(a, |db| vision::index::regions(db, &allowed))
            .map(Value::Array)
            .map_err(|_| UNAVAILABLE)?
    };
    Ok((cams, allowed, zones))
}

async fn execute(a: &Shared, g: &Grant, r: Request, v: Option<&Grant>) -> Http<Value> {
    let (cameras, allowed, zones) = inputs(a, g, v)?;
    if r.op == "options" {
        return Ok(json!({"indexed":allowed,"zones":zones,"providers":provider::list(a)?}));
    }
    if r.op == "reference" {
        let v = v.ok_or(UNAVAILABLE)?;
        let id = r
            .camera
            .as_ref()
            .or_else(|| allowed.first())
            .ok_or(FORBIDDEN)?;
        if !allowed.contains(id) {
            return Err(FORBIDDEN);
        }
        let jpeg = r.jpeg.filter(|s| s.len() <= 700000).ok_or(BAD)?;
        let result = v
            .call(a, json!({"op":"reference","camera":id,"jpeg":jpeg}))
            .await?;
        log("intelligence.reference", id);
        return Ok(json!({"signature":result["signature"],"color":result["color"]}));
    }
    let plan = if matches!(r.op.as_str(), "earlier" | "later") {
        json!({"intent":"search","query":r.query.ok_or(BAD)?})
    } else {
        let text = r.text.filter(|t| text_ok(t, 1024)).ok_or(BAD)?;
        let offset = r.offset.unwrap_or_default();
        let context = r.context.unwrap_or(Value::Null);
        if !(-840..=840).contains(&offset)
            || context.to_string().len() > 4096
            || r.zone.as_ref().is_some_and(|z| z.len() > 64)
            || r.reference
                .as_ref()
                .is_some_and(|s| s.len() != 36 || STANDARD.decode(s).is_err())
        {
            return Err(BAD);
        }
        if let Some(anchor) = context["anchor"].as_object() {
            let id = anchor.get("camera").and_then(Value::as_str).ok_or(BAD)?;
            if !allowed.iter().any(|c| c == id) {
                return Err(FORBIDDEN);
            }
        }
        if let Some(id) = context["draft"]["camera"]
            .as_str()
            .filter(|id| !id.is_empty())
            && !g.selection.cameras.iter().any(|c| c == id)
        {
            return Err(FORBIDDEN);
        }
        let input = json!({"op":"interpret","text":text,"now":frames::now_ms(),
            "cameras":cameras,"zones":zones,"camera":r.camera,"zone":r.zone,
            "since":r.since,"until":r.until,"context":context,"offset":offset,
            "reference":r.reference,"propose":r.propose.unwrap_or(false)});
        g.call(a, input).await?
    };
    match plan["intent"].as_str() {
        Some("clarify") => return Ok(json!({"intent":"clarify","note":plan["note"]})),
        Some("proposal") if permits(g, "rules.propose") => {
            log("intelligence.proposal", "draft only");
            return Ok(json!({"intent":"proposal","draft":plan["draft"],"note":plan["note"]}));
        }
        Some("time") => {
            if !allowed.iter().any(|c| plan["point"]["camera"] == *c) {
                return Err(FORBIDDEN);
            }
            log("intelligence.locate", "admin");
            return Ok(json!({"intent":"time","point":plan["point"],"note":plan["note"]}));
        }
        Some("search") => {}
        _ => return Err(BAD),
    }
    if allowed.is_empty() || v.is_none() {
        return Ok(
            json!({"intent":"clarify","note":"No index is available for this camera. Check Intelligence coverage."}),
        );
    }
    let mut f: vision::index::Filter =
        serde_json::from_value(plan["query"].clone()).map_err(|_| BAD)?;
    if f.camera.as_ref().is_some_and(|c| !allowed.contains(c)) {
        return Ok(
            json!({"intent":"clarify","note":"Include this camera in Intelligence to search its observations."}),
        );
    }
    if (r.op == "later" && !f.oldest_first) || (r.op == "earlier" && f.oldest_first) {
        return Err(BAD);
    }
    if f.region.is_some() && f.camera.is_none() {
        return Err(BAD);
    }
    f.archives = g.selection.archive == Some(true);
    f.limit = Some(f.limit.unwrap_or(12).clamp(1, 30));
    let _slot = vision::READS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let app = a.clone();
    let targets = allowed.clone();
    log(
        "intelligence.search",
        &format!(
            "admin oldest_first={} recorded_only={}",
            f.oldest_first, f.recorded_only
        ),
    );
    let data = tokio::task::spawn_blocking(move || {
        let db = vision::index::open(&app.state)?;
        vision::index::search(&db, &targets, &f)
    })
    .await
    .map_err(|_| ERROR)?
    .map_err(|_| BAD)?;
    if v.is_none_or(|v| !v.valid(a)) || !g.valid(a) {
        return Err(CONFLICT);
    }
    let rows = data["results"].as_array().ok_or(ERROR)?;
    let summarized = g
        .call(
            a,
            json!({"op":"answer","query":plan["query"],"rows":rows.get(..1).unwrap_or_default(),
        "count":plan["count"],"tip":plan["tip"],"coverage":data["coverage"],"more":data["more"]}),
        )
        .await?;
    let scope: Vec<String> = if let Some(id) = plan["query"]["camera"].as_str() {
        vec![id.into()]
    } else {
        allowed
    };
    Ok(
        json!({"intent":"search","note":summarized["note"],"query":plan["query"],"zone":plan["zone"],
        "samples":data,"scope":scope}),
    )
}

static PREVIEWS: Semaphore = Semaphore::const_new(2);
async fn preview(a: &Shared, g: &Grant, user: &Session, camera: &str) -> Http<Value> {
    let _slot = PREVIEWS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let c = lookup(a, camera)?;
    let mut rx = a
        .frames
        .subscribe(a, &c, if c.formats.len() > 1 { 2 } else { 1 })
        .map_err(|_| UNAVAILABLE)?;
    log("intelligence.preview", camera);
    let picture = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            rx.changed().await.map_err(|_| UNAVAILABLE)?;
            if !g.valid(a) {
                return Err(CONFLICT);
            }
            if let Some(v) = rx.borrow_and_update().clone()
                && v.taken.elapsed() < Duration::from_secs(1)
            {
                return Ok(v);
            }
        }
    })
    .await
    .map_err(|_| UNAVAILABLE)??;
    let nonce = random();
    let result = json!({"still":nonce,"camera":camera,"jpeg":STANDARD.encode(&picture.jpeg),"stamp":picture.stamp});
    let mut previews = a.host.intelligence.stills.lock().unwrap();
    if !g.valid(a) {
        return Err(CONFLICT);
    }
    previews
        .retain(|_, p| p.session != user.id && p.picture.taken.elapsed() < Duration::from_secs(45));
    if previews.len() >= 8 {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    previews.insert(
        nonce.clone(),
        Preview {
            session: user.id.clone(),
            revision: g.revision.clone(),
            camera: camera.into(),
            picture,
        },
    );
    let weak = Arc::downgrade(a);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(45)).await;
        if let Some(app) = weak.upgrade() {
            app.host.intelligence.stills.lock().unwrap().remove(&nonce);
        }
    });
    Ok(result)
}

pub async fn handle(State(a): State<Shared>, h: HeaderMap, Json(req): Json<Request>) -> Reply {
    let user = session(&a, &h)?;
    user.require_admin()?;
    let op = req.op.as_str();
    let cap = match op {
        "ask" | "options" | "earlier" | "later" | "reference" => "observations.read",
        "preview" | "discard" => "frames.still",
        "account" | "signIn" | "submitLogin" | "cancelLogin" | "loginState" | "signOut" => {
            "model.prompt"
        }
        "models" | "choose" | "discover" | "save" | "forget" | "test" | "explain" => "model.prompt",
        _ => return Err(BAD),
    };
    let g = a.host.grant(ID, Some(cap), req.camera.as_deref())?;
    let v = a
        .host
        .grant(intelligence::ID, Some("observations.write"), None)
        .ok();
    let result = match op {
        "account" | "signIn" | "submitLogin" | "cancelLogin" | "loginState" | "signOut" => {
            cli::handle(&a, &user, &g, req).await?
        }
        "models" => provider::catalogue(&a)?,
        "discover" => provider::discover(&a, &user, &g, req).await?,
        "choose" => provider::choose(&a, &g, req)?,
        "save" | "forget" => provider::change(&a, &g, req)?,
        "test" | "explain" => provider::ask(&a, &user, &g, req).await?,
        "discard" => {
            let nonce = req.still.ok_or(BAD)?;
            let mut stills = a.host.intelligence.stills.lock().unwrap();
            if stills
                .get(&nonce)
                .is_some_and(|p| p.session == user.id && p.revision == g.revision)
            {
                stills.remove(&nonce);
                log("intelligence.still_discarded", "admin");
            }
            json!({"ok":true})
        }
        "preview" => preview(&a, &g, &user, req.camera.as_deref().ok_or(BAD)?).await?,
        _ => {
            let data = execute(&a, &g, req, v.as_ref()).await?;
            if v.is_some_and(|v| !v.valid(&a)) {
                return Err(CONFLICT);
            }
            data
        }
    };
    if !user.valid() {
        return Err(DENIED);
    }
    if !g.valid(&a) {
        return Err(CONFLICT);
    }
    Ok(Json(result))
}

pub(super) fn app_models(a: &App) -> Http<Value> {
    if a.host.grant(ID, Some("frames.still"), None).is_err() {
        return Ok(json!([]));
    }
    Ok(Value::Array(
        provider::list(a)?
            .as_array()
            .ok_or(ERROR)?
            .iter()
            .filter(|m| m["allowFrame"] == true)
            .map(|m| json!({"id":m["id"],"revision":m["revision"],"name":m["name"],"allowHttp":m["allowHttp"]}))
            .collect(),
    ))
}
pub(super) fn app_model(a: &App, camera: &str, id: &str, revision: &str) -> Http<()> {
    let grant = a.host.grant(ID, Some("model.prompt"), Some(camera))?;
    if !permits(&grant, "frames.still")
        || !app_models(a)?
            .as_array()
            .ok_or(ERROR)?
            .iter()
            .any(|p| p["id"] == id && p["revision"] == revision)
    {
        return Err(FORBIDDEN);
    }
    Ok(())
}
pub(super) async fn app_ask(
    a: &App,
    camera: &str,
    id: &str,
    revision: &str,
    text: &str,
    jpeg: &[u8],
) -> Http<String> {
    app_model(a, camera, id, revision)?;
    if !text_ok(text, 600) {
        return Err(BAD);
    }
    provider::external(a, camera, id, revision, text, jpeg).await
}
