//! Optional local Tapo Wi-Fi operations. A working settings login is a
//! prerequisite, not evidence that a provisioned camera will accept a join.
//! The isolated driver can approve an operation but cannot see any networks.
use super::*;
use crate::wifi::{Fault as Issue, Outcome, valid_name};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use openssl::{
    pkey::{PKey, Public},
    rsa::{Padding, Rsa},
};

// Interoperability constant used when an older camera omits its own public
// wrapping key. See SmartCamDevice.STATIC_PUBLIC_KEY_B64 in python-kasa.
// The legacy format does not authenticate the device or protect transport.
// Both pinned TLS and a verified, encrypted local session are mandatory.
const LEGACY_SPKI: &str = "MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQC4D6i0oD/Ga5qb//RfSe8MrPVIrMIGecCxkcGWGj9kxxk74qQNq8XUuXoy2PczQ30BpiRHrlkbtBEPeWLpq85tfubTUjhBz1NPNvWrC88uaYVGvzNpgzZOqDC35961uPTuvdUa8vztcUQjEZy16WbmetRjURFIiWJgFCmemyYVbQIDAQAB";

fn permission(a: &App, c: &Camera) -> Outcome<Grant> {
    let g = a
        .host
        .grant(ID, Some("tapo.wifi"), Some(&c.id))
        .map_err(|_| Issue::TapoAccess)?;
    if g.pkg.manifest.id != ID
        || g.pkg.manifest.package_type != "driver"
        || !g
            .pkg
            .manifest
            .capabilities
            .iter()
            .any(|cap| cap == "tapo.read")
    {
        return Err(Issue::TapoAccess);
    }
    Ok(g)
}

pub(crate) fn availability(a: &App, c: &Camera) -> Option<&'static str> {
    let g = permission(a, c).ok()?;
    if g.selection.config["allowWifi"] != true {
        return Some("disabled");
    }
    let Ok(Some(trust)) = trusted(a, c) else {
        return Some("setup");
    };
    Some(match trust.access.mode(c) {
        Mode::Verified => "available",
        Mode::Type3 => "read",
        Mode::Unchecked => "compatibility",
        Mode::Paused => "paused",
        Mode::Denied | Mode::Challenge => "denied",
        Mode::Tpap => "tpap",
        Mode::Unknown | Mode::Unsupported => "unsupported",
    })
}

struct AccessPoint {
    bssid: String,
    signal: i64,
    auth: u64,
    encryption: u64,
}

pub(crate) struct Survey {
    revision: String,
    pin: String,
    current: String,
    key: Rsa<Public>,
    networks: BTreeMap<String, AccessPoint>,
}

struct Local {
    grant: Grant,
    pin: String,
    channel: Channel,
    current: String,
    device: tokio::sync::OwnedMutexGuard<Option<Instant>>,
    _permit: tokio::sync::SemaphorePermit<'static>,
}

fn translated(f: Fault) -> Issue {
    match f {
        Fault::Network => Issue::Unavailable,
        Fault::Certificate => Issue::Certificate,
        Fault::Account | Fault::Challenge | Fault::NewProtocol => Issue::TapoAccount,
        Fault::Protocol => Issue::Invalid,
        Fault::Rejected => Issue::TapoRefused,
    }
}

fn guard(a: &App, s: &Session, g: &Grant, c: &Camera, pin: &str) -> Outcome<()> {
    check(a, s, g, c).map_err(|_| Issue::TapoAccess)?;
    let trust = trusted(a, c).ok().flatten().ok_or(Issue::TapoAccess)?;
    if trust.hash != pin || trust.access.mode(c) != Mode::Verified {
        return Err(Issue::TapoAccess);
    }
    Ok(())
}

