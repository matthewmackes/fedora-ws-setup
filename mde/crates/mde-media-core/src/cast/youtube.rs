//! Casting to a TV's own YouTube app. Step one lives here: launch the YouTube receiver over CASTV2 and
//! ask it for its pairing "screen id" on YouTube's own Cast channel. Controlling playback is YouTube's
//! Lounge service (see the Video app's `ytlounge`), which needs that screen id.

use super::chromecast::{connect_msg, decode_message, encode_frame, take_frames, CastMessage, HANDSHAKE_TIMEOUT, NS_RECEIVER, PORT};
use anyhow::{bail, Context, Result};
use native_tls::{TlsConnector, TlsStream};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// The YouTube receiver app.
pub const YOUTUBE_APP: &str = "233637DE";
/// YouTube's own channel on that receiver.
pub const NS_MDX: &str = "urn:x-cast:com.google.youtube.mdx";

fn send(s: &mut TlsStream<TcpStream>, m: &CastMessage) -> Result<()> {
    s.write_all(&encode_frame(m)).context("writing to the Chromecast")?;
    s.flush().ok();
    Ok(())
}

fn msg(ns: &str, dest: &str, payload: Value) -> CastMessage {
    CastMessage { source_id: "sender-0".into(), destination_id: dest.into(), namespace: ns.into(), payload: payload.to_string() }
}

/// The YouTube app's transport id from a `RECEIVER_STATUS`, once it runs.
pub fn parse_youtube_transport(payload: &str) -> Option<String> {
    let v: Value = serde_json::from_str(payload).ok()?;
    if v["type"] != "RECEIVER_STATUS" {
        return None;
    }
    v["status"]["applications"].as_array()?.iter().find(|a| a["appId"] == YOUTUBE_APP).and_then(|a| a["transportId"].as_str()).map(str::to_string)
}

/// The screen id from an `mdxSessionStatus` message.
pub fn parse_screen_id(payload: &str) -> Option<String> {
    let v: Value = serde_json::from_str(payload).ok()?;
    if v["type"] != "mdxSessionStatus" {
        return None;
    }
    v["data"]["screenId"].as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// Launch the YouTube app on `host` and return its screen id. `host` must be resolved just now (mDNS).
pub fn launch_and_get_screen_id(host: &str) -> Result<String> {
    let addr = (host, PORT).to_socket_addrs()?.next().context("bad Chromecast address")?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).with_context(|| format!("could not reach the Chromecast at {host}"))?;
    tcp.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    let connector = TlsConnector::builder().danger_accept_invalid_certs(true).danger_accept_invalid_hostnames(true).build()?;
    let mut tls = connector.connect(host, tcp).map_err(|e| anyhow::anyhow!("TLS handshake failed: {e}"))?;
    tls.get_ref().set_read_timeout(Some(Duration::from_millis(250)))?;
    send(&mut tls, &connect_msg("receiver-0"))?;
    send(&mut tls, &msg(NS_RECEIVER, "receiver-0", json!({"type": "LAUNCH", "appId": YOUTUBE_APP, "requestId": 1})))?;

    let end = Instant::now() + Duration::from_secs(25);
    let (mut buf, mut chunk) = (Vec::new(), [0u8; 8192]);
    let mut transport: Option<String> = None;
    let mut asked = Instant::now() - Duration::from_secs(10);
    while Instant::now() < end {
        // Once the app runs, keep asking it for its session status until it answers.
        if let Some(t) = &transport {
            if asked.elapsed() > Duration::from_secs(2) {
                asked = Instant::now();
                send(&mut tls, &msg(NS_MDX, t, json!({"type": "getMdxSessionStatus"})))?;
            }
        }
        match tls.read(&mut chunk) {
            Ok(0) => bail!("the Chromecast closed the connection"),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(e).context("reading from the Chromecast"),
        }
        for m in take_frames(&mut buf).map_err(|e| anyhow::anyhow!(e))? {
            if let Some(s) = parse_screen_id(&m.payload) {
                return Ok(s);
            }
            if transport.is_none() {
                if let Some(t) = parse_youtube_transport(&m.payload) {
                    send(&mut tls, &connect_msg(&t))?;
                    transport = Some(t);
                }
            }
            let _ = decode_message;
        }
    }
    bail!("the TV's YouTube app did not report a pairing id in time (is YouTube installed on it?)")
}

