//! A tiny HTTP file server so a cast device can fetch a local file from this machine.
//! Supports Range requests (devices seek) and sends CORS headers (the Default Media Receiver
//! requires them). Serves exactly one file and stops when dropped.

use anyhow::{Context, Result};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

pub struct FileServer {
    pub url: String,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    pub requests: Arc<std::sync::atomic::AtomicUsize>,
}

/// The local address this machine would use to reach `peer` (no packet is sent).
pub fn local_ip_towards(peer: IpAddr) -> Result<IpAddr> {
    let sock = UdpSocket::bind(if peer.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" })?;
    sock.connect((peer, 9))?;
    Ok(sock.local_addr()?.ip())
}

fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        _ => "application/octet-stream",
    }
}

/// `bytes=START-END` / `bytes=START-` / `bytes=-SUFFIX` against a file of `len` bytes.
pub fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let r = header.trim().strip_prefix("bytes=")?;
    let (a, b) = r.split_once('-')?;
    if len == 0 {
        return None;
    }
    let (start, end) = match (a.trim(), b.trim()) {
        ("", suffix) => {
            let n: u64 = suffix.parse().ok()?;
            (len.saturating_sub(n), len - 1)
        }
        (s, "") => (s.parse().ok()?, len - 1),
        (s, e) => (s.parse().ok()?, e.parse::<u64>().ok()?.min(len - 1)),
    };
    (start <= end && start < len).then_some((start, end))
}

impl FileServer {
    /// Serve `file` on a free port, advertised at the address this machine uses to reach `peer`.
    pub fn start(file: &Path, peer: IpAddr) -> Result<FileServer> {
        let ip = local_ip_towards(peer)?;
        let listener = TcpListener::bind((ip, 0)).context("binding the file server")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("media").to_string();
        let url = format!("http://{ip}:{port}/{}", urlencoding::encode(&name));
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (stop2, req2, path) = (stop.clone(), requests.clone(), file.to_path_buf());
        let handle = std::thread::spawn(move || {
            while !stop2.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((s, _)) => {
                        req2.fetch_add(1, Ordering::Relaxed);
                        let p = path.clone();
                        std::thread::spawn(move || {
                            let _ = handle(s, &p);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(50)),
                    Err(_) => break,
                }
            }
        });
        Ok(FileServer { url, stop, handle: Some(handle), requests })
    }
}

impl Drop for FileServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn handle(mut s: TcpStream, path: &PathBuf) -> Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut buf = [0u8; 4096];
    let n = s.read(&mut buf)?;
    let req = String::from_utf8_lossy(&buf[..n]).to_string();
    let head_only = req.starts_with("HEAD ");
    let range = req.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("range:").map(|r| r.trim().to_string()));
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let cors = "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: Range\r\nAccess-Control-Expose-Headers: Content-Range, Content-Length, Accept-Ranges\r\n";
    let (status, start, end) = match range.as_deref().and_then(|r| parse_range(r, len)) {
        Some((a, b)) => ("206 Partial Content", a, b),
        None if range.is_some() => {
            s.write_all(format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\n{cors}Content-Length: 0\r\nConnection: close\r\n\r\n").as_bytes())?;
            return Ok(());
        }
        None => ("200 OK", 0, len.saturating_sub(1)),
    };
    let body_len = if len == 0 { 0 } else { end - start + 1 };
    let mut head = format!("HTTP/1.1 {status}\r\nContent-Type: {}\r\nAccept-Ranges: bytes\r\nContent-Length: {body_len}\r\n{cors}Connection: close\r\n", mime(path));
    if status.starts_with("206") {
        head.push_str(&format!("Content-Range: bytes {start}-{end}/{len}\r\n"));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes())?;
    if head_only || body_len == 0 {
        return Ok(());
    }
    f.seek(SeekFrom::Start(start))?;
    let mut left = body_len;
    let mut chunk = vec![0u8; 64 * 1024];
    while left > 0 {
        let want = (left as usize).min(chunk.len());
        let n = f.read(&mut chunk[..want])?;
        if n == 0 {
            break;
        }
        s.write_all(&chunk[..n])?;
        left -= n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_parse_like_http_says() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_range("bytes=900-", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=-100", 1000), Some((900, 999)), "suffix range");
        assert_eq!(parse_range("bytes=500-9999", 1000), Some((500, 999)), "end is clamped");
        assert_eq!(parse_range("bytes=1000-", 1000), None, "start past the end");
        assert_eq!(parse_range("bytes=50-10", 1000), None);
        assert_eq!(parse_range("bytes=0-0", 0), None, "empty file");
        assert_eq!(parse_range("items=0-1", 1000), None);
        assert_eq!(parse_range("bytes=abc-", 1000), None);
    }

    #[test]
    fn serves_whole_files_and_ranges_with_cors() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("clip.mp4");
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&f, &data).unwrap();
        let srv = FileServer::start(&f, "127.0.0.1".parse().unwrap()).unwrap();
        assert!(srv.url.starts_with("http://127.0.0.1:") && srv.url.ends_with("/clip.mp4"), "{}", srv.url);
        let r = ureq::get(&srv.url).call().unwrap();
        assert_eq!((r.status(), r.header("Access-Control-Allow-Origin"), r.header("Accept-Ranges"), r.content_type()), (200, Some("*"), Some("bytes"), "video/mp4"));
        let mut all = Vec::new();
        r.into_reader().read_to_end(&mut all).unwrap();
        assert_eq!(all, data);
        let r = ureq::get(&srv.url).set("Range", "bytes=1000-1999").call().unwrap();
        assert_eq!(r.status(), 206);
        assert_eq!(r.header("Content-Range"), Some("bytes 1000-1999/200000"));
        let mut part = Vec::new();
        r.into_reader().read_to_end(&mut part).unwrap();
        assert_eq!(part, data[1000..2000]);
        match ureq::get(&srv.url).set("Range", "bytes=999999-").call() {
            Err(ureq::Error::Status(416, _)) => {}
            other => panic!("expected 416, got {other:?}"),
        }
        assert!(srv.requests.load(Ordering::Relaxed) >= 3);
    }

    #[test]
    fn the_server_stops_when_dropped() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a.mp4");
        std::fs::write(&f, b"x").unwrap();
        let url = {
            let srv = FileServer::start(&f, "127.0.0.1".parse().unwrap()).unwrap();
            srv.url.clone()
        };
        assert!(ureq::get(&url).timeout(Duration::from_secs(2)).call().is_err(), "nothing listens after drop");
    }
}
