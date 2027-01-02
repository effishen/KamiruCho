//! ONVIF Profile S device, media and leased pan/tilt operations.
use crate::{Camera, Login, Result, err};
use base64::{Engine, engine::general_purpose::STANDARD};
use roxmltree::Document;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[path = "imaging.rs"]
pub mod imaging;

pub fn default_port() -> u16 {
    2020
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Services {
    media: Option<String>,
    ptz: Option<String>,
    #[serde(default)]
    imaging: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Capabilities {
    pub continuous: bool,
    pub relative: bool,
    pub absolute: bool,
    pub feedback: bool,
    pub home: bool,
    pub clock_delta: Option<i64>,
    pub stream_discovery: bool,
}
fn url(login: &Login, service: &str) -> String {
    match service {
        "media" => login.services.media.as_ref(),
        "ptz" => login.services.ptz.as_ref(),
        "imaging" => login.services.imaging.as_ref(),
        _ => None,
    }
    .cloned()
    .unwrap_or_else(|| format!("http://{}:{}/onvif/{service}_service", login.ip, login.port))
}
fn checked(login: &Login, raw: &str, scheme: &str) -> Option<String> {
    if raw.len() > 1024 || raw.chars().any(char::is_control) {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    if url.scheme() != scheme
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str()?.parse::<std::net::Ipv4Addr>().ok()? != login.ip
        || url.fragment().is_some()
        || url.port() == Some(0)
        || (scheme == "http" && url.query().is_some())
    {
        return None;
    }
    Some(url.to_string())
}

pub(crate) fn escape(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub(crate) fn envelope(
    c: &Login,
    service: &str,
    action: &str,
    body: &str,
) -> Result<(String, String)> {
    let ns = format!(
        "http://www.onvif.org/{}/{service}/wsdl",
        if matches!(service, "ptz" | "imaging") {
            "ver20"
        } else {
            "ver10"
        }
    );
    let now = time::OffsetDateTime::now_utc()
        .replace_nanosecond(0)?
        .format(&time::format_description::well_known::Rfc3339)?;
    let mut nonce = [0u8; 16];
    openssl::rand::rand_bytes(&mut nonce)?;
    // SHA-1 is required by the ONVIF UsernameToken PasswordDigest wire format.
    let digest = STANDARD.encode(openssl::sha::sha1(
        &[&nonce[..], now.as_bytes(), c.secret.as_bytes()].concat(),
    ));
    let nonce = STANDARD.encode(nonce);
    let ws = "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-";
    let user = escape(&c.user);
    let xml = format!(
        r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:t="{ns}" xmlns:x="http://www.onvif.org/ver10/schema" xmlns:w="{ws}wssecurity-secext-1.0.xsd" xmlns:u="{ws}wssecurity-utility-1.0.xsd"><s:Header><w:Security><w:UsernameToken><w:Username>{user}</w:Username><w:Password Type="{ws}username-token-profile-1.0#PasswordDigest">{digest}</w:Password><w:Nonce EncodingType="{ws}soap-message-security-1.0#Base64Binary">{nonce}</w:Nonce><u:Created>{now}</u:Created></w:UsernameToken></w:Security></s:Header><s:Body><t:{action}>{body}</t:{action}></s:Body></s:Envelope>"#
    );
    Ok((
        format!("application/soap+xml; charset=utf-8; action=\"{ns}/{action}\""),
        xml,
    ))
}

pub(crate) async fn call(c: &Login, service: &str, action: &str, body: &str) -> Result<String> {
    let timeout = Duration::from_millis(if service == "ptz" { 1200 } else { 4000 });
    call_with_timeout(c, service, action, body, timeout).await
}

async fn call_with_timeout(
    c: &Login,
    service: &str,
    action: &str,
    body: &str,
    timeout: Duration,
) -> Result<String> {
    let (content_type, xml) = envelope(c, service, action, body)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()?;
    let mut response = client
        .post(url(c, service))
        .header("content-type", content_type)
        .body(xml)
        .send()
        .await?
        .error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > 1024 * 1024 {
            return err("oversize");
        };
        bytes.extend_from_slice(&chunk);
    }
    let raw = String::from_utf8(bytes)?;
    let expected = format!("{action}Response");
    if !Document::parse(&raw)?
        .descendants()
        .any(|node| node.has_tag_name(expected.as_str()))
    {
        return err("ONVIF fault");
    }
    Ok(raw)
}

fn field(node: roxmltree::Node<'_, '_>, name: &str) -> String {
    node.descendants()
        .find(|n| n.has_tag_name(name))
        .and_then(|n| n.text())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn identity(info: &str) -> Result<String> {
    let d = Document::parse(info)?;
    let serial = field(d.root(), "SerialNumber");
    if serial.trim().is_empty()
        || serial.len() > 256
        || serial.chars().any(char::is_control)
        || field(d.root(), "Manufacturer").trim().is_empty()
        || matches!(
            serial.trim().to_ascii_lowercase().as_str(),
            "unknown" | "default" | "none" | "null" | "n/a" | "123456789"
        )
        || serial.trim().chars().all(|x| x == '0')
    {
        return err("unidentified");
    }
    Ok(STANDARD.encode(openssl::sha::sha256(
        format!("{}:{serial}", field(d.root(), "Manufacturer")).as_bytes(),
    )))
}
pub enum Verification {
    Credentials,
    Unavailable,
    Identity,
}
impl Verification {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Credentials => "Authentication failed",
            Self::Unavailable => "Device unavailable",
            Self::Identity => "Device identity changed",
        }
    }
}
/// Match the registered manufacturer, serial number and model only.
pub async fn verify(c: &Camera) -> std::result::Result<(), Verification> {
    let info = device_info(c, Duration::from_secs(4)).await?;
    check_identity(c, &info).map(drop)
}
/// Verify the physical identity and report whether its firmware still
/// matches the last capability check. Standard streaming accepts a change.
pub async fn verify_firmware(c: &Camera) -> std::result::Result<bool, Verification> {
    Ok(verified_version(c).await?.firmware == c.firmware)
}

pub(crate) struct VersionInfo {
    pub firmware: String,
    // HardwareId is an opaque ONVIF field. Never persist or forward it as-is.
    pub hardware: String,
}

pub(crate) async fn verified_version(c: &Camera) -> std::result::Result<VersionInfo, Verification> {
    let info = device_info(c, Duration::from_secs(4)).await?;
    check_version(c, &info)
}

// A delayed reply on a busy link must not cancel the shared stream while
// it is starting. Interactive controls keep their short deadlines.
pub(crate) async fn verify_stream(c: &Camera) -> std::result::Result<(), Verification> {
    let info = device_info(c, Duration::from_secs(16)).await?;
    check_identity(c, &info).map(drop)
}

async fn device_info(c: &Camera, timeout: Duration) -> std::result::Result<String, Verification> {
    call_with_timeout(&c.login, "device", "GetDeviceInformation", "", timeout)
        .await
        .map_err(|e| {
            if e.downcast_ref::<reqwest::Error>()
                .and_then(|e| e.status())
                .is_some_and(|s| matches!(s.as_u16(), 401 | 403))
            {
                Verification::Credentials
            } else {
                Verification::Unavailable
            }
        })
}

fn check_identity<'a>(
    c: &Camera,
    info: &'a str,
) -> std::result::Result<Document<'a>, Verification> {
    let d = Document::parse(info).map_err(|_| Verification::Unavailable)?;
    if identity(info).ok().as_ref() != Some(&c.identity) || field(d.root(), "Model") != c.model {
        return Err(Verification::Identity);
    }
    Ok(d)
}

