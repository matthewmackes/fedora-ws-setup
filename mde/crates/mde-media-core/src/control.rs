//! Minimal HTTP remote-control API shared by the Neighbourhood media apps.
//!
//! Binds to 127.0.0.1 by default. `<PREFIX>_CONTROL_BIND=0.0.0.0` opts into the
//! LAN; when a bearer token is configured, any non-loopback peer must send
//! `Authorization: Bearer <token>`.

use anyhow::Result;
use std::io::{Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

/// What the HTTP API needs from an app's player.
pub trait ControlTarget: Send + Sync + 'static {
    /// Human-readable app name for the index page and log line.
    fn app_name(&self) -> &str;
    /// JSON body for `GET /status`.
    fn status_json(&self) -> serde_json::Value;
    fn play(&self);
    fn pause(&self);
    /// Toggle; returns whether it is now playing.
    fn toggle(&self) -> bool;
    fn next(&self);
    fn previous(&self);
    fn seek_secs(&self, secs: u64);
    fn set_volume(&self, volume: f64);
}

const JSON: &str = "application/json";

/// Ask the sibling app listening on `127.0.0.1:port` to pause, but only if its `/status` says it is
/// playing (so an app that is not running or already paused costs one failed connect and no noise).
/// Returns true when a pause was sent. Never blocks longer than about a second.
pub fn pause_sibling(port: u16) -> bool {
    use std::time::Duration;
    let base = format!("http://127.0.0.1:{port}");
    let playing = ureq::get(&format!("{base}/status")).timeout(Duration::from_millis(400)).call().ok().and_then(|r| r.into_json::<serde_json::Value>().ok()).map(|v| v["playing"].as_bool().unwrap_or(false)).unwrap_or(false);
    playing && ureq::post(&format!("{base}/pause")).timeout(Duration::from_millis(600)).send_string("").is_ok()
}

fn ok() -> (u16, String, &'static str) {
    (200, "{\"ok\":true}".into(), JSON)
}

