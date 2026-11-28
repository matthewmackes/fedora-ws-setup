//! Chromecast (CASTV2): framing, the launch/load/control conversation, and a background session.
//!
//! The wire format is a 4-byte big-endian length followed by a protobuf `CastMessage`; the
//! message is small enough to encode by hand, which keeps this crate free of a protobuf toolchain.
//! TLS to the device uses its self-signed certificate, so verification is off: this is a LAN
//! device-control channel, and the user chose the device.

use anyhow::{bail, Context, Result};
use native_tls::{TlsConnector, TlsStream};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const PORT: u16 = 8009;
/// The Default Media Receiver: plays a URL, no custom app needed.
pub const DEFAULT_MEDIA_RECEIVER: &str = "CC1AD845";

pub const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
pub const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
pub const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
pub const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";

/// Time allowed for the TLS handshake with a (possibly slow) device.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Refuse frames larger than this (a corrupt length must not allocate gigabytes).
const MAX_FRAME: usize = 1 << 20;

// ----------------------------------------------------------------- protobuf ---

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CastMessage {
    pub source_id: String,
    pub destination_id: String,
    pub namespace: String,
    pub payload: String,
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn put_string(out: &mut Vec<u8>, field: u32, s: &str) {
    put_varint(out, ((field << 3) | 2) as u64);
    put_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

/// Encode as a length-prefixed frame ready to write to the socket.
pub fn encode_frame(m: &CastMessage) -> Vec<u8> {
    let mut body = Vec::new();
    // 1: protocol_version = CASTV2_1_0 (0)
    put_varint(&mut body, 1 << 3);
    put_varint(&mut body, 0);
    put_string(&mut body, 2, &m.source_id);
    put_string(&mut body, 3, &m.destination_id);
    put_string(&mut body, 4, &m.namespace);
    // 5: payload_type = STRING (0)
    put_varint(&mut body, 5 << 3);
    put_varint(&mut body, 0);
    put_string(&mut body, 6, &m.payload);
    let mut frame = (body.len() as u32).to_be_bytes().to_vec();
    frame.extend(body);
    frame
}

fn get_varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let (mut v, mut shift) = (0u64, 0);
    loop {
        let byte = *b.get(*i)?;
        *i += 1;
        v |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Some(v);
        }
        shift += 7;
        if shift > 63 {
            return None;
        }
    }
}

/// Decode a protobuf body (without the length prefix). Unknown fields are skipped.
pub fn decode_message(b: &[u8]) -> Option<CastMessage> {
    let mut m = CastMessage::default();
    let mut i = 0;
    while i < b.len() {
        let key = get_varint(b, &mut i)?;
        let (field, wire) = ((key >> 3) as u32, (key & 7) as u8);
        match wire {
            0 => {
                get_varint(b, &mut i)?;
            }
            2 => {
                let len = get_varint(b, &mut i)? as usize;
                let end = i.checked_add(len).filter(|e| *e <= b.len())?;
                let bytes = &b[i..end];
                i = end;
                let s = || String::from_utf8_lossy(bytes).to_string();
                match field {
                    2 => m.source_id = s(),
                    3 => m.destination_id = s(),
                    4 => m.namespace = s(),
                    6 => m.payload = s(),
                    _ => {}
                }
            }
            1 => i = i.checked_add(8).filter(|e| *e <= b.len())?,
            5 => i = i.checked_add(4).filter(|e| *e <= b.len())?,
            _ => return None,
        }
    }
    Some(m)
}

/// Pull complete frames off the front of `buf`, leaving any partial frame in place.
/// `Err` means the stream is corrupt (an absurd length) and the connection should be dropped.
pub fn take_frames(buf: &mut Vec<u8>) -> Result<Vec<CastMessage>, &'static str> {
    let mut out = Vec::new();
    loop {
        if buf.len() < 4 {
            return Ok(out);
        }
        let len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        if len > MAX_FRAME {
            return Err("frame too large");
        }
        if buf.len() < 4 + len {
            return Ok(out);
        }
        let body: Vec<u8> = buf.drain(..4 + len).skip(4).collect();
        if let Some(m) = decode_message(&body) {
            out.push(m);
        }
    }
}

