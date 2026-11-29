//! W785/W786: offline downloads. Eviction planning (pure) and a resumable HTTP fetch.

use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub id: String,
    pub bytes: u64,
    /// Unix seconds when downloaded.
    pub downloaded_at: i64,
    pub watched: bool,
    /// Has a resume point (started, not finished).
    pub in_progress: bool,
    /// The user chose "Keep".
    pub pinned: bool,
}

#[derive(Debug, PartialEq)]
pub enum EvictionError {
    /// Even evicting everything allowed would not make room.
    NotEnoughSpace { short_by: u64 },
    TooBigForCap,
}

/// Which stored items to delete so `needed` more bytes fit under `cap`.
/// Order: watched oldest-first, then never-played oldest-first. In-progress and pinned items
/// are never touched.
pub fn plan_eviction(stored: &[Stored], cap: u64, needed: u64) -> Result<Vec<String>, EvictionError> {
    if needed > cap {
        return Err(EvictionError::TooBigForCap);
    }
    let used: u64 = stored.iter().map(|s| s.bytes).sum();
    if used + needed <= cap {
        return Ok(vec![]);
    }
    let mut candidates: Vec<&Stored> = stored.iter().filter(|s| !s.pinned && !s.in_progress).collect();
    // watched first, then by age
    candidates.sort_by_key(|s| (!s.watched, s.downloaded_at));
    let mut freed = 0u64;
    let mut out = Vec::new();
    for c in candidates {
        if used - freed + needed <= cap {
            break;
        }
        freed += c.bytes;
        out.push(c.id.clone());
    }
    if used - freed + needed > cap {
        return Err(EvictionError::NotEnoughSpace { short_by: used - freed + needed - cap });
    }
    Ok(out)
}

/// Make an item id safe as a filename.
pub fn safe_name(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') { c } else { '_' }).collect();
    let t = t.trim().trim_start_matches('.').to_string();
    if t.is_empty() { "item".into() } else { t }
}

#[derive(Debug, PartialEq)]
pub enum Fetch {
    Done { bytes: u64 },
    /// `cancel` returned true; the `.part` file is kept for resuming.
    Cancelled { bytes: u64 },
}

