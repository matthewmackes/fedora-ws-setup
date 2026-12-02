//! The cache index (W1181): one SQLite file listing every cached object, so the daemon knows what it holds, what it
//! is for, and what may be evicted, without walking the disk. Schema changes are numbered migrations tracked in
//! `PRAGMA user_version`, so an older file upgrades in place and a newer file is refused rather than misread.

use crate::evict::{Class, Item};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

/// The schema this build writes. Raise it only together with a new entry in [`MIGRATIONS`].
pub const SCHEMA_VERSION: i64 = 2;

/// `MIGRATIONS[n]` upgrades a database from version `n` to `n + 1`.
const MIGRATIONS: [&str; 2] = [
    // 0 -> 1: the table.
    "CREATE TABLE items (
        key TEXT PRIMARY KEY,
        server_id TEXT NOT NULL,
        item_id TEXT NOT NULL,
        version TEXT NOT NULL DEFAULT '',
        quality TEXT NOT NULL DEFAULT '',
        path TEXT NOT NULL,
        size INTEGER NOT NULL,
        sha256 TEXT NOT NULL DEFAULT '',
        added_ms INTEGER NOT NULL,
        last_played_ms INTEGER,
        pinned INTEGER NOT NULL DEFAULT 0,
        finished INTEGER NOT NULL DEFAULT 0,
        class INTEGER NOT NULL DEFAULT 0,
        policy TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX items_server ON items(server_id, item_id);",
    // 1 -> 2: items the server no longer has stay until they are unpinned or evicted.
    "ALTER TABLE items ADD COLUMN server_removed INTEGER NOT NULL DEFAULT 0;",
];

#[derive(Debug)]
pub enum IndexError {
    Sql(rusqlite::Error),
    /// The file was written by a newer build.
    TooNew { found: i64, supported: i64 },
}

impl std::fmt::Display for IndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IndexError::Sql(e) => write!(f, "cache index: {e}"),
            IndexError::TooNew { found, supported } => write!(f, "cache index is version {found}, this build understands up to {supported}"),
        }
    }
}

impl std::error::Error for IndexError {}

impl From<rusqlite::Error> for IndexError {
    fn from(e: rusqlite::Error) -> Self {
        IndexError::Sql(e)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub key: String,
    pub server_id: String,
    pub item_id: String,
    /// The server's version of the item when it was fetched (Jellyfin DateModified/ETag, Subsonic `changed`).
    pub version: String,
    pub quality: String,
    pub path: String,
    pub size: u64,
    pub sha256: String,
    pub added_ms: u64,
    pub last_played_ms: Option<u64>,
    pub pinned: bool,
    pub finished: bool,
    pub class: Class,
    pub policy: String,
    pub server_removed: bool,
}

fn class_to_i(c: Class) -> i64 {
    match c {
        Class::Auto => 0,
        Class::Played => 1,
        Class::Recent => 2,
        Class::NextUp => 3,
    }
}

fn class_from_i(i: i64) -> Class {
    match i {
        1 => Class::Played,
        2 => Class::Recent,
        3 => Class::NextUp,
        _ => Class::Auto,
    }
}

pub struct Index {
    db: Connection,
}

impl Index {
    pub fn open(path: &Path) -> Result<Index, IndexError> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Index, IndexError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(db: Connection) -> Result<Index, IndexError> {
        let found: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if found > SCHEMA_VERSION {
            return Err(IndexError::TooNew { found, supported: SCHEMA_VERSION });
        }
        for v in found..SCHEMA_VERSION {
            // One transaction per step, so a crash mid-upgrade leaves the previous version intact.
            let tx = db.unchecked_transaction()?;
            tx.execute_batch(MIGRATIONS[v as usize])?;
            tx.execute_batch(&format!("PRAGMA user_version = {}", v + 1))?;
            tx.commit()?;
        }
        Ok(Index { db })
    }

    pub fn version(&self) -> i64 {
        self.db.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap_or(0)
    }

    pub fn upsert(&self, e: &Entry) -> Result<(), IndexError> {
        self.db.execute(
            "INSERT INTO items (key, server_id, item_id, version, quality, path, size, sha256, added_ms, last_played_ms, pinned, finished, class, policy, server_removed)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)
             ON CONFLICT(key) DO UPDATE SET server_id=?2, item_id=?3, version=?4, quality=?5, path=?6, size=?7, sha256=?8,
               added_ms=?9, last_played_ms=?10, pinned=?11, finished=?12, class=?13, policy=?14, server_removed=?15",
            params![e.key, e.server_id, e.item_id, e.version, e.quality, e.path, e.size as i64, e.sha256, e.added_ms as i64, e.last_played_ms.map(|v| v as i64), e.pinned, e.finished, class_to_i(e.class), e.policy, e.server_removed],
        )?;
        Ok(())
    }

