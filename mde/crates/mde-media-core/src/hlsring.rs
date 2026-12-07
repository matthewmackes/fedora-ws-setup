//! A rolling buffer of a live HLS channel (EPIC-CACHE C1, Q9-12): the last minute or so of a channel is kept as files, and a small
//! local web server hands it to the player as an ordinary live playlist. A channel that already has its first segments ready
//! starts at once when tuned, because the player reads them from this machine instead of waiting on the service.
//!
//! The files live in a directory the caller chooses (the app uses the runtime directory, which is memory-backed, so a few channels
//! recorded all day cost no disk writes). Nothing here keeps anything: old segments are deleted as new ones arrive.

use crate::hlsrec::{get_text_at, join, parse_master, parse_media, pick_variant};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub seq: u64,
    pub secs: f64,
    /// The AES-128 key line for this segment, passed on to the player unchanged (its address is the service's own).
    pub key: Option<String>,
}

struct Inner {
    dir: PathBuf,
    stop: AtomicBool,
    held: Mutex<VecDeque<Held>>,
    target_secs: Mutex<f64>,
    /// What the buffer is made of: the picture height and data rate of the stream picked, and the bytes held.
    meta: Mutex<Meta>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Meta {
    height: u32,
    bandwidth: u64,
}

/// What a buffer is doing, for the cache popup.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RingStats {
    /// Segments held and the seconds of video they add up to.
    pub segments: usize,
    pub secs: f64,
    /// Bytes held on disk.
    pub bytes: u64,
    /// The stream picked: picture height (0 when unknown) and its data rate in bits per second (0 when unknown).
    pub height: u32,
    pub bandwidth: u64,
    /// Enough is held to start playing from it.
    pub ready: bool,
    pub stopped: bool,
}

#[derive(Clone)]
pub struct Ring(Arc<Inner>);

/// A segment is playable from the buffer once there are this many.
pub const READY_SEGMENTS: usize = 2;

impl Ring {
    /// Start buffering `master_url` into `dir` (created), keeping the newest `keep` segments of the best stream up to `max_height`.
    pub fn start(master_url: &str, dir: &Path, keep: usize, max_height: u32) -> Ring {
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::create_dir_all(dir);
        let ring = Ring(Arc::new(Inner { dir: dir.to_path_buf(), stop: AtomicBool::new(false), held: Mutex::new(VecDeque::new()), target_secs: Mutex::new(6.0), meta: Mutex::new(Meta::default()) }));
        let (r2, url) = (ring.clone(), master_url.to_string());
        std::thread::Builder::new().name("channel-ring".into()).spawn(move || r2.run(&url, keep, max_height)).ok();
        ring
    }

    pub fn stop(&self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.0.stop.load(Ordering::Relaxed)
    }

    /// A snapshot of what the buffer holds and what it is made of.
    pub fn stats(&self) -> RingStats {
        let held = self.0.held.lock().map(|h| h.iter().map(|x| (x.seq, x.secs)).collect::<Vec<_>>()).unwrap_or_default();
        let meta = self.0.meta.lock().map(|m| *m).unwrap_or_default();
        let bytes = held.iter().filter_map(|(seq, _)| std::fs::metadata(self.0.dir.join(format!("{seq}.ts"))).ok()).map(|m| m.len()).sum();
        RingStats { segments: held.len(), secs: held.iter().map(|(_, s)| *s).sum(), bytes, height: meta.height, bandwidth: meta.bandwidth, ready: held.len() >= READY_SEGMENTS, stopped: self.is_stopped() }
    }

    pub fn ready(&self) -> bool {
        self.0.held.lock().map(|h| h.len() >= READY_SEGMENTS).unwrap_or(false)
    }