// ------------------------------------------------------------- the dialogue ---

fn msg(ns: &str, dest: &str, payload: Value) -> CastMessage {
    CastMessage { source_id: "sender-0".into(), destination_id: dest.into(), namespace: ns.into(), payload: payload.to_string() }
}

pub fn connect_msg(dest: &str) -> CastMessage {
    msg(NS_CONNECTION, dest, json!({"type": "CONNECT"}))
}

pub fn launch_msg(request_id: u32) -> CastMessage {
    msg(NS_RECEIVER, "receiver-0", json!({"type": "LAUNCH", "appId": DEFAULT_MEDIA_RECEIVER, "requestId": request_id}))
}

pub fn stop_app_msg(session_id: &str, request_id: u32) -> CastMessage {
    msg(NS_RECEIVER, "receiver-0", json!({"type": "STOP", "sessionId": session_id, "requestId": request_id}))
}

pub fn load_msg(transport_id: &str, session_id: &str, url: &str, content_type: &str, title: &str, start_secs: f64, request_id: u32) -> CastMessage {
    msg(NS_MEDIA, transport_id, json!({
        "type": "LOAD", "requestId": request_id, "sessionId": session_id, "autoplay": true, "currentTime": start_secs,
        "media": {
            "contentId": url, "streamType": "BUFFERED", "contentType": content_type,
            "metadata": {"metadataType": 0, "title": title},
        },
    }))
}

pub fn media_cmd(transport_id: &str, media_session_id: i64, kind: &str, extra: Value, request_id: u32) -> CastMessage {
    let mut p = json!({"type": kind, "mediaSessionId": media_session_id, "requestId": request_id});
    if let Value::Object(o) = extra {
        for (k, v) in o {
            p[k] = v;
        }
    }
    msg(NS_MEDIA, transport_id, p)
}

#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub app_id: String,
    pub transport_id: String,
    pub session_id: String,
}

