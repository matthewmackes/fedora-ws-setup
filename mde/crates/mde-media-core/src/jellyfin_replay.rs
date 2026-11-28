//! Record real Jellyfin conversations and replay them offline (W706).
//!
//! `Recorder` wraps any [`Http`] transport and writes each exchange as JSON with every secret
//! (access tokens, api keys, passwords) replaced by a placeholder, so recordings are safe to commit.
//! `Replay` serves them back, so tests run with no server and no network.

use crate::jellyfin::{Error, Http, Request, Response};
use base64::Engine;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const REDACTED: &str = "REDACTED";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Recorded {
    pub method: String,
    /// URL with secrets removed; also the replay key.
    pub url: String,
    pub status: u16,
    pub content_type: String,
    /// Response body, base64 so binary replies survive.
    pub body_b64: String,
}

/// Query parameters whose values are secrets.
const SECRET_PARAMS: &[&str] = &["api_key", "apikey", "token", "pw", "password", "loungeidtoken", "jwt", "x-emby-token"];

/// Replace the value of every secret query parameter.
pub fn redact_url(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else { return url.to_string() };
    let q: Vec<String> = query
        .split('&')
        .map(|kv| match kv.split_once('=') {
            Some((k, _)) if SECRET_PARAMS.contains(&k.to_ascii_lowercase().as_str()) => format!("{k}={REDACTED}"),
            _ => kv.to_string(),
        })
        .collect();
    format!("{base}?{}", q.join("&"))
}

/// Replace secret values inside a JSON body (e.g. `AccessToken`, `Pw`).
pub fn redact_json(body: &[u8]) -> Vec<u8> {
    fn scrub(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, val) in m.iter_mut() {
                    if ["accesstoken", "pw", "password", "secret", "loungetoken", "apikey"].contains(&k.to_ascii_lowercase().as_str()) {
                        *val = serde_json::Value::String(REDACTED.into());
                    } else {
                        scrub(val);
                    }
                }
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(scrub),
            _ => {}
        }
    }
    match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(mut v) => {
            scrub(&mut v);
            serde_json::to_vec(&v).unwrap_or_else(|_| body.to_vec())
        }
        Err(_) => body.to_vec(),
    }
}

/// Wraps a real transport and records every exchange into `dir`.
pub struct Recorder {
    inner: Arc<dyn Http>,
    dir: PathBuf,
    n: Mutex<usize>,
}

impl Recorder {
    pub fn new(inner: Arc<dyn Http>, dir: &Path) -> std::io::Result<Recorder> {
        std::fs::create_dir_all(dir)?;
        Ok(Recorder { inner, dir: dir.to_path_buf(), n: Mutex::new(0) })
    }
}

impl Http for Recorder {
    fn send(&self, req: &Request) -> std::result::Result<Response, Error> {
        let resp = self.inner.send(req)?;
        let rec = Recorded {
            method: req.method.to_string(),
            url: redact_url(&req.url),
            status: resp.status,
            content_type: resp.content_type.clone(),
            body_b64: base64::engine::general_purpose::STANDARD.encode(redact_json(&resp.body)),
        };
        let mut n = self.n.lock();
        *n += 1;
        let _ = std::fs::write(self.dir.join(format!("{:04}.json", *n)), serde_json::to_string_pretty(&rec).unwrap_or_default());
        Ok(resp)
    }
}

/// Serves recordings back. Several recordings of the same request are served in order, then the last repeats.
pub struct Replay {
    by_key: Mutex<HashMap<String, (Vec<Recorded>, usize)>>,
}

impl Replay {
    pub fn from_recordings(recs: Vec<Recorded>) -> Replay {
        let mut m: HashMap<String, (Vec<Recorded>, usize)> = HashMap::new();
        for r in recs {
            m.entry(format!("{} {}", r.method, r.url)).or_default().0.push(r);
        }
        Replay { by_key: Mutex::new(m) }
    }

    /// Load every `*.json` recording in a directory, in file-name order.
    pub fn from_dir(dir: &Path) -> std::io::Result<Replay> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
        files.sort();
        let recs = files.iter().filter_map(|p| serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()).collect();
        Ok(Replay::from_recordings(recs))
    }
}