    /// The playlist for the player: the held segments as a live (never-ending) stream. None until [`Ring::ready`].
    pub fn playlist(&self) -> Option<String> {
        let held = self.0.held.lock().ok()?;
        if held.len() < READY_SEGMENTS {
            return None;
        }
        let target = self.0.target_secs.lock().map(|t| *t).unwrap_or(6.0).ceil() as u64;
        let mut out = format!("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{target}\n#EXT-X-MEDIA-SEQUENCE:{}\n", held.front()?.seq);
        let mut prev: Option<&Option<String>> = None;
        for h in held.iter() {
            if prev != Some(&h.key) {
                match &h.key {
                    Some(k) => out.push_str(&format!("{k}\n")),
                    None => out.push_str("#EXT-X-KEY:METHOD=NONE\n"),
                }
            }
            prev = Some(&h.key);
            out.push_str(&format!("#EXTINF:{:.3},\n{}.ts\n", h.secs, h.seq));
        }
        Some(out)
    }

    pub fn segment(&self, seq: u64) -> Option<Vec<u8>> {
        if !self.0.held.lock().ok()?.iter().any(|h| h.seq == seq) {
            return None;
        }
        std::fs::read(self.0.dir.join(format!("{seq}.ts"))).ok()
    }

    fn run(&self, master_url: &str, keep: usize, max_height: u32) {
        let http = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).user_agent("MDELeanback/2026 (channel buffer)").build();
        let mut next_seq: Option<u64> = None;
        while !self.is_stopped() {
            // Resolve the stream (its address carries a token that expires, so this is redone from time to time and after any error).
            let resolved = (|| -> anyhow::Result<String> {
                let (top, at) = get_text_at(&http, master_url)?;
                let vars = parse_master(&top);
                Ok(match pick_variant(&vars, max_height) {
                    Some(v) => {
                        if let Ok(mut m) = self.0.meta.lock() {
                            *m = Meta { height: v.height, bandwidth: v.bandwidth };
                        }
                        join(&at, &v.uri)?
                    }
                    None => at,
                })
            })();
            let Ok(media_url) = resolved else {
                std::thread::sleep(Duration::from_secs(3));
                continue;
            };
            let began = Instant::now();
            while !self.is_stopped() && began.elapsed() < Duration::from_secs(120) {
                let Ok((text, at)) = get_text_at(&http, &media_url) else { break };
                let m = parse_media(&text);
                if m.drm {
                    // Copy-protected (not plain HLS AES-128): never buffered.
                    self.stop();
                    return;
                }
                if let Ok(mut t) = self.0.target_secs.lock() {
                    *t = m.target_secs;
                }
                // Start near the live edge: only the newest two segments the first time, then every new one.
                let start = *next_seq.get_or_insert(m.first_seq + m.segments.len().saturating_sub(2) as u64);
                let mut failed = false;
                for (i, seg) in m.segments.iter().enumerate() {
                    let seq = m.first_seq + i as u64;
                    if seq < start.max(next_seq.unwrap_or(0)) {
                        continue;
                    }
                    let Ok(url) = join(&at, &seg.uri) else { continue };
                    let mut data = Vec::new();
                    let got = http.get(&url).call().ok().and_then(|r| r.into_reader().take(64 * 1024 * 1024).read_to_end(&mut data).ok());
                    if got.is_none() || data.is_empty() {
                        failed = true;
                        break;
                    }
                    if std::fs::write(self.0.dir.join(format!("{seq}.ts")), &data).is_err() {
                        failed = true;
                        break;
                    }
                    next_seq = Some(seq + 1);
                    if let Ok(mut held) = self.0.held.lock() {
                        held.push_back(Held { seq, secs: seg.secs, key: seg.key.clone() });
                        while held.len() > keep {
                            if let Some(old) = held.pop_front() {
                                let _ = std::fs::remove_file(self.0.dir.join(format!("{}.ts", old.seq)));
                            }
                        }
                    }
                }
                if failed {
                    break;
                }
                let wait = self.0.target_secs.lock().map(|t| *t).unwrap_or(6.0) * 500.0;
                std::thread::sleep(Duration::from_millis(wait.clamp(800.0, 4000.0) as u64));
            }
        }
    }
}

/// The rings by name, and the local server that serves them.
pub type Rings = Arc<Mutex<HashMap<String, Ring>>>;

fn respond(mut s: TcpStream, status: &str, ctype: &str, body: &[u8]) {
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n", body.len());
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(body);
}

