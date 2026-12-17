//! The optional read credential is supplied for a single lookup. It never
//! reaches the worker, command line, environment, disk or redirect target.
use super::bundle::{self, Bundle};
use crate::*;
use std::process::Stdio;
use tokio::{io::AsyncWriteExt, process::Command};

const RECORDING: &str = "effishen/KamiruCho-Plugin-Recording";

async fn api(path: &str, credential: Option<&str>, asset: bool) -> Result<Vec<u8>> {
    let limit = if asset {
        bundle::LIMIT
    } else {
        2 * 1024 * 1024
    };
    let mut config = String::new();
    if let Some(value) = credential {
        if !(8..=256).contains(&value.len())
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return err("credential");
        }
        config = format!("header = \"Authorization: Bearer {value}\"\n");
    }
    let accept = if asset {
        "Accept: application/octet-stream"
    } else {
        "Accept: application/vnd.github+json"
    };
    let mut child = Command::new("/usr/bin/curl")
        .env_clear()
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .args([
            "-q",
            "--silent",
            "--fail",
            "--globoff",
            "--proto",
            "=https",
            "--max-time",
            "18",
            "--max-filesize",
            &limit.to_string(),
            "--user-agent",
            "KamiruCho-Extension-Manager",
            "-H",
            accept,
            "--config",
            "-",
            "--write-out",
            r"\n%{response_code}%{redirect_url}",
            &format!("https://api.github.com/{path}"),
        ])
        .spawn()?;
    child
        .stdin
        .take()
        .ok_or("stdin")?
        .write_all(config.as_bytes())
        .await?;
    let result = child.wait_with_output().await?;
    if !result.status.success() {
        return err("download");
    }
    let n = result
        .stdout
        .iter()
        .rposition(|&b| b == b'\n')
        .ok_or("response")?;
    let status = std::str::from_utf8(&result.stdout[n + 1..])?;
    if status == "200" && n <= limit {
        return Ok(result.stdout[..n].to_vec());
    }
    if asset
        && let Some(url) = status.strip_prefix("302")
        && url.len() <= 8192
        && (url.starts_with("https://release-assets.githubusercontent.com/")
            || url.starts_with("https://objects.githubusercontent.com/"))
        && url
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"[]{}".contains(&b))
    {
        if url.contains(['"', '\\']) {
            return err("url");
        }
        let mut download = Command::new("/usr/bin/curl")
            .env_clear()
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .args([
                "-q",
                "--silent",
                "--fail",
                "--globoff",
                "--proto",
                "=https",
                "--max-time",
                "18",
                "--max-filesize",
                &limit.to_string(),
                "--config",
                "-",
            ])
            .spawn()?;
        download
            .stdin
            .take()
            .ok_or("stdin")?
            .write_all(format!("url = \"{url}\"\n").as_bytes())
            .await?;
        let r = download.wait_with_output().await?;
        if r.status.success() && r.stdout.len() <= limit {
            return Ok(r.stdout);
        }
        return err("asset");
    }
    err("redirect")
}

async fn topic(kind: &str) -> Result<Vec<String>> {
    let data = api(
        &format!("search/repositories?q=topic%3Akamirucho-{kind}&per_page=40"),
        None,
        false,
    )
    .await?;
    let v: Value = serde_json::from_slice(&data)?;
    Ok(v["items"]
        .as_array()
        .ok_or("items")?
        .iter()
        .filter_map(|item| {
            let name = item["full_name"].as_str()?;
            bundle::repo(&format!("https://github.com/{name}"))?;
            Some(name.to_owned())
        })
        .collect())
}

/// Recording's dedicated endpoint only accepts anonymous lookups of the
/// official repository or the public plugin topic. Release order can vary.
pub(crate) async fn recording_release(source: &str) -> Result<Value> {
    match source {
        "discover" => lookup("discover/plugin", None).await,
        url if url.strip_prefix("https://github.com/") == Some(RECORDING) => {
            lookup(url, None).await
        }
        _ => err("unsupported publisher"),
    }
}

pub async fn lookup(url: &str, credential: Option<&str>) -> Result<Value> {
    if let Some(kind @ ("plugin" | "driver")) = url.strip_prefix("discover/") {
        let mut list = topic(kind).await?;
        list.sort();
        list.dedup();
        return Ok(json!({"repositories":list}));
    }
    if url == "discover" {
        let (a, b) = tokio::join!(topic("plugin"), topic("driver"));
        if a.is_err() && b.is_err() {
            return err("search");
        }
        let mut list = a.unwrap_or_default();
        list.extend(b.unwrap_or_default());
        list.sort();
        list.dedup();
        return Ok(json!({"repositories":list}));
    }
    let repo = bundle::repo(url).ok_or("source")?;
    if credential.is_some() {
        log("credential.use", "github.release")
    }
    let data = api(
        &format!("repos/{repo}/releases?per_page=20"),
        credential,
        false,
    )
    .await?;
    let list: Vec<Value> = serde_json::from_slice(&data)?;
    let name = format!("{}.kcp", repo.split_once('/').ok_or("repo")?.1);
    let (version, id, digest) = list
        .iter()
        .filter_map(|v| {
            if v["draft"] != false {
                return None;
            }
            let tag = v["tag_name"].as_str()?.strip_prefix('v')?;
            let asset = v["assets"]
                .as_array()?
                .iter()
                .find(|asset| asset["name"] == name)?;
            Some((
                semver::Version::parse(tag).ok()?,
                asset["id"].as_u64()?,
                asset["digest"].as_str(),
            ))
        })
        .max()
        .ok_or("release")?;
    let bytes = api(
        &format!("repos/{repo}/releases/assets/{id}"),
        credential,
        true,
    )
    .await?;
    // Compare the downloaded file to the selected release metadata before
    // parsing it. Both come from GitHub and share its trust boundary.
    if digest != Some(format!("sha256:{}", package::hash(&bytes)).as_str()) {
        return err("asset checksum");
    }
    if repo == RECORDING {
        let pkg = package::Package::verify(String::from_utf8(bytes)?)?;
        if version.to_string() != pkg.version {
            return err("origin");
        }
        return Ok(json!({"pack":pkg.info(),"raw":pkg.raw}));
    }
    let pkg = Bundle::verify(String::from_utf8(bytes)?)?;
    if pkg.manifest.update_source != url || version.to_string() != pkg.manifest.version {
        return err("origin");
    }
    Ok(json!({"pack":pkg.info(),"raw":pkg.raw}))
}
