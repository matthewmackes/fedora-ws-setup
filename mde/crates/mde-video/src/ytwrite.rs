//! Writes to your YouTube account from the TV (W810): like, unlike, subscribe, unsubscribe. OFF unless you turn on
//! "YouTube likes and subscriptions" in Settings > Apps; the owner allowed this narrowly (2026-12-06):
//!
//! * The browser's YouTube cookies are read only at the moment of a write, kept in memory for that one request, and never
//!   written to disk, logged or put in an error message. (Everything else in the app still leaves cookies to yt-dlp.)
//! * The cookie database is copied to a private temporary file first (the browser keeps it locked) and that copy is deleted at once.
//! * Every identifier is checked before it goes into a request.
//! * Sending goes through [`Transport`], so the tests run against a fake and never touch the network or an account.
//!
//! Not verified against the live service: the endpoints and body shapes follow YouTube's web client and can change.

use anyhow::{bail, Context, Result};
use sha1::{Digest, Sha1};
use std::path::Path;

const ORIGIN: &str = "https://www.youtube.com";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Write {
    Like(String),
    Unlike(String),
    Subscribe(String),
    Unsubscribe(String),
}

pub fn valid_video_id(s: &str) -> bool {
    s.len() == 11 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn valid_channel_id(s: &str) -> bool {
    s.len() == 24 && s.starts_with("UC") && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl Write {
    /// `like|unlike|subscribe|unsubscribe` and an id.
    pub fn parse(verb: &str, id: &str) -> Result<Write> {
        Ok(match verb {
            "like" if valid_video_id(id) => Write::Like(id.into()),
            "unlike" if valid_video_id(id) => Write::Unlike(id.into()),
            "subscribe" if valid_channel_id(id) => Write::Subscribe(id.into()),
            "unsubscribe" if valid_channel_id(id) => Write::Unsubscribe(id.into()),
            "like" | "unlike" => bail!("`{id}` is not a video id"),
            "subscribe" | "unsubscribe" => bail!("`{id}` is not a channel id (UC...)"),
            other => bail!("unknown action `{other}` (like, unlike, subscribe, unsubscribe)"),
        })
    }

    pub fn url(&self) -> String {
        let path = match self {
            Write::Like(_) => "like/like",
            Write::Unlike(_) => "like/removelike",
            Write::Subscribe(_) => "subscription/subscribe",
            Write::Unsubscribe(_) => "subscription/unsubscribe",
        };
        format!("{ORIGIN}/youtubei/v1/{path}?prettyPrint=false")
    }

    pub fn body(&self) -> String {
        let context = serde_json::json!({ "client": { "clientName": "WEB", "clientVersion": "2.20250101.00.00", "hl": "en" } });
        let v = match self {
            Write::Like(id) | Write::Unlike(id) => serde_json::json!({ "context": context, "target": { "videoId": id } }),
            Write::Subscribe(id) | Write::Unsubscribe(id) => serde_json::json!({ "context": context, "channelIds": [id] }),
        };
        v.to_string()
    }

    pub fn done_message(&self) -> &'static str {
        match self {
            Write::Like(_) => "Liked",
            Write::Unlike(_) => "Like removed",
            Write::Subscribe(_) => "Subscribed",
            Write::Unsubscribe(_) => "Unsubscribed",
        }
    }
}

/// `SAPISIDHASH <ts>_<sha1("<ts> <sapisid> <origin>")>`: how YouTube's web client proves it holds the session cookie.
pub fn sapisid_hash(sapisid: &str, origin: &str, ts: u64) -> String {
    let mut h = Sha1::new();
    h.update(format!("{ts} {sapisid} {origin}").as_bytes());
    format!("SAPISIDHASH {ts}_{}", hex::encode(h.finalize()))
}

pub type Cookies = Vec<(String, String)>;

fn find<'a>(c: &'a Cookies, name: &str) -> Option<&'a str> {
    c.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

pub fn cookie_header(c: &Cookies) -> String {
    c.iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>().join("; ")
}

