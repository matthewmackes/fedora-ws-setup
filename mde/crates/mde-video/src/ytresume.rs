//! Local resume positions for YouTube videos (the server tracks Jellyfin items; YouTube has no server here).

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Positions below this fraction are accidental starts; above WATCHED the video is done.
pub const MIN_FRACTION: f64 = 0.02;
pub const WATCHED_FRACTION: f64 = 0.90;
/// Keep at most this many videos, newest first.
const MAX_ENTRIES: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub position: u64,
    pub duration: u64,
    /// Unix seconds when saved.
    pub at: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Store {
    videos: BTreeMap<String, Entry>,
}

pub fn path() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("youtube-resume.json")
}

impl Store {
    pub fn load(path: &Path) -> Store {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string(self)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    /// Where to resume `video_id`, if it is worth resuming.
    pub fn resume_at(&self, video_id: &str) -> Option<u64> {
        let e = self.videos.get(video_id)?;
        if e.duration == 0 {
            return None;
        }
        let f = e.position as f64 / e.duration as f64;
        (MIN_FRACTION..WATCHED_FRACTION).contains(&f).then_some(e.position)
    }

    /// Record where playback stopped. Finished (or barely started) videos are forgotten, not remembered.
    pub fn record(&mut self, video_id: &str, position: u64, duration: u64, now: i64) {
        if duration == 0 {
            return;
        }
        let f = position as f64 / duration as f64;
        if !(MIN_FRACTION..WATCHED_FRACTION).contains(&f) {
            self.videos.remove(video_id);
            return;
        }
        self.videos.insert(video_id.to_string(), Entry { position, duration, at: now });
        if self.videos.len() > MAX_ENTRIES {
            let mut by_age: Vec<(String, i64)> = self.videos.iter().map(|(k, v)| (k.clone(), v.at)).collect();
            by_age.sort_by_key(|(_, at)| *at);
            for (k, _) in by_age.into_iter().take(self.videos.len() - MAX_ENTRIES) {
                self.videos.remove(&k);
            }
        }
    }

    /// Videos started and not finished, most recently watched first: `(video id, fraction watched, when)`.
    pub fn in_progress(&self) -> Vec<(String, f32, i64)> {
        let mut v: Vec<(String, f32, i64)> = self.videos.iter().filter(|(_, e)| e.duration > 0).map(|(id, e)| (id.clone(), (e.position as f64 / e.duration as f64).clamp(0.0, 1.0) as f32, e.at)).collect();
        v.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        v
    }

    pub fn len(&self) -> usize {
        self.videos.len()
    }

    pub fn is_empty(&self) -> bool {
        self.videos.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumes_only_in_the_meaningful_range_and_forgets_finished_videos_and_persists_and_ignores_garbage() {
        // Merged from `resumes_only_in_the_meaningful_range_and_forgets_finished_videos` and `persists_and_ignores_garbage`; each runs in its own closure.
        (|| {
        let mut s = Store::default();
        s.record("a", 100, 1000, 1);
        assert_eq!(s.resume_at("a"), Some(100));
        s.record("b", 5, 1000, 1);
        assert_eq!(s.resume_at("b"), None, "an accidental start is not remembered");
        s.record("a", 950, 1000, 2);
        assert_eq!(s.resume_at("a"), None, "finished: forgotten, not resumed");
        assert!(s.is_empty());
        s.record("z", 10, 0, 3);
        assert!(s.is_empty(), "unknown duration records nothing");
        assert_eq!(s.resume_at("never-seen"), None);
    })();
        (|| {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("r.json");
        assert!(Store::load(&p).is_empty());
        let mut s = Store::default();
        s.record("v", 300, 900, 5);
        s.save(&p).unwrap();
        assert_eq!(Store::load(&p).resume_at("v"), Some(300));
        std::fs::write(&p, "junk").unwrap();
        assert!(Store::load(&p).is_empty());
    })();
    }

    #[test]
    fn the_store_is_bounded_and_drops_the_oldest() {
        let mut s = Store::default();
        for i in 0..(MAX_ENTRIES + 20) {
            s.record(&format!("v{i}"), 100, 1000, i as i64);
        }
        assert_eq!(s.len(), MAX_ENTRIES);
        assert_eq!(s.resume_at("v0"), None, "the oldest went first");
        assert_eq!(s.resume_at(&format!("v{}", MAX_ENTRIES + 19)), Some(100));
    }

    #[test]
    fn in_progress_lists_started_videos_most_recent_first_with_their_fraction() {
        let mut s = Store::default();
        s.record("old", 100, 1000, 10);
        s.record("new", 500, 1000, 20);
        s.record("done", 990, 1000, 30); // finished videos are forgotten, not listed
        let v = s.in_progress();
        assert_eq!(v.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["new", "old"]);
        assert!((v[0].1 - 0.5).abs() < 1e-6 && (v[1].1 - 0.1).abs() < 1e-6);
    }
}
