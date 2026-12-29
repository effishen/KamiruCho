//! Only ciphertext is sent to SQLite for camera rows. The wrapping key lives outside the database.
use crate::{Camera, Result, err};
use openssl::{
    rand::rand_bytes,
    symm::{Cipher, decrypt_aead, encrypt_aead},
};
use rusqlite::{Connection, OptionalExtension, params};
use std::{collections::HashMap, fs, io::Write, path::Path};

pub struct Store {
    pub(crate) db: Connection,
    key: [u8; 32],
    // A read-only capability check must not rewrite a registration. Bind
    // the temporary result to the current encrypted row's random nonce.
    checked_spaces: HashMap<String, ([u8; 12], crate::onvif::PositionSpace)>,
}
impl Store {
    pub fn inspect(path: &Path, conf: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let key = fs::read(conf.join("vault.key"))?
            .try_into()
            .map_err(|_| "invalid key")?;
        Ok(Self {
            db,
            key,
            checked_spaces: Default::default(),
        })
    }
    pub fn open(root: &Path, conf: &Path) -> Result<Self> {
        let db = Connection::open(root.join("core.sqlite"))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS trusted_sessions(
            id TEXT PRIMARY KEY, token_hash TEXT UNIQUE NOT NULL, name TEXT NOT NULL,
            issued INTEGER NOT NULL, expires INTEGER NOT NULL, credential TEXT NOT NULL
        )",
        )?;
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS viewers(name TEXT PRIMARY KEY, hash TEXT NOT NULL, grants TEXT NOT NULL); CREATE TABLE IF NOT EXISTS cameras(id TEXT PRIMARY KEY, sealed BLOB NOT NULL); CREATE TABLE IF NOT EXISTS settings(k TEXT PRIMARY KEY, v TEXT NOT NULL); CREATE TABLE IF NOT EXISTS views(owner TEXT NOT NULL,name TEXT NOT NULL,data TEXT NOT NULL,PRIMARY KEY(owner,name)); CREATE TABLE IF NOT EXISTS vault(k TEXT PRIMARY KEY, sealed BLOB NOT NULL);")?;
        let path = conf.join("vault.key");
        if !path.exists()
            && db.query_row("SELECT count(*) FROM cameras", [], |r| r.get::<_, i64>(0))? == 0
        {
            let mut key = [0u8; 32];
            rand_bytes(&mut key)?;
            let mut file = fs::File::create_new(&path)?;
            file.write_all(&key)?;
            file.sync_all()?;
        }
        let key = fs::read(path)?.try_into().map_err(|_| "invalid key")?;
        Ok(Self {
            db,
            key,
            checked_spaces: Default::default(),
        })
    }
    pub fn seal(&self, name: &str, value: &[u8]) -> Result<()> {
        let mut nonce = [0; 12];
        let mut tag = [0; 16];
        rand_bytes(&mut nonce)?;
        let data = encrypt_aead(
            Cipher::aes_256_gcm(),
            &self.key,
            Some(&nonce),
            name.as_bytes(),
            value,
            &mut tag,
        )?;
        let blob = [&nonce[..], &tag[..], &data].concat();
        self.db.execute(
            "INSERT OR REPLACE INTO vault(k,sealed) VALUES(?1,?2)",
            params![name, blob],
        )?;
        Ok(())
    }
    pub fn unseal(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let row = self
            .db
            .query_row("SELECT sealed FROM vault WHERE k=?1", [name], |r| {
                r.get::<_, Vec<u8>>(0)
            })
            .optional()?;
        let Some(blob) = row else { return Ok(None) };
        if blob.len() < 28 {
            return err("invalid sealed record");
        }
        Ok(Some(decrypt_aead(
            Cipher::aes_256_gcm(),
            &self.key,
            Some(&blob[..12]),
            name.as_bytes(),
            &blob[28..],
            &blob[12..28],
        )?))
    }
    pub fn removed(&self) -> Result<Vec<(String, String)>> {
        let mut stmt = self
            .db
            .prepare("SELECT k FROM vault WHERE k LIKE 'former.%' ORDER BY rowid")?;
        let mut rows = stmt.query([])?;
        let mut out = vec![];
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let label = String::from_utf8(self.unseal(&key)?.ok_or("former camera missing")?)?;
            out.push((key[7..].into(), label));
        }
        Ok(out)
    }
    pub fn cameras(&self) -> Result<Vec<Camera>> {
        let mut stmt = self
            .db
            .prepare("SELECT id,sealed FROM cameras ORDER BY rowid")?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let b: Vec<u8> = row.get(1)?;
            if b.len() < 28 {
                return err("corrupt row");
            }
            let data = decrypt_aead(
                Cipher::aes_256_gcm(),
                &self.key,
                Some(&b[..12]),
                id.as_bytes(),
                &b[28..],
                &b[12..28],
            )?;
            let mut c: Camera = serde_json::from_slice(&data)?;
            if let Some((nonce, space)) = self.checked_spaces.get(&id)
                && b[..12] == *nonce
            {
                c.position_space = Some(*space);
                c.capabilities.feedback = true;
                c.capabilities.absolute = true;
            }
            out.push(c);
        }
        Ok(out)
    }
    pub fn remember_space(&mut self, id: &str, space: crate::onvif::PositionSpace) -> Result<()> {
        let nonce = self.db.query_row(
            "SELECT substr(sealed,1,12) FROM cameras WHERE id=?1",
            [id],
            |r| r.get(0),
        )?;
        self.checked_spaces.insert(id.to_owned(), (nonce, space));
        Ok(())
    }
    pub fn save(&self, c: &Camera) -> Result<()> {
        let mut iv = [0; 12];
        rand_bytes(&mut iv)?;
        let mut tag = [0; 16];
        let data = encrypt_aead(
            Cipher::aes_256_gcm(),
            &self.key,
            Some(&iv),
            c.id.as_bytes(),
            &serde_json::to_vec(c)?,
            &mut tag,
        )?;
        let blob = [&iv[..], &tag[..], &data].concat();
        let local = format!("camera.local.{}", c.id);
        let requires_local = !c.positions.is_empty() || c.orientation != crate::Orientation::Normal;
        if requires_local {
            self.save_layout(&local, "1")?;
        }
        if c.capabilities.stream_discovery {
            self.save_layout("camera.standard.v2", "1")?;
        }
        self.db.execute(
            "INSERT INTO cameras VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET sealed=excluded.sealed",
            params![c.id, blob],
        )?;
        if !requires_local {
            self.db
                .execute("DELETE FROM settings WHERE k=?1", [local])?;
        }
        Ok(())
    }
    pub fn layout(&self, key: &str) -> String {
        self.db
            .query_row("SELECT v FROM settings WHERE k=?1", [key], |r| r.get(0))
            .unwrap_or_default()
    }
    pub fn save_layout(&self, key: &str, data: &str) -> Result<()> {
        self.db
            .execute("INSERT OR REPLACE INTO settings VALUES(?1,?2)", [key, data])?;
        Ok(())
    }
}
