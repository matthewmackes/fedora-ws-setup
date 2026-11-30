//! The history store (W991): a small SQLite ring buffer of readings so cards can draw sparklines. It keeps the
//! last 24 hours of each named series (temperature, lake level, bridge waits, aircraft count) and nothing else; a
//! reading older than that is pruned on every write. Private to this computer. Where the store cannot be opened
//! the app runs without sparklines (R-C3: say nothing rather than invent).

use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};

/// How long a reading is kept.
pub const KEEP_SECS: i64 = 24 * 3600;
/// Two readings of one series closer than this are one reading (the newer replaces the older).
pub const MIN_GAP_SECS: i64 = 60;

pub struct History {
    conn: Connection,
}

pub fn default_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(base.join("neighbourhood-video").join("history.sqlite3"))
}

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS reading (series TEXT NOT NULL, t INTEGER NOT NULL, v REAL NOT NULL, PRIMARY KEY (series, t)) WITHOUT ROWID;";

impl History {
    pub fn open(path: &Path) -> Option<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok()?;
        }
        let conn = Connection::open(path).ok()?;
        conn.execute_batch(SCHEMA).ok()?;
        Some(History { conn })
    }

    /// A store that lives in memory (tests, and the demo scenarios).
    pub fn memory() -> Self {
        let conn = Connection::open_in_memory().expect("an in-memory database");
        conn.execute_batch(SCHEMA).expect("the schema");
        History { conn }
    }

    /// Record one reading. Readings of the same series closer than `MIN_GAP_SECS` keep only the newest, and anything
    /// older than the retention is pruned.
    pub fn record(&self, series: &str, t: i64, v: f64) {
        if !v.is_finite() {
            return;
        }
        let _ = self.conn.execute("DELETE FROM reading WHERE series = ?1 AND t > ?2 AND t < ?3", params![series, t - MIN_GAP_SECS, t + MIN_GAP_SECS]);
        let _ = self.conn.execute("INSERT OR REPLACE INTO reading (series, t, v) VALUES (?1, ?2, ?3)", params![series, t, v]);
        let _ = self.conn.execute("DELETE FROM reading WHERE t < ?1", params![t - KEEP_SECS]);
    }

    /// Fill in readings from before the app started (only the times not already stored).
    pub fn backfill(&self, series: &str, points: &[(i64, f64)]) {
        for (t, v) in points {
            if !v.is_finite() {
                continue;
            }
            let near: i64 = self.conn.query_row("SELECT COUNT(*) FROM reading WHERE series = ?1 AND t > ?2 AND t < ?3", params![series, t - MIN_GAP_SECS, t + MIN_GAP_SECS], |r| r.get(0)).unwrap_or(0);
            if near == 0 {
                let _ = self.conn.execute("INSERT OR IGNORE INTO reading (series, t, v) VALUES (?1, ?2, ?3)", params![series, t, v]);
            }
        }
    }

    /// The readings of a series since `since`, oldest first.
    pub fn series(&self, series: &str, since: i64) -> Vec<(i64, f64)> {
        let Ok(mut st) = self.conn.prepare("SELECT t, v FROM reading WHERE series = ?1 AND t >= ?2 ORDER BY t") else { return vec![] };
        st.query_map(params![series, since], |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    pub fn len(&self, series: &str) -> usize {
        self.conn.query_row("SELECT COUNT(*) FROM reading WHERE series = ?1", params![series], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize
    }
}

/// The series name of a bridge's passenger wait.
pub fn bridge_series(name: &str) -> String {
    format!("bridge:{}", name.to_ascii_lowercase().replace(' ', "-"))
}

/// A series as points for a sparkline: x and y both 0.0 to 1.0 (y up), x spread over `from..to`. A flat series draws
/// on the middle line. Fewer than two readings is no line at all.
pub fn sparkline(points: &[(i64, f64)], from: i64, to: i64) -> Vec<(f64, f64)> {
    if points.len() < 2 || to <= from {
        return vec![];
    }
    let (lo, hi) = points.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
    let span = (to - from) as f64;
    points
        .iter()
        .map(|(t, v)| (((*t - from) as f64 / span).clamp(0.0, 1.0), if hi - lo < 1e-9 { 0.5 } else { (v - lo) / (hi - lo) }))
        .collect()
}

/// Which way a series has moved over its readings: a rise or fall of at least `min_change`, else steady.
pub fn trend(points: &[(i64, f64)], min_change: f64) -> Option<std::cmp::Ordering> {
    let (first, last) = (points.first()?, points.last()?);
    if points.len() < 2 {
        return None;
    }
    let d = last.1 - first.1;
    Some(if d >= min_change { std::cmp::Ordering::Greater } else if d <= -min_change { std::cmp::Ordering::Less } else { std::cmp::Ordering::Equal })
}

/// NWS `observations?limit=N` into (unix time, temperature °F) pairs, oldest first. Readings with no temperature are skipped.
pub fn parse_nws_temperatures(json: &str) -> Vec<(i64, f64)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return vec![] };
    let mut out: Vec<(i64, f64)> = v["features"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    let p = &f["properties"];
                    let t = chrono::DateTime::parse_from_rfc3339(p["timestamp"].as_str()?).ok()?.timestamp();
                    let c = p["temperature"]["value"].as_f64()?;
                    Some((t, c * 9.0 / 5.0 + 32.0))
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|p| p.0);
    out
}