/// Download `url` to `dest`, resuming from `dest.part` with an HTTP Range request.
/// `on_progress(bytes_so_far, total)` is called per chunk; `cancel()` is polled between chunks.
pub fn fetch_resumable(
    url: &str,
    dest: &Path,
    mut on_progress: impl FnMut(u64, Option<u64>),
    cancel: impl Fn() -> bool,
) -> Result<Fetch> {
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d)?;
    }
    let part: PathBuf = dest.with_extension("part");
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let mut req = ureq::get(url);
    if have > 0 {
        req = req.set("Range", &format!("bytes={have}-"));
    }
    let resp = match req.call() {
        Ok(r) => r,
        // Range past the end: the .part is already complete.
        Err(ureq::Error::Status(416, _)) if have > 0 => {
            std::fs::rename(&part, dest)?;
            return Ok(Fetch::Done { bytes: have });
        }
        Err(e) => return Err(e).context("download request failed"),
    };
    let resumed = resp.status() == 206;
    let remaining: Option<u64> = resp.header("Content-Length").and_then(|v| v.parse().ok());
    let total = remaining.map(|r| if resumed { r + have } else { r });
    let mut file = std::fs::OpenOptions::new().create(true).write(true).append(resumed).truncate(!resumed).open(&part)?;
    let mut got = if resumed { have } else { 0 };
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if cancel() {
            file.flush()?;
            return Ok(Fetch::Cancelled { bytes: got });
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        got += n as u64;
        on_progress(got, total);
    }
    file.flush()?;
    if let Some(t) = total {
        if got != t {
            bail!("download ended early ({got} of {t} bytes); it will resume next time");
        }
    }
    std::fs::rename(&part, dest)?;
    Ok(Fetch::Done { bytes: got })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    fn st(id: &str, gb: u64, at: i64, watched: bool, in_progress: bool, pinned: bool) -> Stored {
        Stored { id: id.into(), bytes: gb * 1_000_000_000, downloaded_at: at, watched, in_progress, pinned }
    }
    const GB: u64 = 1_000_000_000;

    #[test]
    fn nothing_evicted_when_it_fits_and_watched_go_before_unwatched_and_oldest_first() {
        // Merged from `nothing_evicted_when_it_fits` and `watched_go_before_unwatched_and_oldest_first`; each runs in its own closure.
        (|| {
        assert_eq!(plan_eviction(&[st("a", 5, 1, true, false, false)], 50 * GB, 10 * GB), Ok(vec![]));
    })();
        (|| {
        let s = [st("unwatched-old", 10, 1, false, false, false), st("watched-new", 10, 9, true, false, false), st("watched-old", 10, 2, true, false, false)];
        assert_eq!(plan_eviction(&s, 30 * GB, 10 * GB).unwrap(), vec!["watched-old"]);
        assert_eq!(plan_eviction(&s, 30 * GB, 20 * GB).unwrap(), vec!["watched-old", "watched-new"]);
        assert_eq!(plan_eviction(&s, 30 * GB, 30 * GB).unwrap(), vec!["watched-old", "watched-new", "unwatched-old"]);
    })();
    }

    #[test]
    fn in_progress_and_pinned_survive_even_when_that_means_failing_and_evicts_no_more_than_needed() {
        // Merged from `in_progress_and_pinned_survive_even_when_that_means_failing` and `evicts_no_more_than_needed`; each runs in its own closure.
        (|| {
        let s = [st("mid", 20, 1, false, true, false), st("keep", 20, 2, true, false, true)];
        assert_eq!(plan_eviction(&s, 45 * GB, 10 * GB), Err(EvictionError::NotEnoughSpace { short_by: 5 * GB }));
        assert_eq!(plan_eviction(&s, 5 * GB, 10 * GB), Err(EvictionError::TooBigForCap));
    })();
        (|| {
        let s = [st("a", 10, 1, true, false, false), st("b", 10, 2, true, false, false), st("c", 10, 3, true, false, false)];
        assert_eq!(plan_eviction(&s, 35 * GB, 10 * GB).unwrap(), vec!["a"]);
    })();
    }

    #[test]
    fn filenames_cannot_escape() {
        assert_eq!(safe_name("../../etc/passwd"), "_.._etc_passwd".replace("_.._", "_.._"));
        assert!(!safe_name("a/b\\c").contains(['/', '\\']));
        assert_eq!(safe_name(""), "item");
        assert!(!safe_name("../x").starts_with('.'));
    }

    /// Tiny HTTP server that honours Range, for the resume test.
    fn serve(data: Vec<u8>) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let data = data.clone();
                std::thread::spawn(move || {
                    let mut s = s;
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let start = req.lines().find_map(|l| l.to_lowercase().strip_prefix("range: bytes=").map(|r| r.trim_end_matches('-').to_string())).and_then(|r| r.parse::<usize>().ok());
                    let (status, body) = match start {
                        Some(st) if st >= data.len() => ("416 Range Not Satisfiable", vec![]),
                        Some(st) => ("206 Partial Content", data[st..].to_vec()),
                        None => ("200 OK", data.clone()),
                    };
                    let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = s.write_all(head.as_bytes());
                    let _ = s.write_all(&body);
                });
            }
        });
        format!("http://{addr}/f")
    }

    #[test]
    fn download_resumes_from_a_part_file_and_finishes_intact_and_fresh_download_and_complete_part_and_cancel() {
        // Merged from `download_resumes_from_a_part_file_and_finishes_intact` and `fresh_download_and_complete_part_and_cancel`; each runs in its own closure.
        (|| {
        let data: Vec<u8> = (0..1_000_000u32).map(|i| (i % 251) as u8).collect();
        let url = serve(data.clone());
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("m.mkv");
        // A previous run got the first 300k.
        std::fs::write(dest.with_extension("part"), &data[..300_000]).unwrap();
        let mut last = (0, None);
        let r = fetch_resumable(&url, &dest, |g, t| last = (g, t), || false).unwrap();
        assert_eq!(r, Fetch::Done { bytes: 1_000_000 });
        assert_eq!(std::fs::read(&dest).unwrap(), data, "bytes are identical after resume");
        assert!(!dest.with_extension("part").exists());
        assert_eq!(last, (1_000_000, Some(1_000_000)));
    })();
        (|| {
        let data: Vec<u8> = (0..500_000u32).map(|i| (i % 7) as u8).collect();
        let url = serve(data.clone());
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("a.bin");
        assert_eq!(fetch_resumable(&url, &dest, |_, _| {}, || false).unwrap(), Fetch::Done { bytes: 500_000 });
        // A .part that is already complete (416) is promoted.
        let dest2 = d.path().join("b.bin");
        std::fs::write(dest2.with_extension("part"), &data).unwrap();
        assert_eq!(fetch_resumable(&url, &dest2, |_, _| {}, || false).unwrap(), Fetch::Done { bytes: 500_000 });
        assert_eq!(std::fs::read(&dest2).unwrap(), data);
        // Cancel keeps the part file.
        let dest3 = d.path().join("c.bin");
        let r = fetch_resumable(&url, &dest3, |_, _| {}, || true).unwrap();
        assert!(matches!(r, Fetch::Cancelled { .. }) && !dest3.exists() && dest3.with_extension("part").exists());
    })();
    }
}