async fn open(
    a: &App,
    s: &Session,
    c: &Camera,
    operation: &str,
    previous: Option<&Survey>,
) -> Outcome<Local> {
    let g = permission(a, c)?;
    if g.selection.config["allowWifi"] != true {
        return Err(Issue::TapoAccess);
    }
    let permit = REQUESTS.try_acquire().map_err(|_| Issue::TapoAccess)?;
    let device = a
        .host
        .tapo
        .devices
        .lock()
        .unwrap()
        .entry(c.id.clone())
        .or_default()
        .clone();
    let mut cooldown = device.try_lock_owned().map_err(|_| Issue::TapoAccess)?;
    if cooldown.is_some_and(|t| t > Instant::now()) {
        return Err(Issue::TapoAccount);
    }
    let pin = trusted(a, c).ok().flatten().ok_or(Issue::TapoAccess)?.hash;
    if previous.is_some_and(|v| v.revision != g.revision || v.pin != pin) {
        return Err(Issue::TapoAccess);
    }
    guard(a, s, &g, c, &pin)?;
    let profile = g
        .call(a, payload(c, "profile"))
        .await
        .map_err(|_| Issue::TapoAccess)?;
    if profile["supported"] != true {
        return Err(Issue::TapoAccess);
    }
    log("credential.use", &format!("{} purpose=wifi_tapo", c.id));
    match onvif::verify_firmware(c).await {
        Ok(true) => (),
        Ok(false) => return Err(Issue::Firmware),
        Err(onvif::Verification::Identity) => return Err(Issue::Identity),
        Err(onvif::Verification::Credentials) => return Err(Issue::Account),
        Err(onvif::Verification::Unavailable) => return Err(Issue::Unavailable),
    }
    guard(a, s, &g, c, &pin)?;
    let mut on_fault = |e| {
        exchange_error(a, &g, c, &pin, e, &mut cooldown);
        translated(e)
    };
    let mut channel = Channel::open(c, &pin).await.map_err(&mut on_fault)?;
    guard(a, s, &g, c, &pin)?;
    let queries = vec![
        json!({"method":"getLensMaskConfig","params":{"lens_mask":{"name":["lens_mask_info"]}}}),
        json!({"method":"getConnectionType","params":{"network":{"get_connection_type":[]}}}),
    ];
    let mut readings = channel.call(c, &pin, queries).await.map_err(on_fault)?;
    guard(a, s, &g, c, &pin)?;
    let wifi = readings.pop().ok_or(Issue::TapoNetwork)?;
    let privacy = readings.pop().ok_or(Issue::TapoPrivacy)?;
    if privacy["error_code"] != 0
        || privacy
            .get("method")
            .is_some_and(|m| m != "getLensMaskConfig")
    {
        return Err(Issue::TapoPrivacy);
    }
    let state = &privacy["result"]["lens_mask"]["lens_mask_info"]["enabled"];
    note(a, &g, c, &json!({"privacy":state})).map_err(|_| Issue::TapoAccess)?;
    if state != "off" {
        return Err(Issue::TapoPrivacy);
    }
    if wifi["error_code"] != 0
        || wifi.get("method").is_some_and(|m| m != "getConnectionType")
        || wifi["result"]["link_type"] != "wifi"
    {
        return Err(Issue::TapoNetwork);
    }
    // getConnectionType and scanApList carry literal names. The separate
    // get_device_info API encodes them. Never guess based on the alphabet.
    let current = wifi["result"]["ssid"]
        .as_str()
        .filter(|s| valid_name(s))
        .ok_or(Issue::TapoNetwork)?
        .to_owned();
    let mut req = payload(c, "wifi");
    req["operation"] = json!(operation);
    req["privacy"] = json!("off");
    let plan = g.call(a, req).await.map_err(|_| Issue::TapoAccess)?;
    if plan["operation"] != operation {
        return Err(Issue::TapoAccess);
    }
    guard(a, s, &g, c, &pin)?;
    Ok(Local {
        grant: g,
        pin,
        channel,
        current,
        device: cooldown,
        _permit: permit,
    })
}

fn parse_key(scan: &Value) -> Outcome<Rsa<Public>> {
    let raw = match (scan.get("publicKey"), scan.get("public_key")) {
        (None, None) => LEGACY_SPKI,
        (Some(v), None) | (None, Some(v)) => v
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 2048)
            .ok_or(Issue::TapoKey)?,
        _ => return Err(Issue::TapoKey),
    };
    let public = if raw.starts_with("-----BEGIN PUBLIC KEY-----") {
        PKey::public_key_from_pem(raw.as_bytes())
    } else {
        PKey::public_key_from_der(&STANDARD.decode(raw).map_err(|_| Issue::TapoKey)?)
    }
    .and_then(|k| k.rsa())
    .map_err(|_| Issue::TapoKey)?;
    if !matches!(public.size(), 128 | 256 | 384 | 512) || public.e().to_vec() != [1, 0, 1] {
        return Err(Issue::TapoKey);
    }
    Ok(public)
}