impl Http for Replay {
    fn send(&self, req: &Request) -> std::result::Result<Response, Error> {
        let key = format!("{} {}", req.method, redact_url(&req.url));
        let mut m = self.by_key.lock();
        let Some((list, i)) = m.get_mut(&key) else {
            return Err(Error::Unreachable(format!("no recording for {key}")));
        };
        let r = list[(*i).min(list.len() - 1)].clone();
        *i += 1;
        let body = base64::engine::general_purpose::STANDARD.decode(&r.body_b64).unwrap_or_default();
        Ok(Response { status: r.status, content_type: r.content_type, body })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jellyfin::{Client, ClientInfo};
    use std::time::Duration;

    struct Fixed(Vec<(u16, &'static str)>, Mutex<usize>);
    impl Http for Fixed {
        fn send(&self, _r: &Request) -> std::result::Result<Response, Error> {
            let mut i = self.1.lock();
            let (status, body) = self.0[(*i).min(self.0.len() - 1)];
            *i += 1;
            Ok(Response { status, content_type: "application/json".into(), body: body.as_bytes().to_vec() })
        }
    }

    #[test]
    fn secrets_are_removed_from_urls_and_bodies() {
        assert_eq!(redact_url("http://h/Items?api_key=SECRET&Limit=5"), "http://h/Items?api_key=REDACTED&Limit=5");
        assert_eq!(redact_url("http://h/x?jwt=a&Token=b&loungeIdToken=c&keep=1"), "http://h/x?jwt=REDACTED&Token=REDACTED&loungeIdToken=REDACTED&keep=1");
        assert_eq!(redact_url("http://h/plain"), "http://h/plain");
        let body = redact_json(br#"{"AccessToken":"TOPSECRET","User":{"Id":"u","Pw":"hunter2"},"list":[{"Secret":"s"}],"Name":"fine"}"#);
        let t = String::from_utf8(body).unwrap();
        assert!(!t.contains("TOPSECRET") && !t.contains("hunter2") && !t.contains("\"s\""), "{t}");
        assert!(t.contains("fine") && t.contains("\"Id\":\"u\""), "non-secrets are kept: {t}");
        assert_eq!(redact_json(b"not json"), b"not json", "non-JSON passes through");
    }

    #[test]
    fn a_recorded_conversation_replays_offline_and_a_client_cannot_tell() {
        let dir = tempfile::tempdir().unwrap();
        let live = Arc::new(Fixed(vec![(200, r#"{"Items":[{"Id":"a"}],"TotalRecordCount":1}"#)], Mutex::new(0)));
        let rec = Arc::new(Recorder::new(live, dir.path()).unwrap());
        let c = Client::with_http("http://jf", ClientInfo::new("T", "d"), rec).with_session("SECRET-TOKEN", "u");
        let first = c.get("/Users/u/Items?Limit=1&api_key=SECRET-TOKEN").unwrap();
        // The recording on disk holds no token.
        let saved: String = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
        assert!(!saved.contains("SECRET-TOKEN"), "recordings are safe to commit: {saved}");
        // Replay it with a DIFFERENT token and no server: the same answer comes back.
        let replay = Arc::new(Replay::from_dir(dir.path()).unwrap());
        let c2 = Client::with_http("http://jf", ClientInfo::new("T", "d"), replay).with_session("A-DIFFERENT-TOKEN", "u").timeout(Duration::from_secs(1));
        assert_eq!(c2.get("/Users/u/Items?Limit=1&api_key=A-DIFFERENT-TOKEN").unwrap(), first);
    }

    #[test]
    fn unrecorded_requests_fail_loudly_and_repeats_are_served_in_order() {
        let r = Replay::from_recordings(vec![
            Recorded { method: "GET".into(), url: "http://h/x".into(), status: 200, content_type: "application/json".into(), body_b64: base64::engine::general_purpose::STANDARD.encode(b"{\"n\":1}") },
            Recorded { method: "GET".into(), url: "http://h/x".into(), status: 200, content_type: "application/json".into(), body_b64: base64::engine::general_purpose::STANDARD.encode(b"{\"n\":2}") },
        ]);
        let req = |u: &str| Request { method: "GET", url: u.into(), headers: vec![], body: None, timeout: Duration::from_secs(1) };
        assert_eq!(r.send(&req("http://h/x")).unwrap().body, b"{\"n\":1}");
        assert_eq!(r.send(&req("http://h/x")).unwrap().body, b"{\"n\":2}");
        assert_eq!(r.send(&req("http://h/x")).unwrap().body, b"{\"n\":2}", "the last recording repeats");
        let err = r.send(&req("http://h/never-recorded")).unwrap_err();
        assert!(format!("{err}").contains("no recording"), "a test that asks for something unrecorded must not silently pass: {err}");
    }
}