pub(crate) fn check_version(
    c: &Camera,
    info: &str,
) -> std::result::Result<VersionInfo, Verification> {
    let d = check_identity(c, info)?;
    let mut hardware = d.descendants().filter(|n| n.has_tag_name("HardwareId"));
    let revision = hardware.next().and_then(|n| n.text()).unwrap_or_default();
    Ok(VersionInfo {
        firmware: field(d.root(), "FirmwareVersion"),
        hardware: if hardware.next().is_none() && revision.len() <= 80 {
            revision.trim().to_owned()
        } else {
            String::new()
        },
    })
}
pub(super) async fn clock(login: &Login) -> Option<i64> {
    let reply = call(login, "device", "GetSystemDateAndTime", "")
        .await
        .ok()?;
    clock_delta(&reply)
}
fn clock_delta(reply: &str) -> Option<i64> {
    let d = Document::parse(reply).ok()?;
    let utc = d.descendants().find(|n| n.has_tag_name("UTCDateTime"))?;
    let date = time::Date::from_calendar_date(
        field(utc, "Year").parse().ok()?,
        time::Month::try_from(field(utc, "Month").parse::<u8>().ok()?).ok()?,
        field(utc, "Day").parse().ok()?,
    )
    .ok()?;
    let stamp = date
        .with_hms(
            field(utc, "Hour").parse().ok()?,
            field(utc, "Minute").parse().ok()?,
            field(utc, "Second").parse().ok()?,
        )
        .ok()?;
    Some(stamp.assume_utc().unix_timestamp() - time::OffsetDateTime::now_utc().unix_timestamp())
}
async fn services(login: &Login) -> Result<Services> {
    let raw = call(
        login,
        "device",
        "GetCapabilities",
        "<t:Category>All</t:Category>",
    )
    .await?;
    let xml = Document::parse(&raw)?;
    let endpoint = |service: &str| {
        let entry = xml.descendants().find(|n| n.has_tag_name(service))?;
        checked(login, &field(entry, "XAddr"), "http")
    };
    Ok(Services {
        media: endpoint("Media"),
        ptz: endpoint("PTZ"),
        imaging: endpoint("Imaging"),
    })
}
fn normalized(raw: &str, name: &str) -> bool {
    let Ok(d) = Document::parse(raw) else {
        return false;
    };
    d.descendants()
        .filter(|n| n.has_tag_name(name))
        .any(|node| {
            ["XRange", "YRange"].iter().all(|axis| {
                node.descendants()
                    .find(|n| n.has_tag_name(*axis))
                    .is_some_and(|r| {
                        field(r, "Min").parse::<f32>() == Ok(-1.0)
                            && field(r, "Max").parse::<f32>() == Ok(1.0)
                    })
            })
        })
}

