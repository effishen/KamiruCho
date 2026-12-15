//! Read-only inventory. Inspect metadata without loading or executing extension code.
use crate::{Result, err, log};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, io::Read, os::unix::fs::OpenOptionsExt, path::Path};

const API: u32 = 1;
const LIMIT: u64 = 65536;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    id: String,
    publisher: String,
    package_type: String,
    version: String,
    api_min: u32,
    api_max: u32,
    platforms: Vec<String>,
    dependencies: Vec<String>,
    capabilities: Vec<String>,
    resources: Resources,
    entry_point: String,
    configuration: serde_json::Value,
    gui: Vec<serde_json::Value>,
    update_source: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Resources {
    #[serde(rename = "memoryMiB")]
    memory_mib: u32,
    cpu_percent: u32,
}

fn token(value: &str) -> bool {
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
        || m.package_type != "plugin"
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

pub fn recording(data: &str) -> Result<String> {
    let m: Manifest = serde_json::from_str(data)?;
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
        || m.capabilities
            != [
                "stream.h264",
                "stream.pcma",
                "recordings.write",
                "archive.write",
            ]
        || m.update_source != "https://github.com/effishen/KamiruCho-Plugin-Recording"
    {
        return err("unsupported extension");
    }
    Ok(m.version)
}
