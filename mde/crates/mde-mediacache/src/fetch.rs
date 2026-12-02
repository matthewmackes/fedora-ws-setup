//! The downloader (W1182): copy one item from a server into the cache, resumably and verifiably.
//!
//! * Only `GET` is ever sent (rule R-T3: the cache reads from servers, it never writes to them).
//! * The file is written as `<name>.part` and renamed into place only after it is complete and checked, so a
//!   half-written file is never mistaken for media and a crash leaves something to resume.
//! * An existing `.part` is continued with an HTTP `Range` request. A server that ignores `Range` (answers 200) makes
//!   the download start over; a `416` for a part that is already complete finishes it.
//! * The size and the SHA-256 are checked when the caller knows them; a bad copy is deleted, never kept.

use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// The server refused or failed (status or connection).
    Http(String),
    Io(String),
    /// The connection broke mid-way; `have` bytes are kept in the `.part` file for the next try.
    Interrupted { have: u64 },
    SizeMismatch { expected: u64, actual: u64 },
    ChecksumMismatch,
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Http(m) => write!(f, "server: {m}"),
            FetchError::Io(m) => write!(f, "disk: {m}"),
            FetchError::Interrupted { have } => write!(f, "interrupted after {have} bytes"),
            FetchError::SizeMismatch { expected, actual } => write!(f, "expected {expected} bytes, got {actual}"),
            FetchError::ChecksumMismatch => write!(f, "checksum does not match"),
        }
    }
}

impl std::error::Error for FetchError {}

pub struct Request<'a> {
    pub url: &'a str,
    /// Where the finished file goes.
    pub dest: &'a Path,
    pub expected_size: Option<u64>,
    /// Lowercase hex SHA-256 when the server (or the index) supplies one.
    pub expected_sha256: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub size: u64,
    pub sha256: String,
    /// How many bytes were already there from an earlier try (0 = a fresh download).
    pub resumed_from: u64,
}

pub fn part_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

fn io(e: std::io::Error) -> FetchError {
    FetchError::Io(e.to_string())
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(30)).build()
}

fn hash_file(path: &Path) -> Result<(String, u64), FetchError> {
    let mut f = File::open(path).map_err(io)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(io)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        total += n as u64;
    }
    Ok((h.finalize().iter().map(|b| format!("{b:02x}")).collect(), total))
}

/// Download `req.url` to `req.dest`. `progress(bytes_so_far, total_if_known)` is called as data arrives.
pub fn fetch(req: &Request<'_>, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<Outcome, FetchError> {
    if let Some(dir) = req.dest.parent() {
        fs::create_dir_all(dir).map_err(io)?;
    }
    let part = part_path(req.dest);
    let mut have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let resumed_from_try = have;

    let mut attempt = agent().get(req.url);
    if have > 0 {
        attempt = attempt.set("Range", &format!("bytes={have}-"));
    }
    let resp = match attempt.call() {
        Ok(r) => r,
        // The part is already the whole file (or longer than the server's): if it is exactly the expected size
        // finish with it, else throw it away and start again from the beginning.
        Err(ureq::Error::Status(416, _)) => {
            if req.expected_size == Some(have) {
                return finish(req, &part, have);
            }
            let _ = fs::remove_file(&part);
            return fetch(req, progress);
        }
        Err(ureq::Error::Status(code, r)) => return Err(FetchError::Http(format!("{code} {}", r.status_text()))),
        Err(e) => return Err(FetchError::Http(e.to_string())),
    };

    let mut file = if resp.status() == 206 && have > 0 {
        OpenOptions::new().append(true).open(&part).map_err(io)?
    } else {
        // A plain 200: the server sent everything (it ignored Range), so start the file again.
        have = 0;
        File::create(&part).map_err(io)?
    };
    let resumed_from = if have > 0 { resumed_from_try } else { 0 };
    let total = resp.header("Content-Length").and_then(|v| v.parse::<u64>().ok()).map(|n| n + have);
    let mut body = resp.into_reader();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match body.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                file.write_all(&buf[..n]).map_err(io)?;
                have += n as u64;
                progress(have, total);
            }
            Err(_) => {
                // Keep what arrived: the next call continues from here.
                let _ = file.flush();
                return Err(FetchError::Interrupted { have });
            }
        }
    }
    file.flush().map_err(io)?;
    drop(file);
    if let Some(t) = total {
        if have < t {
            return Err(FetchError::Interrupted { have });
        }
    }
    let mut out = finish(req, &part, have)?;
    out.resumed_from = resumed_from;
    Ok(out)
}

