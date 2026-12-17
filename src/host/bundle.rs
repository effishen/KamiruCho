//! Verification, grants and schema for a signed, source-only API 1 worker.
use crate::{
    extensions::{API, Manifest, token},
    *,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use openssl::{
    pkey::{KeyType, PKey},
    sha::sha256,
    sign::Verifier,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

pub const LIMIT: usize = 524288;
pub const FIRST_PARTY: &str = "effishen";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Keys {
    ed25519: String,
    mldsa65: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    payload: String,
    ed25519: String,
    mldsa65: String,
    signer: Option<Keys>,
}

pub struct Bundle {
    pub manifest: Manifest,
    pub digest: String,
    pub fingerprint: String,
    pub official: bool,
    pub sources: Vec<u8>,
    pub raw: String,
}

pub fn hash(data: &[u8]) -> String {
    sha256(data).iter().map(|n| format!("{n:02x}")).collect()
}
fn label(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 96
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
pub fn repo(url: &str) -> Option<&str> {
    let name = url.strip_prefix("https://github.com/")?;
    let (owner, repo) = name.split_once('/')?;
    (token(owner) && token(repo) && !repo.ends_with(".git")).then_some(name)
}
fn field(schema: &Value, value: &Value) -> bool {
    let kind = schema["type"].as_str();
    let valid = match kind {
        Some("integer") => value.as_i64().is_some_and(|n| {
            let Some(lo) = schema["minimum"].as_i64() else {
                return false;
            };
            let Some(hi) = schema["maximum"].as_i64() else {
                return false;
            };
            (-1_000_000_000..=1_000_000_000).contains(&lo)
                && hi <= 1_000_000_000
                && (lo..=hi).contains(&n)
                && schema.get("enum").is_none_or(|v| {
                    v.as_array().is_some_and(|values| {
                        !values.is_empty()
                            && values.len() <= 32
                            && values.contains(value)
                            && values
                                .iter()
                                .all(|i| i.as_i64().is_some_and(|x| (lo..=hi).contains(&x)))
                    })
                })
        }),
        Some("boolean") => value.is_boolean(),
        Some("string") => schema["enum"].as_array().is_some_and(|items| {
            items.len() <= 24
                && items.contains(value)
                && items.iter().all(|s| s.as_str().is_some_and(label))
        }),
        _ => false,
    };
    valid
        && schema
            .get("label")
            .is_none_or(|s| s.as_str().is_some_and(label))
}
fn allowed(m: &Manifest, cap: &str) -> bool {
    match cap {
        "camera.status" | "events.publish" => true,
        "tapo.read" | "tapo.control" | "tapo.releases" => {
            m.id == super::tapo::ID && m.package_type == "driver"
        }
        "rules.run" | "events.notify" | "recordings.trigger" | "observations.read"
        | "rules.propose" | "model.prompt" | "frames.still" | "frames.sample"
        | "recordings.analyze" | "observations.write" | "models.local" => {
            m.id == super::intelligence::ID
        }
        _ => false,
    }
}

fn validate(m: &Manifest, official: bool) -> Result<()> {
    let Some(src) = repo(&m.update_source) else {
        return err("repository");
    };
    if !token(&m.id)
        || !token(&m.publisher)
        || !m.id.starts_with(&format!("{}.", m.publisher))
        || m.id != m.id.to_ascii_lowercase()
        || m.publisher.contains('.')
        || m.id.ends_with('.')
        || m.id.contains("..")
        || m.id == "effishen.recording"
        || super::RETIRED.contains(&m.id.as_str())
        || (m.id == super::intelligence::ID && m.package_type != "plugin")
        || (m.id == super::tapo::ID && m.package_type != "driver")
        || !src
            .split('/')
            .next()
            .is_some_and(|v| v.eq_ignore_ascii_case(&m.publisher))
        || official != (m.publisher == FIRST_PARTY)
        || !matches!(m.package_type.as_str(), "plugin" | "driver")
        || !token(&m.version)
        || semver::Version::parse(&m.version).is_err()
        || m.api_min == 0
        || !(m.api_min..=m.api_max).contains(&API)
        || !m
            .platforms
            .contains(&format!("linux-{}", std::env::consts::ARCH))
        || m.platforms.len() > 16
        || !m.platforms.iter().all(|v| token(v))
        || m.entry_point != "worker.py"
        || m.dependencies.len() > 16
        || !m.dependencies.iter().all(|v| label(v))
        || m.capabilities.len() > 16
        || !m.capabilities.iter().all(|cap| allowed(m, cap))
        || m.capabilities.iter().collect::<BTreeSet<_>>().len() != m.capabilities.len()
        || !(48..=1536).contains(&m.resources.memory_mib)
        || !(5..=100).contains(&m.resources.cpu_percent)
        || m.gui.len() > 16
    {
        return err("manifest");
    }
    let fields = m.configuration.as_object().ok_or("schema")?;
    if fields.len() > 24
        || !fields
            .iter()
            .all(|(name, s)| token(name) && field(s, &s["default"]))
    {
        return err("fields");
    }
    let mut actions = BTreeSet::new();
    for item in &m.gui {
        if !item["label"].as_str().is_some_and(label)
            || !matches!(
                item["view"].as_str(),
                Some("page" | "action" | "camera" | "overlay")
            )
            || matches!(item["view"].as_str(), Some("action" | "camera"))
                && !item["command"]
                    .as_str()
                    .is_some_and(|c| token(c) && actions.insert(c))
            || !item.as_object().is_some_and(|o| {
                o.keys()
                    .all(|k| matches!(k.as_str(), "view" | "label" | "command"))
            })
        {
            return err("gui");
        }
    }
    Ok(())
}
impl Bundle {
    pub fn verify(raw: String) -> Result<Self> {
        if raw.len() > LIMIT {
            return err("size");
        }
        let env: Signed = serde_json::from_str(&raw)?;
        let data = STANDARD.decode(env.payload)?;
        let ed = include_str!("../../packaging/publisher-ed25519.pub").trim();
        let pq = include_str!("../../packaging/publisher-mldsa65.pub").trim();
        let keys = env.signer.unwrap_or_else(|| Keys {
            ed25519: ed.into(),
            mldsa65: pq.into(),
        });
        let official = keys.ed25519 == ed && keys.mldsa65 == pq;
        let mut pin = Vec::new();
        for (key, kind, sig) in [
            (&keys.ed25519, KeyType::ED25519, env.ed25519),
            (&keys.mldsa65, KeyType::ML_DSA_65, env.mldsa65),
        ] {
            let der = STANDARD.decode(key)?;
            let public = PKey::public_key_from_der(&der)?;
            if !public.is_a(kind)
                || public.public_key_to_der()? != der
                || !Verifier::new_without_digest(&public)?
                    .verify_oneshot(&STANDARD.decode(sig)?, &data)?
            {
                return err("signature");
            }
            pin.extend(der);
        }
        let files: BTreeMap<String, String> = serde_json::from_slice(&data)?;
        if files.len() > 24
            || !files.contains_key("worker.py")
            || files
                .keys()
                .any(|k| k != "kamirucho.json" && !(token(k) && k.ends_with(".py")))
        {
            return err("files");
        }
        let spec = files.get("kamirucho.json").ok_or("manifest")?;
        if spec.len() > 65536 {
            return err("size");
        }
        let manifest: Manifest = serde_json::from_str(spec)?;
        validate(&manifest, official)?;
        if manifest.id == super::intelligence::ID {
            super::worker::validate_roles(&manifest, &files)?;
        }
        // Re-encode after validation. Only validated plain basenames enter the worker.
        let mut sources = serde_json::to_vec(&files)?;
        sources.push(b'\n');
        Ok(Self {
            manifest,
            digest: hash(&data),
            fingerprint: hash(&pin),
            official,
            sources,
            raw,
        })
    }
    pub fn info(&self) -> Value {
        json!({"manifest":self.manifest,"digest":self.digest,"fingerprint":self.fingerprint,"official":self.official})
    }
    pub fn config(&self, vals: &Value, strict: bool) -> Result<Value> {
        let spec = self.manifest.configuration.as_object().ok_or("schema")?;
        let mut config = json!({});
        for (key, s) in spec {
            config[key] = vals
                .get(key)
                .filter(|v| field(s, v))
                .unwrap_or(&s["default"])
                .clone();
        }
        if strict && &config != vals {
            return err("configuration");
        }
        Ok(config)
    }
    pub fn upgrade(&self, prev: &Self) -> bool {
        self.manifest.id == prev.manifest.id
            && self.fingerprint == prev.fingerprint
            && self.manifest.package_type == prev.manifest.package_type
            && self.manifest.update_source == prev.manifest.update_source
            && semver::Version::parse(&self.manifest.version).ok()
                > semver::Version::parse(&prev.manifest.version).ok()
    }
}
pub fn candidates() -> Vec<Bundle> {
    let Some(dir) = std::env::var_os("KAMIRU_UPDATES").and_then(|d| fs::read_dir(d).ok()) else {
        return vec![];
    };
    dir.take(128)
        .flatten()
        .filter_map(|e| {
            if e.path().extension()? != "kcp"
                || !e.file_type().ok()?.is_file()
                || e.metadata().ok()?.len() > LIMIT as u64
            {
                return None;
            }
            Bundle::verify(fs::read_to_string(e.path()).ok()?).ok()
        })
        .take(32)
        .collect()
}