// Keep one coordinate system for local presets. Some devices report physical
// limits even for the ONVIF generic space. Accept only a unique, matching
// profile, node and status. Velocity and relative moves use separate spaces.
const GENERIC: &str = "http://www.onvif.org/ver10/tptz/PanTiltSpaces/PositionGenericSpace";
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PositionSpace {
    x: [f64; 2],
    y: [f64; 2],
}
impl PositionSpace {
    const NORMAL: Self = Self {
        x: [-1., 1.],
        y: [-1., 1.],
    };

    pub fn equivalent(left: Option<Self>, right: Option<Self>) -> bool {
        left.unwrap_or(Self::NORMAL) == right.unwrap_or(Self::NORMAL)
    }

    fn parse(node: roxmltree::Node<'_, '_>) -> Option<Self> {
        let axis = |name: &str| {
            let range = node.children().find(|n| n.has_tag_name(name))?;
            let low = field(range, "Min").parse::<f64>().ok()?;
            let high = field(range, "Max").parse::<f64>().ok()?;
            (low >= -360. && high <= 360. && high - low >= 0.00001).then_some([low, high])
        };
        Some(Self {
            x: axis("XRange")?,
            y: axis("YRange")?,
        })
    }

    fn detect(profiles: &str, nodes: &str, token: &str) -> Option<Self> {
        let profiles = Document::parse(profiles).ok()?;
        let nodes = Document::parse(nodes).ok()?;
        let mut profiles = profiles
            .descendants()
            .filter(|n| n.has_tag_name("Profiles") && n.attribute("token") == Some(token));
        let config = profiles
            .next()?
            .children()
            .find(|n| n.has_tag_name("PTZConfiguration"))?;
        if profiles.next().is_some() {
            return None;
        }
        let id = field(config, "NodeToken");
        let mut matches = nodes.descendants().filter(|n| {
            n.has_tag_name("PTZNode")
                && (id.is_empty() || n.attribute("token") == Some(id.as_str()))
        });
        let node = match matches.next() {
            Some(n) if matches.next().is_none() => n,
            None if id.is_empty() => nodes.root(),
            _ => return None,
        };
        // ONVIF spells the default element with an extra "t" in "PantTilt".
        let default = config
            .children()
            .find(|n| {
                n.has_tag_name("DefaultAbsolutePantTiltPositionSpace")
                    || n.has_tag_name("DefaultAbsolutePanTiltPositionSpace")
            })
            .and_then(|n| n.text())
            .unwrap_or_default()
            .trim();
        if !default.is_empty() && default != GENERIC {
            return None;
        }
        let mut spaces = node.descendants().filter(|n| {
            n.has_tag_name("AbsolutePanTiltPositionSpace")
                && (default.is_empty() || field(*n, "URI") == default)
        });
        let space = spaces.next()?;
        let bounds = Self::parse(space)?;
        let uri = field(space, "URI");
        if spaces.next().is_some()
            || (!uri.is_empty() && uri != GENERIC)
            || (bounds != Self::NORMAL && (default != GENERIC || uri != GENERIC))
        {
            return None;
        }
        if let Some(limits) = config.children().find(|n| n.has_tag_name("PanTiltLimits")) {
            let range = limits.children().find(|n| n.has_tag_name("Range"))?;
            // Some profiles repeat the numeric limits without repeating
            // the space URI. A named limit must agree with the node.
            let limits_uri = field(range, "URI");
            if Self::parse(range)? != bounds || (!limits_uri.is_empty() && limits_uri != uri) {
                return None;
            }
        }
        Some(bounds)
    }

