//! The caching queue (EPIC-CACHE C2): what is to be recorded or downloaded, in what order, how far each job has got, and what to
//! delete when the disk budget is full. UI-free and clock-free (callers pass the time), so it is all unit-tested. The queue is kept
//! as one JSON file and rewritten atomically after every change.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// At most this many jobs run together (owner, Q16).
pub const MAX_PARALLEL: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// A programme recorded from a live channel.
    Live,
    Youtube,
    /// A film or episode from a streaming catalogue.
    OnDemand,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Queued,
    Running,
    Paused,
    Done,
    Failed(String),
    Cancelled,
}

impl State {
    pub fn finished(&self) -> bool {
        matches!(self, State::Done | State::Failed(_) | State::Cancelled)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    pub kind: Kind,
    pub title: String,
    /// What is fetched (a stream or video address); two jobs never share one.
    pub source: String,
    /// The channel it came from, for a recording.
    #[serde(default)]
    pub channel: Option<String>,
    pub state: State,
    #[serde(default)]
    pub bytes_done: u64,
    #[serde(default)]
    pub bytes_total: Option<u64>,
    #[serde(default)]
    pub speed_bps: u64,
    /// A recording that begins at this time (unix seconds) and ends at `end_at`; the length is worked out when it starts.
    #[serde(default)]
    pub start_at: Option<i64>,
    #[serde(default)]
    pub end_at: Option<i64>,
    /// A recording's length in seconds (a live stream has no end of its own).
    #[serde(default)]
    pub duration_secs: Option<u64>,
    /// Jumps the queue ("now").
    #[serde(default)]
    pub priority: bool,
    pub added: i64,
    #[serde(default)]
    pub finished_at: Option<i64>,
    /// Where the saved file is, once there is one.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub watched: bool,
    /// Copied to Jellyfin by the viewer's "Archive" press.
    #[serde(default)]
    pub archived: bool,
    /// Marked keep: never deleted to make room.
    #[serde(default)]
    pub keep: bool,
}

impl Job {
    pub fn percent(&self) -> Option<u8> {
        self.bytes_total.filter(|t| *t > 0).map(|t| ((self.bytes_done.min(t) * 100) / t) as u8)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Queue {
    jobs: Vec<Job>,
    next_id: u64,
}

impl Queue {
    pub fn default_path() -> PathBuf {
        dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("mde").join("cache-queue.json")
    }

    /// Load the queue; a missing or damaged file is an empty queue. A job that was running when the app stopped goes back to queued.
    pub fn load(path: &Path) -> Self {
        let mut q: Queue = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        for j in &mut q.jobs {
            if j.state == State::Running {
                j.state = State::Queued;
                j.speed_bps = 0;
            }
        }
        q
    }

    pub fn save(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("json.tmp");
        if serde_json::to_string(self).ok().and_then(|j| std::fs::write(&tmp, j).ok()).is_some() {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    pub fn get(&self, id: u64) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }

    /// Queue something. The same source is never queued twice while its earlier job is not finished or failed;
    /// returns the id of the job that covers it.
    pub fn add(&mut self, kind: Kind, title: &str, source: &str, channel: Option<&str>, now: i64) -> u64 {
        if let Some(j) = self.jobs.iter().find(|j| j.source == source && !matches!(j.state, State::Cancelled | State::Failed(_))) {
            return j.id;
        }
        self.next_id += 1;
        let id = self.next_id;
        self.jobs.push(Job { id, kind, title: title.into(), source: source.into(), channel: channel.map(str::to_string), state: State::Queued, bytes_done: 0, bytes_total: None, speed_bps: 0, priority: false, start_at: None, end_at: None, duration_secs: None, added: now, finished_at: None, path: None, watched: false, archived: false, keep: false });
        id
    }

    /// Schedule a programme recording between two times; it starts when its time comes. The same channel address at the same start
    /// time is the same recording (one address serves every programme on a channel, so the start time is part of the identity).
    pub fn add_scheduled(&mut self, title: &str, source: &str, channel: &str, start: i64, end: i64, now: i64) -> u64 {
        if let Some(j) = self.jobs.iter().find(|j| j.source == source && j.start_at == Some(start) && !matches!(j.state, State::Cancelled | State::Failed(_))) {
            return j.id;
        }
        self.next_id += 1;
        let id = self.next_id;
        self.jobs.push(Job { id, kind: Kind::Live, title: title.into(), source: source.into(), channel: Some(channel.to_string()), state: State::Queued, bytes_done: 0, bytes_total: None, speed_bps: 0, priority: false, start_at: Some(start), end_at: Some(end), duration_secs: None, added: now, finished_at: None, path: None, watched: false, archived: false, keep: false });
        id
    }

    /// How many recordings are scheduled and have not started.
    pub fn scheduled_waiting(&self) -> usize {
        self.jobs.iter().filter(|j| j.state == State::Queued && j.start_at.is_some()).count()
    }

    /// A scheduled recording whose end has passed without ever starting did not happen: say so.
    pub fn expire_missed(&mut self, now: i64) {
        let ids: Vec<u64> = self.jobs.iter().filter(|j| j.state == State::Queued && j.end_at.is_some_and(|e| e <= now)).map(|j| j.id).collect();
        for id in ids {
            self.fail(id, "the programme ended before it could be recorded", now);
        }
    }

    /// Queue a recording of `secs` seconds.
    pub fn add_timed(&mut self, kind: Kind, title: &str, source: &str, channel: Option<&str>, secs: u64, now: i64) -> u64 {
        let id = self.add(kind, title, source, channel, now);
        if let Some(j) = self.get_mut(id) {
            j.duration_secs = Some(secs);
        }
        id
    }

    /// The jobs to start now: priority first, then in the order added, only as many as there are free places.
    pub fn runnable(&self, parallel: usize, now: i64) -> Vec<u64> {
        let running = self.jobs.iter().filter(|j| j.state == State::Running).count();
        let free = parallel.min(MAX_PARALLEL).saturating_sub(running);
        let mut waiting: Vec<&Job> = self.jobs.iter().filter(|j| j.state == State::Queued && j.start_at.map_or(true, |s| s <= now) && j.end_at.map_or(true, |e| e > now)).collect();
        waiting.sort_by_key(|j| (!j.priority, j.added, j.id));
        waiting.into_iter().take(free).map(|j| j.id).collect()
    }

    pub fn start(&mut self, id: u64) {
        if let Some(j) = self.get_mut(id).filter(|j| j.state == State::Queued) {
            j.state = State::Running;
        }
    }

    pub fn progress(&mut self, id: u64, done: u64, total: Option<u64>, speed_bps: u64) {
        if let Some(j) = self.get_mut(id) {
            j.bytes_done = done;
            if total.is_some() {
                j.bytes_total = total;
            }
            j.speed_bps = speed_bps;
        }
    }

    pub fn finish(&mut self, id: u64, path: &str, now: i64) {
        if let Some(j) = self.get_mut(id) {
            j.state = State::Done;
            j.path = Some(path.into());
            j.speed_bps = 0;
            j.finished_at = Some(now);
            if let Some(t) = j.bytes_total {
                j.bytes_done = t;
            }
        }
    }

    pub fn fail(&mut self, id: u64, why: &str, now: i64) {
        if let Some(j) = self.get_mut(id) {
            j.state = State::Failed(why.into());
            j.speed_bps = 0;
            j.finished_at = Some(now);
        }
    }

    pub fn pause(&mut self, id: u64) {
        if let Some(j) = self.get_mut(id).filter(|j| matches!(j.state, State::Queued | State::Running)) {
            j.state = State::Paused;
            j.speed_bps = 0;
        }
    }

    pub fn resume(&mut self, id: u64) {
        if let Some(j) = self.get_mut(id).filter(|j| j.state == State::Paused) {
            j.state = State::Queued;
        }
    }

    /// Pause or resume everything at once.
    pub fn pause_all(&mut self, on: bool) {
        let ids: Vec<u64> = self.jobs.iter().map(|j| j.id).collect();
        for id in ids {
            if on {
                self.pause(id);
            } else {
                self.resume(id);
            }
        }
    }

    pub fn cancel(&mut self, id: u64, now: i64) {
        if let Some(j) = self.get_mut(id).filter(|j| !j.state.finished()) {
            j.state = State::Cancelled;
            j.speed_bps = 0;
            j.finished_at = Some(now);
        }
    }

    /// Try again a failed job.
    pub fn retry(&mut self, id: u64) {
        if let Some(j) = self.get_mut(id).filter(|j| matches!(j.state, State::Failed(_))) {
            j.state = State::Queued;
            j.bytes_done = 0;
            j.finished_at = None;
        }
    }

    pub fn set_priority(&mut self, id: u64, on: bool) {
        if let Some(j) = self.get_mut(id) {
            j.priority = on;
        }
    }

    /// Move a waiting job one place up (`-1`) or down (`+1`) among the waiting jobs.
    pub fn reorder(&mut self, id: u64, delta: i32) {
        let waiting: Vec<usize> = self.jobs.iter().enumerate().filter(|(_, j)| j.state == State::Queued).map(|(i, _)| i).collect();
        let Some(pos) = waiting.iter().position(|&i| self.jobs[i].id == id) else { return };
        let to = pos as i32 + delta;
        if to < 0 || to as usize >= waiting.len() {
            return;
        }
        let (a, b) = (waiting[pos], waiting[to as usize]);
        // Swap the order stamps as well, because that is what the queue sorts on.
        let (aa, ba) = (self.jobs[a].added, self.jobs[b].added);
        self.jobs[a].added = ba;
        self.jobs[b].added = aa;
        self.jobs.swap(a, b);
    }

    pub fn mark_watched(&mut self, id: u64) {
        if let Some(j) = self.get_mut(id) {
            j.watched = true;
        }
    }

    pub fn mark_archived(&mut self, id: u64) {
        if let Some(j) = self.get_mut(id) {
            j.archived = true;
        }
    }

    pub fn set_keep(&mut self, id: u64, on: bool) {
        if let Some(j) = self.get_mut(id) {
            j.keep = on;
        }
    }

    /// Drop a finished job from the list.
    pub fn remove(&mut self, id: u64) {
        self.jobs.retain(|j| !(j.id == id && j.state.finished()));
    }

    /// Bytes the finished jobs hold on disk.
    pub fn cached_bytes(&self) -> u64 {
        self.jobs.iter().filter(|j| j.state == State::Done).map(|j| j.bytes_done).sum()
    }

    /// Jobs running or waiting, for the widget.
    pub fn active(&self) -> Vec<&Job> {
        self.jobs.iter().filter(|j| matches!(j.state, State::Running | State::Queued)).collect()
    }

    pub fn failures(&self) -> usize {
        self.jobs.iter().filter(|j| matches!(j.state, State::Failed(_))).count()
    }
}

/// Which finished jobs to delete so the cache fits in `budget` bytes: archived first, then watched, then the oldest unwatched.
/// A job marked keep is never chosen. Returns ids in deletion order; stops as soon as the cache fits.
pub fn eviction_plan(q: &Queue, budget: u64) -> Vec<u64> {
    let mut used = q.cached_bytes();
    if used <= budget {
        return Vec::new();
    }
    let mut done: Vec<&Job> = q.jobs.iter().filter(|j| j.state == State::Done && !j.keep).collect();
    done.sort_by_key(|j| (if j.archived { 0 } else if j.watched { 1 } else { 2 }, j.finished_at.unwrap_or(j.added), j.id));
    let mut out = Vec::new();
    for j in done {
        if used <= budget {
            break;
        }
        used = used.saturating_sub(j.bytes_done);
        out.push(j.id);
    }
    out
}

/// A cut is allowed only for something that is not already on Jellyfin or Airsonic and is not copy-protected.
pub fn worth_caching(on_servers: bool, drm: bool) -> bool {
    !on_servers && !drm
}

/// The disk the cache lives on: `(total bytes, free bytes)`, from `df`. None if it cannot be read.
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    let out = std::process::Command::new("df").args(["-B1", "--output=size,avail"]).arg(path).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let mut it = text.lines().nth(1)?.split_whitespace();
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q3() -> (Queue, [u64; 3]) {
        let mut q = Queue::default();
        let a = q.add(Kind::Live, "A", "u://a", Some("ch1"), 10);
        let b = q.add(Kind::Youtube, "B", "u://b", None, 20);
        let c = q.add(Kind::OnDemand, "C", "u://c", None, 30);
        (q, [a, b, c])
    }

    #[test]
    fn the_same_source_is_never_queued_twice_unless_the_first_failed() {
        let (mut q, [a, ..]) = q3();
        assert_eq!(q.add(Kind::Live, "A again", "u://a", None, 99), a);
        q.fail(a, "no network", 50);
        assert_ne!(q.add(Kind::Live, "A again", "u://a", None, 99), a, "a failed one may be queued afresh");
    }

    #[test]
    fn runnable_obeys_priority_order_and_the_number_of_free_places() {
        let (mut q, [a, b, c]) = q3();
        assert_eq!(q.runnable(2, 0), [a, b]);
        q.set_priority(c, true);
        assert_eq!(q.runnable(2, 0), [c, a]);
        q.start(c);
        assert_eq!(q.runnable(2, 0), [a], "one place is taken");
        assert_eq!(q.runnable(9, 0).len(), 2, "never more than MAX_PARALLEL in total, here 3 waiting minus nothing");
        q.start(a);
        q.start(b);
        assert!(q.runnable(3, 0).is_empty());
    }

    #[test]
    fn pause_resume_cancel_retry_and_reorder() {
        let (mut q, [a, b, c]) = q3();
        q.pause(a);
        assert_eq!(q.runnable(4, 0), [b, c]);
        q.resume(a);
        assert_eq!(q.runnable(4, 0), [a, b, c]);
        q.reorder(c, -1);
        assert_eq!(q.runnable(4, 0), [a, c, b]);
        q.reorder(a, -1);
        assert_eq!(q.runnable(4, 0), [a, c, b], "the top stays the top");
        q.cancel(b, 40);
        assert!(q.get(b).unwrap().state.finished());
        q.fail(c, "gone", 41);
        q.retry(c);
        assert_eq!(q.get(c).unwrap().state, State::Queued);
        q.pause_all(true);
        assert!(q.runnable(4, 0).is_empty());
        q.pause_all(false);
        assert_eq!(q.runnable(4, 0).len(), 2);
    }

    #[test]
    fn a_scheduled_recording_waits_for_its_time_and_a_missed_one_fails() {
        let mut q = Queue::default();
        let a = q.add_scheduled("Film", "u://f", "ch", 1000, 2000, 0);
        assert_eq!(q.add_scheduled("Film", "u://f", "ch", 1000, 2000, 5), a, "the same showing is not queued twice");
        let mut other = Queue::default();
        let x = other.add_scheduled("One", "u://f", "ch", 1000, 2000, 0);
        assert_ne!(other.add_scheduled("Two", "u://f", "ch", 2000, 3000, 0), x, "another time on the same channel is another recording");
        assert!(q.runnable(4, 999).is_empty());
        assert_eq!(q.runnable(4, 1000), [a]);
        assert!(q.runnable(4, 2000).is_empty(), "already over");
        q.expire_missed(2000);
        assert!(matches!(q.get(a).unwrap().state, State::Failed(_)));
    }

    #[test]
    fn progress_is_a_percentage_and_a_finished_job_holds_its_bytes() {
        let (mut q, [a, ..]) = q3();
        q.start(a);
        q.progress(a, 250, Some(1000), 5000);
        assert_eq!(q.get(a).unwrap().percent(), Some(25));
        q.finish(a, "/m/a.mp4", 60);
        assert_eq!((q.cached_bytes(), q.get(a).unwrap().percent()), (1000, Some(100)));
        assert!(q.active().iter().all(|j| j.id != a));
    }

    #[test]
    fn eviction_takes_archived_then_watched_then_oldest_and_never_keep() {
        let mut q = Queue::default();
        let mut ids = Vec::new();
        for (i, t) in ["old", "watched", "archived", "kept", "new"].iter().enumerate() {
            let id = q.add(Kind::Live, t, &format!("u://{t}"), None, i as i64);
            q.progress(id, 100, Some(100), 0);
            q.finish(id, "/x", 100 + i as i64);
            ids.push(id);
        }
        q.mark_watched(ids[1]);
        q.mark_archived(ids[2]);
        q.set_keep(ids[3], true);
        assert!(eviction_plan(&q, 500).is_empty(), "fits");
        assert_eq!(eviction_plan(&q, 300), [ids[2], ids[1]], "archived, then watched; stops when it fits");
        assert_eq!(eviction_plan(&q, 0), [ids[2], ids[1], ids[0], ids[4]], "keep survives even then");
    }

    #[test]
    fn the_queue_survives_a_restart_and_a_running_job_goes_back_to_waiting() {
        let dir = std::env::temp_dir().join(format!("mde-cq-{}", std::process::id()));
        let path = dir.join("q.json");
        let (mut q, [a, ..]) = q3();
        q.start(a);
        q.save(&path);
        let back = Queue::load(&path);
        assert_eq!(back.jobs().len(), 3);
        assert_eq!(back.get(a).unwrap().state, State::Queued);
        assert_eq!(Queue::load(&dir.join("nope.json")).jobs().len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_things_not_on_the_servers_and_not_protected_are_worth_caching() {
        assert!(worth_caching(false, false));
        assert!(!worth_caching(true, false) && !worth_caching(false, true));
        assert!(disk_space(Path::new("/")).is_some_and(|(t, f)| t > 0 && f <= t));
    }
}