/// Pure routing: no sockets, so it can be unit-tested.
/// `peer_is_loopback` and `auth_header` drive the optional token check.
pub fn route(
    target: &dyn ControlTarget,
    method: &str,
    path: &str,
    peer_is_loopback: bool,
    auth_header: Option<&str>,
    token: Option<&str>,
) -> (u16, String, &'static str) {
    if let Some(token) = token {
        if !peer_is_loopback {
            let supplied = auth_header
                .and_then(|h| h.strip_prefix("Bearer "))
                .map(str::trim)
                .unwrap_or("");
            if !constant_time_eq(supplied.as_bytes(), token.as_bytes()) {
                return (401, "{\"error\":\"unauthorized\"}".into(), JSON);
            }
        }
    }
    match (method, path) {
        ("GET", "/status") | ("GET", "/api/status") => (200, target.status_json().to_string(), JSON),
        ("POST", "/play") | ("POST", "/api/play") => {
            target.play();
            ok()
        }
        ("POST", "/pause") | ("POST", "/api/pause") => {
            target.pause();
            ok()
        }
        ("POST", "/toggle") | ("POST", "/api/toggle") => {
            let playing = target.toggle();
            (200, format!("{{\"playing\":{playing}}}"), JSON)
        }
        ("POST", "/next") | ("POST", "/api/next") => {
            target.next();
            ok()
        }
        ("POST", "/previous") | ("POST", "/api/previous") => {
            target.previous();
            ok()
        }
        ("GET", "/") => (
            200,
            format!(
                "<html><body><h1>{}</h1><p>POST /play /pause /toggle /next /previous — GET /status</p></body></html>",
                target.app_name()
            ),
            "text/html",
        ),
        _ if path.starts_with("/seek/") => {
            if let Ok(secs) = path.trim_start_matches("/seek/").parse::<u64>() {
                target.seek_secs(secs);
            }
            ok()
        }
        _ if path.starts_with("/volume/") => {
            if let Ok(v) = path.trim_start_matches("/volume/").parse::<f64>() {
                target.set_volume(v);
            }
            ok()
        }
        _ => (404, "{\"error\":\"not found\"}".into(), JSON),
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Start the API on a background thread.
/// `bind_env` is the env var that overrides the bind host (e.g. `"NM_CONTROL_BIND"`).
pub fn spawn(target: Arc<dyn ControlTarget>, port: u16, bind_env: &str, token: Option<String>) {
    let bind_env = bind_env.to_string();
    thread::spawn(move || {
        let host = std::env::var(&bind_env).unwrap_or_else(|_| "127.0.0.1".into());
        let bind = format!("{host}:{port}");
        let listener = match TcpListener::bind(&bind) {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!("control HTTP bind failed: {e}");
                return;
            }
        };
        let off_loopback = host.parse::<IpAddr>().map(|ip| !ip.is_loopback()).unwrap_or(true);
        if off_loopback && token.is_none() {
            tracing::warn!("control API is on the LAN ({bind}) with no token: unauthenticated");
        }
        tracing::info!("{} control API on http://{bind}", target.app_name());
        for stream in listener.incoming().flatten() {
            let t = target.clone();
            let tok = token.clone();
            thread::spawn(move || {
                let _ = handle(stream, t.as_ref(), tok.as_deref());
            });
        }
    });
}

fn handle(mut stream: TcpStream, target: &dyn ControlTarget, token: Option<&str>) -> Result<()> {
    let loopback = stream.peer_addr().map(|a| a.ip().is_loopback()).unwrap_or(false);
    let mut buf = [0u8; 4096];
    let n = stream.read(&mut buf)?;
    let req = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");
    let auth = lines
        .take_while(|l| !l.is_empty())
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("authorization").then(|| v.trim().to_string())
        });

    let (code, body, ctype) = route(target, method, path, loopback, auth.as_deref(), token);
    let reason = match code {
        200 => "OK",
        401 => "Unauthorized",
        404 => "Not Found",
        _ => "OK",
    };
    let resp = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(resp.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-shot fake sibling app: serves `/status` and records whether `/pause` arrived.
    fn fake_sibling(playing: bool) -> (u16, Arc<std::sync::atomic::AtomicBool>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let paused = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let p2 = paused.clone();
        thread::spawn(move || {
            for stream in l.incoming().flatten().take(2) {
                let mut s = stream;
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let body = if req.starts_with("GET /status") { format!("{{\"playing\":{playing}}}") } else { p2.store(req.starts_with("POST /pause"), std::sync::atomic::Ordering::SeqCst); "{}".into() };
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        (port, paused)
    }

    #[test]
    fn a_playing_sibling_is_paused_and_an_idle_or_absent_one_is_left_alone() {
        let (port, paused) = fake_sibling(true);
        assert!(pause_sibling(port));
        thread::sleep(std::time::Duration::from_millis(100));
        assert!(paused.load(std::sync::atomic::Ordering::SeqCst), "the pause request reached it");
        let (port2, paused2) = fake_sibling(false);
        assert!(!pause_sibling(port2), "already paused: nothing sent");
        assert!(!paused2.load(std::sync::atomic::Ordering::SeqCst));
        let unused = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert!(!pause_sibling(unused), "not running: quietly false");
    }

    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<String>>,
        seek: AtomicU64,
    }
    impl ControlTarget for Fake {
        fn app_name(&self) -> &str {
            "Fake"
        }
        fn status_json(&self) -> serde_json::Value {
            serde_json::json!({"playing": true})
        }
        fn play(&self) {
            self.calls.lock().unwrap().push("play".into());
        }
        fn pause(&self) {
            self.calls.lock().unwrap().push("pause".into());
        }
        fn toggle(&self) -> bool {
            true
        }
        fn next(&self) {
            self.calls.lock().unwrap().push("next".into());
        }
        fn previous(&self) {}
        fn seek_secs(&self, s: u64) {
            self.seek.store(s, Ordering::SeqCst);
        }
        fn set_volume(&self, _: f64) {}
    }

    #[test]
    fn routes_map_to_target_calls() {
        let f = Fake::default();
        assert_eq!(route(&f, "GET", "/status", true, None, None).1, "{\"playing\":true}");
        assert_eq!(route(&f, "POST", "/play", true, None, None).0, 200);
        assert_eq!(route(&f, "POST", "/api/next", true, None, None).0, 200);
        assert_eq!(route(&f, "POST", "/toggle", true, None, None).1, "{\"playing\":true}");
        route(&f, "POST", "/seek/42", true, None, None);
        assert_eq!(f.seek.load(Ordering::SeqCst), 42);
        assert_eq!(route(&f, "POST", "/seek/notanumber", true, None, None).0, 200, "bad number is ignored");
        assert_eq!(f.seek.load(Ordering::SeqCst), 42);
        assert_eq!(route(&f, "GET", "/nope", true, None, None).0, 404);
        assert_eq!(*f.calls.lock().unwrap(), vec!["play", "next"]);
    }

    #[test]
    fn token_is_required_off_loopback_only() {
        let f = Fake::default();
        let tok = Some("s3cret");
        // loopback: no token needed
        assert_eq!(route(&f, "GET", "/status", true, None, tok).0, 200);
        // LAN: missing / wrong / right
        assert_eq!(route(&f, "GET", "/status", false, None, tok).0, 401);
        assert_eq!(route(&f, "GET", "/status", false, Some("Bearer nope"), tok).0, 401);
        assert_eq!(route(&f, "GET", "/status", false, Some("Basic s3cret"), tok).0, 401);
        assert_eq!(route(&f, "GET", "/status", false, Some("Bearer s3cret"), tok).0, 200);
        // a rejected request must not reach the player
        assert!(f.calls.lock().unwrap().is_empty());
        assert_eq!(route(&f, "POST", "/pause", false, None, tok).0, 401);
        assert!(f.calls.lock().unwrap().is_empty());
        // no token configured: LAN is open (documented, warned at startup)
        assert_eq!(route(&f, "GET", "/status", false, None, None).0, 200);
    }
}
