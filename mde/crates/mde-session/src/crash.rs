//! Crash counter for the MDE TV session (W1133). The host (`mde-tv`) is restarted by the session when it
//! exits; if it keeps dying, the box should stop restarting into the same failure and offer the safe-mode
//! screen (W1193): reset config, roll back the last update, open diagnostics.
//!
//! Each exit is a timestamp in `crashes.log` (one number per line). [`CrashLog::record`] keeps only the
//! last [`WINDOW_SECS`] and says how many are left; [`THRESHOLD`] exits inside the window set the
//! `tv-safe-mode` flag that W1193 reads. A long stable run clears the log. Pure file logic with the clock
//! passed in, so it is tested without waiting.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Exits older than this no longer count.
pub const WINDOW_SECS: u64 = 600;
/// This many exits inside the window mean the host is crash-looping.
pub const THRESHOLD: usize = 3;
pub const LOG_FILE: &str = "crashes.log";
pub const FLAG_FILE: &str = "tv-safe-mode";

/// `~/.local/state/mde`
pub fn state_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state/mde"))
}

pub struct CrashLog {
    dir: PathBuf,
}

impl CrashLog {
    pub fn new(dir: &Path) -> Self {
        Self { dir: dir.to_path_buf() }
    }

    fn log_path(&self) -> PathBuf {
        self.dir.join(LOG_FILE)
    }

    pub fn flag_path(&self) -> PathBuf {
        self.dir.join(FLAG_FILE)
    }

    /// Timestamps still inside the window at `now`. A missing or damaged file is an empty history.
    fn recent(&self, now: u64) -> Vec<u64> {
        let text = fs::read_to_string(self.log_path()).unwrap_or_default();
        text.lines()
            .filter_map(|l| l.trim().parse::<u64>().ok())
            .filter(|t| *t <= now && now - *t <= WINDOW_SECS)
            .collect()
    }

    pub fn count(&self, now: u64) -> usize {
        self.recent(now).len()
    }

    /// Note one exit at `now`. Returns how many exits are inside the window (this one included); on reaching
    /// [`THRESHOLD`] the safe-mode flag is written.
    pub fn record(&self, now: u64) -> io::Result<usize> {
        let mut times = self.recent(now);
        times.push(now);
        fs::create_dir_all(&self.dir)?;
        let body: String = times.iter().map(|t| format!("{t}\n")).collect();
        let tmp = self.log_path().with_extension("log.tmp");
        fs::write(&tmp, body)?;
        fs::rename(&tmp, self.log_path())?;
        if times.len() >= THRESHOLD {
            fs::write(self.flag_path(), format!("{now}\n{} exits in {WINDOW_SECS}s\n", times.len()))?;
        }
        Ok(times.len())
    }

    pub fn safe_mode_due(&self) -> bool {
        self.flag_path().exists()
    }

    /// The host ran long enough to be called stable: forget the exits. The flag is left for the safe-mode
    /// screen to consume (W1193); only that screen removes it.
    pub fn clear(&self) {
        let _ = fs::remove_file(self.log_path());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mde-crash-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn one_or_two_exits_do_not_trip_safe_mode_and_the_third_does() {
        let d = dir("three");
        let log = CrashLog::new(&d);
        assert_eq!(log.record(1000).unwrap(), 1);
        assert_eq!(log.record(1100).unwrap(), 2);
        assert!(!log.safe_mode_due());
        assert_eq!(log.record(1200).unwrap(), 3);
        assert!(log.safe_mode_due());
        let flag = fs::read_to_string(log.flag_path()).unwrap();
        assert!(flag.starts_with("1200\n") && flag.contains("3 exits"));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn exits_outside_the_window_are_forgotten() {
        let d = dir("window");
        let log = CrashLog::new(&d);
        log.record(1000).unwrap();
        log.record(1100).unwrap();
        // 700 s later both are older than the 600 s window: this is the first again.
        assert_eq!(log.record(1800).unwrap(), 1);
        assert_eq!(log.count(1800), 1);
        assert!(!log.safe_mode_due());
        // Exactly at the edge still counts, one second past does not.
        assert_eq!(log.count(1800 + WINDOW_SECS), 1);
        assert_eq!(log.count(1800 + WINDOW_SECS + 1), 0);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_stable_run_clears_the_log_but_not_the_flag() {
        let d = dir("clear");
        let log = CrashLog::new(&d);
        for t in [10, 20, 30] {
            log.record(t).unwrap();
        }
        assert!(log.safe_mode_due());
        log.clear();
        assert_eq!(log.count(40), 0);
        assert!(log.safe_mode_due(), "only the safe-mode screen removes the flag");
        assert_eq!(log.record(50).unwrap(), 1, "counting starts over");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_damaged_or_future_log_is_an_empty_history_not_a_crash() {
        let d = dir("damaged");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join(LOG_FILE), "garbage\n\n99999999999\n-5\n").unwrap();
        let log = CrashLog::new(&d);
        assert_eq!(log.count(1000), 0, "unparsable and future entries are ignored");
        assert_eq!(log.record(1000).unwrap(), 1);
        let _ = fs::remove_dir_all(d);
    }
}
