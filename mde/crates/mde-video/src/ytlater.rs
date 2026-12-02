//! "Watch later" for YouTube on the TV: a short list of video ids kept on this box only (the owner chose local, not synced to
//! the YouTube account). Newest first, no duplicates, capped. Each entry keeps what the row needs to show it, so the list
//! works with no network.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX_ENTRIES: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub video_id: String,
    pub title: String,
    pub channel: String,
    pub channel_id: String,
    /// Unix seconds when added.
    pub at: i64,
    /// Unix seconds the video was published (for "2 days ago").
    #[serde(default)]
    pub published: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Later {
    items: Vec<Saved>,
}

pub fn path() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("youtube-watch-later.json")
}

impl Later {
    pub fn load(path: &Path) -> Later {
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

    pub fn contains(&self, video_id: &str) -> bool {
        self.items.iter().any(|s| s.video_id == video_id)
    }

    /// Add (newest first) or, when already there, remove: one key does both (Red on a video toggles). Returns whether the
    /// video is on the list afterwards.
    pub fn toggle(&mut self, s: Saved) -> bool {
        if let Some(i) = self.items.iter().position(|x| x.video_id == s.video_id) {
            self.items.remove(i);
            return false;
        }
        self.items.insert(0, s);
        self.items.truncate(MAX_ENTRIES);
        true
    }

    /// Take a video off the list (it was watched).
    pub fn remove(&mut self, video_id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|s| s.video_id != video_id);
        self.items.len() != before
    }

    pub fn items(&self) -> &[Saved] {
        &self.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(id: &str, at: i64) -> Saved {
        Saved { video_id: id.into(), title: id.into(), channel: "C".into(), channel_id: "UC".into(), at, published: 0 }
    }

    #[test]
    fn toggling_adds_newest_first_and_a_second_toggle_removes() {
        let mut l = Later::default();
        assert!(l.toggle(saved("a", 1)));
        assert!(l.toggle(saved("b", 2)));
        assert_eq!(l.items().iter().map(|s| s.video_id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert!(l.contains("a"));
        assert!(!l.toggle(saved("a", 3)), "already there: removed");
        assert!(!l.contains("a") && l.items().len() == 1);
        assert!(l.remove("b") && !l.remove("b"));
    }

    #[test]
    fn the_list_is_capped_and_survives_a_save_and_a_broken_file() {
        let mut l = Later::default();
        for i in 0..(MAX_ENTRIES + 20) {
            l.toggle(saved(&format!("v{i}"), i as i64));
        }
        assert_eq!(l.items().len(), MAX_ENTRIES);
        assert_eq!(l.items()[0].video_id, format!("v{}", MAX_ENTRIES + 19), "the newest is kept");
        let d = std::env::temp_dir().join(format!("nv-later-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("later.json");
        l.save(&p).unwrap();
        assert_eq!(Later::load(&p).items().len(), MAX_ENTRIES);
        std::fs::write(&p, "not json").unwrap();
        assert!(Later::load(&p).items().is_empty(), "a broken file is an empty list, not a crash");
        assert!(Later::load(&d.join("missing.json")).items().is_empty());
        let _ = std::fs::remove_dir_all(d);
    }
}