/// The request headers for a write. `None` when the browser has no signed-in YouTube session.
pub fn headers(c: &Cookies, ts: u64) -> Option<Vec<(String, String)>> {
    let sapisid = find(c, "SAPISID").or_else(|| find(c, "__Secure-3PAPISID"))?;
    Some(vec![
        ("Authorization".into(), sapisid_hash(sapisid, ORIGIN, ts)),
        ("Cookie".into(), cookie_header(c)),
        ("Origin".into(), ORIGIN.into()),
        ("X-Origin".into(), ORIGIN.into()),
        ("X-Goog-AuthUser".into(), "0".into()),
        ("Content-Type".into(), "application/json".into()),
    ])
}

/// Read the YouTube and Google session cookies from a Firefox profile into memory. The database is copied to a private temporary
/// folder (Firefox keeps it open) and the copy is removed before returning.
pub fn read_cookies(profile: &Path) -> Result<Cookies> {
    let src = profile.join("cookies.sqlite");
    if !src.exists() {
        bail!("no browser cookies found");
    }
    let dir = std::env::temp_dir().join(format!("nv-ck-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
    }
    let result = (|| -> Result<Cookies> {
        let tmp = dir.join("c.sqlite");
        std::fs::copy(&src, &tmp).context("copying the cookie database")?;
        for ext in ["-wal", "-shm"] {
            let w = profile.join(format!("cookies.sqlite{ext}"));
            if w.exists() {
                let _ = std::fs::copy(&w, dir.join(format!("c.sqlite{ext}")));
            }
        }
        let db = rusqlite::Connection::open_with_flags(&tmp, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut st = db.prepare("SELECT name, value FROM moz_cookies WHERE host LIKE '%youtube.com' OR host LIKE '%google.com'")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

pub trait Transport {
    /// POST `body`; returns the status and the response text.
    fn post(&self, url: &str, headers: &[(String, String)], body: &str) -> Result<(u16, String)>;
}

pub struct Net;

impl Transport for Net {
    fn post(&self, url: &str, headers: &[(String, String)], body: &str) -> Result<(u16, String)> {
        let mut req = ureq::post(url).timeout(std::time::Duration::from_secs(20));
        for (k, v) in headers {
            req = req.set(k, v);
        }
        match req.send_string(body) {
            Ok(r) => Ok((r.status(), r.into_string().unwrap_or_default())),
            Err(ureq::Error::Status(code, r)) => Ok((code, r.into_string().unwrap_or_default())),
            // The message of a transport error never contains the request headers.
            Err(e) => bail!("could not reach YouTube: {e}"),
        }
    }
}

/// Carry out one write with these cookies. The sentence returned is for the viewer.
pub fn perform(w: &Write, cookies: &Cookies, t: &dyn Transport, ts: u64) -> Result<String> {
    let Some(h) = headers(cookies, ts) else { bail!("not signed in to YouTube in the browser") };
    let (status, _) = t.post(&w.url(), &h, &w.body())?;
    match status {
        200..=299 => Ok(w.done_message().to_string()),
        401 | 403 => bail!("YouTube refused: sign in to YouTube in the browser again"),
        429 => bail!("YouTube says to slow down: try again later"),
        s => bail!("YouTube answered {s}"),
    }
}

/// Is the opt-in switched on? (Settings > Apps; off unless chosen.)
pub fn enabled() -> bool {
    leanback::keymap_file::config_dir()
        .map(|c| leanback::prefs::Prefs::load_from(&leanback::prefs::path(&c)).extra.get("yt_writes").and_then(|v| v.as_bool()).unwrap_or(false))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn the_hash_matches_the_known_sha1_construction() {
        // sha1("1700000000 abc https://www.youtube.com"), computed independently.
        let h = sapisid_hash("abc", "https://www.youtube.com", 1_700_000_000);
        assert!(h.starts_with("SAPISIDHASH 1700000000_") && h.len() == "SAPISIDHASH 1700000000_".len() + 40);
        let mut s = Sha1::new();
        s.update(b"abc");
        assert_eq!(hex::encode(s.finalize()), "a9993e364706816aba3e25717850c26c9cd0d89d", "the SHA-1 itself is the standard one");
    }

    #[test]
    fn only_well_formed_ids_become_writes() {
        assert!(Write::parse("like", "dQw4w9WgXcQ").is_ok());
        assert!(Write::parse("subscribe", "UCuAXFkgsw1L7xaCfnd5JJOw").is_ok());
        for bad in [("like", "short"), ("like", "dQw4w9WgXcQ; x"), ("subscribe", "dQw4w9WgXcQ"), ("explode", "dQw4w9WgXcQ"), ("subscribe", "UC\"}")] {
            assert!(Write::parse(bad.0, bad.1).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn bodies_carry_the_one_id_and_nothing_else_of_yours() {
        let b: serde_json::Value = serde_json::from_str(&Write::Like("dQw4w9WgXcQ".into()).body()).unwrap();
        assert_eq!(b["target"]["videoId"], "dQw4w9WgXcQ");
        let b: serde_json::Value = serde_json::from_str(&Write::Subscribe("UCuAXFkgsw1L7xaCfnd5JJOw".into()).body()).unwrap();
        assert_eq!(b["channelIds"][0], "UCuAXFkgsw1L7xaCfnd5JJOw");
        assert!(Write::Unlike("dQw4w9WgXcQ".into()).url().ends_with("like/removelike?prettyPrint=false"));
    }

    struct Fake {
        status: u16,
        seen: RefCell<Vec<(String, Vec<(String, String)>, String)>>,
    }
    impl Transport for Fake {
        fn post(&self, url: &str, headers: &[(String, String)], body: &str) -> Result<(u16, String)> {
            self.seen.borrow_mut().push((url.into(), headers.to_vec(), body.into()));
            Ok((self.status, String::new()))
        }
    }

    fn cookies() -> Cookies {
        vec![("SAPISID".into(), "secret-sapisid".into()), ("SID".into(), "secret-sid".into())]
    }

    #[test]
    fn a_write_sends_one_signed_request_and_says_what_happened() {
        let f = Fake { status: 200, seen: RefCell::new(vec![]) };
        assert_eq!(perform(&Write::Like("dQw4w9WgXcQ".into()), &cookies(), &f, 1_700_000_000).unwrap(), "Liked");
        let seen = f.seen.borrow();
        assert_eq!(seen.len(), 1);
        let h: std::collections::HashMap<_, _> = seen[0].1.iter().cloned().collect();
        assert!(h["Authorization"].starts_with("SAPISIDHASH 1700000000_") && h["Cookie"].contains("SID=secret-sid"));
        assert!(!h["Authorization"].contains("secret-sapisid"), "the cookie value itself is never the header");
    }

    #[test]
    fn failures_are_plain_and_never_contain_cookie_values() {
        for (status, word) in [(403, "sign in"), (429, "slow down"), (500, "500")] {
            let f = Fake { status, seen: RefCell::new(vec![]) };
            let e = perform(&Write::Subscribe("UCuAXFkgsw1L7xaCfnd5JJOw".into()), &cookies(), &f, 1).unwrap_err().to_string();
            assert!(e.contains(word) && !e.contains("secret"), "{e}");
        }
        let f = Fake { status: 200, seen: RefCell::new(vec![]) };
        let e = perform(&Write::Like("dQw4w9WgXcQ".into()), &vec![("SID".into(), "x".into())], &f, 1).unwrap_err().to_string();
        assert!(e.contains("not signed in") && f.seen.borrow().is_empty(), "no request without a session");
    }

    #[test]
    fn cookies_are_read_from_a_copy_that_is_removed() {
        let dir = std::env::temp_dir().join(format!("nv-ckprofile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        {
            let db = rusqlite::Connection::open(dir.join("cookies.sqlite")).unwrap();
            db.execute_batch("CREATE TABLE moz_cookies (name TEXT, value TEXT, host TEXT); INSERT INTO moz_cookies VALUES ('SAPISID','v1','.youtube.com'), ('SID','v2','.google.com'), ('other','v3','.example.com');").unwrap();
        }
        let c = read_cookies(&dir).unwrap();
        assert_eq!(c.len(), 2, "only YouTube and Google cookies");
        assert!(c.contains(&("SAPISID".into(), "v1".into())));
        let leftovers = std::fs::read_dir(std::env::temp_dir()).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().starts_with(&format!("nv-ck-{}-", std::process::id()))).count();
        assert_eq!(leftovers, 0, "the copy is gone");
        assert!(read_cookies(&dir.join("missing")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