    fn read(self, node: roxmltree::Node<'_, '_>) -> Result<(f32, f32)> {
        let uri = node.attribute("space").unwrap_or_default();
        if uri != GENERIC && (!uri.is_empty() || self != Self::NORMAL) {
            return err("position space");
        }
        let coord = |name: &str, [lo, hi]: [f64; 2]| -> Result<f32> {
            let v = node.attribute(name).ok_or("coordinate")?.parse::<f64>()?;
            if !(lo..=hi).contains(&v) {
                return err("coordinate");
            }
            Ok(((v - lo) * 2. / (hi - lo) - 1.) as f32)
        };
        Ok((coord("x", self.x)?, coord("y", self.y)?))
    }

    fn command(self, x: f32, y: f32) -> Result<String> {
        if !(-1.0..=1.0).contains(&x) || !(-1.0..=1.0).contains(&y) {
            return err("coordinate");
        }
        if self == Self::NORMAL {
            return Ok(format!(
                r#"<t:Position><x:PanTilt x="{x:.6}" y="{y:.6}"/></t:Position><t:Speed><x:PanTilt x="0.45" y="0.45"/></t:Speed>"#
            ));
        }
        let native = |v: f32, [lo, hi]: [f64; 2]| {
            let raw = lo + (f64::from(v) + 1.) * (hi - lo) / 2.;
            // Drop round-off from the saved f32 for integer-valued devices.
            if (raw - raw.round()).abs() <= (hi - lo) * f64::from(f32::EPSILON) / 2. {
                raw.round().clamp(lo, hi)
            } else {
                raw.clamp(lo, hi)
            }
        };
        let (x, y) = (native(x, self.x), native(y, self.y));
        // The camera supplies its own default speed in this space.
        Ok(format!(
            r#"<t:Position><x:PanTilt space="{GENERIC}" x="{x}" y="{y}"/></t:Position>"#
        ))
    }
}

/// Read the current limits for this profile and its PTZ node after verifying
/// the device. Neither request moves the head or reads vendor presets.
pub async fn position_space(c: &Camera) -> Result<PositionSpace> {
    let (profiles, nodes) = tokio::try_join!(
        call(&c.login, "media", "GetProfiles", ""),
        call(&c.login, "ptz", "GetNodes", ""),
    )?;
    PositionSpace::detect(&profiles, &nodes, &c.token).ok_or_else(|| "position space".into())
}

pub async fn check_positions(c: &Camera) -> Result<PositionSpace> {
    verify(c).await.map_err(|_| "device check")?;
    let space = position_space(c).await?;
    position(&c.login, &profile(c), space).await?;
    Ok(space)
}