fn mac(s: &str) -> bool {
    let sep = if s.contains('-') { '-' } else { ':' };
    s.len() == 17
        && s.split(sep).count() == 6
        && s.split(sep)
            .all(|v| v.len() == 2 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        && u8::from_str_radix(&s[..2], 16).is_ok_and(|n| n & 1 == 0)
        && s.bytes().any(|v| v.is_ascii_hexdigit() && v != b'0')
}

fn point(row: &Value) -> Option<AccessPoint> {
    let bssid = row["bssid"].as_str().filter(|s| mac(s))?.to_owned();
    let auth = row["auth"].as_u64()?;
    let encryption = row["encryption"].as_u64()?;
    let signal = row["rssi"].as_i64()?;
    // Accept only known personal/AES scan entries. Never construct
    // authentication, cipher or access point fields from browser input.
    if !matches!(auth, 3 | 4) || encryption != 2 || !(-127..=100).contains(&signal) {
        return None;
    }
    Some(AccessPoint {
        bssid,
        auth,
        encryption,
        signal,
    })
}

pub(crate) async fn scan(a: &App, s: &Session, c: &Camera) -> Outcome<Survey> {
    let mut local = open(a, s, c, "scan", None).await?;
    let result = local
        .channel
        .wireless(
            c,
            &local.pin,
            json!({"method":"scanApList","params":{"onboarding":{"scan":{}}}}),
            None,
        )
        .await
        .map_err(|e| {
            exchange_error(a, &local.grant, c, &local.pin, e, &mut local.device);
            if matches!(e, Fault::Rejected) {
                Issue::TapoScan
            } else {
                translated(e)
            }
        })?;
    guard(a, s, &local.grant, c, &local.pin)?;
    let scan = &result["onboarding"]["scan"];
    let entries = scan["ap_list"]
        .as_array()
        .filter(|v| v.len() <= 256)
        .ok_or(Issue::TapoScan)?;
    let key = parse_key(scan)?;
    let mut networks = BTreeMap::<String, AccessPoint>::new();
    let mut excluded = BTreeSet::new();
    for row in entries {
        let Some(name) = row["ssid"]
            .as_str()
            .filter(|n| valid_name(n) && *n != local.current)
        else {
            continue;
        };
        let Some(ap) = point(row) else {
            excluded.insert(name);
            continue;
        };
        if let Some(old) = networks.get(name) {
            if old.auth != ap.auth || old.encryption != ap.encryption {
                excluded.insert(name);
                continue;
            }
            if old.signal >= ap.signal {
                continue;
            }
        }
        networks.insert(name.into(), ap);
    }
    networks.retain(|name, _| !excluded.contains(name.as_str()));
    if networks.len() > 64 {
        return Err(Issue::TapoScan);
    }
    Ok(Survey {
        revision: local.grant.revision,
        pin: local.pin,
        current: local.current,
        key,
        networks,
    })
}

impl Survey {
    pub(crate) fn current(&self) -> &str {
        &self.current
    }
    pub(crate) fn names(&self) -> Vec<&str> {
        self.networks.keys().map(String::as_str).collect()
    }
    pub(crate) fn contains(&self, ssid: &str) -> bool {
        self.networks.contains_key(ssid)
    }

    pub(crate) async fn apply(
        &self,
        a: &App,
        s: &Session,
        c: &Camera,
        ssid: &str,
        phrase: &str,
        sent: &crate::wifi::Submission<'_>,
    ) -> Outcome<bool> {
        let ap = self.networks.get(ssid).ok_or(Issue::TapoNetwork)?;
        let mut local = open(a, s, c, "switch", Some(self)).await?;
        if local.current != self.current {
            return Err(Issue::Changed);
        }
        let mut wrapped = vec![0; self.key.size() as usize];
        let used = self
            .key
            .public_encrypt(phrase.as_bytes(), &mut wrapped, Padding::PKCS1)
            .map_err(|_| Issue::TapoKey)?;
        let encrypted = STANDARD.encode(&wrapped[..used]);
        let message = json!({"method":"connectAp","params":{"onboarding":{"connect":{
            "auth":ap.auth,"encryption":ap.encryption,"bssid":ap.bssid,"ssid":ssid,
            "rssi":ap.signal,"password":encrypted
        }}}});
        let _cam = a.camera_ops.try_lock().map_err(|_| Issue::Changed)?;
        let _ext = a
            .host
            .operations
            .try_lock()
            .map_err(|_| Issue::TapoAccess)?;
        let _head = a.controls.reserve_idle(&c.id).map_err(|_| Issue::Changed)?;
        guard(a, s, &local.grant, c, &local.pin)?;
        timeout(
            Duration::from_secs(6),
            local.channel.wireless(c, &local.pin, message, Some(sent)),
        )
        .await
        .map_err(|_| Issue::Unavailable)?
        .map_err(|e| {
            exchange_error(a, &local.grant, c, &local.pin, e, &mut local.device);
            translated(e)
        })?;
        Ok(false)
    }

    pub(crate) async fn verify(&self, a: &App, s: &Session, c: &Camera) -> Outcome<String> {
        Ok(open(a, s, c, "verify", Some(self)).await?.current)
    }
}
