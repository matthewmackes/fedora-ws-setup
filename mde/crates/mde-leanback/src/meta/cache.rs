//! W847: disk cache under `<cache_dir>/neighbourhood-video/meta`.
//!
//! * Hits live 30 days, misses 3 days (a miss is not re-queried inside that window).
//! * Total size is capped (~500 MB, metadata and artwork share it); the least recently used files
//!   (by mtime, touched on every hit) go first.
//! * The key is a hash of normalised title + year + kind, so a changed programme is a fresh entry.
//! * Time comes from an injected [`Clock`]; mtimes are set from it too, so tests are deterministic.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::resolver::{Meta, Query};

pub const HIT_TTL_SECS: i64 = 30 * 86_400;
pub const MISS_TTL_SECS: i64 = 3 * 86_400;
pub const DEFAULT_CAP_BYTES: u64 = 500 * 1024 * 1024;

pub trait Clock: Send + Sync {
    fn now(&self) -> i64;
}

pub struct SystemClock;
impl Clock for SystemClock {
    fn now(&self) -> i64 {
        std::time::SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Lookup {
    /// Fresh positive entry.
    Hit(Box<Meta>),
    /// Fresh negative entry: do not query again yet.
    Miss,
    /// Nothing usable (absent, expired or unreadable): go to the network.
    Absent,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    fetched: i64,
    meta: Option<Meta>,
}

pub struct DiskCache {
    root: PathBuf,
    clock: Box<dyn Clock>,
    cap: u64,
}

pub fn default_root() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("neighbourhood-video").join("meta"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash_key(s: &str) -> String {
    hex(&Sha256::digest(s.as_bytes()))
}

impl DiskCache {
    pub fn new(root: PathBuf, clock: Box<dyn Clock>, cap: u64) -> Self {
        Self { root, clock, cap }
    }

    /// The real location with the real clock and default cap; `None` when there is no cache dir.
    pub fn open_default() -> Option<Self> {
        Some(Self::new(default_root()?, Box::new(SystemClock), DEFAULT_CAP_BYTES))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn now(&self) -> i64 {
        self.clock.now()
    }

    fn meta_path(&self, q: &Query) -> PathBuf {
        self.root.join("meta").join(format!("{}.json", hash_key(&q.key_text())))
    }

    fn touch(&self, p: &Path) {
        if let Ok(f) = fs::OpenOptions::new().write(true).open(p) {
            let _ = f.set_modified(UNIX_EPOCH + Duration::from_secs(self.now().max(0) as u64));
        }
    }

    fn write_atomic(&self, p: &Path, bytes: &[u8]) -> std::io::Result<()> {
        if let Some(d) = p.parent() {
            fs::create_dir_all(d)?;
        }
        let tmp = p.with_extension("tmp");
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, p)?;
        self.touch(p);
        Ok(())
    }

    pub fn get_meta(&self, q: &Query) -> Lookup {
        let p = self.meta_path(q);
        let Ok(bytes) = fs::read(&p) else { return Lookup::Absent };
        let Ok(e) = serde_json::from_slice::<Entry>(&bytes) else {
            let _ = fs::remove_file(&p);
            return Lookup::Absent;
        };
        let ttl = if e.meta.is_some() { HIT_TTL_SECS } else { MISS_TTL_SECS };
        if self.now() - e.fetched >= ttl {
            let _ = fs::remove_file(&p);
            return Lookup::Absent;
        }
        self.touch(&p);
        match e.meta {
            Some(m) => Lookup::Hit(Box::new(m)),
            None => Lookup::Miss,
        }
    }

    pub fn put_meta(&self, q: &Query, meta: Option<&Meta>) {
        let e = Entry { fetched: self.now(), meta: meta.cloned() };
        if let Ok(b) = serde_json::to_vec(&e) {
            if let Err(err) = self.write_atomic(&self.meta_path(q), &b) {
                tracing::debug!("meta cache write failed: {err}");
                return;
            }
            self.evict();
        }
    }

    fn blob_path(&self, key: &str) -> PathBuf {
        self.root.join("art").join(format!("{}.img", hash_key(key)))
    }

    /// Path of a cached blob, touching it as used. Blobs have no TTL; they age out by LRU.
    pub fn get_blob(&self, key: &str) -> Option<PathBuf> {
        let p = self.blob_path(key);
        if p.is_file() {
            self.touch(&p);
            Some(p)
        } else {
            None
        }
    }

    pub fn put_blob(&self, key: &str, bytes: &[u8]) -> Option<PathBuf> {
        let p = self.blob_path(key);
        self.write_atomic(&p, bytes).ok()?;
        self.evict();
        // The new file is the most recently used, so it survives unless it alone exceeds the cap.
        p.is_file().then_some(p)
    }

    /// Total bytes of all cached files.
    pub fn size(&self) -> u64 {
        files(&self.root).iter().map(|f| f.1).sum()
    }

    /// Remove least-recently-used files until the total is within the cap.
    pub fn evict(&self) -> usize {
        let mut all = files(&self.root);
        let mut total: u64 = all.iter().map(|f| f.1).sum();
        if total <= self.cap {
            return 0;
        }
        all.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.0.cmp(&b.0)));
        let mut removed = 0;
        for (path, size, _) in all {
            if total <= self.cap {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total -= size;
                removed += 1;
            }
        }
        removed
    }
}

/// (path, size, mtime secs) of every regular file below `root` (two levels deep at most).
fn files(root: &Path) -> Vec<(PathBuf, u64, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0u8)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() && depth < 2 {
                stack.push((e.path(), depth + 1));
            } else if md.is_file() {
                let m = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                out.push((e.path(), md.len(), m));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::resolver::{Kind, Source};
    use super::super::testutil::*;
    use super::*;

    const T0: i64 = 1_800_000_000;

    fn meta(t: &str) -> Meta {
        Meta { title: t.into(), year: None, description: Some("d".into()), poster_url: None, fanart_url: None, genres: vec![], rating: None, source: Source::Tvmaze }
    }
    fn cache(td: &TempDir, clock: &FakeClock, cap: u64) -> DiskCache {
        DiskCache::new(td.path().to_path_buf(), Box::new(clock.clone()), cap)
    }

    #[test]
    fn hit_lives_thirty_days_and_miss_is_not_requeried_fo_and_key_includes_title_year_and_kind_and_corrupt_entry() {
        // Merged from `hit_lives_thirty_days_and_miss_is_not_requeried_for_three_days` and `key_includes_title_year_and_kind_and_corrupt_entry_is_just_absent`; each runs in its own closure.
        (|| {
        // Merged from `hit_lives_thirty_days` and `miss_is_not_requeried_for_three_days`; each runs in its own closure.
        (|| {
        let (td, clock) = (TempDir::new(), FakeClock::new(T0));
        let c = cache(&td, &clock, u64::MAX);
        let q = Query::new("Columbo", Some(1971), Kind::Show);
        assert_eq!(c.get_meta(&q), Lookup::Absent);
        c.put_meta(&q, Some(&meta("Columbo")));
        clock.advance(29 * 86_400);
        assert!(matches!(c.get_meta(&q), Lookup::Hit(_)));
        clock.advance(31 * 86_400); // the 29-day read refreshed mtime, not `fetched`
        assert_eq!(c.get_meta(&q), Lookup::Absent);
    })();
        (|| {
        let (td, clock) = (TempDir::new(), FakeClock::new(T0));
        let c = cache(&td, &clock, u64::MAX);
        let q = Query::new("Obscure", None, Kind::Show);
        c.put_meta(&q, None);
        clock.advance(2 * 86_400 + 3600);
        assert_eq!(c.get_meta(&q), Lookup::Miss);
        clock.advance(86_400);
        assert_eq!(c.get_meta(&q), Lookup::Absent);
    })();
    })();
        (|| {
        // Merged from `key_includes_title_year_and_kind` and `corrupt_entry_is_just_absent`; each runs in its own closure.
        (|| {
        let (td, clock) = (TempDir::new(), FakeClock::new(T0));
        let c = cache(&td, &clock, u64::MAX);
        c.put_meta(&Query::new("Heat", Some(1995), Kind::Film), Some(&meta("Heat")));
        assert!(matches!(c.get_meta(&Query::new("heat", Some(1995), Kind::Film)), Lookup::Hit(_)), "case-insensitive");
        assert_eq!(c.get_meta(&Query::new("Heat", Some(1996), Kind::Film)), Lookup::Absent, "year changed");
        assert_eq!(c.get_meta(&Query::new("Heat", Some(1995), Kind::Show)), Lookup::Absent, "kind changed");
        assert_eq!(c.get_meta(&Query::new("Heat 2", Some(1995), Kind::Film)), Lookup::Absent, "title changed");
    })();
        (|| {
        let (td, clock) = (TempDir::new(), FakeClock::new(T0));
        let c = cache(&td, &clock, u64::MAX);
        let q = Query::new("X", None, Kind::Show);
        c.put_meta(&q, Some(&meta("X")));
        let p = c.meta_path(&q);
        fs::write(&p, b"not json").unwrap();
        assert_eq!(c.get_meta(&q), Lookup::Absent);
    })();
    })();
    }

    #[test]
    fn eviction_removes_least_recently_used_first_and_eviction_spans_meta_and_art() {
        // Merged from `eviction_removes_least_recently_used_first` and `eviction_spans_meta_and_art`; each runs in its own closure.
        (|| {
        let (td, clock) = (TempDir::new(), FakeClock::new(T0));
        let c = cache(&td, &clock, 2500);
        let blob = vec![7u8; 1000];
        c.put_blob("a", &blob).unwrap();
        clock.advance(10);
        c.put_blob("b", &blob).unwrap();
        clock.advance(10);
        assert!(c.get_blob("a").is_some(), "touch a so b is now the oldest");
        clock.advance(10);
        c.put_blob("c", &blob).unwrap(); // 3000 > 2500: evict one
        assert!(c.size() <= 2500);
        assert!(c.get_blob("b").is_none(), "least recently used goes first");
        assert!(c.get_blob("a").is_some() && c.get_blob("c").is_some());
    })();
        (|| {
        let (td, clock) = (TempDir::new(), FakeClock::new(T0));
        let c = cache(&td, &clock, 1100);
        c.put_blob("img", &vec![1u8; 1000]).unwrap();
        clock.advance(5);
        c.put_meta(&Query::new("Show", None, Kind::Show), Some(&meta("Show")));
        assert!(c.size() <= 1100);
        assert!(c.get_blob("img").is_none(), "old art evicted to make room for newer metadata");
        assert!(matches!(c.get_meta(&Query::new("Show", None, Kind::Show)), Lookup::Hit(_)));
    })();
    }
}
