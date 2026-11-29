//! Legacy AirPlay (AirPlay 1) video: the receiver pulls the URL itself (W767). Receivers that only speak
//! AirPlay 2 / FairPlay refuse the request; that is reported, not worked around.
//!
//! Endpoints (HTTP on the receiver's AirPlay port, usually 7000): `POST /play`, `POST /scrub?position=`,
//! `POST /rate?value=`, `POST /stop`, `GET /playback-info` (an XML property list).

use crate::castctl::CastControl;
use anyhow::{bail, Result};
use mde_media_core::cast::chromecast::MediaState;
use std::time::Duration;

/// The `/play` body. `Start-Position` is a FRACTION (0..1) of the duration, not seconds.
pub fn play_body(url: &str, start_secs: f64, duration_secs: Option<f64>) -> String {
    let frac = match duration_secs {
        Some(d) if d > 0.0 => (start_secs / d).clamp(0.0, 0.999),
        _ => 0.0,
    };
    format!("Content-Location: {url}\nStart-Position: {frac:.6}\n")
}

fn plist_real(xml: &str, key: &str) -> Option<f64> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let mut it = doc.descendants().filter(|n| n.is_element());
    while let Some(n) = it.next() {
        if n.tag_name().name() == "key" && n.text() == Some(key) {
            return it.next()?.text()?.trim().parse().ok();
        }
    }
    None
}

/// Playback state from `/playback-info`.
pub fn parse_playback_info(xml: &str) -> MediaState {
    let (duration, position, rate) = (plist_real(xml, "duration"), plist_real(xml, "position"), plist_real(xml, "rate"));
    let player_state = match (duration, rate) {
        (Some(_), Some(r)) if r > 0.0 => "PLAYING",
        (Some(_), Some(_)) => "PAUSED",
        _ => "IDLE",
    };
    MediaState { player_state: player_state.into(), current_time: position.unwrap_or(0.0), duration, ..Default::default() }
}

pub struct AirPlayCtl {
    name: String,
    base: String,
}

impl AirPlayCtl {
    /// Ask the receiver to play `url` (it fetches it directly from the media server).
    pub fn start(name: &str, host: &str, port: u16, url: &str, start_secs: f64, duration_secs: Option<f64>) -> Result<AirPlayCtl> {
        let base = format!("http://{host}:{port}");
        match ureq::post(&format!("{base}/play")).timeout(Duration::from_secs(8)).set("Content-Type", "text/parameters").send_string(&play_body(url, start_secs, duration_secs)) {
            Ok(_) => Ok(AirPlayCtl { name: name.to_string(), base }),
            Err(ureq::Error::Status(c, _)) if c == 403 || c == 401 || c == 404 => bail!("{name} only supports AirPlay 2, which this app cannot use (legacy AirPlay returned HTTP {c})"),
            Err(e) => bail!("{name} did not accept the video: {}", match e { ureq::Error::Status(c, _) => format!("HTTP {c}"), e => e.kind().to_string() }),
        }
    }

    fn post(&self, path: &str) {
        let _ = ureq::post(&format!("{}{path}", self.base)).timeout(Duration::from_secs(4)).send_string("");
    }
}

