//! Bounded local HTTPS for the Tapo type 3 protocol. Only Core can use
//! camera credentials. No redirects, proxies, DNS, or fallback login.
use super::*;
use crate::wifi::Submission;
use axum::body::{Body, to_bytes};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use hyper::Request;
use hyper_util::rt::TokioIo;
use openssl::{
    memcmp,
    rand::rand_bytes,
    sha::sha256,
    symm::{Cipher, decrypt, encrypt},
};
use tokio::io::AsyncWriteExt;

const LIMIT: usize = 65536;
type Wire<T> = std::result::Result<T, Fault>;

#[derive(Clone, Copy)]
pub enum Fault {
    Certificate,
    Network,
    Account,
    Challenge,
    NewProtocol,
    Protocol,
    Rejected,
}

pub async fn inspect(c: &Camera) -> Result<(String, String)> {
    let (mut socket, hash) = crate::camera_tls::connect(c.login.ip, 443).await?;
    let tls_version = socket.ssl().version_str().to_string();
    let _ = socket.shutdown().await;
    Ok((hash, tls_version))
}

async fn post(
    c: &Camera,
    pin: &str,
    path: &str,
    bytes: Vec<u8>,
    auth: Option<(u64, String)>,
    discovery: bool,
    sent: Option<&Submission<'_>>,
) -> Wire<Value> {
    let ip = c.login.ip;
    let (mut socket, hash) = crate::camera_tls::connect(ip, 443)
        .await
        .map_err(|_| Fault::Network)?;
    if hash != pin {
        let _ = socket.shutdown().await;
        return Err(Fault::Certificate);
    }
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
        .await
        .map_err(|_| Fault::Network)?;
    let mut req = Request::post(path)
        .header("Host", ip.to_string())
        .header("Referer", format!("https://{ip}"))
        .header("User-Agent", "KamiruCho")
        .header("Connection", "close")
        .header("Content-Type", "application/json; charset=UTF-8")
        .header("Accept", "application/json");
    if let Some((seq, tag)) = auth {
        req = req.header("Seq", seq).header("Tapo_tag", tag);
    }
    let req = req.body(Body::from(bytes)).map_err(|_| Fault::Protocol)?;
    let driver = tokio::spawn(async move {
        let _ = tokio::time::timeout(Duration::from_secs(5), conn).await;
    });
    if sent.is_some_and(|submission| !submission.begin()) {
        return Err(Fault::Protocol);
    }
    let response = sender.send_request(req).await.map_err(|_| Fault::Network)?;
    let status = response.status();
    if !matches!(status.as_u16(), 200 | 401 | 403) {
        return Err(Fault::Protocol);
    }
    let buf = to_bytes(Body::new(response.into_body()), LIMIT)
        .await
        .map_err(|_| Fault::Protocol)?;
    driver.abort();
    let data: Value = serde_json::from_slice(&buf).map_err(|_| Fault::Protocol)?;
    if discovery {
        return Ok(data);
    }
    if data["error_code"] == -40211 {
        return Err(Fault::NewProtocol);
    }
    if !status.is_success() && data.pointer("/result/data/device_confirm").is_none() {
        return Err(Fault::Account);
    }
    Ok(data)
}

/// Some devices count discovery towards their lockout. Do this only on
/// explicit request, after pinning, with no user name, proof or fallback.
pub async fn discover(c: &Camera, pin: &str) -> Wire<Mode> {
    let data = post(
        c,
        pin,
        "/",
        br#"{"method":"login","params":{"sub_method":"discover"}}"#.to_vec(),
        None,
        true,
        None,
    )
    .await?;
    let info = &data["result"]["data"];
    let methods = info["encrypt_type"].as_array();
    let pake = data["result"]["tpap"]["pake"].as_array();
    let counter = |v: &Value| v.as_u64().or_else(|| v.as_str()?.parse::<u64>().ok());
    let paused = info.get("sec_left").is_some_and(|v| counter(v) != Some(0))
        || info
            .get("attempts_left")
            .is_some_and(|v| counter(v).unwrap_or_default() == 0);
    Ok(if paused {
        Mode::Paused
    } else if pake.is_some_and(|v| v.iter().any(|n| n == 2 || n == "2")) {
        Mode::Tpap
    } else if data["error_code"] == -40413
        && methods.is_some_and(|v| v.iter().any(|n| n == "3" || n == 3))
    {
        Mode::Type3
    } else if data["error_code"] == -40211 || methods.is_some_and(|v| !v.is_empty()) {
        Mode::Unsupported
    } else {
        Mode::Unknown
    })
}

