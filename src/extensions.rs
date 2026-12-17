//! Read-only inventory. Inspect metadata without loading or executing extension code.
use crate::{Result, err, log};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::Read, os::unix::fs::OpenOptionsExt, path::Path};

pub const API: u32 = 1;
const LIMIT: u64 = 65536;

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub publisher: String,
    pub package_type: String,
    pub version: String,
    pub api_min: u32,
    pub api_max: u32,
    pub platforms: Vec<String>,
    pub dependencies: Vec<String>,
    pub capabilities: Vec<String>,
    pub resources: Resources,
    pub entry_point: String,
    pub configuration: serde_json::Value,
    pub gui: Vec<serde_json::Value>,
    pub update_source: String,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Resources {
    #[serde(rename = "memoryMiB")]
    pub memory_mib: u32,
    pub cpu_percent: u32,
}

pub fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn read(dir: &Path) -> Result<Manifest> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join("kamirucho.json"))?;
    if !file.metadata()?.is_file() {
        return err("invalid manifest");
    }
    let mut data = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > LIMIT {
        return err("oversized manifest");
    }
    let m: Manifest = serde_json::from_slice(&data)?;
    if ![&m.id, &m.version, &m.publisher, &m.entry_point]
        .iter()
        .all(|v| token(v))
        || !m.id.starts_with(&format!("{}.", m.publisher))
        || !matches!(m.package_type.as_str(), "plugin" | "driver")
        || m.api_min == 0
        || m.api_min > m.api_max
        || m.platforms.is_empty()
        || !m.capabilities.iter().all(|v| token(v))
        || m.dependencies.iter().any(|v| v.is_empty())
        || m.resources.memory_mib == 0
        || m.resources.cpu_percent == 0
        || !m.configuration.is_object()
        || !m.gui.iter().all(|v| v.is_object())
        || !m.update_source.starts_with("https://")
        || !dir.join(&m.entry_point).symlink_metadata()?.is_file()
    {
        return err("invalid fields");
    }
    Ok(m)
}

pub fn inventory(root: &Path) -> Result<()> {
    let mut entries = BTreeMap::new();
    let mut errors = 0;
    if root.try_exists()? {
        if !root.symlink_metadata()?.is_dir() {
            return err("invalid directory");
        }
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            match read(&entry.path()) {
                Ok(m) => {
                    if entries.insert(m.id.clone(), m).is_some() {
                        return err("duplicate extension");
                    }
                }
                Err(_) => errors += 1,
            }
        }
    }
    let platform = format!("linux-{}", std::env::consts::ARCH);
    for (id, m) in &entries {
        let supported = (m.api_min..=m.api_max).contains(&API) && m.platforms.contains(&platform);
        log(
            "plugin.source",
            &format!(
                "{id} version={} compatible={supported} state=unverified requested={}",
                m.version,
                m.capabilities.join(",")
            ),
        );
    }
    log(
        "plugins.scan",
        &format!("api={API} sources={} invalid={errors}", entries.len()),
    );
    if errors > 0 {
        return err("invalid manifest");
    }
    Ok(())
}

pub fn recording(data: &str) -> Result<(String, bool, bool)> {
    let m: Manifest = serde_json::from_str(data)?;
    let mut expected = vec![
        "stream.h264",
        "stream.pcma",
        "recordings.write",
        "archive.write",
    ];
    let hevc = m.capabilities.last().is_some_and(|v| v == "stream.h265");
    if hevc {
        expected.push("stream.h265");
    }
    if m.id != "effishen.recording"
        || m.publisher != "effishen"
        || m.package_type != "plugin"
        || m.api_min == 0
        || !(m.api_min..=m.api_max).contains(&API)
        || !m
            .platforms
            .contains(&format!("linux-{}", std::env::consts::ARCH))
        || m.entry_point != "worker.py"
        || !token(&m.version)
        || semver::Version::parse(&m.version).is_err()
        || m.capabilities != expected
        || m.update_source != "https://github.com/effishen/KamiruCho-Plugin-Recording"
    {
        return err("unsupported extension");
    }
    let orientation = m.configuration["orientation"]["enum"]
        == serde_json::json!(["normal", "rotate180", "mirror", "vertical"]);
    Ok((m.version, orientation, hevc))
}