pub async fn inspect(mut login: Login) -> Result<Camera> {
    if !login.ip.is_private()
        || login.port == 0
        || login.user.is_empty()
        || login.user.len() > 256
        || login.secret.is_empty()
        || login.secret.len() > 512
        || login.name.trim().is_empty()
        || login.name.len() > 160
        || login.name.chars().any(char::is_control)
    {
        return err("invalid input");
    }
    login.services = Services::default();
    let info = call(&login, "device", "GetDeviceInformation", "").await?;
    let identity = identity(&info)?;
    let d = Document::parse(&info)?;
    login.services = services(&login).await.unwrap_or_default();
    let profiles = call(&login, "media", "GetProfiles", "").await?;
    let p = Document::parse(&profiles)?;
    let mut choices = vec![];
    for node in p
        .descendants()
        .filter(|n| n.has_tag_name("Profiles"))
        .take(64)
    {
        let config = node
            .descendants()
            .find(|v| v.has_tag_name("VideoEncoderConfiguration"))
            .unwrap_or(node);
        if !matches!(
            field(config, "Encoding").to_ascii_uppercase().as_str(),
            "H264" | "H265" | "HEVC"
        ) {
            continue;
        }
        let width = field(config, "Width").parse::<u16>()?;
        let height = field(config, "Height").parse::<u16>()?;
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            continue;
        }
        let name = node.attribute("token").unwrap_or_default();
        if name.is_empty() || name.len() > 256 {
            continue;
        }
        let ptz = node
            .descendants()
            .any(|n| n.has_tag_name("PTZConfiguration"));
        choices.push((
            u32::from(width) * u32::from(height),
            name,
            ptz,
            format!("{width}×{height} · {} fps", field(config, "FrameRateLimit")),
        ));
    }
    if choices.is_empty() {
        return err("no compatible video profile");
    }
    choices.sort_by_key(|v| std::cmp::Reverse(v.0));
    if choices.len() > 2 {
        let small = choices.pop().ok_or("profile")?;
        choices.truncate(1);
        choices.push(small);
    }
    let mut formats = vec![];
    let mut token = String::new();
    let mut urls = vec![];
    for (_, id, ptz, description) in choices {
        if ptz && token.is_empty() {
            token = id.to_owned()
        }
        let args = format!(
            "<t:StreamSetup><x:Stream>RTP-Unicast</x:Stream><x:Transport><x:Protocol>RTSP</x:Protocol></x:Transport></t:StreamSetup><t:ProfileToken>{}</t:ProfileToken>",
            escape(id)
        );
        let xml = call(&login, "media", "GetStreamUri", &args).await?;
        let uri = field(Document::parse(&xml)?.root(), "Uri");
        urls.push(checked(&login, &uri, "rtsp").ok_or("invalid stream destination")?);
        formats.push(description);
    }
    let mut capabilities = Capabilities {
        clock_delta: clock(&login).await,
        stream_discovery: true,
        ..Default::default()
    };
    let mut position_space = None;
    if !token.is_empty() {
        let nodes = call(&login, "ptz", "GetNodes", "")
            .await
            .unwrap_or_default();
        capabilities.continuous = normalized(&nodes, "ContinuousPanTiltVelocitySpace");
        capabilities.relative = normalized(&nodes, "RelativePanTiltTranslationSpace");
        position_space = PositionSpace::detect(&profiles, &nodes, &token);
        capabilities.absolute = position_space.is_some();
        capabilities.home = Document::parse(&nodes)
            .ok()
            .is_some_and(|d| matches!(field(d.root(), "HomeSupported").as_str(), "true" | "1"));
        let args = format!("<t:ProfileToken>{}</t:ProfileToken>", escape(&token));
        capabilities.feedback = position(
            &login,
            &args,
            position_space.unwrap_or(PositionSpace::NORMAL),
        )
        .await
        .is_ok();
        if !capabilities.continuous {
            token.clear()
        }
    }
    Ok(Camera {
        id: uuid::Uuid::new_v4().to_string(),
        model: field(d.root(), "Model"),
        firmware: field(d.root(), "FirmwareVersion"),
        identity,
        formats,
        token,
        urls,
        capabilities,
        position_space,
        positions: vec![],
        wifi: None,
        orientation: Default::default(),
        login,
    })
}

async fn position(login: &Login, args: &str, space: PositionSpace) -> Result<(f32, f32)> {
    let response = call(login, "ptz", "GetStatus", args).await?;
    let xml = Document::parse(&response)?;
    let node = xml
        .descendants()
        .find(|p| p.has_tag_name("Position"))
        .and_then(|p| p.descendants().find(|x| x.has_tag_name("PanTilt")))
        .ok_or("feedback")?;
    space.read(node)
}
fn profile(c: &Camera) -> String {
    format!("<t:ProfileToken>{}</t:ProfileToken>", escape(&c.token))
}
pub async fn feedback(c: &Camera) -> Result<(f32, f32)> {
    position(
        &c.login,
        &profile(c),
        c.position_space.unwrap_or(PositionSpace::NORMAL),
    )
    .await
}
pub enum Move {
    Stop,
    Velocity(f32, f32),
    Relative(f32, f32),
    Home,
    Absolute(f32, f32),
}
pub async fn motion(c: &Camera, op: Move) -> Result<()> {
    let args = profile(c);
    let (action, suffix) = match op {
        Move::Stop => (
            "Stop",
            String::from("<t:PanTilt>true</t:PanTilt><t:Zoom>false</t:Zoom>"),
        ),
        Move::Velocity(x, y) => (
            "ContinuousMove",
            format!(
                r#"<t:Velocity><x:PanTilt x="{x:.4}" y="{y:.4}"/></t:Velocity><t:Timeout>PT1S</t:Timeout>"#
            ),
        ),
        Move::Relative(x, y) => (
            "RelativeMove",
            format!(r#"<t:Translation><x:PanTilt x="{x:.5}" y="{y:.5}"/></t:Translation>"#),
        ),
        Move::Home => ("GotoHomePosition", String::new()),
        Move::Absolute(x, y) => (
            "AbsoluteMove",
            c.position_space
                .unwrap_or(PositionSpace::NORMAL)
                .command(x, y)?,
        ),
    };
    call(&c.login, "ptz", action, &(args + &suffix)).await?;
    Ok(())
}
