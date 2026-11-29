//! W841: type on your phone (R6). A one-page, text-only endpoint that exists only while an
//! on-screen text field is open.
//!
//! R6 asks for this on the existing control API. `mde_media_core::control::route` has no hook for
//! extra routes (and that crate is not part of this track), so the page is served by a tiny
//! listener here that applies the SAME token rule (loopback free, any other peer needs the bearer
//! token) and exists only between `open` and `close`. The extension point wanted in
//! `mde-media-core` is described in the worklist row.
//!
//! The phone browser cannot send an Authorization header on a plain page load, so the token is
//! also accepted as `?t=<token>`; the QR code encodes that URL.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const MAX_TEXT: usize = 500;

#[derive(Debug, Default)]
pub struct PhoneState {
    /// A text field is open and asked for the page.
    open: bool,
    label: String,
    /// Text the phone sent, not yet taken by the UI.
    pending: Option<String>,
}

#[derive(Clone, Default)]
pub struct Phone(Arc<Mutex<PhoneState>>);

impl Phone {
    pub fn open(&self, label: &str) {
        let mut s = self.0.lock().unwrap();
        s.open = true;
        s.label = label.to_string();
        s.pending = None;
    }

    /// Called when the field loses focus or the screen closes: the page refuses from now on.
    pub fn close(&self) {
        let mut s = self.0.lock().unwrap();
        s.open = false;
        s.pending = None;
    }

    pub fn is_open(&self) -> bool {
        self.0.lock().unwrap().open
    }

    /// The UI polls this; each text is delivered once.
    pub fn take(&self) -> Option<String> {
        self.0.lock().unwrap().pending.take()
    }