impl CastControl for AirPlayCtl {
    fn name(&self) -> &str {
        &self.name
    }
    fn state(&self) -> MediaState {
        ureq::get(&format!("{}/playback-info", self.base)).timeout(Duration::from_secs(3)).call().ok().and_then(|r| r.into_string().ok()).map(|x| parse_playback_info(&x)).unwrap_or_default()
    }
    fn pause(&self) {
        self.post("/rate?value=0.000000");
    }
    fn play(&self) {
        self.post("/rate?value=1.000000");
    }
    fn seek(&self, secs: f64) {
        self.post(&format!("/scrub?position={:.3}", secs.max(0.0)));
    }
    fn stop(self: Box<Self>) {
        self.post("/stop");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    const PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>duration</key><real>5400.5</real><key>position</key><real>123.25</real><key>rate</key><real>1.0</real><key>readyToPlay</key><true/></dict></plist>"#;

    #[test]
    fn the_play_body_uses_a_fraction_of_the_duration_and_playback_info_becomes_state() {
        // Merged from `the_play_body_uses_a_fraction_of_the_duration` and `playback_info_becomes_state`; each runs in its own closure.
        (|| {
        assert_eq!(play_body("http://h/v.mp4", 900.0, Some(3600.0)), "Content-Location: http://h/v.mp4\nStart-Position: 0.250000\n");
        assert!(play_body("u", 5.0, None).contains("Start-Position: 0.000000"), "unknown length starts from the beginning");
        assert!(play_body("u", 9999.0, Some(100.0)).contains("Start-Position: 0.999000"), "clamped below the end");
    })();
        (|| {
        let s = parse_playback_info(PLIST);
        assert_eq!((s.player_state.as_str(), s.current_time, s.duration), ("PLAYING", 123.25, Some(5400.5)));
        assert_eq!(parse_playback_info(&PLIST.replace("<real>1.0</real>", "<real>0.0</real>")).player_state, "PAUSED");
        assert_eq!(parse_playback_info("<plist><dict/></plist>").player_state, "IDLE");
        assert_eq!(parse_playback_info("garbage").player_state, "IDLE");
    })();
    }

    /// A fake receiver that records each request line and body, answering 200.
    fn fake_receiver(status: u16) -> (u16, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let log = Arc::new(Mutex::new(Vec::new()));
        let l2 = log.clone();
        std::thread::spawn(move || {
            for stream in l.incoming().flatten() {
                let mut s = stream;
                // A request can arrive in several segments (headers, then body): read until it is complete.
                let mut raw = Vec::new();
                let mut chunk = [0u8; 2048];
                loop {
                    let n = s.read(&mut chunk).unwrap_or(0);
                    raw.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&raw).to_string();
                    let done = match text.split_once("\r\n\r\n") {
                        Some((head, body)) => {
                            let want = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                            body.len() >= want
                        }
                        None => false,
                    };
                    if done || n == 0 {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&raw).to_string();
                let line = text.lines().next().unwrap_or("").to_string();
                let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                l2.lock().unwrap().push(format!("{line} | {body}"));
                let reply = if line.contains("playback-info") { PLIST } else { "" };
                let _ = write!(s, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            }
        });
        (port, log)
    }

    #[test]
    fn the_controller_sends_the_legacy_airplay_requests_and_a_receiver_that_refuses_is_named_as_airplay_2_only() {
        // Merged from `the_controller_sends_the_legacy_airplay_requests` and `a_receiver_that_refuses_is_named_as_airplay_2_only`; each runs in its own closure.
        (|| {
        let (port, log) = fake_receiver(200);
        let ctl = AirPlayCtl::start("TV", "127.0.0.1", port, "http://server/v.mp4", 60.0, Some(600.0)).unwrap();
        assert_eq!(ctl.state().player_state, "PLAYING");
        ctl.pause();
        ctl.play();
        ctl.seek(75.5);
        Box::new(ctl).stop();
        let l = log.lock().unwrap().clone();
        assert!(l[0].starts_with("POST /play") && l[0].contains("Content-Location: http://server/v.mp4") && l[0].contains("Start-Position: 0.100000"), "{l:?}");
        for want in ["GET /playback-info", "POST /rate?value=0.000000", "POST /rate?value=1.000000", "POST /scrub?position=75.500", "POST /stop"] {
            assert!(l.iter().any(|x| x.starts_with(want)), "{want} in {l:?}");
        }
    })();
        (|| {
        let (port, _) = fake_receiver(403);
        let e = AirPlayCtl::start("Living Room", "127.0.0.1", port, "http://s/v.mp4", 0.0, None).err().unwrap();
        assert!(format!("{e}").contains("only supports AirPlay 2"), "{e}");
    })();
    }
}
