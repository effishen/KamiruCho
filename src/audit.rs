//! A bounded local audit history. Never put request bodies, names or URLs here.
use crate::*;
use std::sync::{
    OnceLock,
    mpsc::{self, SyncSender},
};

enum Entry {
    Line(u64, String, String),
    Finish(mpsc::Sender<()>),
}
static TX: OnceLock<SyncSender<Entry>> = OnceLock::new();
static MISSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn start(root: &std::path::Path) -> Result<()> {
    let mut db = rusqlite::Connection::open(root.join("core.sqlite"))?;
    db.busy_timeout(Duration::from_secs(1))?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS audit(id INTEGER PRIMARY KEY,at INTEGER NOT NULL,action TEXT NOT NULL,detail TEXT NOT NULL);")?;
    let (tx, rx) = mpsc::sync_channel::<Entry>(2048);
    TX.set(tx).map_err(|_| "writer")?;
    std::thread::Builder::new().name("local-audit".into()).spawn(move ||{
        let mut count=0u32;
        while let Ok(item)=rx.recv(){
            match item{
                Entry::Finish(done)=>{let _=done.send(());return;}
                Entry::Line(at,action,detail)=>{
                    let mut persist=||->Result<()>{
                        let tx=db.transaction()?;
                        tx.execute("INSERT INTO audit(at,action,detail) VALUES(?1,?2,?3)",rusqlite::params![at,action,detail])?;
                        if count.is_multiple_of(128){tx.execute("DELETE FROM audit WHERE id<=(SELECT max(id)-10000 FROM audit) OR at<?1",[at.saturating_sub(90*86400)])?;}
                        tx.commit()?;
                        Ok(())
                    };
                    if persist().is_err(){MISSED.fetch_add(1,Ordering::Relaxed);}
                    count=count.wrapping_add(1);
                }
            }
        }
    })?;
    Ok(())
}
pub fn finish() {
    let (tx, rx) = mpsc::channel();
    if let Some(sender) = TX.get() {
        let _ = sender.try_send(Entry::Finish(tx));
        let _ = rx.recv_timeout(Duration::from_secs(2));
    }
}
pub fn record(action: &str, detail: &str) {
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let action = if action.len() <= 80
        && action
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        action
    } else {
        "redacted"
    };
    let safe = detail.len() <= 300
        && !detail.contains(['@', '/', ':', '\\'])
        && detail
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b". _-=,".contains(&b))
        && !detail
            .split(|c: char| c != '.' && !c.is_ascii_digit())
            .any(|p| p.parse::<Ipv4Addr>().is_ok());
    let detail = if safe { detail } else { "redacted" };
    println!("[{at}] {action} {detail}");
    if let Some(tx) = TX.get()
        && tx
            .try_send(Entry::Line(at, action.into(), detail.into()))
            .is_err()
    {
        MISSED.fetch_add(1, Ordering::Relaxed);
    }
}
pub async fn list(State(a): State<Shared>, h: HeaderMap) -> Reply {
    session(&a, &h)?.require_admin()?;
    let db = a.db.lock().unwrap();
    let mut q = db
        .db
        .prepare("SELECT id,at,action,detail FROM audit ORDER BY id DESC LIMIT 200")
        .map_err(|_| ERROR)?;
    let rows=q.query_map([],|r|Ok(json!({"id":r.get::<_,u64>(0)?,"at":r.get::<_,u64>(1)?,"action":r.get::<_,String>(2)?,"detail":r.get::<_,String>(3)?}))).map_err(|_|ERROR)?;
    let rows = rows
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| ERROR)?;
    Ok(Json(
        json!({"entries":rows,"missed":MISSED.load(Ordering::Relaxed)}),
    ))
}
