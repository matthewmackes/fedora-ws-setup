//! The Jellyfin WebSocket (`/socket`): holding it open makes this app a controllable session (other
//! clients can send it Play / Pause / Seek) and delivers SyncPlay commands (W764, W765).

use anyhow::{Context, Result};
use serde_json::Value;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// `ws://host:port/socket?...` for an `http://host:port` server (https becomes wss, which needs TLS
/// support this build does not have, so it returns `None`).
pub fn socket_url(base: &str, token: &str, device_id: &str) -> Option<String> {
    let rest = base.trim_end_matches('/').strip_prefix("http://")?;
    let enc = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    Some(format!("ws://{rest}/socket?api_key={}&deviceId={}", enc(token), enc(device_id)))
}

/// Open the socket and return a channel of parsed messages. The reader thread answers keep-alives and
/// ends (closing the channel) when the connection drops.
pub fn connect(base: &str, token: &str, device_id: &str) -> Result<Receiver<Value>> {
    let url = socket_url(base, token, device_id).context("live connections need a plain http server address")?;
    let (mut ws, _) = tungstenite::connect(url).context("open the server socket")?;
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(500)))?;
    }
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut last_ping = Instant::now();
        loop {
            match ws.read() {
                Ok(tungstenite::Message::Text(t)) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&t) {
                        if v["MessageType"] == "ForceKeepAlive" || v["MessageType"] == "KeepAlive" {
                            let _ = ws.send(tungstenite::Message::Text(r#"{"MessageType":"KeepAlive"}"#.into()));
                        }
                        if tx.send(v).is_err() {
                            break;
                        }
                    }
                }
                Ok(tungstenite::Message::Close(_)) => break,
                Ok(_) => {}
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
            if last_ping.elapsed() > Duration::from_secs(25) {
                last_ping = Instant::now();
                if ws.send(tungstenite::Message::Text(r#"{"MessageType":"KeepAlive"}"#.into())).is_err() {
                    break;
                }
            }
        }
    });
    Ok(rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_urls_are_built_and_escaped() {
        assert_eq!(socket_url("http://172.20.0.2:8096/", "tok en", "dev/1").as_deref(), Some("ws://172.20.0.2:8096/socket?api_key=tok%20en&deviceId=dev%2F1"));
        assert_eq!(socket_url("https://x", "t", "d"), None);
    }
}
