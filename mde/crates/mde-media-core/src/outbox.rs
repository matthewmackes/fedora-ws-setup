//! The outbox (EPIC-SYNC R-S1): every write to the household's server (a scrobble, a star, a resume point, the play queue) is put
//! on disk first and removed only when the server accepts it, so a server that is down, or an app that is killed mid-way, loses
//! nothing. Entries are sent in the order they were made; a failure backs the retry off and ends the pass (no hammering a server that
//! is down, and an entry that is waiting holds back every later one so the server sees things in the order they happened). An entry can carry a `key`: a newer entry with the same kind and key replaces the older one that has not been sent yet
//! (the last resume point for an episode is the only one worth sending).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Longest wait between tries.
pub const MAX_BACKOFF_SECS: i64 = 3600;
/// First wait after a failure.
pub const FIRST_BACKOFF_SECS: i64 = 15;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    /// What to do: "scrobble", "star", "unstar", "rating", "bookmark", "queue"...
    pub kind: String,
    /// Replaces an unsent entry of the same kind and key, when set.
    pub key: Option<String>,
    pub payload: serde_json::Value,
    pub created: i64,
    pub attempts: u32,
    /// Unix seconds before which it is not tried again.
    pub next_try: i64,
}

/// How a send went.
#[derive(Debug)]
pub enum Sent {
    /// The server has it: remove the entry.
    Done,
    /// Could not reach the server, or it is struggling: keep the entry, wait, and stop this pass.
    Retry(String),
    /// The server will never take this (an item that no longer exists): remove the entry.
    Refused(String),
}

/// What one pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pass {
    pub sent: usize,
    pub refused: usize,
    pub waiting: usize,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    next_id: u64,
    entries: Vec<Entry>,
}

pub struct Outbox {
    path: PathBuf,
    data: Stored,
}

impl Outbox {
    /// Open (or start) the outbox kept in `path`. A damaged file is set aside and a new outbox started: sync must never stop the app.
    pub fn open(path: &Path) -> Self {
        let data = match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_| {
                let _ = std::fs::rename(path, path.with_extension("damaged"));
                Stored::default()
            }),
            Err(_) => Stored::default(),
        };
        Self { path: path.to_path_buf(), data }
    }

    pub fn default_path() -> PathBuf {
        dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("mde").join("sync-outbox.json")
    }

    fn save(&self) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).context("create the outbox folder")?;
        }
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(&self.data)?).context("write the outbox")?;
        std::fs::rename(&tmp, &self.path).context("replace the outbox")?;
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.data.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.entries.is_empty()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.data.entries
    }

    /// Put a write on the queue (on disk before this returns). With a `key`, an unsent entry of the same kind and key is replaced.
    pub fn push(&mut self, kind: &str, key: Option<&str>, payload: serde_json::Value, now: i64) -> Result<u64> {
        if let Some(k) = key {
            self.data.entries.retain(|e| !(e.kind == kind && e.key.as_deref() == Some(k)));
        }
        let id = self.data.next_id;
        self.data.next_id += 1;
        self.data.entries.push(Entry { id, kind: kind.to_string(), key: key.map(str::to_string), payload, created: now, attempts: 0, next_try: 0 });
        self.save()?;
        Ok(id)
    }

    /// Send what is due, oldest first. The first `Retry` ends the pass.
    pub fn drain(&mut self, now: i64, mut send: impl FnMut(&Entry) -> Sent) -> Pass {
        let mut pass = Pass::default();
        let mut i = 0;
        while i < self.data.entries.len() {
            // Strict order: an entry that is waiting holds back everything made after it.
            if self.data.entries[i].next_try > now {
                pass.waiting = self.data.entries.len() - i;
                break;
            }
            match send(&self.data.entries[i]) {
                Sent::Done => {
                    self.data.entries.remove(i);
                    pass.sent += 1;
                }
                Sent::Refused(why) => {
                    tracing::warn!("the server refused a {}: {why}", self.data.entries[i].kind);
                    self.data.entries.remove(i);
                    pass.refused += 1;
                }
                Sent::Retry(why) => {
                    let e = &mut self.data.entries[i];
                    e.attempts += 1;
                    e.next_try = now + backoff_secs(e.attempts);
                    tracing::debug!("will retry a {} ({why}) in {} s", e.kind, e.next_try - now);
                    pass.waiting = self.data.entries.len() - pass.sent - pass.refused;
                    let _ = self.save();
                    return pass;
                }
            }
        }
        let _ = self.save();
        pass
    }
}