    /// Pure request handler. `target` is the path with its query string.
    pub fn route(&self, method: &str, target: &str, body: &str, peer_is_loopback: bool, auth_header: Option<&str>, token: Option<&str>) -> (u16, String, &'static str) {
        const JSON: &str = "application/json";
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if let Some(token) = token {
            if !peer_is_loopback {
                let from_header = auth_header.and_then(|h| h.strip_prefix("Bearer ")).map(str::trim).unwrap_or("");
                let from_query = query.split('&').find_map(|kv| kv.strip_prefix("t=")).unwrap_or("");
                let ok = |s: &str| constant_time_eq(s.as_bytes(), token.as_bytes());
                if !(ok(from_header) || ok(from_query)) {
                    return (401, "{\"error\":\"unauthorized\"}".into(), JSON);
                }
            }
        }
        if path != "/text" {
            return (404, "{\"error\":\"not found\"}".into(), JSON);
        }
        let mut s = self.0.lock().unwrap();
        if !s.open {
            // Off until a text field asks.
            return (409, "{\"error\":\"no text field is open\"}".into(), JSON);
        }
        match method {
            "GET" => (200, page(&s.label), "text/html; charset=utf-8"),
            "POST" => {
                let text = parse_text(body);
                match text {
                    Some(t) if t.chars().count() <= MAX_TEXT => {
                        s.pending = Some(t);
                        (200, "{\"ok\":true}".into(), JSON)
                    }
                    _ => (400, "{\"error\":\"bad text\"}".into(), JSON),
                }
            }
            _ => (405, "{\"error\":\"method not allowed\"}".into(), JSON),
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Body is `{"text":"..."}` or form `text=...`.
fn parse_text(body: &str) -> Option<String> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        return v["text"].as_str().map(str::to_string);
    }
    let raw = body.split('&').find_map(|kv| kv.strip_prefix("text="))?;
    urlencoding::decode(&raw.replace('+', " ")).ok().map(|c| c.into_owned())
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The whole phone page: one text box, text only, no external resources.
pub fn page(label: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>Type on TV</title>\
<style>body{{font:20px system-ui;margin:0;padding:24px;background:#0b0d10;color:#f3f5f7}}input{{width:100%;box-sizing:border-box;font-size:24px;padding:14px;border-radius:10px;border:0;margin:12px 0}}button{{font-size:22px;padding:14px 28px;border:0;border-radius:10px;background:#e5484d;color:#fff}}</style></head>\
<body><h2>{}</h2><form id=f><input id=t autofocus autocomplete=off maxlength={MAX_TEXT}><button>Send to TV</button></form><p id=m></p>\
<script>f.onsubmit=async e=>{{e.preventDefault();const r=await fetch('/text'+location.search,{{method:'POST',body:JSON.stringify({{text:t.value}})}});m.textContent=r.ok?'Sent':'The TV is not asking for text any more'}}</script></body></html>",
        escape(label)
    )
}

/// May this machine offer phone entry? Only on the LAN with a token (R6).
pub fn availability(bind_host: Option<&str>, token: Option<&str>) -> Result<(), String> {
    let host = bind_host.unwrap_or("127.0.0.1");
    let lan = host.parse::<std::net::IpAddr>().map(|ip| !ip.is_loopback()).unwrap_or(true);
    if !lan || token.map(str::is_empty).unwrap_or(true) {
        return Err("Phone typing needs NV_CONTROL_BIND=0.0.0.0 and NV_CONTROL_TOKEN set before starting the app".into());
    }
    Ok(())
}

/// The URL the QR code encodes.
pub fn entry_url(ip: &str, port: u16, token: &str) -> String {
    format!("http://{ip}:{port}/text?t={}", urlencoding::encode(token))
}

/// This machine's LAN address (a UDP connect sends nothing).
pub fn lan_ip() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

/// QR modules (true = dark) for `text`, or None when it does not fit.
pub fn qr_matrix(text: &str) -> Option<Vec<Vec<bool>>> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let w = code.width();
    let colors = code.to_colors();
    Some((0..w).map(|y| (0..w).map(|x| colors[y * w + x] == qrcode::Color::Dark).collect()).collect())
}

/// Serve the page until the returned flag is cleared. Binds only when called, so the listener does
/// not exist while no text field is open.
pub fn serve(phone: Phone, bind: &str, token: Option<String>) -> std::io::Result<Arc<AtomicBool>> {
    let listener = TcpListener::bind(bind)?;
    listener.set_nonblocking(true)?;
    let run = Arc::new(AtomicBool::new(true));
    let flag = run.clone();
    std::thread::spawn(move || {
        while flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let (p, t) = (phone.clone(), token.clone());
                    std::thread::spawn(move || {
                        let _ = handle(stream, &p, t.as_deref());
                    });
                }
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
            }
        }
    });
    Ok(run)
}