/// What a request path asks for: `("name", None)` for the playlist or `("name", Some(seq))` for a segment.
pub fn route(path: &str) -> Option<(&str, Option<u64>)> {
    let rest = path.split('?').next()?.strip_prefix('/')?;
    let (name, file) = rest.split_once('/')?;
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    if file == "index.m3u8" {
        return Some((name, None));
    }
    file.strip_suffix(".ts")?.parse().ok().map(|n| (name, Some(n)))
}

fn handle(mut s: TcpStream, rings: &Rings) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 2048];
    let n = s.read(&mut buf).unwrap_or(0);
    let req = String::from_utf8_lossy(&buf[..n]);
    let path = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("");
    let Some((name, seq)) = route(path) else { return respond(s, "404 Not Found", "text/plain", b"no") };
    let ring = rings.lock().ok().and_then(|r| r.get(name).cloned());
    let Some(ring) = ring else { return respond(s, "404 Not Found", "text/plain", b"no such channel") };
    match seq {
        None => match ring.playlist() {
            Some(p) => respond(s, "200 OK", "application/vnd.apple.mpegurl", p.as_bytes()),
            None => respond(s, "503 Service Unavailable", "text/plain", b"not ready"),
        },
        Some(n) => match ring.segment(n) {
            Some(b) => respond(s, "200 OK", "video/mp2t", &b),
            None => respond(s, "404 Not Found", "text/plain", b"gone"),
        },
    }
}

/// Serve the rings on a free local port; returns the port.
pub fn serve(rings: Rings) -> std::io::Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    std::thread::Builder::new()
        .name("ring-server".into())
        .spawn(move || {
            for conn in listener.incoming().flatten() {
                let rings = rings.clone();
                std::thread::spawn(move || handle(conn, &rings));
            }
        })
        .ok();
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_paths_are_the_playlist_or_a_numbered_segment_and_nothing_else() {
        assert_eq!(route("/tubi-123/index.m3u8"), Some(("tubi-123", None)));
        assert_eq!(route("/pluto_5/42.ts?x=1"), Some(("pluto_5", Some(42))));
        for bad in ["/", "/a", "/a/b.txt", "/../etc/passwd", "/a b/index.m3u8", "//index.m3u8", "/a/x.ts"] {
            assert_eq!(route(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_ring_serves_its_playlist_and_segments_over_the_local_server_once_two_are_held() {
        let dir = std::env::temp_dir().join(format!("mde-ring-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ring = Ring(Arc::new(Inner { dir: dir.clone(), stop: AtomicBool::new(true), held: Mutex::new(VecDeque::new()), target_secs: Mutex::new(6.0), meta: Mutex::new(Meta::default()) }));
        assert!(ring.playlist().is_none() && !ring.ready());
        for seq in [10u64, 11] {
            std::fs::write(dir.join(format!("{seq}.ts")), vec![seq as u8; 100]).unwrap();
            ring.0.held.lock().unwrap().push_back(Held { seq, secs: 6.006, key: None });
        }
        assert!(ring.ready());
        let pl = ring.playlist().unwrap();
        assert!(pl.contains("#EXT-X-MEDIA-SEQUENCE:10") && pl.contains("#EXTINF:6.006,\n10.ts\n") && !pl.contains("ENDLIST"), "{pl}");
        let rings: Rings = Arc::new(Mutex::new(HashMap::from([("chan".to_string(), ring)])));
        let port = serve(rings).unwrap();
        let get = |path: &str| -> (String, Vec<u8>) {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).unwrap();
            let mut all = Vec::new();
            s.read_to_end(&mut all).unwrap();
            let at = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            (String::from_utf8_lossy(&all[..at]).to_string(), all[at + 4..].to_vec())
        };
        let (h, b) = get("/chan/index.m3u8");
        assert!(h.starts_with("HTTP/1.1 200") && String::from_utf8_lossy(&b).contains("11.ts"));
        let (h, b) = get("/chan/11.ts");
        assert!(h.starts_with("HTTP/1.1 200") && b == vec![11u8; 100]);
        assert!(get("/chan/99.ts").0.starts_with("HTTP/1.1 404"));
        assert!(get("/nope/index.m3u8").0.starts_with("HTTP/1.1 404"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