fn hash(parts: &[&str]) -> String {
    exports::digest(parts.concat().as_bytes()).to_ascii_uppercase()
}

pub struct Channel {
    path: String,
    seq: u64,
    tag: String,
    key: [u8; 16],
    iv: [u8; 16],
}

impl Channel {
    pub async fn open(c: &Camera, pin: &str) -> Wire<Self> {
        let mut random = [0u8; 8];
        rand_bytes(&mut random).map_err(|_| Fault::Network)?;
        let local: String = random.iter().map(|b| format!("{b:02X}")).collect();
        let mut login = json!({"method":"login","params":{"cnonce":local,"encrypt_type":"3","username":c.login.user}});
        let challenge = post(
            c,
            pin,
            "/",
            login.to_string().into_bytes(),
            None,
            false,
            None,
        )
        .await?;
        let device = &challenge["result"]["data"];
        let remote = device["nonce"]
            .as_str()
            .filter(|n| (8..=64).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or(Fault::Challenge)?;
        let confirm = device["device_confirm"].as_str().ok_or(Fault::Challenge)?;
        let secret = hash(&[&c.login.secret]);
        let proof = hash(&[&local, &secret, remote]);
        let expected = format!("{proof}{remote}{local}");
        if confirm.len() != expected.len() || !memcmp::eq(confirm.as_bytes(), expected.as_bytes()) {
            return Err(Fault::Challenge);
        }
        let reply = hash(&[&secret, &local, remote]);
        login["params"]["digest_passwd"] = json!(format!("{reply}{local}{remote}"));
        let response = post(
            c,
            pin,
            "/",
            login.to_string().into_bytes(),
            None,
            false,
            None,
        )
        .await?;
        if response["error_code"] != 0 {
            return Err(Fault::Account);
        }
        let result = &response["result"];
        let token = result["stok"]
            .as_str()
            .filter(|s| {
                (1..=128).contains(&s.len())
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
            .ok_or(Fault::Account)?;
        let seq = result["start_seq"]
            .as_u64()
            .filter(|n| *n <= u64::from(u32::MAX))
            .ok_or(Fault::Protocol)?;
        let derive = |purpose: &str| {
            let digest = sha256(format!("{purpose}{local}{remote}{proof}").as_bytes());
            let mut key = [0; 16];
            key.copy_from_slice(&digest[..16]);
            key
        };
        Ok(Self {
            path: format!("/stok={token}/ds"),
            seq,
            tag: hash(&[&secret, &local]),
            key: derive("lsk"),
            iv: derive("ivb"),
        })
    }

    async fn exchange(
        &mut self,
        c: &Camera,
        pin: &str,
        message: Value,
        sent: Option<&Submission<'_>>,
    ) -> Wire<Value> {
        let data = message.to_string();
        let cipher = Cipher::aes_128_cbc();
        let ciphertext = encrypt(cipher, &self.key, Some(&self.iv), data.as_bytes())
            .map_err(|_| Fault::Protocol)?;
        let body =
            json!({"method":"securePassthrough","params":{"request":STANDARD.encode(ciphertext)}})
                .to_string();
        let tag = hash(&[&self.tag, &body, &self.seq.to_string()]);
        let headers = (self.seq, tag);
        self.seq += 1;
        let out = post(
            c,
            pin,
            &self.path,
            body.into_bytes(),
            Some(headers),
            false,
            sent,
        )
        .await?;
        if out["error_code"].as_i64().ok_or(Fault::Protocol)? != 0 {
            return Err(Fault::Rejected);
        }
        let encrypted = STANDARD
            .decode(out["result"]["response"].as_str().ok_or(Fault::Protocol)?)
            .map_err(|_| Fault::Protocol)?;
        let clear =
            decrypt(cipher, &self.key, Some(&self.iv), &encrypted).map_err(|_| Fault::Protocol)?;
        let packet: Value = serde_json::from_slice(&clear).map_err(|_| Fault::Protocol)?;
        if packet["error_code"].as_i64().ok_or(Fault::Protocol)? != 0 {
            return Err(Fault::Rejected);
        }
        Ok(packet)
    }

    // The camera accepts its Wi-Fi methods as individual operations only.
    pub(super) async fn wireless(
        &mut self,
        c: &Camera,
        pin: &str,
        message: Value,
        sent: Option<&Submission<'_>>,
    ) -> Wire<Value> {
        let packet = self.exchange(c, pin, message, sent).await?;
        Ok(packet["result"].clone())
    }

    pub(super) async fn call(
        &mut self,
        c: &Camera,
        pin: &str,
        requests: Vec<Value>,
    ) -> Wire<Vec<Value>> {
        let len = requests.len();
        let mut packet = self
            .exchange(
                c,
                pin,
                json!({"method":"multipleRequest","params":{"requests":requests}}),
                None,
            )
            .await?;
        let replies = packet["result"]["responses"]
            .as_array_mut()
            .ok_or(Fault::Protocol)?;
        if replies.len() != len {
            return Err(Fault::Protocol);
        }
        Ok(std::mem::take(replies))
    }

    pub async fn read(&mut self, c: &Camera, pin: &str, privacy_only: bool) -> Wire<Value> {
        let fields = [
            (
                "indicator",
                "getLedStatus",
                json!({"led":{"name":["config"]}}),
                "/led/config/enabled",
            ),
            (
                "night",
                "getLightFrequencyInfo",
                json!({"image":{"name":"common"}}),
                "/image/common/inf_type",
            ),
            (
                "tracking",
                "getTargetTrackConfig",
                json!({"target_track":{"name":["target_track_info"]}}),
                "/target_track/target_track_info/enabled",
            ),
            (
                "privacy",
                "getLensMaskConfig",
                json!({"lens_mask":{"name":["lens_mask_info"]}}),
                "/lens_mask/lens_mask_info/enabled",
            ),
        ];
        let start = if privacy_only { 3 } else { 0 };
        let queries = fields[start..]
            .iter()
            .map(|(_, method, params, _)| json!({"method":method,"params":params}))
            .collect();
        let replies = self.call(c, pin, queries).await?;
        let mut result = json!({});
        for ((key, op, _, pointer), entry) in fields.into_iter().skip(start).zip(replies) {
            if entry["error_code"] == 0
                && entry.get("method").is_none_or(|v| v == op)
                && let Some(v) = entry["result"].pointer(pointer).and_then(Value::as_str)
                && valid(key, v)
            {
                result[key] = json!(v);
            }
        }
        Ok(result)
    }

    pub async fn write(&mut self, c: &Camera, pin: &str, field: &str, value: &str) -> Wire<()> {
        if !valid(field, value) {
            return Err(Fault::Rejected);
        }
        let (method, params) = match field {
            "indicator" => ("setLedStatus", json!({"led":{"config":{"enabled":value}}})),
            "night" => (
                "setDayNightModeConfig",
                json!({"image":{"common":{"inf_type":value}}}),
            ),
            "tracking" => (
                "setTargetTrackConfig",
                json!({"target_track":{"target_track_info":{"enabled":value}}}),
            ),
            _ => return Err(Fault::Rejected),
        };
        let reply = self
            .call(c, pin, vec![json!({"method":method,"params":params})])
            .await?;
        if reply[0]["error_code"] != 0 || reply[0].get("method").is_some_and(|v| v != method) {
            return Err(Fault::Rejected);
        }
        Ok(())
    }
}
pub fn valid(field: &str, value: &str) -> bool {
    match field {
        "night" => matches!(value, "on" | "off" | "auto"),
        "privacy" | "indicator" | "tracking" => matches!(value, "on" | "off"),
        _ => false,
    }
}
