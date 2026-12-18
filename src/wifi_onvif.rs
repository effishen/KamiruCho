//! ONVIF Core 8.2.22. Only capability discovery uses the saved ONVIF
//! endpoint. Send credentials for a new network only over pinned HTTPS.
use super::Submission;
use super::{Fault, Outcome, valid_name};
use crate::{Camera, camera_tls, onvif, onvif::escape};
use axum::body::{Body, to_bytes};
use hyper::Request;
use hyper_util::rt::TokioIo;
use roxmltree::{Document, Node};
use tokio::io::AsyncWriteExt;

const DEVICE: &str = "http://www.onvif.org/ver10/device/wsdl";
const SOAP: &str = "http://www.w3.org/2003/05/soap-envelope";
const SCHEMA: &str = "http://www.onvif.org/ver10/schema";

#[derive(Clone, PartialEq)]
pub(super) struct Pin {
    port: u16,
    pub digest: String,
}

#[derive(Clone, PartialEq)]
pub(super) struct Radio {
    pin: Pin,
    token: String,
    alias: String,
    priority: u8,
    pub current: String,
    pub scans: bool,
}

fn one<T>(mut it: impl Iterator<Item = T>) -> Option<T> {
    it.next().filter(|_| it.next().is_none())
}

fn child<'a>(parent: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    one(parent.children().filter(|n| {
        n.has_tag_name(name) && matches!(n.tag_name().namespace(), Some(DEVICE | SCHEMA))
    }))
}

fn value<'a>(parent: Node<'a, 'a>, name: &str) -> Option<&'a str> {
    let el = child(parent, name)?;
    one(el.children()).filter(Node::is_text)?.text()
}

