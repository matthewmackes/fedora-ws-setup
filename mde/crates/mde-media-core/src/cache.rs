//! LAN detection and per-app on-disk cache helpers.

use anyhow::Result;
use serde::{de::DeserializeOwned, Serialize};
use std::fs;
use std::io::Read;
use std::net::UdpSocket;
use std::path::PathBuf;

/// True when `url` points at a loopback / private / link-local / `.local` host.
pub fn is_lan_host(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    // Use the typed host: `host_str()` keeps the brackets on IPv6 literals,
    // which would make `parse::<IpAddr>()` fail for e.g. `[fd00::1]`.
    let host = match parsed.host() {
        Some(url::Host::Ipv4(v4)) => return v4.is_private() || v4.is_loopback(),
        Some(url::Host::Ipv6(v6)) => {
            let o = v6.octets();
            return v6.is_loopback() || (o[0] & 0xfe) == 0xfc || (o[0] == 0xfe && (o[1] & 0xc0) == 0x80);
        }
        Some(url::Host::Domain(d)) => d.to_string(),
        None => return false,
    };
    if host == "localhost" || host.ends_with(".local") {
        return true;
    }
    // Heuristic: try UDP connect to discover local iface reachability
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| s.connect(format!("{host}:9")).map(|_| true))
        .unwrap_or(false)
}

/// A per-app cache root, e.g. `~/.cache/neighbourhood-music`.
#[derive(Debug, Clone)]
pub struct CacheDir {
    root: PathBuf,
}

impl CacheDir {
    /// Cache under the user cache dir: `~/.cache/<app_dir>`.
    pub fn new(app_dir: &str) -> Self {
        Self {
            root: dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join(app_dir),
        }
    }

    /// Cache at an explicit root (tests).
    pub fn at(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    fn snapshot_path(&self, server_id: &str) -> PathBuf {
        self.root.join(server_id).join("library.json")
    }

    pub fn load_snapshot<T: DeserializeOwned>(&self, server_id: &str) -> Option<T> {
        let text = fs::read_to_string(self.snapshot_path(server_id)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save_snapshot<T: Serialize>(&self, server_id: &str, snap: &T) -> Result<()> {
        let path = self.snapshot_path(server_id);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, serde_json::to_string(snap)?)?;
        Ok(())
    }

    pub fn artwork_path(&self, server_id: &str, key: &str) -> PathBuf {
        let safe: String = key
            .chars()
            .map(|c| if c.is_ascii() && c.is_alphanumeric() { c } else { '_' })
            .collect();
        self.root.join(server_id).join("art").join(safe)
    }

    pub fn cache_artwork(&self, server_id: &str, key: &str, url: &str) -> Result<PathBuf> {
        let path = self.artwork_path(server_id, key);
        if path.exists() {
            return Ok(path);
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let resp = ureq::get(url).call()?;
        let mut bytes = Vec::new();
        resp.into_reader().read_to_end(&mut bytes)?;
        fs::write(&path, bytes)?;
        Ok(path)
    }

    pub fn cache_bytes(&self) -> u64 {
        fn walk(path: &PathBuf, total: &mut u64) {
            let Ok(rd) = fs::read_dir(path) else { return };
            for entry in rd.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, total);
                } else if let Ok(meta) = entry.metadata() {
                    *total += meta.len();
                }
            }
        }
        let mut total = 0;
        walk(&self.root, &mut total);
        total
    }

    pub fn clear_web_art(&self) -> Result<()> {
        let dir = self.root.join("web-art");
        if dir.exists() {
            fs::remove_dir_all(&dir)?;
        }
        fs::create_dir_all(dir)?;
        Ok(())
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        fs::create_dir_all(&self.root)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_hosts() {
        assert!(is_lan_host("http://192.168.1.5:8096"));
        assert!(is_lan_host("http://10.0.0.2"));
        assert!(is_lan_host("http://nas.local:8096"));
        assert!(is_lan_host("http://localhost:1"));
        assert!(is_lan_host("http://[fd00::1]:80"));
        assert!(!is_lan_host("http://8.8.8.8"));
        assert!(!is_lan_host("not a url"));
    }

    #[test]
    fn snapshot_round_trip_and_art_path_is_sanitised() {
        let d = tempfile::tempdir().unwrap();
        let c = CacheDir::at(d.path().to_path_buf());
        c.save_snapshot("srv", &vec![1u32, 2, 3]).unwrap();
        assert_eq!(c.load_snapshot::<Vec<u32>>("srv"), Some(vec![1, 2, 3]));
        assert_eq!(c.load_snapshot::<Vec<u32>>("missing"), None);
        let p = c.artwork_path("srv", "../../etc/passwd");
        assert!(p.starts_with(d.path()), "key must not escape the cache root");
        assert!(c.cache_bytes() > 0);
    }
}
