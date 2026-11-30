//! The model cache (W1081): the models are downloaded from the Flightradar24 repository the first time an aircraft needs one and
//! kept in the user's cache folder. Nothing is bundled or committed (the models are GPL-2.0, from FlightGear). A download is
//! written as `.part` and renamed only when it checks out (a glTF 1.0 binary of a believable size), so a broken download is
//! never used. Blocking: call from a worker thread.

use std::path::{Path, PathBuf};

pub const BASE_URL: &str = "https://raw.githubusercontent.com/Flightradar24/fr24-3d-models/master/models";

/// What to show wherever a model is shown: who made it and under what licence.
pub const CREDIT: &str = "3D models: Flightradar24 (github.com/Flightradar24/fr24-3d-models), from the FlightGear project, GPL-2.0";

/// The cache folder: `$XDG_CACHE_HOME` or `~/.cache`, then `neighbourhood-music/models`.
pub fn dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache"))).unwrap_or_else(|| PathBuf::from("."));
    base.join("neighbourhood-music").join("models")
}

pub fn path_in(base: &Path, stem: &str) -> PathBuf {
    base.join(format!("{stem}.glb"))
}

/// A believable model file: the glTF magic, version 1, and not tiny.
pub fn looks_valid(bytes: &[u8]) -> bool {
    bytes.len() > 4_000 && bytes.starts_with(b"glTF") && bytes.get(4..8) == Some(&1u32.to_le_bytes())
}

/// The cached model's path when it is there and valid.
pub fn cached_in(base: &Path, stem: &str) -> Option<PathBuf> {
    let p = path_in(base, stem);
    let bytes = std::fs::read(&p).ok()?;
    looks_valid(&bytes).then_some(p)
}

pub fn cached(stem: &str) -> Option<PathBuf> {
    cached_in(&dir(), stem)
}

/// Get the model's file: from the cache, else download it from `url_base`. Errors say what went wrong (offline, 404, not a model).
#[cfg(feature = "net")]
pub fn ensure_in(base: &Path, stem: &str, url_base: &str) -> Result<PathBuf, String> {
    use std::io::Read;
    if let Some(p) = cached_in(base, stem) {
        return Ok(p);
    }
    if !stem.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!("`{stem}` is not a model name"));
    }
    std::fs::create_dir_all(base).map_err(|e| e.to_string())?;
    let url = format!("{}/{stem}.glb", url_base.trim_end_matches('/'));
    let resp = ureq::get(&url).set("User-Agent", "neighbourhood aircraft models").timeout(std::time::Duration::from_secs(120)).call().map_err(|e| match e {
        ureq::Error::Status(c, _) => format!("the model server answered {c} for {stem}"),
        e => format!("could not download {stem}: {e}"),
    })?;
    let mut bytes = Vec::new();
    resp.into_reader().take(40_000_000).read_to_end(&mut bytes).map_err(|e| format!("download of {stem} broke off: {e}"))?;
    if !looks_valid(&bytes) {
        return Err(format!("{stem} did not download as a glTF 1.0 model ({} bytes)", bytes.len()));
    }
    let (target, part) = (path_in(base, stem), base.join(format!("{stem}.part")));
    std::fs::write(&part, &bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&part, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

#[cfg(feature = "net")]
pub fn ensure(stem: &str) -> Result<PathBuf, String> {
    ensure_in(&dir(), stem, BASE_URL)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glb(len: usize) -> Vec<u8> {
        let mut v = b"glTF".to_vec();
        v.extend_from_slice(&1u32.to_le_bytes());
        v.resize(len, 0);
        v
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("a3d-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn only_a_glTF_1_binary_of_believable_size_counts_as_a_model() {
        assert!(looks_valid(&glb(5_000)));
        assert!(!looks_valid(&glb(100)), "too small");
        let mut v2 = glb(5_000);
        v2[4] = 2;
        assert!(!looks_valid(&v2), "version 2 is not what these models are");
        assert!(!looks_valid(b"<html>404</html>".repeat(500).as_slice()), "a web page");
        assert!(!looks_valid(b""));
    }

    #[test]
    fn the_cache_path_and_lookup_use_the_stem_and_ignore_broken_files() {
        let d = tmp("lookup");
        std::fs::create_dir_all(&d).unwrap();
        assert!(path_in(&d, "a320").ends_with("a320.glb"));
        assert!(cached_in(&d, "a320").is_none());
        std::fs::write(path_in(&d, "a320"), b"garbage").unwrap();
        assert!(cached_in(&d, "a320").is_none(), "a broken file is not a cached model");
        std::fs::write(path_in(&d, "a320"), glb(6_000)).unwrap();
        assert!(cached_in(&d, "a320").is_some());
        let _ = std::fs::remove_dir_all(&d);
        assert!(CREDIT.contains("GPL-2.0") && dir().ends_with("neighbourhood-music/models"));
    }

    #[cfg(feature = "net")]
    #[test]
    fn a_model_downloads_once_from_a_server_and_a_bad_reply_leaves_nothing_behind() {
        use std::io::{Read, Write};
        let body = glb(9_000);
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let served = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let s2 = served.clone();
        std::thread::spawn(move || {
            for _ in 0..4 {
                let Ok((mut s, _)) = l.accept() else { return };
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                s2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if req.contains("/bad.glb") {
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\n<html");
                } else if req.contains("/ok.glb") {
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
                    let _ = s.write_all(&body);
                } else {
                    let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                }
            }
        });
        let d = tmp("net");
        let p = ensure_in(&d, "ok", &url).unwrap();
        assert!(p.exists() && looks_valid(&std::fs::read(&p).unwrap()));
        assert_eq!(served.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(ensure_in(&d, "ok", &url).unwrap(), p, "the second call is a cache hit");
        assert_eq!(served.load(std::sync::atomic::Ordering::SeqCst), 1, "nothing was downloaded again");
        assert!(ensure_in(&d, "bad", &url).unwrap_err().contains("did not download as a glTF"));
        assert!(!path_in(&d, "bad").exists() && !d.join("bad.part").exists(), "no broken file left");
        assert!(ensure_in(&d, "missing", &url).unwrap_err().contains("404"));
        assert!(ensure_in(&d, "../evil", &url).unwrap_err().contains("not a model name"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Network check (run with `--ignored --features net`): a real model comes from the real repository and parses.
    #[cfg(feature = "net")]
    #[test]
    #[ignore]
    fn live_a_real_model_downloads_and_parses() {
        let d = tmp("live");
        let p = ensure_in(&d, "b736", BASE_URL).expect("download b736");
        let m = crate::gltf1::parse(&std::fs::read(&p).unwrap()).expect("parse b736");
        eprintln!("downloaded {} bytes, {} triangles", std::fs::metadata(&p).unwrap().len(), m.triangle_count());
        assert!(m.triangle_count() > 5_000);
        let _ = std::fs::remove_dir_all(&d);
    }
}
