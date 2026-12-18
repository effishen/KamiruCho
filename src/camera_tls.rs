//! Local camera TLS. A device-issued certificate is never a trust decision.
//! Callers must check the approved digest before sending application data.
use crate::{Result, err, exports};
use openssl::ssl::{SslConnector, SslMethod, SslVerifyMode, SslVersion};
use std::{net::Ipv4Addr, pin::Pin};
use tokio::net::TcpStream;
use tokio_openssl::SslStream;

pub(crate) type Connection = SslStream<TcpStream>;

pub(crate) async fn connect(ip: Ipv4Addr, port: u16) -> Result<(Connection, String)> {
    if !ip.is_private() || port == 0 {
        return err("camera");
    }
    let tcp = TcpStream::connect((ip, port)).await?;
    let mut ctx = SslConnector::builder(SslMethod::tls_client())?;
    ctx.set_min_proto_version(Some(SslVersion::TLS1_2))?;
    ctx.set_groups_list("X25519MLKEM768:X25519:P-256:P-384")?;
    // Devices issue their own certificates. Inspect with no application
    // bytes, then require the approved DER digest on every authenticated call.
    ctx.set_verify(SslVerifyMode::NONE);
    let ssl = ctx
        .build()
        .configure()?
        .verify_hostname(false)
        .use_server_name_indication(false)
        .into_ssl(&ip.to_string())?;
    let mut socket = SslStream::new(ssl, tcp)?;
    Pin::new(&mut socket).connect().await?;
    let peer = socket.ssl().peer_certificate().ok_or("certificate")?;
    Ok((socket, exports::digest(&peer.to_der()?)))
}
