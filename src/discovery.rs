//! Optional ONVIF discovery. A result is an address hint, never a verified identity.
use crate::*;
use std::collections::BTreeSet;
use std::os::fd::AsRawFd;
use tokio::net::UdpSocket;
use tokio::time::timeout_at;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    #[serde(default)]
    targets: Vec<Ipv4Addr>,
    #[serde(default)]
    multicast: bool,
}

fn response(bytes: &[u8], source: Ipv4Addr, id: &str) -> Option<u16> {
    let text = std::str::from_utf8(bytes).ok()?;
    let xml = roxmltree::Document::parse(text).ok()?;
    if !xml
        .descendants()
        .any(|n| n.has_tag_name("RelatesTo") && n.text().is_some_and(|s| s.trim() == id))
    {
        return None;
    }
    for matched in xml.descendants().filter(|n| n.has_tag_name("ProbeMatch")) {
        let mut types = matched
            .descendants()
            .filter(|n| n.has_tag_name("Types"))
            .filter_map(|n| n.text())
            .flat_map(str::split_whitespace);
        if !types.any(|t| {
            matches!(
                t.rsplit(':').next(),
                Some("NetworkVideoTransmitter" | "Device")
            )
        }) {
            continue;
        }
        for addr in matched
            .descendants()
            .filter(|n| n.has_tag_name("XAddrs"))
            .filter_map(|n| n.text())
            .flat_map(str::split_whitespace)
            .take(12)
        {
            if let Ok(url) = reqwest::Url::parse(addr)
                && url.scheme() == "http"
                && url.username().is_empty()
                && url.password().is_none()
                && url.host_str().and_then(|h| h.parse::<Ipv4Addr>().ok()) == Some(source)
                && url.path().trim_end_matches('/') == "/onvif/device_service"
                && url.port() != Some(0)
            {
                return Some(url.port().unwrap_or(80));
            }
        }
    }
    None
}
fn local() -> Option<Ipv4Addr> {
    if let SocketAddr::V4(addr) = std::env::var("KAMIRU_ADDR").ok()?.parse().ok()?
        && addr.ip().is_private()
    {
        Some(*addr.ip())
    } else {
        None
    }
}
pub async fn discover(State(a): State<Shared>, h: HeaderMap, Json(req): Json<Request>) -> Reply {
    session(&a, &h)?.require_admin()?;
    static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _slot = LIMIT
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    if req.targets.len() > 8
        || req.targets.iter().any(|ip| !ip.is_private())
        || req.targets.is_empty() != req.multicast
    {
        return Err(BAD);
    }
    let id = format!("urn:uuid:{}", uuid::Uuid::new_v4());
    let types = if req.multicast {
        "<d:Types>dn:NetworkVideoTransmitter</d:Types>"
    } else {
        ""
    };
    let probe = format!(
        r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:a="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl"><s:Header><a:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</a:Action><a:MessageID>{id}</a:MessageID><a:ReplyTo><a:Address>http://schemas.xmlsoap.org/ws/2004/08/addressing/role/anonymous</a:Address></a:ReplyTo><a:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</a:To></s:Header><s:Body><d:Probe>{types}</d:Probe></s:Body></s:Envelope>"#
    );
    let bind = if req.multicast {
        local().ok_or(BAD)?
    } else {
        Ipv4Addr::UNSPECIFIED
    };
    let socket = UdpSocket::bind((bind, 0)).await.map_err(|_| ERROR)?;
    let mut targets = req.targets.into_iter().collect::<BTreeSet<_>>();
    if req.multicast {
        let interface = libc::in_addr {
            s_addr: u32::from_ne_bytes(bind.octets()),
        };
        // The interface is the private IPv4 address on which Core listens.
        let rc = unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::IPPROTO_IP,
                libc::IP_MULTICAST_IF,
                (&interface as *const libc::in_addr).cast(),
                std::mem::size_of_val(&interface) as libc::socklen_t,
            )
        };
        if rc != 0 {
            return Err(ERROR);
        }
        socket.set_multicast_ttl_v4(1).map_err(|_| ERROR)?;
        targets.insert(Ipv4Addr::new(239, 255, 255, 250));
    }
    log(
        "discovery.started",
        if req.multicast {
            "local-interface"
        } else {
            "selected-devices"
        },
    );
    for ip in &targets {
        socket
            .send_to(probe.as_bytes(), (*ip, 3702))
            .await
            .map_err(|_| ERROR)?;
    }
    let until = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut found = BTreeSet::new();
    let mut buf = vec![0; 32768];
    for _ in 0..128 {
        let Ok(Ok((len, SocketAddr::V4(src)))) =
            timeout_at(until, socket.recv_from(&mut buf)).await
        else {
            break;
        };
        let ip = *src.ip();
        if ip.is_private()
            && (req.multicast || targets.contains(&ip))
            && let Some(port) = response(&buf[..len], ip, &id)
        {
            found.insert((ip, port));
        }
        if !req.multicast && found.len() == targets.len() {
            break;
        }
    }
    log("discovery.complete", &format!("responses={}", found.len()));
    Ok(Json(json!(
        found
            .into_iter()
            .map(|(ip, port)| json!({"ip":ip,"port":port}))
            .collect::<Vec<_>>()
    )))
}
