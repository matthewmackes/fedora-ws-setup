//! The shared metadata store (EPIC-SYNC S108, rule R-S3 "fetch once"): bios, found artwork addresses, chapters, lyrics and
//! YouTube matches are kept in one SQLite file keyed by what they are for, so a lookup done once is not done again, on this
//! device or (when the file is on a shared folder) on another.
//!
//! An entry is `(kind, key) -> JSON text` with the time it was stored. Entries can expire (a bio may be refreshed after a month;
//! a chapter list never changes), and a failed lookup is remembered for a while too, so a dead link is not retried every minute.

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};

pub struct Store {
    db: Connection,
}

/// A remembered failed lookup is kept this long before it is tried again.
pub const MISS_SECS: i64 = 6 * 3600;

impl Store {
    pub fn default_path() -> PathBuf {
        dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("mde").join("metadata.db")
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        let db = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
        // Several apps may share the file: wait for each other rather than fail.
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS meta (kind TEXT NOT NULL, key TEXT NOT NULL, value TEXT, stored INTEGER NOT NULL, PRIMARY KEY (kind, key));")?;
        Ok(Self { db })
    }

    pub fn in_memory() -> Result<Self> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE meta (kind TEXT NOT NULL, key TEXT NOT NULL, value TEXT, stored INTEGER NOT NULL, PRIMARY KEY (kind, key));")?;
        Ok(Self { db })
    }

    /// What is stored: `Some(Some(json))` a value, `Some(None)` a remembered miss, `None` nothing. Entries older than `max_age_secs`
    /// (when given) count as nothing.
    pub fn get(&self, kind: &str, key: &str, now: i64, max_age_secs: Option<i64>) -> Result<Option<Option<String>>> {
        let row: Option<(Option<String>, i64)> = self.db.query_row("SELECT value, stored FROM meta WHERE kind = ?1 AND key = ?2", params![kind, key], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        Ok(row.and_then(|(value, stored)| {
            let limit = if value.is_none() { Some(MISS_SECS) } else { max_age_secs };
            (limit.map_or(true, |l| now - stored <= l)).then_some(value)
        }))
    }

    pub fn put(&self, kind: &str, key: &str, value: &str, now: i64) -> Result<()> {
        self.db.execute("INSERT INTO meta (kind, key, value, stored) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(kind, key) DO UPDATE SET value = ?3, stored = ?4", params![kind, key, value, now])?;
        Ok(())
    }

    /// Remember that a lookup found nothing (or failed).
    pub fn put_miss(&self, kind: &str, key: &str, now: i64) -> Result<()> {
        self.db.execute("INSERT INTO meta (kind, key, value, stored) VALUES (?1, ?2, NULL, ?3) ON CONFLICT(kind, key) DO UPDATE SET value = NULL, stored = ?3", params![kind, key, now])?;
        Ok(())
    }

    /// The stored value, or run `fetch` once and keep what it returns. `Ok(None)` from `fetch` is remembered as a miss.
    pub fn get_or_fetch(&self, kind: &str, key: &str, now: i64, max_age_secs: Option<i64>, fetch: impl FnOnce() -> Result<Option<String>>) -> Result<Option<String>> {
        if let Some(hit) = self.get(kind, key, now, max_age_secs)? {
            return Ok(hit);
        }
        match fetch() {
            Ok(Some(v)) => {
                self.put(kind, key, &v, now)?;
                Ok(Some(v))
            }
            Ok(None) => {
                self.put_miss(kind, key, now)?;
                Ok(None)
            }
            Err(e) => {
                self.put_miss(kind, key, now)?;
                Err(e)
            }
        }
    }

    /// Every stored value of one kind: `(key, value)`; remembered misses are left out.
    pub fn all(&self, kind: &str) -> Result<Vec<(String, String)>> {
        let mut stmt = self.db.prepare("SELECT key, value FROM meta WHERE kind = ?1 AND value IS NOT NULL ORDER BY key")?;
        let rows = stmt.query_map(params![kind], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn count(&self, kind: &str) -> Result<usize> {
        Ok(self.db.query_row("SELECT COUNT(*) FROM meta WHERE kind = ?1 AND value IS NOT NULL", params![kind], |r| r.get::<_, i64>(0))? as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_lookup_is_done_once_and_then_read_back() {
        let s = Store::in_memory().unwrap();
        let calls = Cell::new(0);
        let fetch = || {
            calls.set(calls.get() + 1);
            Ok(Some("{\"bio\":\"x\"}".to_string()))
        };
        assert_eq!(s.get_or_fetch("bio", "artist:1", 100, None, fetch).unwrap().as_deref(), Some("{\"bio\":\"x\"}"));
        assert_eq!(s.get_or_fetch("bio", "artist:1", 200, None, || panic!("fetched twice")).unwrap().as_deref(), Some("{\"bio\":\"x\"}"));
        assert_eq!((calls.get(), s.count("bio").unwrap(), s.count("lyrics").unwrap()), (1, 1, 0));
    }

    #[test]
    fn all_lists_a_kind_without_misses() {
        let s = Store::in_memory().unwrap();
        s.put("played", "b", "1", 0).unwrap();
        s.put("played", "a", "0", 0).unwrap();
        s.put_miss("played", "c", 0).unwrap();
        s.put("other", "z", "1", 0).unwrap();
        assert_eq!(s.all("played").unwrap(), [("a".to_string(), "0".to_string()), ("b".to_string(), "1".to_string())]);
    }

    #[test]
    fn entries_can_expire_and_are_then_fetched_again() {
        let s = Store::in_memory().unwrap();
        s.put("bio", "a", "old", 0).unwrap();
        assert_eq!(s.get("bio", "a", 100, Some(200)).unwrap(), Some(Some("old".into())));
        assert_eq!(s.get("bio", "a", 1000, Some(200)).unwrap(), None, "too old");
        assert_eq!(s.get_or_fetch("bio", "a", 1000, Some(200), || Ok(Some("new".into()))).unwrap().as_deref(), Some("new"));
        assert_eq!(s.get("bio", "a", 1001, None).unwrap(), Some(Some("new".into())));
    }

    #[test]
    fn a_miss_or_failure_is_remembered_for_a_while_not_retried_at_once() {
        let s = Store::in_memory().unwrap();
        assert_eq!(s.get_or_fetch("art", "x", 0, None, || Ok(None)).unwrap(), None);
        assert_eq!(s.get_or_fetch("art", "x", 60, None, || panic!("retried")).unwrap(), None);
        assert!(s.get_or_fetch("art", "x", MISS_SECS + 1, None, || Ok(Some("found".into()))).unwrap().is_some(), "tried again after a while");
        assert!(s.get_or_fetch("art", "y", 0, None, || anyhow::bail!("offline")).is_err());
        assert_eq!(s.get("art", "y", 10, None).unwrap(), Some(None), "the failure is remembered too");
    }

    #[test]
    fn the_file_is_shared_between_connections() {
        let dir = std::env::temp_dir().join(format!("mde-meta-{}", std::process::id()));
        let path = dir.join("m.db");
        Store::open(&path).unwrap().put("chapters", "ep:9", "[1,2]", 5).unwrap();
        assert_eq!(Store::open(&path).unwrap().get("chapters", "ep:9", 6, None).unwrap(), Some(Some("[1,2]".into())));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
