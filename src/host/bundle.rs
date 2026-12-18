//! Verification, grants and schema for a source-only API 1 worker.
pub(super) use crate::package::hash;
use crate::{
    extensions::{API, Manifest, token},
    *,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

pub const LIMIT: usize = 524288;

pub struct Bundle {
    pub manifest: Manifest,
    pub digest: String,
    pub sources: Vec<u8>,
    pub raw: String,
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
        "tapo.read" | "tapo.control" | "tapo.releases" | "tapo.wifi" => {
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

fn validate(m: &Manifest) -> Result<()> {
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
        || (m.publisher == "effishen"
            && !matches!(
                (m.id.as_str(), src),
                (
                    super::intelligence::ID,
                    "effishen/KamiruCho-Plugin-Intelligence"
                ) | (super::tapo::ID, "effishen/KamiruCho-Driver-Tapo")
            ))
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
    pub(super) fn restore(raw: String) -> Result<Self> {
        // The host authenticates the saved slot with the local vault key.
        Self::verify(package::stored(raw, LIMIT, |_| true)?)
    }

    pub fn verify(raw: String) -> Result<Self> {
        let (data, digest) = package::unpack(&raw, LIMIT)?;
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
        validate(&manifest)?;
        if manifest.id == super::intelligence::ID {
            super::worker::validate_roles(&manifest, &files)?;
        }
        // Re-encode after validation. Only validated plain basenames enter the worker.
        let mut sources = serde_json::to_vec(&files)?;
        sources.push(b'\n');
        Ok(Self {
            manifest,
            digest,
            sources,
            raw,
        })
    }
    pub fn info(&self) -> Value {
        json!({"manifest":self.manifest,"digest":self.digest,"fileSha256":hash(self.raw.as_bytes())})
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
            && self.manifest.publisher == prev.manifest.publisher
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
