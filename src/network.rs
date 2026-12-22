//! Only the web listener follows LAN changes. The worker and recording
//! lifetimes are independent of the address, including during boot.
use crate::{App, Result, Router, err, log};
use axum_server::tls_openssl::{OpenSSLAcceptor, OpenSSLConfig};
use openssl::{
    asn1::Asn1Time,
    bn::{BigNum, MsbOption},
    hash::MessageDigest,
    nid::Nid,
    pkey::{PKey, Private},
    ssl::{SslAcceptor, SslMethod, SslVersion},
    x509::{
        X509,
        extension::{BasicConstraints, SubjectAlternativeName},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    path::Path,
    sync::Arc,
    time::Duration,
};

const SETTING: &str = "web.lan.v1";
const RETRY: Duration = Duration::from_secs(3);
type WebResult<T> = std::result::Result<T, &'static str>;

#[derive(Default)]
pub struct Endpoint {
    pub address: Option<SocketAddrV4>,
    pub certificate: String,
    renewed: bool,
    issue: &'static str,
}

impl Endpoint {
    pub fn status(&self) -> Value {
        json!({"address": self.address, "issue": self.issue,
               "pem": self.renewed.then_some(&self.certificate)})
    }
}

// Keep the systemd mounts read-only. Only the public leaf, never the TLS
// private key, is cached with the existing local settings.
#[derive(Serialize, Deserialize, PartialEq, Default)]
struct Saved {
    source: String,
    interface: String,
    hostname: String,
    #[serde(default)]
    pem: Option<String>,
}

#[derive(Deserialize)]
struct Interface {
    ifname: String,
    flags: Vec<String>,
    #[serde(default)]
    addr_info: Vec<Address>,
}
#[derive(Deserialize)]
struct Address {
    local: Ipv4Addr,
    prefixlen: u8,
    #[serde(default)]
    secondary: bool,
    #[serde(default)]
    deprecated: bool,
    #[serde(default)]
    tentative: bool,
}

#[derive(Debug, PartialEq, Clone)]
struct Target {
    address: SocketAddrV4,
    interface: String,
    hostname: String,
}

fn hostname() -> String {
    let raw = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let host = raw.trim().trim_end_matches('.');
    if host.len() <= 253
        && host.parse::<Ipv4Addr>().is_err()
        && host.split('.').all(|s| {
            !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        host.to_ascii_lowercase()
    } else {
        String::new()
    }
}

fn select_lan(wanted: SocketAddrV4, last: &str, interfaces: &[Interface]) -> WebResult<Target> {
    let mut choice = None;
    for nic in interfaces {
        if !nic.flags.iter().any(|s| s == "BROADCAST")
            || nic
                .flags
                .iter()
                .any(|s| s == "LOOPBACK" || s == "POINTOPOINT")
            || (!last.is_empty() && last != nic.ifname)
        {
            continue;
        }
        for a in &nic.addr_info {
            if a.secondary
                || a.tentative
                || a.deprecated
                || !a.local.is_private()
                || !(1..=30).contains(&a.prefixlen)
            {
                continue;
            }
            let mask = u32::MAX << (32 - a.prefixlen);
            if last.is_empty() && (u32::from(a.local) ^ u32::from(*wanted.ip())) & mask != 0 {
                continue;
            }
            if choice.is_some() {
                return Err("ambiguous");
            }
            choice = Some(Target {
                address: SocketAddrV4::new(a.local, wanted.port()),
                interface: nic.ifname.clone(),
                hostname: hostname(),
            });
        }
    }
    choice.ok_or("unavailable")
}

async fn interfaces() -> Result<Vec<Interface>> {
    // Never use a default route or an external request to guess a LAN.
    let ip = if Path::new("/usr/sbin/ip").is_file() {
        "/usr/sbin/ip"
    } else {
        "/usr/bin/ip"
    };
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::process::Command::new(ip)
            .kill_on_drop(true)
            .args([
                "-j", "-4", "address", "show", "up", "primary", "scope", "global",
            ])
            .output(),
    )
    .await??;
    if !result.status.success() {
        return err("ip");
    }
    Ok(serde_json::from_slice(&result.stdout)?)
}

fn assigned(ip: Ipv4Addr) -> bool {
    // Check a local address without sending anything over the network.
    ip.is_loopback() || UdpSocket::bind((ip, 0)).is_ok()
}

pub struct Network {
    preferred: SocketAddrV4,
    cert: X509,
    key: PKey<Private>,
    automatic: bool,
    source: String,
}

fn covers(cert: &X509, ip: Ipv4Addr) -> bool {
    cert.subject_alt_names().is_some_and(|names| {
        names
            .iter()
            .any(|n| n.ipaddress() == Some(ip.octets().as_slice()))
    })
}

fn current(cert: &X509) -> Result<bool> {
    let now = Asn1Time::days_from_now(0)?;
    Ok(cert.not_before() <= &now && cert.not_after() > &now)
}

impl Network {
    pub fn load(conf: &Path) -> Result<Self> {
        let preferred: SocketAddrV4 = std::env::var("KAMIRU_ADDR")?.parse()?;
        if preferred.port() == 0 || !(preferred.ip().is_private() || preferred.ip().is_loopback()) {
            return err("nonlocal");
        }
        let cert = X509::from_pem(&fs::read(conf.join("tls.crt"))?)?;
        let key = PKey::private_key_from_pem(&fs::read(conf.join("tls.key"))?)?;
        if !cert.public_key()?.public_eq(&key) {
            return err("TLS key mismatch");
        }
        // Match the launcher's self-signed P-256 identity. A locally
        // renewed copy can also include one hostname next to the IP.
        let automatic = cert.subject_name().entries().count() == 1
            && cert
                .subject_name()
                .entries_by_nid(Nid::COMMONNAME)
                .any(|cn| cn.data().as_slice() == b"KamiruCho")
            && cert.subject_name().to_der()? == cert.issuer_name().to_der()?
            && cert.subject_alt_names().is_some_and(|v| {
                (v.len() == 1 || (v.len() == 2 && v[1].dnsname().is_some_and(|s| !s.contains('*'))))
                    && v[0].ipaddress().is_some_and(|ip| ip.len() == 4)
            })
            && key
                .ec_key()
                .is_ok_and(|k| k.group().curve_name() == Some(Nid::X9_62_PRIME256V1))
            && cert.verify(&key)?;
        let source = format!("{preferred}-{}", crate::exports::digest(&cert.to_der()?));
        Ok(Self {
            preferred,
            cert,
            key,
            automatic,
            source,
        })
    }

    async fn resolve(&self, last: &str) -> WebResult<Target> {
        let preferred = self.preferred;
        if preferred.ip().is_loopback() {
            return Ok(Target {
                address: preferred,
                interface: String::new(),
                hostname: String::new(),
            });
        }
        let list = interfaces().await;
        if assigned(*preferred.ip()) {
            let interface = list
                .as_ref()
                .ok()
                .and_then(|all| {
                    all.iter()
                        .find(|nic| nic.addr_info.iter().any(|a| a.local == *preferred.ip()))
                })
                .map_or_else(|| last.to_owned(), |nic| nic.ifname.clone());
            return Ok(Target {
                address: preferred,
                interface,
                hostname: hostname(),
            });
        }
        select_lan(preferred, last, &list.map_err(|_| "inventory")?)
    }

    fn issue(&self, target: &Target) -> Result<X509> {
        let mut x = X509::builder()?;
        x.set_version(2)?;
        let mut serial = BigNum::new()?;
        serial.rand(128, MsbOption::ONE, false)?;
        x.set_serial_number(serial.to_asn1_integer()?.as_ref())?;
        x.set_subject_name(self.cert.subject_name())?;
        x.set_issuer_name(self.cert.subject_name())?;
        x.set_pubkey(&self.key)?;
        x.set_not_before(Asn1Time::days_from_now(0)?.as_ref())?;
        x.set_not_after(Asn1Time::days_from_now(365)?.as_ref())?;
        let mut names = SubjectAlternativeName::new();
        names.ip(&target.address.ip().to_string());
        if !target.hostname.is_empty() {
            names.dns(&target.hostname);
        }
        x.append_extension(names.build(&x.x509v3_context(None, None))?)?;
        x.append_extension(BasicConstraints::new().critical().build()?)?;
        x.sign(&self.key, MessageDigest::sha256())?;
        Ok(x.build())
    }

    fn certificate(&self, target: &Target, saved: &Saved) -> Result<(X509, bool)> {
        let ip = *target.address.ip();
        let original = covers(&self.cert, ip) && current(&self.cert)?;
        if !self.automatic {
            if !original {
                return err("check custom TLS certificate");
            }
            return Ok((self.cert.clone(), false));
        }
        if saved.hostname == target.hostname
            && let Some(pem) = &saved.pem
            && let Ok(cert) = X509::from_pem(pem.as_bytes())
            && covers(&cert, ip)
            && current(&cert)?
            && cert.public_key()?.public_eq(&self.key)
            && cert.verify(&self.key)?
        {
            return Ok((cert, true));
        }
        let hostname_changed = !target.hostname.is_empty()
            && self.cert.subject_alt_names().is_some_and(|names| {
                names.iter().any(|n| {
                    n.dnsname()
                        .is_some_and(|s| !s.eq_ignore_ascii_case(&target.hostname))
                })
            });
        if original
            && !hostname_changed
            && (saved.source.is_empty()
                || (saved.pem.is_none() && saved.hostname == target.hostname))
        {
            return Ok((self.cert.clone(), false));
        }
        log(
            "web.certificate",
            "renew local certificate with the existing TLS key",
        );
        Ok((self.issue(target)?, true))
    }

    fn tls(&self, target: &Target, saved: &Saved) -> Result<(OpenSSLConfig, Endpoint)> {
        let (cert, renewed) = self.certificate(target, saved)?;
        let mut tls = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls())?;
        tls.set_min_proto_version(Some(SslVersion::TLS1_3))?;
        tls.set_groups_list("X25519MLKEM768:X25519:P-256")?;
        tls.set_certificate(&cert)?;
        tls.set_private_key(&self.key)?;
        tls.check_private_key()?;
        Ok((
            OpenSSLConfig::from_acceptor(Arc::new(tls.build())),
            Endpoint {
                address: Some(target.address),
                certificate: String::from_utf8(cert.to_pem()?)?,
                renewed,
                issue: "",
            },
        ))
    }

    fn start(
        &self,
        target: Target,
        saved: &mut Saved,
        app: &App,
        router: &Router,
    ) -> WebResult<Listener> {
        let tcp = std::net::TcpListener::bind(target.address).map_err(|e| match e.kind() {
            ErrorKind::AddrNotAvailable => "unavailable",
            ErrorKind::AddrInUse => "busy",
            _ => "bind",
        })?;
        tcp.set_nonblocking(true).map_err(|_| "bind")?;
        let (tls, endpoint) = self.tls(&target, saved).map_err(|_| "certificate")?;
        let handle = axum_server::Handle::new();
        let server = axum_server::from_tcp(tcp)
            .map_err(|_| "bind")?
            .acceptor(OpenSSLAcceptor::new(tls))
            .handle(handle.clone());
        let next = Saved {
            source: self.source.clone(),
            interface: target.interface.clone(),
            hostname: target.hostname.clone(),
            pem: endpoint.renewed.then(|| endpoint.certificate.clone()),
        };
        if *saved != next && (target.address.ip().is_private() || endpoint.renewed) {
            let value = serde_json::to_string(&next).map_err(|_| "settings")?;
            app.db
                .lock()
                .unwrap()
                .save_layout(SETTING, &value)
                .map_err(|_| "settings")?;
            *saved = next;
            log(
                "web.settings",
                "saved public LAN settings in core.sqlite settings",
            );
        }
        *app.endpoint.lock().unwrap() = endpoint;
        let task = tokio::spawn(server.serve(router.clone().into_make_service()));
        log("startup.bind", env!("CARGO_PKG_VERSION"));
        if target.address != self.preferred {
            log("web.moved", "use launcher status for the current address");
        }
        Ok(Listener {
            target,
            handle,
            task,
        })
    }

    pub async fn serve(&self, app: &App, router: Router, stop: impl Future<Output = ()>) {
        let mut saved = serde_json::from_str::<Saved>(&app.db.lock().unwrap().layout(SETTING))
            .ok()
            .filter(|s| s.source == self.source)
            .unwrap_or_default();
        let mut active: Option<Listener> = None;
        let mut pending = None;
        let mut timer = tokio::time::interval(RETRY);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tokio::pin!(stop);
        loop {
            tokio::select! { biased; _ = &mut stop => break, _ = timer.tick() => {} }
            if active.as_ref().is_some_and(|s| s.unchanged(self.preferred)) {
                continue;
            }
            if let Some(server) = active.take() {
                *app.endpoint.lock().unwrap() = Endpoint::default();
                server.stop().await;
            }
            let issue = match self.resolve(&saved.interface).await {
                // Do not adopt the first DHCP address while the link is coming up.
                Ok(target)
                    if target.address != self.preferred && pending.as_ref() != Some(&target) =>
                {
                    pending = Some(target);
                    "settling"
                }
                Ok(target) => match self.start(target, &mut saved, app, &router) {
                    Ok(server) => {
                        active = Some(server);
                        pending = None;
                        continue;
                    }
                    Err(issue) => issue,
                },
                Err(issue) => {
                    pending = None;
                    issue
                }
            };
            let mut web = app.endpoint.lock().unwrap();
            if web.issue != issue {
                web.issue = issue;
                log(
                    "web.waiting",
                    &format!("{issue}, retrying HTTPS without restarting Core"),
                );
            }
        }
        if let Some(server) = active {
            server.stop().await;
        }
    }
}

struct Listener {
    target: Target,
    handle: axum_server::Handle<std::net::SocketAddr>,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
}
impl Listener {
    fn unchanged(&self, preferred: SocketAddrV4) -> bool {
        let ip = *self.target.address.ip();
        !self.task.is_finished()
            && (ip.is_loopback()
                || (assigned(ip)
                    && self.target.hostname == hostname()
                    && (self.target.address == preferred || !assigned(*preferred.ip()))))
    }

    async fn stop(self) {
        self.handle.graceful_shutdown(Some(Duration::from_secs(4)));
        if !matches!(self.task.await, Ok(Ok(()))) {
            log("web.stopped", "HTTPS listener failed");
        }
    }
}