/// 15 s, 30 s, 60 s... up to an hour.
pub fn backoff_secs(attempts: u32) -> i64 {
    (FIRST_BACKOFF_SECS << attempts.saturating_sub(1).min(8)).min(MAX_BACKOFF_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn path() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("outbox.json");
        (d, p)
    }

    #[test]
    fn what_is_pushed_is_on_disk_at_once_and_survives_a_restart() {
        let (_d, p) = path();
        let mut o = Outbox::open(&p);
        o.push("star", None, json!({"id": "1"}), 100).unwrap();
        o.push("scrobble", None, json!({"id": "2"}), 101).unwrap();
        drop(o); // the app is killed
        let o = Outbox::open(&p);
        assert_eq!(o.entries().iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(), ["star", "scrobble"]);
    }

    #[test]
    fn a_pass_sends_in_order_removes_what_the_server_took_and_each_item_is_sent_once() {
        let (_d, p) = path();
        let mut o = Outbox::open(&p);
        for n in 0..3 {
            o.push("scrobble", None, json!({"n": n}), 0).unwrap();
        }
        let mut seen = Vec::new();
        let pass = o.drain(10, |e| {
            seen.push(e.payload["n"].as_i64().unwrap());
            Sent::Done
        });
        assert_eq!((seen, pass.sent, o.len()), (vec![0, 1, 2], 3, 0));
        assert!(Outbox::open(&p).is_empty(), "removal is on disk too");
        assert_eq!(o.drain(11, |_| panic!("nothing left to send")), Pass::default());
    }

    #[test]
    fn a_server_that_is_down_keeps_everything_backs_off_and_ends_the_pass_after_the_first_failure() {
        let (_d, p) = path();
        let mut o = Outbox::open(&p);
        for n in 0..3 {
            o.push("star", None, json!({"n": n}), 0).unwrap();
        }
        let mut tries = 0;
        let pass = o.drain(100, |_| {
            tries += 1;
            Sent::Retry("connection refused".into())
        });
        assert_eq!((tries, pass.sent, o.len()), (1, 0, 3), "one try, nothing lost");
        assert_eq!((o.entries()[0].attempts, o.entries()[0].next_try), (1, 100 + 15));
        // Not due yet: the pass does not even try.
        assert_eq!(o.drain(105, |_| panic!("too early")).waiting, 3);
        // Later it is tried again and, once the server is back, everything goes in order.
        let mut order = Vec::new();
        let pass = o.drain(200, |e| {
            order.push(e.payload["n"].as_i64().unwrap());
            Sent::Done
        });
        assert_eq!((order, pass.sent, o.len()), (vec![0, 1, 2], 3, 0));
    }

    #[test]
    fn a_refused_entry_is_dropped_and_the_rest_carry_on() {
        let (_d, p) = path();
        let mut o = Outbox::open(&p);
        o.push("star", None, json!({"id": "gone"}), 0).unwrap();
        o.push("star", None, json!({"id": "ok"}), 0).unwrap();
        let pass = o.drain(1, |e| if e.payload["id"] == "gone" { Sent::Refused("no such song".into()) } else { Sent::Done });
        assert_eq!((pass.refused, pass.sent, o.len()), (1, 1, 0));
    }

    #[test]
    fn a_newer_entry_with_the_same_key_replaces_the_unsent_one() {
        let (_d, p) = path();
        let mut o = Outbox::open(&p);
        o.push("bookmark", Some("ep1"), json!({"position": 100}), 0).unwrap();
        o.push("bookmark", Some("ep2"), json!({"position": 5}), 0).unwrap();
        o.push("bookmark", Some("ep1"), json!({"position": 900}), 1).unwrap();
        o.push("scrobble", Some("ep1"), json!({}), 1).unwrap();
        assert_eq!(o.len(), 3, "only the last resume point for ep1 is kept; another kind with the same key is separate");
        assert_eq!(o.entries().iter().find(|e| e.key.as_deref() == Some("ep1") && e.kind == "bookmark").unwrap().payload["position"], 900);
    }

    #[test]
    fn backoff_doubles_up_to_an_hour_and_a_damaged_file_is_set_aside_not_fatal() {
        assert_eq!([1, 2, 3, 4].map(backoff_secs), [15, 30, 60, 120]);
        assert_eq!(backoff_secs(40), MAX_BACKOFF_SECS);
        let (d, p) = path();
        std::fs::write(&p, "{ not json").unwrap();
        let mut o = Outbox::open(&p);
        assert!(o.is_empty() && d.path().join("outbox.damaged").is_file());
        o.push("star", None, json!({}), 0).unwrap();
        assert_eq!(Outbox::open(&p).len(), 1);
    }
}