fn finish(req: &Request<'_>, part: &Path, have: u64) -> Result<Outcome, FetchError> {
    if let Some(expected) = req.expected_size {
        if expected != have {
            let _ = fs::remove_file(part);
            return Err(FetchError::SizeMismatch { expected, actual: have });
        }
    }
    let (sha, size) = hash_file(part)?;
    if let Some(want) = req.expected_sha256 {
        if !want.eq_ignore_ascii_case(&sha) {
            let _ = fs::remove_file(part);
            return Err(FetchError::ChecksumMismatch);
        }
    }
    fs::rename(part, req.dest).map_err(io)?;
    Ok(Outcome { size, sha256: sha, resumed_from: 0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    const N: usize = 300_000;

    fn body() -> Vec<u8> {
        (0..N).map(|i| ((i * 7 + 3) % 251) as u8).collect()
    }

    fn sha(b: &[u8]) -> String {
        Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
    }

    #[derive(Clone, Copy)]
    enum Mode {
        Normal,
        /// Ignore Range and always answer 200 with the whole body.
        IgnoreRange,
        /// On the FIRST request send only this many body bytes, then close the connection.
        DropFirstAfter(usize),
        NotFound,
    }

    /// (method, range start) for every request seen.
    type Log = Arc<Mutex<Vec<(String, Option<u64>)>>>;

    fn serve(mode: Mode) -> (String, Log) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/item.bin", listener.local_addr().unwrap());
        let log: Log = Arc::default();
        let log2 = log.clone();
        std::thread::spawn(move || {
            let data = body();
            let mut first = true;
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { break };
                let mut reader = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    continue;
                }
                let method = line.split_whitespace().next().unwrap_or("").to_string();
                let mut range: Option<u64> = None;
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        range = v.trim().trim_end_matches('-').parse().ok();
                    }
                }
                log2.lock().unwrap().push((method, range));
                if let Mode::NotFound = mode {
                    let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let start = match (mode, range) {
                    (Mode::IgnoreRange, _) | (_, None) => 0,
                    (_, Some(r)) => r as usize,
                };
                if start > data.len() {
                    let _ = s.write_all(b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let slice = &data[start..];
                let head = if start > 0 {
                    format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n", slice.len(), start, data.len() - 1, data.len())
                } else {
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", slice.len())
                };
                let _ = s.write_all(head.as_bytes());
                match mode {
                    Mode::DropFirstAfter(n) if first => {
                        let _ = s.write_all(&slice[..n.min(slice.len())]);
                        let _ = s.flush();
                        // Dropping the stream here closes it with the promised length unmet.
                    }
                    _ => {
                        let _ = s.write_all(slice);
                    }
                }
                first = false;
            }
        });
        (url, log)
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mediacache-fetch-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn req<'a>(url: &'a str, dest: &'a Path, size: Option<u64>, sha: Option<&'a str>) -> Request<'a> {
        Request { url, dest, expected_size: size, expected_sha256: sha }
    }

    #[test]
    fn a_full_download_lands_verified_and_leaves_no_part_file() {
        let (url, log) = serve(Mode::Normal);
        let d = tmp("full");
        let dest = d.join("a/item.bin");
        let want = sha(&body());
        let mut seen = 0u64;
        let out = fetch(&req(&url, &dest, Some(N as u64), Some(&want)), &mut |n, _| seen = n).unwrap();
        assert_eq!((out.size, out.sha256.as_str(), out.resumed_from), (N as u64, want.as_str(), 0));
        assert_eq!(fs::read(&dest).unwrap(), body());
        assert!(!part_path(&dest).exists());
        assert_eq!(seen, N as u64, "progress reached the end");
        assert!(log.lock().unwrap().iter().all(|(m, _)| m == "GET"), "only GET is ever sent (R-T3)");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn an_interrupted_download_resumes_with_a_range_request_and_ends_identical() {
        let (url, log) = serve(Mode::DropFirstAfter(100_000));
        let d = tmp("resume");
        let dest = d.join("item.bin");
        let want = sha(&body());
        let first = fetch(&req(&url, &dest, Some(N as u64), Some(&want)), &mut |_, _| {});
        let have = match first {
            Err(FetchError::Interrupted { have }) => have,
            other => panic!("{other:?}"),
        };
        assert!(have > 0 && have < N as u64, "{have}");
        assert!(!dest.exists() && part_path(&dest).exists(), "a half file is never the real file");
        let out = fetch(&req(&url, &dest, Some(N as u64), Some(&want)), &mut |_, _| {}).unwrap();
        assert_eq!(out.resumed_from, have, "continued, not restarted");
        assert_eq!(fs::read(&dest).unwrap(), body());
        let reqs = log.lock().unwrap().clone();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[1].1, Some(have), "the second request asked for the rest");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_server_that_ignores_range_makes_it_start_over_and_still_end_correct() {
        let (url, _) = serve(Mode::IgnoreRange);
        let d = tmp("ignore");
        let dest = d.join("item.bin");
        fs::write(part_path(&dest), &body()[..50_000]).unwrap();
        let out = fetch(&req(&url, &dest, Some(N as u64), Some(&sha(&body()))), &mut |_, _| {}).unwrap();
        assert_eq!(out.resumed_from, 0, "it could not resume");
        assert_eq!(fs::read(&dest).unwrap(), body(), "and must not contain the old half twice");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_bad_checksum_is_refused_and_nothing_is_kept() {
        let (url, _) = serve(Mode::Normal);
        let d = tmp("badsum");
        let dest = d.join("item.bin");
        let wrong = "0".repeat(64);
        assert_eq!(fetch(&req(&url, &dest, None, Some(&wrong)), &mut |_, _| {}), Err(FetchError::ChecksumMismatch));
        assert!(!dest.exists() && !part_path(&dest).exists());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_wrong_size_is_refused_and_a_missing_file_is_a_clear_error() {
        let (url, _) = serve(Mode::Normal);
        let d = tmp("badsize");
        let dest = d.join("item.bin");
        assert_eq!(fetch(&req(&url, &dest, Some(123), None), &mut |_, _| {}), Err(FetchError::SizeMismatch { expected: 123, actual: N as u64 }));
        assert!(!dest.exists() && !part_path(&dest).exists());
        let (url404, _) = serve(Mode::NotFound);
        match fetch(&req(&url404, &dest, None, None), &mut |_, _| {}) {
            Err(FetchError::Http(m)) => assert!(m.contains("404"), "{m}"),
            other => panic!("{other:?}"),
        }
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_part_that_is_already_complete_finishes_without_downloading_again() {
        let (url, _) = serve(Mode::Normal);
        let d = tmp("complete");
        let dest = d.join("item.bin");
        fs::write(part_path(&dest), body()).unwrap();
        let out = fetch(&req(&url, &dest, Some(N as u64), Some(&sha(&body()))), &mut |_, _| {}).unwrap();
        assert_eq!(out.size, N as u64);
        assert_eq!(fs::read(&dest).unwrap(), body());
        let _ = fs::remove_dir_all(d);
    }
}