fn handle(mut stream: TcpStream, phone: &Phone, token: Option<&str>) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
    let loopback = stream.peer_addr().map(|a| a.ip().is_loopback()).unwrap_or(false);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    let head_end = loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > 8192 {
            return Ok(());
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let len = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse::<usize>().ok())).unwrap_or(0).min(4096);
    while buf.len() < head_end + len {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = String::from_utf8_lossy(&buf[head_end..(head_end + len).min(buf.len())]).into_owned();
    let mut first = head.lines().next().unwrap_or("").split_whitespace();
    let (method, target) = (first.next().unwrap_or("GET"), first.next().unwrap_or("/"));
    let auth = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("authorization")).map(|(_, v)| v.trim().to_string()));
    let (code, text, ctype) = phone.route(method, target, &body, loopback, auth.as_deref(), token);
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        _ => "OK",
    };
    let resp = format!("HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{text}", text.len());
    stream.write_all(resp.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_refuses_while_no_text_field_is_open_and_text_arrives_once_and_only_text() {
        // Merged from `the_page_refuses_while_no_text_field_is_open` and `text_arrives_once_and_only_text`; each runs in its own closure.
        (|| {
        let p = Phone::default();
        assert_eq!(p.route("GET", "/text", "", true, None, None).0, 409);
        assert_eq!(p.route("POST", "/text", "{\"text\":\"x\"}", true, None, None).0, 409);
        assert!(p.take().is_none());
        p.open("Search");
        assert_eq!(p.route("GET", "/text", "", true, None, None).0, 200);
        p.close();
        assert_eq!(p.route("GET", "/text", "", true, None, None).0, 409, "closed again");
    })();
        (|| {
        let p = Phone::default();
        p.open("Search");
        assert_eq!(p.route("POST", "/text", "{\"text\":\"news today\"}", true, None, None).0, 200);
        assert_eq!(p.take().as_deref(), Some("news today"));
        assert!(p.take().is_none(), "delivered once");
        assert_eq!(p.route("POST", "/text", "text=hello+w%C3%B6rld", true, None, None).0, 200);
        assert_eq!(p.take().as_deref(), Some("hello wörld"));
        assert_eq!(p.route("POST", "/text", "{\"cmd\":\"x\"}", true, None, None).0, 400);
        assert_eq!(p.route("POST", "/text", &format!("{{\"text\":\"{}\"}}", "a".repeat(501)), true, None, None).0, 400);
        assert_eq!(p.route("DELETE", "/text", "", true, None, None).0, 405);
        assert_eq!(p.route("GET", "/play", "", true, None, None).0, 404, "no other routes here");
    })();
    }

    #[test]
    fn a_token_is_required_off_loopback_only_and_the_label_is_escaped_in_the_page() {
        // Merged from `a_token_is_required_off_loopback_only` and `the_label_is_escaped_in_the_page`; each runs in its own closure.
        (|| {
        let p = Phone::default();
        p.open("Search");
        let tok = Some("s3cret");
        assert_eq!(p.route("GET", "/text", "", true, None, tok).0, 200);
        assert_eq!(p.route("GET", "/text", "", false, None, tok).0, 401);
        assert_eq!(p.route("GET", "/text", "", false, Some("Bearer nope"), tok).0, 401);
        assert_eq!(p.route("GET", "/text?t=wrong", "", false, None, tok).0, 401);
        assert_eq!(p.route("GET", "/text?t=s3cret", "", false, None, tok).0, 200);
        assert_eq!(p.route("POST", "/text", "{\"text\":\"a\"}", false, Some("Bearer s3cret"), tok).0, 200);
        // 401 is decided before "is it open", so a stranger cannot probe the state.
        p.close();
        assert_eq!(p.route("GET", "/text", "", false, None, tok).0, 401);
    })();
        (|| {
        let html = page("<script>alert(1)</script>");
        assert!(!html.contains("<script>alert"));
        assert!(html.contains("&lt;script&gt;"));
    })();
    }

    #[test]
    fn availability_needs_lan_and_token_and_the_qr_code_is_a_square_matrix_for_the_url() {
        // Merged from `availability_needs_lan_and_token` and `the_qr_code_is_a_square_matrix_for_the_url`; each runs in its own closure.
        (|| {
        assert!(availability(None, None).is_err());
        assert!(availability(Some("0.0.0.0"), None).is_err());
        assert!(availability(Some("127.0.0.1"), Some("t")).is_err());
        assert!(availability(Some("0.0.0.0"), Some("t")).is_ok());
    })();
        (|| {
        let url = entry_url("192.168.1.20", 3849, "a b");
        assert_eq!(url, "http://192.168.1.20:3849/text?t=a%20b");
        let m = qr_matrix(&url).unwrap();
        assert!(m.len() >= 21 && m.iter().all(|r| r.len() == m.len()));
        assert!(m[0][0] && m[0][1] && m[1][0], "finder pattern corner is dark");
    })();
    }

    #[test]
    fn a_real_socket_round_trip_works_and_stops() {
        let p = Phone::default();
        p.open("Search");
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let run = serve(p.clone(), &format!("127.0.0.1:{port}"), None).unwrap();
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let body = "{\"text\":\"hi\"}";
        write!(s, "POST /text HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 200"), "{out}");
        assert_eq!(p.take().as_deref(), Some("hi"));
        run.store(false, Ordering::Relaxed);
    }
}
