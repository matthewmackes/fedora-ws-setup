//! W863a: the Bookmarks store (= "Watch Later", Q27): a local, ordered list of YouTube videos.
//!
//! Add refuses duplicates, order is the user's (reorderable), and Channel Up/Down walks it in
//! saved order with wrap-around (W863, Q8).

use crate::model::{Item, ItemKind};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    /// The YouTube video id (not the `youtube:` item id).
    pub video_id: String,
    pub title: String,
    pub channel: String,
    /// Unix seconds when bookmarked.
    pub added: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Bookmarks {
    items: Vec<Bookmark>,
}

pub fn path() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("bookmarks.json")
}

impl Bookmarks {
    pub fn items(&self) -> &[Bookmark] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn contains(&self, video_id: &str) -> bool {
        self.items.iter().any(|b| b.video_id == video_id)
    }

    pub fn position(&self, video_id: &str) -> Option<usize> {
        self.items.iter().position(|b| b.video_id == video_id)
    }

    /// Append. A video that is already bookmarked is refused (returns false); empty ids too.
    pub fn add(&mut self, b: Bookmark) -> bool {
        if b.video_id.trim().is_empty() || self.contains(&b.video_id) {
            return false;
        }
        self.items.push(b);
        true
    }

    pub fn remove(&mut self, video_id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|b| b.video_id != video_id);
        self.items.len() != before
    }

    /// Add when absent, remove when present. Returns true when it is now bookmarked.
    pub fn toggle(&mut self, b: Bookmark) -> bool {
        if self.remove(&b.video_id) {
            false
        } else {
            self.add(b)
        }
    }

    /// Move one entry up (`delta` < 0) or down (`delta` > 0) the list, clamped at the ends.
    pub fn reorder(&mut self, video_id: &str, delta: i32) -> bool {
        let Some(i) = self.position(video_id) else { return false };
        let j = (i as i64 + delta as i64).clamp(0, self.items.len() as i64 - 1) as usize;
        if i == j {
            return false;
        }
        let b = self.items.remove(i);
        self.items.insert(j, b);
        true
    }

    /// The bookmark `delta` steps from `current` in saved order, wrapping. A `current` that is not
    /// in the list (removed meanwhile) steps from the start/end so Channel Up/Down still works.
    pub fn step(&self, current: &str, delta: i32) -> Option<&Bookmark> {
        let n = self.items.len() as i64;
        if n == 0 || delta == 0 {
            return None;
        }
        let i = match self.position(current) {
            Some(i) => i as i64,
            None if delta > 0 => -1,
            None => n,
        };
        self.items.get((i + delta.signum() as i64).rem_euclid(n) as usize)
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    /// Atomic write (temp file + rename).
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }
}

impl Bookmark {
    pub fn to_item(&self) -> Item {
        Item {
            id: crate::youtube::item_id(&self.video_id),
            backend_id: crate::youtube::BACKEND_ID.into(),
            kind: ItemKind::YouTube,
            title: self.title.clone(),
            overview: self.channel.clone(),
            series_name: Some(self.channel.clone()),
            has_primary: true,
            added: self.added,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(id: &str) -> Bookmark {
        Bookmark { video_id: id.into(), title: format!("T {id}"), channel: "C".into(), added: 1 }
    }

    fn list(ids: &[&str]) -> Bookmarks {
        let mut s = Bookmarks::default();
        for i in ids {
            s.add(b(i));
        }
        s
    }

    fn ids(s: &Bookmarks) -> Vec<&str> {
        s.items().iter().map(|b| b.video_id.as_str()).collect()
    }

    #[test]
    fn duplicates_and_empty_ids_are_refused_and_toggle_adds_then_removes() {
        // Merged from `duplicates_and_empty_ids_are_refused` and `toggle_adds_then_removes`; each runs in its own closure.
        (|| {
        let mut s = list(&["a"]);
        assert!(!s.add(b("a")));
        assert!(!s.add(b(" ")));
        assert_eq!(ids(&s), vec!["a"]);
    })();
        (|| {
        let mut s = Bookmarks::default();
        assert!(s.toggle(b("x")));
        assert!(s.contains("x"));
        assert!(!s.toggle(b("x")));
        assert!(s.is_empty());
    })();
    }

    #[test]
    fn reorder_moves_and_clamps_at_the_ends_and_step_walks_in_saved_order_and_wraps() {
        // Merged from `reorder_moves_and_clamps_at_the_ends` and `step_walks_in_saved_order_and_wraps`; each runs in its own closure.
        (|| {
        let mut s = list(&["a", "b", "c"]);
        assert!(s.reorder("c", -1));
        assert_eq!(ids(&s), vec!["a", "c", "b"]);
        assert!(s.reorder("a", 5), "clamped to the end");
        assert_eq!(ids(&s), vec!["c", "b", "a"]);
        assert!(!s.reorder("a", 1), "already last");
        assert!(!s.reorder("zz", 1), "unknown id");
    })();
        (|| {
        let s = list(&["a", "b", "c"]);
        assert_eq!(s.step("a", 1).unwrap().video_id, "b");
        assert_eq!(s.step("c", 1).unwrap().video_id, "a", "wraps forward");
        assert_eq!(s.step("a", -1).unwrap().video_id, "c", "wraps back");
        assert!(Bookmarks::default().step("a", 1).is_none());
    })();
    }

    #[test]
    fn step_from_a_removed_bookmark_still_moves_and_order_survives_a_restart() {
        // Merged from `step_from_a_removed_bookmark_still_moves` and `order_survives_a_restart`; each runs in its own closure.
        (|| {
        let s = list(&["a", "b"]);
        assert_eq!(s.step("gone", 1).unwrap().video_id, "a");
        assert_eq!(s.step("gone", -1).unwrap().video_id, "b");
    })();
        (|| {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("bookmarks.json");
        let mut s = list(&["a", "b", "c"]);
        s.reorder("c", -2);
        s.save(&p).unwrap();
        let back = Bookmarks::load(&p);
        assert_eq!(ids(&back), vec!["c", "a", "b"]);
        std::fs::write(&p, "garbage").unwrap();
        assert!(Bookmarks::load(&p).is_empty(), "a corrupt file means empty, never a crash");
    })();
    }

    #[test]
    fn bookmarks_become_youtube_items() {
        let it = b("abc").to_item();
        assert_eq!(it.kind, ItemKind::YouTube);
        assert_eq!(crate::youtube::video_id(&it.id), Some("abc"));
    }
}
