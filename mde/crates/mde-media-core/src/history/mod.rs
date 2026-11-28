use anyhow::Result;
use rusqlite::{params, Connection};
use std::path::PathBuf;
use std::sync::Mutex;

pub struct History {
    conn: Mutex<Connection>,
}

/// What was played. Stored in the `kind` column (`audio` | `video`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayKind {
    Audio,
    Video,
}

impl PlayKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PlayKind::Audio => "audio",
            PlayKind::Video => "video",
        }
    }
}

fn app_db_path(app_dir: &str) -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(app_dir)
        .join("history.sqlite3")
}

fn db_path() -> PathBuf {
    app_db_path("neighbourhood-music")
}

impl History {
    /// Neighbourhood Music's history DB (path unchanged for existing installs).
    pub fn open() -> Result<Self> {
        Self::open_path(&db_path())
    }

    /// History DB for another app, under `~/.local/share/<app_dir>/history.sqlite3`
    /// (e.g. `"neighbourhood-video"`).
    pub fn open_app(app_dir: &str) -> Result<Self> {
        Self::open_path(&app_db_path(app_dir))
    }

    pub fn open_path(path: &std::path::Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS listens (
                id INTEGER PRIMARY KEY,
                server_id TEXT NOT NULL,
                track_id TEXT NOT NULL,
                title TEXT,
                artist TEXT,
                played_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
        )?;
        // Migration: add `kind` to databases created before the core extraction.
        let has_kind = conn
            .prepare("SELECT 1 FROM pragma_table_info('listens') WHERE name='kind'")?
            .exists([])?;
        if !has_kind {
            conn.execute_batch("ALTER TABLE listens ADD COLUMN kind TEXT NOT NULL DEFAULT 'audio';")?;
        }
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Record a play of any kind. `track_id` is the item id; `artist` is the
    /// secondary line (artist for audio, series/collection for video).
    pub fn record_play(
        &self,
        kind: PlayKind,
        server_id: &str,
        item_id: &str,
        title: &str,
        artist: &str,
    ) -> Result<()> {
        let now = chrono::Utc::now().timestamp();
        self.conn.lock().unwrap().execute(
            "INSERT INTO listens (server_id, track_id, title, artist, played_at, kind) VALUES (?1,?2,?3,?4,?5,?6)",
            params![server_id, item_id, title, artist, now, kind.as_str()],
        )?;
        Ok(())
    }

    /// Recent plays of one kind, newest first: (item_id, title, artist, played_at).
    pub fn recent_kind(
        &self,
        kind: PlayKind,
        server_id: &str,
        limit: usize,
    ) -> Result<Vec<(String, String, String, i64)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT track_id, title, artist, played_at FROM listens WHERE server_id=?1 AND kind=?2 ORDER BY played_at DESC, id DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![server_id, kind.as_str(), limit as i64], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn record_listen(
        &self,
        server_id: &str,
        track_id: &str,
        title: &str,
        artist: &str,
    ) -> Result<()> {
        self.record_play(PlayKind::Audio, server_id, track_id, title, artist)
    }

    pub fn recent(&self, server_id: &str, limit: usize) -> Result<Vec<(String, String, String, i64)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT track_id, title, artist, played_at FROM listens WHERE server_id=?1 ORDER BY played_at DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![server_id, limit as i64], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Option<String> {
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT value FROM settings WHERE key=?1",
                params![key],
                |row| row.get(0),
            )
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_database_migrates_and_kinds_are_separate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.sqlite3");
        // Pre-core schema, no `kind` column.
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE listens (id INTEGER PRIMARY KEY, server_id TEXT NOT NULL, track_id TEXT NOT NULL, title TEXT, artist TEXT, played_at INTEGER NOT NULL);
                 INSERT INTO listens (server_id, track_id, title, artist, played_at) VALUES ('s','t1','Old','A',1);",
            )
            .unwrap();
        }
        let h = History::open_path(&path).unwrap();
        assert_eq!(h.recent_kind(PlayKind::Audio, "s", 10).unwrap().len(), 1, "old rows default to audio");
        h.record_play(PlayKind::Video, "s", "m1", "Movie", "").unwrap();
        h.record_listen("s", "t2", "New", "B").unwrap();
        assert_eq!(h.recent_kind(PlayKind::Video, "s", 10).unwrap().len(), 1);
        assert_eq!(h.recent_kind(PlayKind::Audio, "s", 10).unwrap().len(), 2);
        assert_eq!(h.recent("s", 10).unwrap().len(), 3, "legacy recent() still sees everything");
        // Re-opening an already-migrated DB is a no-op.
        drop(h);
        History::open_path(&path).unwrap();
    }
}