/// The Default Media Receiver's ids from a `RECEIVER_STATUS`, once it has launched.
pub fn parse_receiver_status(payload: &str) -> Option<App> {
    let v: Value = serde_json::from_str(payload).ok()?;
    if v["type"] != "RECEIVER_STATUS" {
        return None;
    }
    v["status"]["applications"].as_array()?.iter().find(|a| a["appId"] == DEFAULT_MEDIA_RECEIVER).and_then(|a| {
        Some(App { app_id: a["appId"].as_str()?.into(), transport_id: a["transportId"].as_str()?.into(), session_id: a["sessionId"].as_str()?.into() })
    })
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MediaState {
    pub media_session_id: Option<i64>,
    /// IDLE, BUFFERING, PLAYING, PAUSED
    pub player_state: String,
    pub current_time: f64,
    pub duration: Option<f64>,
    /// Set when the receiver says why it went idle (e.g. ERROR, FINISHED).
    pub idle_reason: Option<String>,
    pub volume: Option<f64>,
    pub error: Option<String>,
}

/// Fold a media-namespace message into `state`. Returns true if it changed anything.
pub fn apply_media_message(state: &mut MediaState, payload: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(payload) else { return false };
    match v["type"].as_str() {
        Some("MEDIA_STATUS") => {
            let Some(s) = v["status"].as_array().and_then(|a| a.first()) else { return false };
            state.media_session_id = s["mediaSessionId"].as_i64().or(state.media_session_id);
            state.player_state = s["playerState"].as_str().unwrap_or("").to_string();
            state.current_time = s["currentTime"].as_f64().unwrap_or(state.current_time);
            state.duration = s["media"]["duration"].as_f64().or(state.duration);
            state.idle_reason = s["idleReason"].as_str().map(str::to_string);
            state.volume = s["volume"]["level"].as_f64().or(state.volume);
            true
        }
        Some("LOAD_FAILED") | Some("INVALID_REQUEST") | Some("LOAD_CANCELLED") => {
            state.error = Some(format!("{}{}", v["type"].as_str().unwrap_or(""), v["reason"].as_str().map(|r| format!(" ({r})")).unwrap_or_default()));
            true
        }
        _ => false,
    }
}

/// Guess a content type from a URL's file extension.
pub fn content_type_for(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    match path.rsplit('.').next().unwrap_or("") {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "m3u8" => "application/x-mpegURL",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "m4a" | "aac" => "audio/mp4",
        "ogg" | "opus" => "audio/ogg",
        _ => "video/mp4",
    }
}

// ----------------------------------------------------------------- session ---

enum Cmd {
    Pause,
    Play,
    Seek(f64),
    SetVolume(f64),
    Stop,
}

/// A live connection to one Chromecast. Dropping it stops the receiver app and disconnects.
pub struct Session {
    tx: Sender<Cmd>,
    state: Arc<Mutex<MediaState>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

fn write_all(s: &mut TlsStream<TcpStream>, m: &CastMessage) -> Result<()> {
    s.write_all(&encode_frame(m)).context("writing to the Chromecast")?;
    s.flush().ok();
    Ok(())
}

impl Session {
    /// Connect to `host` (resolved fresh by the caller: never reuse an old IP), launch the Default
    /// Media Receiver, and load `url`. Returns once the device has accepted the app launch.
    pub fn start(host: &str, url: &str, content_type: &str, title: &str, start_secs: f64) -> Result<Session> {
        let addr = (host, PORT).to_socket_addrs()?.next().context("bad Chromecast address")?;
        let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).with_context(|| format!("could not reach the Chromecast at {host}"))?;
        // A generous timeout for the TLS handshake (slow Chromecasts on Wi-Fi need several round trips),
        // then a short one so the session loop stays responsive.
        tcp.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
        tcp.set_nodelay(true).ok();
        let connector = TlsConnector::builder().danger_accept_invalid_certs(true).danger_accept_invalid_hostnames(true).build()?;
        let mut tls = connector.connect(host, tcp).map_err(|e| anyhow::anyhow!("TLS handshake with the Chromecast failed: {e}"))?;
        tls.get_ref().set_read_timeout(Some(Duration::from_millis(250)))?;

        write_all(&mut tls, &connect_msg("receiver-0"))?;
        write_all(&mut tls, &launch_msg(1))?;

        let state = Arc::new(Mutex::new(MediaState::default()));
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<std::result::Result<(), String>>();
        let (state2, url, ct, title) = (state.clone(), url.to_string(), content_type.to_string(), title.to_string());
        let handle = std::thread::spawn(move || run(tls, rx, state2, ready_tx, url, ct, title, start_secs));
        match ready_rx.recv_timeout(Duration::from_secs(20)) {
            Ok(Ok(())) => Ok(Session { tx, state, handle: Some(handle) }),
            Ok(Err(e)) => bail!("{e}"),
            Err(_) => bail!("the Chromecast did not start the player in time"),
        }
    }

    pub fn state(&self) -> MediaState {
        self.state.lock().clone()
    }
    pub fn pause(&self) {
        let _ = self.tx.send(Cmd::Pause);
    }
    pub fn play(&self) {
        let _ = self.tx.send(Cmd::Play);
    }
    pub fn seek(&self, secs: f64) {
        let _ = self.tx.send(Cmd::Seek(secs));
    }
    pub fn set_volume(&self, level: f64) {
        let _ = self.tx.send(Cmd::SetVolume(level.clamp(0.0, 1.0)));
    }
    /// Stop playback, close the receiver app (the TV returns to its home screen) and disconnect.
    pub fn stop(mut self) {
        let _ = self.tx.send(Cmd::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Never leave the TV playing if the app forgets about it.
        let _ = self.tx.send(Cmd::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run(mut tls: TlsStream<TcpStream>, rx: Receiver<Cmd>, state: Arc<Mutex<MediaState>>, ready: Sender<std::result::Result<(), String>>, url: String, ct: String, title: String, start: f64) {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut app: Option<App> = None;
    let mut loaded = false;
    let mut ready_sent = false;
    let mut req = 10u32;
    let mut last_ping = Instant::now();
    let mut last_status = Instant::now();
    let begin = Instant::now();
    let fail = |ready: &Sender<std::result::Result<(), String>>, sent: &mut bool, why: String| {
        if !*sent {
            let _ = ready.send(Err(why));
            *sent = true;
        }
    };

    'outer: loop {
        // Commands from the app.
        while let Ok(cmd) = rx.try_recv() {
            let (Some(a), mid) = (app.as_ref(), state.lock().media_session_id) else {
                if matches!(cmd, Cmd::Stop) {
                    break 'outer;
                }
                continue;
            };
            req += 1;
            let sent = match (cmd, mid) {
                (Cmd::Stop, _) => {
                    let _ = write_all(&mut tls, &stop_app_msg(&a.session_id, req));
                    break 'outer;
                }
                (Cmd::Pause, Some(m)) => write_all(&mut tls, &media_cmd(&a.transport_id, m, "PAUSE", json!({}), req)),
                (Cmd::Play, Some(m)) => write_all(&mut tls, &media_cmd(&a.transport_id, m, "PLAY", json!({}), req)),
                (Cmd::Seek(t), Some(m)) => write_all(&mut tls, &media_cmd(&a.transport_id, m, "SEEK", json!({"currentTime": t}), req)),
                (Cmd::SetVolume(v), _) => write_all(&mut tls, &msg(NS_RECEIVER, "receiver-0", json!({"type": "SET_VOLUME", "volume": {"level": v}, "requestId": req}))),
                _ => Ok(()),
            };
            if sent.is_err() {
                break 'outer;
            }
        }

        // Heartbeat (the device drops silent senders) and a periodic status poll.
        if last_ping.elapsed() > Duration::from_secs(5) {
            last_ping = Instant::now();
            if write_all(&mut tls, &msg(NS_HEARTBEAT, "receiver-0", json!({"type": "PING"}))).is_err() {
                break;
            }
        }
        if loaded && last_status.elapsed() > Duration::from_secs(2) {
            last_status = Instant::now();
            if let Some(a) = &app {
                req += 1;
                let _ = write_all(&mut tls, &msg(NS_MEDIA, &a.transport_id, json!({"type": "GET_STATUS", "requestId": req})));
            }
        }
        if !ready_sent && begin.elapsed() > Duration::from_secs(18) {
            fail(&ready, &mut ready_sent, "the Chromecast never reported the player as running".into());
            break;
        }

        // Incoming data.
        match tls.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
        let frames = match take_frames(&mut buf) {
            Ok(f) => f,
            Err(_) => break,
        };
        for m in frames {
            match m.namespace.as_str() {
                NS_HEARTBEAT => {
                    if m.payload.contains("PING") {
                        let _ = write_all(&mut tls, &msg(NS_HEARTBEAT, "receiver-0", json!({"type": "PONG"})));
                    }
                }
                NS_RECEIVER => {
                    if app.is_none() {
                        if let Some(a) = parse_receiver_status(&m.payload) {
                            // Join the app, then hand it the URL.
                            if write_all(&mut tls, &connect_msg(&a.transport_id)).is_err() {
                                break 'outer;
                            }
                            req += 1;
                            if write_all(&mut tls, &load_msg(&a.transport_id, &a.session_id, &url, &ct, &title, start, req)).is_err() {
                                break 'outer;
                            }
                            loaded = true;
                            app = Some(a);
                            if !ready_sent {
                                let _ = ready.send(Ok(()));
                                ready_sent = true;
                            }
                        }
                    }
                }
                NS_MEDIA => {
                    apply_media_message(&mut state.lock(), &m.payload);
                }
                NS_CONNECTION => {
                    if m.payload.contains("CLOSE") {
                        break 'outer;
                    }
                }
                _ => {}
            }
        }
    }
    fail(&ready, &mut ready_sent, "the connection to the Chromecast closed".into());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> CastMessage {
        CastMessage { source_id: "sender-0".into(), destination_id: "receiver-0".into(), namespace: NS_CONNECTION.into(), payload: r#"{"type":"CONNECT"}"#.into() }
    }

    #[test]
    fn frames_round_trip() {
        let f = encode_frame(&sample());
        let len = u32::from_be_bytes([f[0], f[1], f[2], f[3]]) as usize;
        assert_eq!(len, f.len() - 4, "length prefix excludes itself");
        assert_eq!(decode_message(&f[4..]), Some(sample()));
    }

    #[test]
    fn the_wire_bytes_match_the_protocol_definition() {
        // Hand-checked against cast_channel.proto: field 1 varint 0, 2/3/4 strings, 5 varint 0, 6 string.
        let m = CastMessage { source_id: "a".into(), destination_id: "b".into(), namespace: "c".into(), payload: "d".into() };
        let f = encode_frame(&m);
        assert_eq!(&f[4..], &[0x08, 0x00, 0x12, 1, b'a', 0x1a, 1, b'b', 0x22, 1, b'c', 0x28, 0x00, 0x32, 1, b'd']);
    }

    #[test]
    fn long_payloads_use_multi_byte_varints() {
        let m = CastMessage { payload: "x".repeat(300), ..sample() };
        let f = encode_frame(&m);
        assert_eq!(decode_message(&f[4..]).unwrap().payload.len(), 300);
    }

    #[test]
    fn partial_and_concatenated_frames_are_handled() {
        let a = encode_frame(&sample());
        let b = encode_frame(&CastMessage { payload: "{\"type\":\"PING\"}".into(), ..sample() });
        let mut buf: Vec<u8> = [a.clone(), b.clone()].concat();
        let tail = buf.split_off(a.len() + 5);
        let first = take_frames(&mut buf).unwrap();
        assert_eq!(first.len(), 1, "one whole frame, the second is still partial");
        buf.extend(tail);
        let second = take_frames(&mut buf).unwrap();
        assert_eq!(second.len(), 1);
        assert!(second[0].payload.contains("PING") && buf.is_empty());
    }

    #[test]
    fn corrupt_input_is_rejected_not_allocated() {
        let mut huge = vec![0xff, 0xff, 0xff, 0xff, 1, 2, 3];
        assert!(take_frames(&mut huge).is_err(), "a 4 GB length must not be waited for");
        assert_eq!(decode_message(&[0x12, 0x50, b'a']), None, "length past the end");
        assert_eq!(decode_message(&[0x0f]), None, "unknown wire type");
        assert_eq!(decode_message(&[]), Some(CastMessage::default()));
        let mut garbage = vec![0, 0, 0, 3, 0xff, 0xff, 0xff];
        assert!(take_frames(&mut garbage).unwrap().is_empty(), "an undecodable body is dropped, the stream continues");
    }

    #[test]
    fn unknown_fields_are_skipped() {
        let mut body = vec![0x08, 0x00, 0x38, 0x07]; // protocol_version, an unknown varint field 7
        body.extend([0x22, 1, b'n']);
        assert_eq!(decode_message(&body).unwrap().namespace, "n");
    }

    #[test]
    fn launch_and_load_messages_are_what_the_receiver_expects() {
        let l: Value = serde_json::from_str(&launch_msg(1).payload).unwrap();
        assert_eq!((l["type"].as_str(), l["appId"].as_str()), (Some("LAUNCH"), Some("CC1AD845")));
        let m = load_msg("tr-1", "sess-1", "http://10.0.0.2:8080/a.mp4", "video/mp4", "Test", 12.5, 7);
        assert_eq!((m.destination_id.as_str(), m.namespace.as_str()), ("tr-1", NS_MEDIA));
        let p: Value = serde_json::from_str(&m.payload).unwrap();
        assert_eq!((p["type"].as_str(), p["sessionId"].as_str(), p["autoplay"].as_bool(), p["currentTime"].as_f64()), (Some("LOAD"), Some("sess-1"), Some(true), Some(12.5)));
        assert_eq!((p["media"]["contentId"].as_str(), p["media"]["streamType"].as_str(), p["media"]["contentType"].as_str()), (Some("http://10.0.0.2:8080/a.mp4"), Some("BUFFERED"), Some("video/mp4")));
        let seek = media_cmd("tr", 3, "SEEK", json!({"currentTime": 30}), 9);
        let s: Value = serde_json::from_str(&seek.payload).unwrap();
        assert_eq!((s["type"].as_str(), s["mediaSessionId"].as_i64(), s["currentTime"].as_i64()), (Some("SEEK"), Some(3), Some(30)));
    }

    #[test]
    fn receiver_status_yields_the_ids_only_for_the_media_receiver() {
        let ok = r#"{"type":"RECEIVER_STATUS","status":{"applications":[{"appId":"CC1AD845","transportId":"tr-9","sessionId":"se-9"}]}}"#;
        assert_eq!(parse_receiver_status(ok), Some(App { app_id: "CC1AD845".into(), transport_id: "tr-9".into(), session_id: "se-9".into() }));
        let other = r#"{"type":"RECEIVER_STATUS","status":{"applications":[{"appId":"233637DE","transportId":"t","sessionId":"s"}]}}"#;
        assert_eq!(parse_receiver_status(other), None, "YouTube or another app is not ours");
        assert_eq!(parse_receiver_status(r#"{"type":"RECEIVER_STATUS","status":{}}"#), None, "no app yet: keep waiting");
        assert_eq!(parse_receiver_status(r#"{"type":"PONG"}"#), None);
        assert_eq!(parse_receiver_status("junk"), None);
    }

    #[test]
    fn media_status_updates_state() {
        let mut s = MediaState::default();
        let st = r#"{"type":"MEDIA_STATUS","status":[{"mediaSessionId":4,"playerState":"PLAYING","currentTime":12.5,"media":{"duration":15.0},"volume":{"level":0.3}}]}"#;
        assert!(apply_media_message(&mut s, st));
        assert_eq!((s.media_session_id, s.player_state.as_str(), s.current_time, s.duration, s.volume), (Some(4), "PLAYING", 12.5, Some(15.0), Some(0.3)));
        let idle = r#"{"type":"MEDIA_STATUS","status":[{"mediaSessionId":4,"playerState":"IDLE","idleReason":"FINISHED","currentTime":15.0}]}"#;
        apply_media_message(&mut s, idle);
        assert_eq!((s.player_state.as_str(), s.idle_reason.as_deref(), s.duration), ("IDLE", Some("FINISHED"), Some(15.0)), "duration is kept when a later status omits it");
        assert!(apply_media_message(&mut s, r#"{"type":"LOAD_FAILED","reason":"x"}"#));
        assert!(s.error.as_deref().unwrap().starts_with("LOAD_FAILED"));
        assert!(!apply_media_message(&mut s, r#"{"type":"MEDIA_STATUS","status":[]}"#), "an empty status changes nothing");
        assert!(!apply_media_message(&mut s, "junk"));
    }

    #[test]
    fn content_types_from_urls() {
        assert_eq!(content_type_for("http://h/a/b.MP4?x=1"), "video/mp4");
        assert_eq!(content_type_for("http://h/p.m3u8"), "application/x-mpegURL");
        assert_eq!(content_type_for("http://h/s.mp3"), "audio/mpeg");
        assert_eq!(content_type_for("http://h/noext"), "video/mp4");
    }
}