    pub fn get(&self, key: &str) -> Result<Option<Entry>, IndexError> {
        Ok(self.db.query_row("SELECT key,server_id,item_id,version,quality,path,size,sha256,added_ms,last_played_ms,pinned,finished,class,policy,server_removed FROM items WHERE key=?1", [key], row_to_entry).optional()?)
    }

    pub fn all(&self) -> Result<Vec<Entry>, IndexError> {
        let mut st = self.db.prepare("SELECT key,server_id,item_id,version,quality,path,size,sha256,added_ms,last_played_ms,pinned,finished,class,policy,server_removed FROM items ORDER BY key")?;
        let rows = st.query_map([], row_to_entry)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn remove(&self, key: &str) -> Result<bool, IndexError> {
        Ok(self.db.execute("DELETE FROM items WHERE key=?1", [key])? > 0)
    }

    pub fn total_size(&self) -> Result<u64, IndexError> {
        let n: i64 = self.db.query_row("SELECT COALESCE(SUM(size), 0) FROM items", [], |r| r.get(0))?;
        Ok(n as u64)
    }

    pub fn set_pinned(&self, key: &str, pinned: bool) -> Result<bool, IndexError> {
        Ok(self.db.execute("UPDATE items SET pinned=?2 WHERE key=?1", params![key, pinned])? > 0)
    }

    /// Played (or finished) at this time: it moves up the eviction order, a finished item becomes evictable first.
    pub fn mark_played(&self, key: &str, now_ms: u64, finished: bool) -> Result<bool, IndexError> {
        Ok(self.db.execute("UPDATE items SET last_played_ms=?2, finished=?3 WHERE key=?1", params![key, now_ms as i64, finished])? > 0)
    }

    /// The server no longer has this item: keep it only if pinned (the caller evicts the rest).
    pub fn mark_server_removed(&self, server_id: &str, item_id: &str) -> Result<usize, IndexError> {
        Ok(self.db.execute("UPDATE items SET server_removed=1 WHERE server_id=?1 AND item_id=?2", params![server_id, item_id])?)
    }

    /// The eviction view of the index.
    pub fn eviction_items(&self) -> Result<Vec<Item>, IndexError> {
        Ok(self
            .all()?
            .into_iter()
            .map(|e| Item { key: e.key, size: e.size, class: e.class, pinned: e.pinned, finished: e.finished, touched_ms: e.last_played_ms.unwrap_or(e.added_ms) })
            .collect())
    }

    /// Items whose stored version differs from what the server reports now (key -> new version): they need fetching again.
    pub fn stale(&self, server_versions: &[(String, String)]) -> Result<Vec<String>, IndexError> {
        let mut out = Vec::new();
        for (key, version) in server_versions {
            if let Some(e) = self.get(key)? {
                if &e.version != version {
                    out.push(key.clone());
                }
            }
        }
        Ok(out)
    }
}

fn row_to_entry(r: &rusqlite::Row<'_>) -> rusqlite::Result<Entry> {
    Ok(Entry {
        key: r.get(0)?,
        server_id: r.get(1)?,
        item_id: r.get(2)?,
        version: r.get(3)?,
        quality: r.get(4)?,
        path: r.get(5)?,
        size: r.get::<_, i64>(6)? as u64,
        sha256: r.get(7)?,
        added_ms: r.get::<_, i64>(8)? as u64,
        last_played_ms: r.get::<_, Option<i64>>(9)?.map(|v| v as u64),
        pinned: r.get(10)?,
        finished: r.get(11)?,
        class: class_from_i(r.get(12)?),
        policy: r.get(13)?,
        server_removed: r.get(14)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, size: u64) -> Entry {
        Entry { key: key.into(), server_id: "srv1".into(), item_id: format!("i-{key}"), version: "v1".into(), quality: "orig".into(), path: format!("/m/{key}"), size, sha256: "ab".repeat(32), added_ms: 1000, last_played_ms: None, pinned: false, finished: false, class: Class::Auto, policy: "next-up".into(), server_removed: false }
    }

    #[test]
    fn a_new_database_is_migrated_to_the_current_schema() {
        let i = Index::open_in_memory().unwrap();
        assert_eq!(i.version(), SCHEMA_VERSION);
        assert_eq!(MIGRATIONS.len() as i64, SCHEMA_VERSION, "one migration per version");
        assert!(i.all().unwrap().is_empty() && i.total_size().unwrap() == 0);
    }

    #[test]
    fn rows_round_trip_and_upsert_replaces_by_key() {
        let i = Index::open_in_memory().unwrap();
        let mut e = entry("a", 100);
        e.class = Class::NextUp;
        e.last_played_ms = Some(5000);
        e.pinned = true;
        i.upsert(&e).unwrap();
        assert_eq!(i.get("a").unwrap(), Some(e.clone()));
        let mut changed = e.clone();
        changed.size = 250;
        changed.version = "v2".into();
        i.upsert(&changed).unwrap();
        assert_eq!(i.all().unwrap().len(), 1);
        assert_eq!(i.get("a").unwrap().unwrap().size, 250);
        assert_eq!(i.get("nope").unwrap(), None);
    }

    #[test]
    fn totals_pins_played_state_and_removal() {
        let i = Index::open_in_memory().unwrap();
        i.upsert(&entry("a", 100)).unwrap();
        i.upsert(&entry("b", 50)).unwrap();
        assert_eq!(i.total_size().unwrap(), 150);
        assert!(i.set_pinned("a", true).unwrap() && !i.set_pinned("zzz", true).unwrap());
        assert!(i.mark_played("b", 9000, true).unwrap());
        let b = i.get("b").unwrap().unwrap();
        assert_eq!((b.last_played_ms, b.finished), (Some(9000), true));
        assert!(i.remove("a").unwrap() && !i.remove("a").unwrap());
        assert_eq!(i.total_size().unwrap(), 50);
    }

    #[test]
    fn the_eviction_view_uses_played_time_else_added_time_and_keeps_pins() {
        let i = Index::open_in_memory().unwrap();
        i.upsert(&entry("fresh", 10)).unwrap();
        let mut p = entry("played", 20);
        p.last_played_ms = Some(7777);
        p.pinned = true;
        p.finished = true;
        i.upsert(&p).unwrap();
        let v = i.eviction_items().unwrap();
        let fresh = v.iter().find(|x| x.key == "fresh").unwrap();
        let played = v.iter().find(|x| x.key == "played").unwrap();
        assert_eq!((fresh.touched_ms, fresh.pinned), (1000, false));
        assert_eq!((played.touched_ms, played.pinned, played.finished), (7777, true, true));
        // And it really drives the planner.
        let plan = crate::evict::plan(&v, 0);
        assert_eq!(plan.evict, ["fresh"], "the pinned one survives");
    }

    #[test]
    fn stale_finds_items_whose_server_version_changed_and_ignores_unknown_keys() {
        let i = Index::open_in_memory().unwrap();
        i.upsert(&entry("a", 1)).unwrap();
        i.upsert(&entry("b", 1)).unwrap();
        let s = i.stale(&[("a".into(), "v1".into()), ("b".into(), "v2".into()), ("zzz".into(), "v9".into())]).unwrap();
        assert_eq!(s, ["b"]);
    }

    #[test]
    fn server_removed_marks_every_copy_of_that_item() {
        let i = Index::open_in_memory().unwrap();
        let mut a = entry("a", 1);
        a.item_id = "same".into();
        let mut b = entry("b", 1);
        b.item_id = "same".into();
        i.upsert(&a).unwrap();
        i.upsert(&b).unwrap();
        i.upsert(&entry("c", 1)).unwrap();
        assert_eq!(i.mark_server_removed("srv1", "same").unwrap(), 2);
        assert!(i.get("a").unwrap().unwrap().server_removed && !i.get("c").unwrap().unwrap().server_removed);
    }

    #[test]
    fn an_old_file_upgrades_in_place_keeping_its_rows_and_a_newer_one_is_refused() {
        let dir = std::env::temp_dir().join(format!("mediacache-index-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("index.db");
        // A version-1 database (before server_removed existed) with one row.
        {
            let db = Connection::open(&f).unwrap();
            db.execute_batch(MIGRATIONS[0]).unwrap();
            db.execute_batch("PRAGMA user_version = 1").unwrap();
            db.execute("INSERT INTO items (key,server_id,item_id,path,size,added_ms) VALUES ('old','s','i','/p',42,1)", []).unwrap();
        }
        let i = Index::open(&f).unwrap();
        assert_eq!(i.version(), SCHEMA_VERSION);
        let old = i.get("old").unwrap().unwrap();
        assert_eq!((old.size, old.server_removed), (42, false), "the old row survived with the new column defaulted");
        drop(i);
        {
            let db = Connection::open(&f).unwrap();
            db.execute_batch("PRAGMA user_version = 99").unwrap();
        }
        match Index::open(&f) {
            Err(IndexError::TooNew { found: 99, supported }) => assert_eq!(supported, SCHEMA_VERSION),
            other => panic!("{:?}", other.map(|_| ())),
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