/// The session id of the running YouTube app from a `RECEIVER_STATUS`.
pub fn parse_youtube_session(payload: &str) -> Option<String> {
    let v: Value = serde_json::from_str(payload).ok()?;
    if v["type"] != "RECEIVER_STATUS" {
        return None;
    }
    v["status"]["applications"].as_array()?.iter().find(|a| a["appId"] == YOUTUBE_APP).and_then(|a| a["sessionId"].as_str()).map(str::to_string)
}

/// Close the YouTube app on `host` so the TV returns to its home screen. Best effort.
pub fn stop_app(host: &str) -> Result<()> {
    let addr = (host, PORT).to_socket_addrs()?.next().context("bad Chromecast address")?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    tcp.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    let connector = TlsConnector::builder().danger_accept_invalid_certs(true).danger_accept_invalid_hostnames(true).build()?;
    let mut tls = connector.connect(host, tcp).map_err(|e| anyhow::anyhow!("TLS handshake failed: {e}"))?;
    tls.get_ref().set_read_timeout(Some(Duration::from_millis(250)))?;
    send(&mut tls, &connect_msg("receiver-0"))?;
    send(&mut tls, &msg(NS_RECEIVER, "receiver-0", json!({"type": "GET_STATUS", "requestId": 1})))?;
    let end = Instant::now() + Duration::from_secs(8);
    let (mut buf, mut chunk) = (Vec::new(), [0u8; 8192]);
    while Instant::now() < end {
        match tls.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
        for m in take_frames(&mut buf).map_err(|e| anyhow::anyhow!(e))? {
            if let Some(sid) = parse_youtube_session(&m.payload) {
                send(&mut tls, &msg(NS_RECEIVER, "receiver-0", json!({"type": "STOP", "sessionId": sid, "requestId": 2})))?;
                std::thread::sleep(Duration::from_millis(400));
                return Ok(());
            }
        }
    }
    Ok(()) // nothing was running
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_youtube_app_transport_is_found_only_for_the_youtube_receiver() {
        let ok = r#"{"type":"RECEIVER_STATUS","status":{"applications":[{"appId":"233637DE","transportId":"web-7"}]}}"#;
        assert_eq!(parse_youtube_transport(ok).as_deref(), Some("web-7"));
        let other = r#"{"type":"RECEIVER_STATUS","status":{"applications":[{"appId":"CC1AD845","transportId":"x"}]}}"#;
        assert_eq!(parse_youtube_transport(other), None);
        assert_eq!(parse_youtube_transport(r#"{"type":"RECEIVER_STATUS","status":{}}"#), None);
        assert_eq!(parse_youtube_transport("junk"), None);
    }

    #[test]
    fn the_youtube_session_id_is_found_for_stopping() {
        let ok = r#"{"type":"RECEIVER_STATUS","status":{"applications":[{"appId":"233637DE","sessionId":"sess-1","transportId":"t"}]}}"#;
        assert_eq!(parse_youtube_session(ok).as_deref(), Some("sess-1"));
        assert_eq!(parse_youtube_session(r#"{"type":"RECEIVER_STATUS","status":{"applications":[{"appId":"CC1AD845","sessionId":"x"}]}}"#), None, "never stop someone else's app");
        assert_eq!(parse_youtube_session("junk"), None);
    }

    #[test]
    fn the_screen_id_comes_only_from_an_mdx_session_status() {
        assert_eq!(parse_screen_id(r#"{"type":"mdxSessionStatus","data":{"screenId":"abc123"}}"#).as_deref(), Some("abc123"));
        assert_eq!(parse_screen_id(r#"{"type":"mdxSessionStatus","data":{"screenId":""}}"#), None, "an empty id is not an id");
        assert_eq!(parse_screen_id(r#"{"type":"mdxSessionStatus","data":{}}"#), None);
        assert_eq!(parse_screen_id(r#"{"type":"PONG","data":{"screenId":"x"}}"#), None, "wrong message type");
        assert_eq!(parse_screen_id("junk"), None);
    }
}
