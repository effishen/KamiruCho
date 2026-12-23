//! Discovery is optional. A reply is an address hint, not a verified identity.
use crate::*;
use percent_encoding::percent_decode_str;
use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::AsRawFd;
use tokio::net::UdpSocket;
use tokio::time::timeout_at;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Request {
    targets: Vec<Ipv4Addr>,
    multicast: bool,
    subnet: Option<String>,
    details: bool,
    check_tapo: bool,
    editing: Option<String>,
}

const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);
const SUBNETS: &str = "discovery.subnets.v1";

fn recent(db: &store::Store) -> Result<Vec<String>> {
    match db.unseal(SUBNETS)? {
        Some(bytes) => Ok(serde_json::from_slice(&bytes)?),
        None => Ok(Vec::new()),
    }
}

// Keep the read and write under one database lock, including across admin tabs.
fn update_recent(db: &store::Store, subnet: &str, remember: bool) -> Result<Vec<String>> {
    let mut entries = recent(db)?;
    entries.retain(|s| s != subnet);
    if remember {
        entries.insert(0, subnet.to_owned());
    }
    db.seal(SUBNETS, &serde_json::to_vec(&entries)?)?;
    Ok(entries)
}

pub async fn subnets(State(a): State<Shared>, h: HeaderMap) -> Reply {
    session(&a, &h)?.require_admin()?;
    let entries = recent(&a.db.lock().unwrap()).map_err(|_| ERROR)?;
    Ok(Json(json!(entries)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Forget {
    remove: String,
}

pub async fn forget(State(a): State<Shared>, h: HeaderMap, Json(input): Json<Forget>) -> Reply {
    session(&a, &h)?.require_admin()?;
    let entries = update_recent(&a.db.lock().unwrap(), &input.remove, false).map_err(|_| ERROR)?;
    Ok(Json(json!(entries)))
}

// One explicit scope per request. Never infer a range from the server's mask.
fn destinations(req: &Request) -> Option<BTreeSet<Ipv4Addr>> {
    if req.multicast || req.subnet.is_some() {
        if !req.targets.is_empty() || req.check_tapo || (req.multicast && req.subnet.is_some()) {
            return None;
        }
        if req.multicast {
            return Some(BTreeSet::from([GROUP]));
        }
        let (addr, prefix) = req.subnet.as_deref()?.split_once('/')?;
        let net = addr.parse::<Ipv4Addr>().ok()?;
        let bits = prefix.parse::<u32>().ok()?;
        if !net.is_private() || !(24..=30).contains(&bits) || prefix != bits.to_string() {
            return None;
        }
        let first = u32::from(net);
        let mask = (1u32 << (32 - bits)) - 1;
        if first & mask != 0 {
            return None;
        }
        return Some((first + 1..first + mask).map(Ipv4Addr::from).collect());
    }
    if !(1..=8).contains(&req.targets.len())
        || req.targets.iter().any(|ip| !ip.is_private())
        || (req.check_tapo && !req.details)
    {
        return None;
    }
    Some(req.targets.iter().copied().collect())
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Details {
    name: Option<String>,
    hardware: Option<String>,
    locations: Vec<String>,
    types: Vec<String>,
    profiles: Vec<String>,
    manufacturer: Option<String>,
    model: Option<String>,
    firmware: Option<String>,
    discovery: bool,
    direct: bool,
}

// Only return short, printable labels. Never expose raw scopes, credentials,
// serial numbers, endpoint references, or arbitrary service URLs.
fn label(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty()
        || text.len() > 120
        || text.contains("://")
        || text.chars().any(|c| {
            c.is_control()
                || matches!(c, '<' | '>' | '@' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    Some(text.to_owned())
}

fn scopes(matched: roxmltree::Node<'_, '_>) -> Details {
    let mut info = Details {
        discovery: true,
        ..Default::default()
    };
    for scope in matched
        .children()
        .filter(|n| n.has_tag_name("Scopes"))
        .filter_map(|n| n.text())
        .flat_map(str::split_whitespace)
        .take(48)
    {
        let Some((kind, raw)) = scope
            .strip_prefix("onvif://www.onvif.org/")
            .and_then(|s| s.split_once('/'))
        else {
            continue;
        };
        if raw.len() > 360 || raw.contains(['?', '#']) {
            continue;
        }
        let Ok(decoded) = percent_decode_str(raw).decode_utf8() else {
            continue;
        };
        let Some(value) = label(&decoded) else {
            continue;
        };
        let values = match kind.to_ascii_lowercase().as_str() {
            "name" => {
                info.name.get_or_insert(value);
                continue;
            }
            "hardware" => {
                info.hardware.get_or_insert(value);
                continue;
            }
            "location" => &mut info.locations,
            "type" => &mut info.types,
            "profile" => &mut info.profiles,
            _ => continue,
        };
        if values.len() < 6 && !values.contains(&value) {
            values.push(value);
        }
    }
    if info.types.is_empty()
        && matched
            .children()
            .filter(|n| n.has_tag_name("Types"))
            .filter_map(|n| n.text())
            .flat_map(str::split_whitespace)
            .any(|s| s.rsplit(':').next() == Some("NetworkVideoTransmitter"))
    {
        info.types.push("Video transmitter".into());
    }
    info
}

type Conflicts = BTreeMap<Ipv4Addr, Ipv4Addr>;

fn response(
    bytes: &[u8],
    source: Ipv4Addr,
    id: &str,
    conflicts: &mut Conflicts,
) -> Option<(u16, Details)> {
    let xml = roxmltree::Document::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    if !xml
        .descendants()
        .any(|n| n.has_tag_name("RelatesTo") && n.text().is_some_and(|s| s.trim() == id))
    {
        return None;
    }
    for matched in xml
        .descendants()
        .filter(|n| n.has_tag_name("ProbeMatch"))
        .take(16)
    {
        let mut types = matched
            .children()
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
            .children()
            .filter(|n| n.has_tag_name("XAddrs"))
            .filter_map(|n| n.text())
            .flat_map(str::split_whitespace)
            .take(12)
        {
            let Ok(url) = reqwest::Url::parse(addr) else {
                continue;
            };
            if url.scheme() != "http"
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
                || url.path().trim_end_matches('/') != "/onvif/device_service"
                || url.port() == Some(0)
            {
                continue;
            }
            let Some(ip) = url.host_str().and_then(|h| h.parse::<Ipv4Addr>().ok()) else {
                continue;
            };
            if ip == source {
                return Some((url.port().unwrap_or(80), scopes(matched)));
            }
            if ip.is_private() && conflicts.len() < 32 {
                conflicts.insert(source, ip);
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
enum DeviceReply {
    LoginRequired,
    Info {
        manufacturer: String,
        model: String,
        firmware: Option<String>,
    },
}

// This optional read is limited to addresses typed by an administrator.
// No request follows a discovery URL. Never attach saved credentials.
async fn device_info(client: reqwest::Client, ip: Ipv4Addr) -> Option<DeviceReply> {
    const BODY: &str = r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:t="http://www.onvif.org/ver10/device/wsdl"><s:Body><t:GetDeviceInformation/></s:Body></s:Envelope>"#;
    let mut result = client.post(format!("http://{ip}:{}/onvif/device_service", onvif::default_port()))
        .header("content-type", r#"application/soap+xml; charset=utf-8; action="http://www.onvif.org/ver10/device/wsdl/GetDeviceInformation""#)
        .body(BODY).send().await.ok()?;
    let status = result.status();
    if matches!(status.as_u16(), 401 | 403) {
        return Some(DeviceReply::LoginRequired);
    }
    if !status.is_success() && !matches!(status.as_u16(), 400 | 500) {
        return None;
    }
    let mut buf = Vec::new();
    while let Some(chunk) = result.chunk().await.ok()? {
        if buf.len() + chunk.len() > 32768 {
            return None;
        }
        buf.extend_from_slice(&chunk);
    }
    let xml = roxmltree::Document::parse(std::str::from_utf8(&buf).ok()?).ok()?;
    if let Some(fault) = xml.descendants().find(|n| n.has_tag_name("Fault")) {
        return fault
            .descendants()
            .any(|n| {
                (n.has_tag_name("Value") || n.has_tag_name("faultcode"))
                    && n.text().and_then(|v| v.trim().rsplit(':').next()) == Some("NotAuthorized")
            })
            .then_some(DeviceReply::LoginRequired);
    }
    if !status.is_success() {
        return None;
    }
    let info = xml.descendants().find(|n| {
        n.has_tag_name((
            "http://www.onvif.org/ver10/device/wsdl",
            "GetDeviceInformationResponse",
        ))
    })?;
    let field = |name: &str| {
        info.children()
            .find(|n| n.has_tag_name(name))
            .and_then(|n| n.text())
            .and_then(label)
    };
    Some(DeviceReply::Info {
        manufacturer: field("Manufacturer")?,
        model: field("Model")?,
        firmware: field("FirmwareVersion"),
    })
}

type Devices = BTreeMap<(Ipv4Addr, u16), Details>;

async fn receive(
    socket: &UdpSocket,
    bind: Ipv4Addr,
    targets: &BTreeSet<Ipv4Addr>,
    id: &str,
    until: tokio::time::Instant,
) -> (Devices, Conflicts) {
    let multicast = bind != Ipv4Addr::UNSPECIFIED;
    let mut devices = Devices::new();
    let mut conflicts = Conflicts::new();
    let mut buf = vec![0; 32769];
    for _ in 0..(128 + 3 * targets.len()) {
        let Ok(Ok((len, SocketAddr::V4(src)))) =
            timeout_at(until, socket.recv_from(&mut buf)).await
        else {
            break;
        };
        let ip = *src.ip();
        if len >= buf.len() || !ip.is_private() || (!multicast && !targets.contains(&ip)) {
            continue;
        }
        if let Some((port, info)) = response(&buf[..len], ip, id, &mut conflicts) {
            devices.entry((ip, port)).or_insert(info);
        }
    }
    for (ip, _) in devices.keys() {
        conflicts.remove(ip);
    }
    (devices, conflicts)
}

pub async fn discover(State(a): State<Shared>, h: HeaderMap, Json(req): Json<Request>) -> Reply {
    session(&a, &h)?.require_admin()?;
    let targets = destinations(&req).ok_or(BAD)?;
    static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _slot = LIMIT
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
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
    }
    let range = req.subnet.is_some();
    let kind = if range {
        "subnet"
    } else if req.multicast {
        "local-interface"
    } else {
        "selected-devices"
    };
    log(
        "discovery.started",
        &format!("{kind} targets={}", targets.len()),
    );
    let mut reads = tokio::task::JoinSet::new();
    if req.check_tapo {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|_| ERROR)?;
        for &ip in &targets {
            let c = client.clone();
            reads.spawn(async move { (ip, device_info(c, ip).await) });
        }
    }
    // Receive while sending so early replies survive a larger search.
    let gap = Duration::from_millis(if range { 10 } else { 0 });
    let until = tokio::time::Instant::now() + Duration::from_secs(3) + gap * targets.len() as u32;
    let send = async {
        let mut sent = 0;
        for &ip in &targets {
            if range {
                tokio::time::sleep(gap).await;
            }
            if socket.send_to(probe.as_bytes(), (ip, 3702)).await.is_ok() {
                sent += 1;
            }
        }
        sent
    };
    let (sent, (mut found, mut conflicts)) =
        tokio::join!(send, receive(&socket, bind, &targets, &id, until));
    let mut restricted = BTreeSet::new();
    while let Some(res) = reads.join_next().await {
        match res {
            Ok((ip, Some(DeviceReply::LoginRequired))) => {
                restricted.insert(ip);
            }
            Ok((
                ip,
                Some(DeviceReply::Info {
                    manufacturer,
                    model,
                    firmware,
                }),
            )) => {
                let info = found.entry((ip, onvif::default_port())).or_default();
                info.manufacturer = Some(manufacturer);
                info.model = Some(model);
                info.firmware = firmware;
                info.direct = true;
            }
            _ => {}
        }
    }
    if sent == 0 && found.is_empty() && restricted.is_empty() {
        return Err(ERROR);
    }
    log(
        "discovery.complete",
        &format!(
            "sent={sent} responses={} mismatches={}",
            found.len(),
            conflicts.len()
        ),
    );
    // Use the current inventory after the search. Keep the camera being edited
    // selectable and allow separate ONVIF services at the same IP.
    let (registered, subnets) = {
        let db = a.db.lock().unwrap();
        let registered = db
            .cameras()
            .map_err(|_| ERROR)?
            .into_iter()
            .filter(|c| req.editing.as_ref() != Some(&c.id))
            .map(|c| (c.login.ip, c.login.port))
            .collect::<BTreeSet<_>>();
        let subnets = req
            .subnet
            .as_deref()
            .map(|s| update_recent(&db, s, true))
            .transpose()
            .map_err(|_| ERROR)?;
        (registered, subnets)
    };
    let registered_ips = registered
        .iter()
        .map(|&(ip, _)| ip)
        .collect::<BTreeSet<_>>();
    let before = found.len();
    found.retain(|address, _| !registered.contains(address));
    let already_added =
        before > found.len() || req.targets.iter().any(|ip| registered_ips.contains(ip));
    if !req.details {
        return Ok(Json(json!(
            found
                .keys()
                .map(|(ip, port)| json!({"ip":ip,"port":port}))
                .collect::<Vec<_>>()
        )));
    }
    conflicts.retain(|ip, _| !registered_ips.contains(ip));
    restricted.retain(|ip| !registered.contains(&(*ip, onvif::default_port())));
    let missing = req
        .targets
        .iter()
        .copied()
        .filter(|ip| {
            !registered_ips.contains(ip)
                && !found.keys().any(|(found_ip, _)| found_ip == ip)
                && !restricted.contains(ip)
                && !conflicts.contains_key(ip)
        })
        .collect::<BTreeSet<_>>();
    let devices = found
        .into_iter()
        .map(|((ip, port), info)| json!({"ip":ip,"port":port,"info":info}))
        .collect::<Vec<_>>();
    let conflicts = conflicts
        .into_iter()
        .map(|(ip, reported)| json!({"ip":ip,"reported":reported}))
        .collect::<Vec<_>>();
    Ok(Json(json!({
        "devices":devices, "conflicts":conflicts, "restricted":restricted,
        "alreadyAdded":already_added, "missing":missing, "subnets":subnets,
        "interface":req.multicast.then_some(bind),
        "sent":sent, "failed":targets.len()-sent
    })))
}
