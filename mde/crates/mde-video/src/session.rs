//! W733: resume points, watched threshold and an offline-safe progress queue.

use crate::model::{Item, PlayMethod};
use anyhow::Result;
use rusqlite::{params, Connection};
use std::path::Path;

/// Fraction of runtime at which an item counts as watched.
pub const WATCHED_FRACTION: f64 = 0.90;
/// Below this fraction a resume point is ignored (accidental starts).
pub const MIN_RESUME_FRACTION: f64 = 0.02;
/// Seconds between progress reports while playing.
pub const REPORT_INTERVAL_SECS: u64 = 10;

/// Watched once past 90%, or once the credits segment has started.
pub fn is_watched(position_secs: f64, runtime_secs: f64, credits_start: Option<f64>) -> bool {
    if runtime_secs <= 0.0 {
        return false;
    }
    position_secs / runtime_secs >= WATCHED_FRACTION || credits_start.is_some_and(|c| c > 0.0 && position_secs >= c)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Resume {
    /// Play from the start, no prompt.
    FromStart,
    /// Ask "Resume from <secs> / Start over".
    Prompt(u64),
}

pub fn resume_decision(item: &Item) -> Resume {
    match (item.runtime_secs, item.resume_secs) {
        (Some(rt), pos) if rt > 0 && pos > 0 => {
            let f = pos as f64 / rt as f64;
            if (MIN_RESUME_FRACTION..WATCHED_FRACTION).contains(&f) {
                Resume::Prompt(pos)
            } else {
                Resume::FromStart
            }
        }
        _ => Resume::FromStart,
    }
}

/// Whether a progress report is due. Forced on pause/seek.
pub fn should_report(last_report_secs: Option<u64>, now_secs: u64, force: bool) -> bool {
    force || last_report_secs.map_or(true, |l| now_secs.saturating_sub(l) >= REPORT_INTERVAL_SECS)
}

/// Silent-stall detector: the pipeline says it is playing but the position has not moved.
/// `last_progress_ms` is when the position last advanced; `buffering` and `paused` excuse a stall.
pub fn is_stalled(playing: bool, buffering: bool, last_progress_ms: i64, now_ms: i64, limit_ms: i64) -> bool {
    playing && !buffering && now_ms - last_progress_ms > limit_ms
}

/// "1:02:03" / "42:10".
pub fn format_clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

// ---------------------------------------------------------------- offline queue

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportKind {
    Start,
    Progress,
    Stop,
}

impl ReportKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Progress => "progress",
            Self::Stop => "stop",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "start" => Self::Start,
            "progress" => Self::Progress,
            "stop" => Self::Stop,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PendingReport {
    pub id: i64,
    pub server: String,
    pub item_id: String,
    pub media_source_id: String,
    pub play_session_id: String,
    pub method: PlayMethod,
    pub kind: ReportKind,
    pub position_secs: u64,
    pub paused: bool,
    pub at: i64,
}

/// SQLite-backed queue: reports made while the server is unreachable replay in order on reconnect.
pub struct OfflineQueue {
    conn: Connection,
}

impl OfflineQueue {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS pending (
                id INTEGER PRIMARY KEY, server TEXT NOT NULL, item_id TEXT NOT NULL,
                media_source_id TEXT NOT NULL, play_session_id TEXT NOT NULL, method TEXT NOT NULL,
                kind TEXT NOT NULL, position_secs INTEGER NOT NULL, paused INTEGER NOT NULL, at INTEGER NOT NULL
            );",
        )?;
        Ok(Self { conn })
    }

    /// Queue a report. Older `progress` rows for the same play session are dropped:
    /// only the latest position matters, and a long offline stretch must not grow the table.
    pub fn push(&self, r: &PendingReport) -> Result<()> {
        if r.kind == ReportKind::Progress {
            self.conn.execute(
                "DELETE FROM pending WHERE server=?1 AND play_session_id=?2 AND kind='progress'",
                params![r.server, r.play_session_id],
            )?;
        }
        self.conn.execute(
            "INSERT INTO pending (server,item_id,media_source_id,play_session_id,method,kind,position_secs,paused,at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![r.server, r.item_id, r.media_source_id, r.play_session_id, r.method.jellyfin_name(), r.kind.as_str(), r.position_secs as i64, r.paused as i64, r.at],
        )?;
        Ok(())
    }

    /// Oldest first, which is the order the server must see them.
    pub fn pending(&self, server: &str) -> Result<Vec<PendingReport>> {
        let mut st = self.conn.prepare(
            "SELECT id,server,item_id,media_source_id,play_session_id,method,kind,position_secs,paused,at
             FROM pending WHERE server=?1 ORDER BY at ASC, id ASC",
        )?;
        let rows = st.query_map(params![server], |r| {
            let method = match r.get::<_, String>(5)?.as_str() {
                "DirectStream" => PlayMethod::DirectStream,
                "Transcode" => PlayMethod::Transcode,
                _ => PlayMethod::DirectPlay,
            };
            Ok(PendingReport {
                id: r.get(0)?,
                server: r.get(1)?,
                item_id: r.get(2)?,
                media_source_id: r.get(3)?,
                play_session_id: r.get(4)?,
                method,
                kind: ReportKind::parse(&r.get::<_, String>(6)?).unwrap_or(ReportKind::Progress),
                position_secs: r.get::<_, i64>(7)?.max(0) as u64,
                paused: r.get::<_, i64>(8)? != 0,
                at: r.get(9)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn remove(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM pending WHERE id=?1", params![id])?;
        Ok(())
    }

    /// Replay in order through `send`. Stops at the first failure and keeps the rest
    /// (the server is still down); returns how many were delivered.
    pub fn replay<F: FnMut(&PendingReport) -> Result<()>>(&self, server: &str, mut send: F) -> Result<usize> {
        let mut sent = 0;
        for r in self.pending(server)? {
            if send(&r).is_err() {
                break;
            }
            self.remove(r.id)?;
            sent += 1;
        }
        Ok(sent)
    }

    pub fn len(&self) -> usize {
        self.conn.query_row("SELECT COUNT(*) FROM pending", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Automatic retries after a network error, then the error page.
pub const MAX_NET_RETRIES: u32 = 3;

/// Wait before retry number `attempt` (0-based): 1, 2, 4 … seconds, never more than 60.
pub fn retry_delay_secs(attempt: u32) -> u64 {
    (1u64 << attempt.min(6)).min(60)
}

/// Does a GStreamer/HTTP error message look like a lost connection (worth retrying) rather than a
/// codec or container problem (where retrying the same stream cannot help)?
pub fn is_network_error(msg: &str) -> bool {
    let m = msg.to_lowercase();
    ["could not read from resource", "connection", "timed out", "timeout", "unreachable", "reset by peer", "broken pipe", "http 5", "502", "503", "504", "temporarily", "resource not found", "could not resolve", "stalled"]
        .iter()
        .any(|k| m.contains(k))
}

#[cfg(test)]
mod tests {
    #[test]
    fn retries_back_off_and_only_for_network_errors() {
        assert_eq!((0..8).map(super::retry_delay_secs).collect::<Vec<_>>(), vec![1, 2, 4, 8, 16, 32, 60, 60]);
        for e in ["Could not read from resource.", "Connection reset by peer", "HTTP 503 Service Unavailable", "no video frames were produced (stalled)", "Timed out"] {
            assert!(super::is_network_error(e), "{e}");
        }
        for e in ["Your GStreamer installation is missing a plug-in", "Internal data stream error", "Unsupported codec"] {
            assert!(!super::is_network_error(e), "{e}");
        }
    }

    use super::*;

    fn rep(kind: ReportKind, pos: u64, at: i64) -> PendingReport {
        PendingReport {
            id: 0, server: "s".into(), item_id: "i".into(), media_source_id: "m".into(), play_session_id: "p".into(),
            method: PlayMethod::DirectPlay, kind, position_secs: pos, paused: false, at,
        }
    }

    #[test]
    fn watched_threshold_and_credits_and_resume_prompts_only_in_the_meaningful_range() {
        // Merged from `watched_threshold_and_credits` and `resume_prompts_only_in_the_meaningful_range`; each runs in its own closure.
        (|| {
        assert!(!is_watched(100.0, 1000.0, None));
        assert!(is_watched(900.0, 1000.0, None));
        assert!(is_watched(700.0, 1000.0, Some(650.0)), "credits reached counts as watched");
        assert!(!is_watched(600.0, 1000.0, Some(650.0)));
        assert!(!is_watched(5.0, 0.0, None), "unknown runtime is never 'watched'");
    })();
        (|| {
        let mk = |rt, pos| Item { runtime_secs: Some(rt), resume_secs: pos, ..Default::default() };
        assert_eq!(resume_decision(&mk(1000, 0)), Resume::FromStart);
        assert_eq!(resume_decision(&mk(1000, 10)), Resume::FromStart, "1% is an accidental start");
        assert_eq!(resume_decision(&mk(1000, 500)), Resume::Prompt(500));
        assert_eq!(resume_decision(&mk(1000, 950)), Resume::FromStart, "nearly finished: start over");
        assert_eq!(resume_decision(&Item::default()), Resume::FromStart);
    })();
    }

    #[test]
    fn report_cadence_and_stall_detection_excuses_buffering_and_pause() {
        // Merged from `report_cadence` and `stall_detection_excuses_buffering_and_pause`; each runs in its own closure.
        (|| {
        assert!(should_report(None, 0, false));
        assert!(!should_report(Some(100), 105, false));
        assert!(should_report(Some(100), 110, false));
        assert!(should_report(Some(100), 101, true), "pause/seek force a report");
    })();
        (|| {
        assert!(is_stalled(true, false, 0, 11_000, 10_000), "playing, no progress for 11 s");
        assert!(!is_stalled(true, false, 0, 9_000, 10_000), "not yet");
        assert!(!is_stalled(true, true, 0, 60_000, 10_000), "buffering is allowed to take time");
        assert!(!is_stalled(false, false, 0, 60_000, 10_000), "paused is not a stall");
    })();
    }

    #[test]
    fn clock_format_and_queue_keeps_only_latest_progress_and_replays_in_order() {
        // Merged from `clock_format` and `queue_keeps_only_latest_progress_and_replays_in_order`; each runs in its own closure.
        (|| {
        assert_eq!(format_clock(65), "1:05");
        assert_eq!(format_clock(2530), "42:10");
        assert_eq!(format_clock(3723), "1:02:03");
    })();
        (|| {
        let q = OfflineQueue::in_memory().unwrap();
        q.push(&rep(ReportKind::Start, 0, 1)).unwrap();
        for (i, pos) in [10, 20, 30, 40].into_iter().enumerate() {
            q.push(&rep(ReportKind::Progress, pos, 2 + i as i64)).unwrap();
        }
        q.push(&rep(ReportKind::Stop, 45, 9)).unwrap();
        assert_eq!(q.len(), 3, "start + latest progress + stop");
        let mut seen = vec![];
        let n = q.replay("s", |r| { seen.push((r.kind, r.position_secs)); Ok(()) }).unwrap();
        assert_eq!(n, 3);
        assert_eq!(seen, vec![(ReportKind::Start, 0), (ReportKind::Progress, 40), (ReportKind::Stop, 45)]);
        assert!(q.is_empty());
    })();
    }

    #[test]
    fn replay_stops_at_first_failure_and_keeps_the_rest_and_queues_are_per_server_and_survive_reopen() {
        // Merged from `replay_stops_at_first_failure_and_keeps_the_rest` and `queues_are_per_server_and_survive_reopen`; each runs in its own closure.
        (|| {
        let q = OfflineQueue::in_memory().unwrap();
        q.push(&rep(ReportKind::Start, 0, 1)).unwrap();
        q.push(&rep(ReportKind::Stop, 50, 2)).unwrap();
        let mut calls = 0;
        let n = q.replay("s", |_| { calls += 1; if calls == 2 { anyhow::bail!("down") } else { Ok(()) } }).unwrap();
        assert_eq!(n, 1);
        assert_eq!(q.len(), 1, "the undelivered stop is still queued");
        assert_eq!(q.pending("s").unwrap()[0].kind, ReportKind::Stop);
    })();
        (|| {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("q.db");
        {
            let q = OfflineQueue::open(&p).unwrap();
            q.push(&rep(ReportKind::Stop, 5, 1)).unwrap();
            q.push(&PendingReport { server: "other".into(), ..rep(ReportKind::Stop, 6, 2) }).unwrap();
        }
        let q = OfflineQueue::open(&p).unwrap();
        assert_eq!(q.pending("s").unwrap().len(), 1);
        assert_eq!(q.pending("other").unwrap()[0].position_secs, 6);
    })();
    }
}