/// CO-OPS `datagetter` (a range of water levels) into (unix time, feet) pairs, oldest first. Times are local, so the
/// caller passes the UTC offset in hours that the request used (`time_zone=gmt` gives 0).
pub fn parse_coops_series(json: &str) -> Vec<(i64, f64)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return vec![] };
    v["data"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    let t = chrono::NaiveDateTime::parse_from_str(r["t"].as_str()?, "%Y-%m-%d %H:%M").ok()?.and_utc().timestamp();
                    let value: f64 = r["v"].as_str()?.parse().ok()?;
                    Some((t, value))
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_come_back_oldest_first_close_ones_merge_and_old_ones_are_pruned() {
        let h = History::memory();
        let now = 1_000_000;
        h.record("temp", now - 7200, 40.0);
        h.record("temp", now - 3600, 42.0);
        h.record("temp", now - 3590, 43.0); // within a minute of the one above: replaces it
        h.record("temp", now, 45.0);
        assert_eq!(h.series("temp", 0), vec![(now - 7200, 40.0), (now - 3590, 43.0), (now, 45.0)]);
        assert_eq!(h.series("temp", now - 3600).len(), 2, "since filters");
        assert!(h.series("other", 0).is_empty());
        h.record("temp", now + KEEP_SECS + 10, 50.0);
        assert_eq!(h.series("temp", 0), vec![(now + KEEP_SECS + 10, 50.0)], "everything older than 24 h is gone");
        h.record("temp", now + KEEP_SECS + 200, f64::NAN);
        assert_eq!(h.len("temp"), 1, "a NaN is never stored");
    }

    #[test]
    fn a_backfill_fills_only_the_gaps_and_the_series_persists_in_a_file() {
        let dir = std::env::temp_dir().join(format!("nv-history-{}", std::process::id()));
        let path = dir.join("h.sqlite3");
        {
            let h = History::open(&path).unwrap();
            h.record("lake", 5000, 1.0);
            h.backfill("lake", &[(1000, 0.5), (4990, 0.9), (2000, 0.7)]);
            assert_eq!(h.series("lake", 0), vec![(1000, 0.5), (2000, 0.7), (5000, 1.0)], "4990 is within a minute of a stored reading");
        }
        let h = History::open(&path).unwrap();
        assert_eq!(h.len("lake"), 3, "readings survive a restart");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_sparkline_is_normalised_flat_means_the_middle_and_one_reading_is_no_line() {
        let s = sparkline(&[(0, 10.0), (50, 20.0), (100, 15.0)], 0, 100);
        assert_eq!(s, vec![(0.0, 0.0), (0.5, 1.0), (1.0, 0.5)]);
        assert_eq!(sparkline(&[(0, 5.0), (10, 5.0)], 0, 10), vec![(0.0, 0.5), (1.0, 0.5)]);
        assert!(sparkline(&[(0, 5.0)], 0, 10).is_empty());
        assert!(sparkline(&[(0, 1.0), (1, 2.0)], 5, 5).is_empty());
        assert_eq!(trend(&[(0, 40.0), (1, 44.0)], 2.0), Some(std::cmp::Ordering::Greater));
        assert_eq!(trend(&[(0, 40.0), (1, 41.0)], 2.0), Some(std::cmp::Ordering::Equal));
        assert_eq!(trend(&[(0, 40.0)], 2.0), None);
        assert_eq!(bridge_series("Peace Bridge"), "bridge:peace-bridge");
    }

    #[test]
    fn nws_and_coops_replies_parse_into_series() {
        let nws = r#"{"features":[{"properties":{"timestamp":"2026-11-29T18:00:00+00:00","temperature":{"value":10.0}}},{"properties":{"timestamp":"2026-11-29T17:00:00+00:00","temperature":{"value":null}}},{"properties":{"timestamp":"2026-11-29T16:00:00+00:00","temperature":{"value":5.0}}}]}"#;
        let t = parse_nws_temperatures(nws);
        assert_eq!(t.len(), 2, "a reading with no temperature is skipped");
        assert!(t[0].0 < t[1].0 && (t[0].1 - 41.0).abs() < 1e-9 && (t[1].1 - 50.0).abs() < 1e-9);
        let co = r#"{"data":[{"t":"2026-11-29 12:00","v":"571.2"},{"t":"2026-11-29 12:06","v":"571.3"},{"t":"bad","v":"1"}]}"#;
        let l = parse_coops_series(co);
        assert_eq!(l.len(), 2);
        assert_eq!(l[1].0 - l[0].0, 360);
    }
}