fn boolean(s: &str) -> Option<bool> {
    match s.trim() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

fn parse<T>(raw: &str, action: &str, f: impl FnOnce(Node<'_, '_>) -> Outcome<T>) -> Outcome<T> {
    let doc = Document::parse(raw).map_err(|_| Fault::Invalid)?;
    let root = doc.root_element();
    if !root.has_tag_name((SOAP, "Envelope")) {
        return Err(Fault::Invalid);
    }
    let body =
        one(root.children().filter(|n| n.has_tag_name((SOAP, "Body")))).ok_or(Fault::Invalid)?;
    let reply = one(body.children().filter(Node::is_element)).ok_or(Fault::Invalid)?;
    if reply.has_tag_name((SOAP, "Fault")) {
        return Err(Fault::Rejected);
    }
    if !reply.has_tag_name((DEVICE, format!("{action}Response").as_str())) {
        return Err(Fault::Invalid);
    }
    f(reply)
}

fn decode(hex: &str) -> Option<String> {
    let hex = hex.trim();
    if hex.len() > 64 || !hex.len().is_multiple_of(2) || !hex.bytes().all(|v| v.is_ascii_hexdigit())
    {
        return None;
    }
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok().filter(|v| valid_name(v))
}

fn advertised(raw: &str, action: &str) -> Outcome<Option<bool>> {
    parse(raw, action, |reply| {
        let caps = child(reply, "Capabilities").ok_or(Fault::Invalid)?;
        let Some(net) = (if action == "GetCapabilities" {
            child(caps, "Device").and_then(|d| child(d, "Network"))
        } else {
            child(caps, "Network")
        }) else {
            return Ok(None);
        };
        let attr = net.attribute("Dot11Configuration");
        let tag = child(net, "Extension").and_then(|e| value(e, "Dot11Configuration"));
        match (attr, tag) {
            (None, None) => Ok(None),
            (Some(_), Some(_)) => Err(Fault::Invalid),
            (Some(v), _) | (_, Some(v)) => boolean(v).map(Some).ok_or(Fault::Invalid),
        }
    })
}

pub(super) async fn inspect(c: &Camera) -> Outcome<Pin> {
    let plain = |action, body| onvif::call(&c.login, "device", action, body);
    let caps = plain("GetCapabilities", "<t:Category>Device</t:Category>")
        .await
        .map_err(|_| Fault::Unavailable)?;
    let active = match advertised(&caps, "GetCapabilities").ok().flatten() {
        Some(flag) => flag,
        None => match plain("GetServiceCapabilities", "").await {
            Ok(raw) => advertised(&raw, "GetServiceCapabilities")?.ok_or(Fault::Unlisted)?,
            Err(_) => return Err(Fault::Unlisted),
        },
    };
    if !active {
        return Err(Fault::Unsupported);
    }
    let protocols = plain("GetNetworkProtocols", "")
        .await
        .map_err(|_| Fault::NoTls)?;
    let port = parse(&protocols, "GetNetworkProtocols", |reply| {
        let entry = one(reply.children().filter(|n| {
            n.has_tag_name((DEVICE, "NetworkProtocols"))
                && value(*n, "Name") == Some("HTTPS")
                && value(*n, "Enabled").and_then(boolean) == Some(true)
        }))
        .ok_or(Fault::NoTls)?;
        value(entry, "Port")
            .and_then(|n| n.parse::<u16>().ok())
            .filter(|n| *n > 0)
            .ok_or(Fault::NoTls)
    })?;
    let (mut socket, digest) = camera_tls::connect(c.login.ip, port)
        .await
        .map_err(|_| Fault::NoTls)?;
    let _ = socket.shutdown().await;
    Ok(Pin { port, digest })
}

impl Pin {
    async fn call(
        &self,
        c: &Camera,
        action: &str,
        body: &str,
        sent: Option<&Submission<'_>>,
    ) -> Outcome<String> {
        let ip = c.login.ip;
        let (mut socket, digest) = camera_tls::connect(ip, self.port)
            .await
            .map_err(|_| Fault::Unavailable)?;
        if digest != self.digest {
            let _ = socket.shutdown().await;
            return Err(Fault::Certificate);
        }
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .map_err(|_| Fault::Unavailable)?;
        let (kind, xml) =
            onvif::envelope(&c.login, "device", action, body).map_err(|_| Fault::Invalid)?;
        let req = Request::post("/onvif/device_service")
            .header("Host", format!("{ip}:{}", self.port))
            .header("Content-Type", kind)
            .header("Connection", "close")
            .body(Body::from(xml))
            .map_err(|_| Fault::Invalid)?;
        // Drive this one request in the same future. Cancellation never
        // leaves a detached sender or a redirect/retry path for a write.
        let exchange = async move {
            if sent.is_some_and(|submission| !submission.begin()) {
                return Err(Fault::Changed);
            }
            let response = sender
                .send_request(req)
                .await
                .map_err(|_| Fault::Unavailable)?;
            let status = response.status().as_u16();
            if matches!(status, 401 | 403) {
                return Err(Fault::Account);
            }
            if !matches!(status, 200 | 400 | 500) {
                return Err(Fault::Invalid);
            }
            let bytes = to_bytes(Body::new(response.into_body()), 256 * 1024)
                .await
                .map_err(|_| Fault::Invalid)?;
            let raw = String::from_utf8(bytes.to_vec()).map_err(|_| Fault::Invalid)?;
            parse(&raw, action, |_| Ok(()))?;
            if status != 200 {
                return Err(Fault::Invalid);
            }
            Ok(raw)
        };
        tokio::pin!(exchange);
        tokio::select! {
            biased;
            result=&mut exchange=>result,
            _=conn=>exchange.await,
        }
    }

    async fn identify(&self, c: &Camera) -> Outcome<()> {
        let info = self.call(c, "GetDeviceInformation", "", None).await?;
        parse(&info, "GetDeviceInformation", |entry| {
            for key in ["Manufacturer", "SerialNumber", "Model", "FirmwareVersion"] {
                value(entry, key).ok_or(Fault::Identity)?;
                if one(entry
                    .document()
                    .descendants()
                    .filter(|n| n.has_tag_name(key)))
                .is_none()
                {
                    return Err(Fault::Identity);
                }
            }
            Ok(())
        })?;
        let version = onvif::check_version(c, &info).map_err(|_| Fault::Identity)?;
        if version.firmware != c.firmware {
            return Err(Fault::Firmware);
        }
        Ok(())
    }

    pub(super) async fn read(&self, c: &Camera) -> Outcome<Radio> {
        self.identify(c).await?;
        let caps = self.call(c, "GetDot11Capabilities", "", None).await?;
        let scans = parse(&caps, "GetDot11Capabilities", |entry| {
            child(entry, "Capabilities")
                .and_then(|n| value(n, "ScanAvailableNetworks"))
                .and_then(boolean)
                .ok_or(Fault::Invalid)
        })?;
        let list = self.call(c, "GetNetworkInterfaces", "", None).await?;
        let radio = parse(&list, "GetNetworkInterfaces", |entry| {
            let item = one(entry.children().filter(|n| {
                n.has_tag_name((DEVICE, "NetworkInterfaces"))
                    && value(*n, "Enabled").and_then(boolean) == Some(true)
                    && child(*n, "Extension").and_then(|e| value(e, "InterfaceType")) == Some("71")
            }))
            .ok_or(Fault::Interfaces)?;
            let token = item
                .attribute("token")
                .filter(|s| valid_reference(s))
                .ok_or(Fault::Invalid)?;
            let ext = child(item, "Extension").ok_or(Fault::Interfaces)?;
            // SetNetworkInterfaces replaces the list. Never drop another
            // saved profile or guess which radio the operator means.
            let network = one(ext.children().filter(|n| n.has_tag_name((SCHEMA, "Dot11"))))
                .ok_or(Fault::Profiles)?;
            if value(network, "Mode") != Some("Infrastructure") {
                return Err(Fault::Profiles);
            }
            let alias = value(network, "Alias")
                .filter(|s| valid_reference(s))
                .ok_or(Fault::Profiles)?;
            let priority = value(network, "Priority")
                .and_then(|p| p.parse::<u8>().ok())
                .filter(|p| *p <= 31)
                .ok_or(Fault::Invalid)?;
            let current = value(network, "SSID").and_then(decode).ok_or(Fault::Name)?;
            Ok(Radio {
                pin: self.clone(),
                token: token.into(),
                alias: alias.into(),
                priority,
                current,
                scans,
            })
        })?;
        if radio.status(c).await? != radio.current {
            return Err(Fault::Changed);
        }
        Ok(radio)
    }
}

fn valid_reference(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 64 && !s.chars().any(char::is_control)
}

impl Radio {
    fn interface(&self) -> String {
        format!(
            "<t:InterfaceToken>{}</t:InterfaceToken>",
            escape(&self.token)
        )
    }
    async fn status(&self, c: &Camera) -> Outcome<String> {
        let raw = self
            .pin
            .call(c, "GetDot11Status", &self.interface(), None)
            .await?;
        parse(&raw, "GetDot11Status", |reply| {
            let status = child(reply, "Status").ok_or(Fault::Invalid)?;
            if value(status, "ActiveConfigAlias") != Some(self.alias.as_str()) {
                return Err(Fault::Changed);
            }
            value(status, "SSID").and_then(decode).ok_or(Fault::Name)
        })
    }
    pub(super) async fn verify(&self, c: &Camera) -> Outcome<String> {
        self.pin.identify(c).await?;
        self.status(c).await
    }

    pub(super) async fn scan(&self, c: &Camera) -> Outcome<Vec<String>> {
        if !self.scans {
            return Err(Fault::Unsupported);
        }
        self.pin.identify(c).await?;
        let raw = self
            .pin
            .call(c, "ScanAvailableDot11Networks", &self.interface(), None)
            .await?;
        parse(&raw, "ScanAvailableDot11Networks", |reply| {
            let mut choices = Vec::new();
            for net in reply
                .children()
                .filter(|n| n.has_tag_name((DEVICE, "Networks")))
            {
                let has = |tag: &str, v: &str| {
                    net.children()
                        .any(|n| n.has_tag_name((SCHEMA, tag)) && n.text() == Some(v))
                };
                // "Mangement" is the wire spelling in the ONVIF schema.
                if has("AuthAndMangementSuite", "PSK")
                    && has("PairCipher", "CCMP")
                    && has("GroupCipher", "CCMP")
                    && let Some(name) = value(net, "SSID").and_then(decode)
                    && name != self.current
                    && !choices.contains(&name)
                {
                    choices.push(name);
                    if choices.len() >= 64 {
                        break;
                    }
                }
            }
            choices.sort();
            Ok(choices)
        })
    }
    pub(super) async fn recheck(&self, c: &Camera) -> Outcome<()> {
        if &self.pin.read(c).await? != self {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    pub(super) async fn apply(
        &self,
        c: &Camera,
        name: &str,
        phrase: &str,
        sent: &Submission<'_>,
    ) -> Outcome<bool> {
        use std::fmt::Write;
        let mut hex = String::new();
        for b in name.bytes() {
            write!(hex, "{b:02X}").map_err(|_| Fault::Invalid)?;
        }
        let body = format!(
            "{}<t:NetworkInterface><x:Extension><x:Dot11><x:SSID>{hex}</x:SSID><x:Mode>Infrastructure</x:Mode><x:Alias>{}</x:Alias><x:Priority>{}</x:Priority><x:Security><x:Mode>PSK</x:Mode><x:Algorithm>CCMP</x:Algorithm><x:PSK><x:Passphrase>{}</x:Passphrase></x:PSK></x:Security></x:Dot11></x:Extension></t:NetworkInterface>",
            self.interface(),
            escape(&self.alias),
            self.priority,
            escape(phrase)
        );
        let raw = self
            .pin
            .call(c, "SetNetworkInterfaces", &body, Some(sent))
            .await?;
        parse(&raw, "SetNetworkInterfaces", |reply| {
            value(reply, "RebootNeeded")
                .and_then(boolean)
                .ok_or(Fault::Invalid)
        })
    }
}
