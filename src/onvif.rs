//! ONVIF Profile S device, media and leased pan/tilt operations.
use crate::{Camera, Login, Result, err};
use base64::{Engine, engine::general_purpose::STANDARD};
use roxmltree::Document;
use std::time::Duration;

fn escape(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

async fn call(c: &Login, service: &str, action: &str, body: &str) -> Result<String> {
    let ns = format!(
        "http://www.onvif.org/{}/{service}/wsdl",
        if service == "ptz" { "ver20" } else { "ver10" }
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
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(if service == "ptz" {
            1200
        } else {
            4000
        }))
        .build()?;
    let mut response = client
        .post(format!("http://{}:2020/onvif/{service}_service", c.ip))
        .header(
            "content-type",
            format!("application/soap+xml; charset=utf-8; action=\"{ns}/{action}\""),
        )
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

pub async fn inspect(login: Login) -> Result<Camera> {
    if !login.ip.is_private()
        || login.user.is_empty()
        || login.secret.is_empty()
        || login.name.trim().is_empty()
        || login.name.len() > 80
    {
        return err("invalid input");
    }
    let info = call(&login, "device", "GetDeviceInformation", "").await?;
    let d = Document::parse(&info)?;
    let serial = field(d.root(), "SerialNumber");
    if serial.is_empty() {
        return err("unidentified");
    }
    let identity = STANDARD.encode(openssl::sha::sha256(
        format!("{}:{serial}", field(d.root(), "Manufacturer")).as_bytes(),
    ));
    let profiles = call(&login, "media", "GetProfiles", "").await?;
    let p = Document::parse(&profiles)?;
    let mut formats = Vec::new();
    let mut token = String::new();
    for node in p.descendants().filter(|n| n.has_tag_name("Profiles")) {
        if field(node, "Encoding") != "H264" {
            continue;
        }
        formats.push(format!(
            "{}×{} · {} fps",
            field(node, "Width"),
            field(node, "Height"),
            field(node, "FrameRateLimit")
        ));
        if token.is_empty()
            && node
                .descendants()
                .any(|n| n.has_tag_name("PTZConfiguration"))
        {
            token = node.attribute("token").unwrap_or_default().to_owned();
        }
    }
    if formats.is_empty() {
        return err("no h264");
    }
    if !token.is_empty()
        && !call(&login, "ptz", "GetNodes", "")
            .await
            .unwrap_or_default()
            .contains("ContinuousPanTiltVelocitySpace")
    {
        token.clear()
    }
    Ok(Camera {
        id: uuid::Uuid::new_v4().to_string(),
        model: field(d.root(), "Model"),
        firmware: field(d.root(), "FirmwareVersion"),
        identity,
        formats,
        token,
        login,
    })
}

pub async fn motion(c: &Camera, dir: &str) -> Result<()> {
    let args = format!("<t:ProfileToken>{}</t:ProfileToken>", escape(&c.token));
    if dir == "stop" {
        call(
            &c.login,
            "ptz",
            "Stop",
            &format!("{args}<t:PanTilt>true</t:PanTilt><t:Zoom>false</t:Zoom>"),
        )
        .await?;
    } else {
        let (x, y) = match dir {
            "left" => (-0.35, 0.),
            "right" => (0.35, 0.),
            "up" => (0., 0.35),
            "down" => (0., -0.35),
            _ => return err("direction"),
        };
        call(&c.login,"ptz","ContinuousMove",&format!(r#"{args}<t:Velocity><x:PanTilt x="{x}" y="{y}"/></t:Velocity><t:Timeout>PT1S</t:Timeout>"#)).await?;
    }
    Ok(())
}
