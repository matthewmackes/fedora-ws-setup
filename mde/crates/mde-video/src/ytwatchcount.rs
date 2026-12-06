//! Which YouTube channels you really watch (W1225): a play counter per video, and from it the favourite channels and the few
//! unwatched videos worth fetching overnight. Pure and tested; nothing here touches the network. The counter is local to the
//! box (`youtube-plays.json`) and never sent anywhere.

use crate::ytfeed::Entry;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

const MAX_VIDEOS: usize = 1000;

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Store {
    plays: BTreeMap<String, u32>,
}

pub fn path() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("youtube-plays.json")
}

impl Store {
    pub fn load(path: &Path) -> Store {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// One more play of a video. The least played videos are dropped when the list is full.
    pub fn record(&mut self, video_id: &str) {
        *self.plays.entry(video_id.to_string()).or_insert(0) += 1;
        if self.plays.len() > MAX_VIDEOS {
            if let Some(least) = self.plays.iter().min_by_key(|(_, n)| **n).map(|(k, _)| k.clone()) {
                self.plays.remove(&least);
            }
        }
    }

    pub fn plays(&self, video_id: &str) -> u32 {
        self.plays.get(video_id).copied().unwrap_or(0)
    }
}

/// The `n` channels with the most plays among the videos the feed knows, most played first (ties by channel id so the answer
/// is stable). Channels with no plays are never favourites.
pub fn favourite_channels(store: &Store, feed: &[Entry], n: usize) -> Vec<String> {
    let mut by: BTreeMap<&str, u32> = BTreeMap::new();
    for e in feed {
        let p = store.plays(&e.video_id);
        if p > 0 {
            *by.entry(e.channel_id.as_str()).or_insert(0) += p;
        }
    }
    let mut v: Vec<(&str, u32)> = by.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    v.into_iter().take(n).map(|(c, _)| c.to_string()).collect()
}

/// The videos to fetch overnight: for each favourite channel in rank order, its newest videos that are not watched, not already
/// kept, not Shorts and not live, up to `per_channel` each and `total` overall.
pub fn precache_plan(feed: &[Entry], favourites: &[String], watched: &HashSet<String>, kept: &HashSet<String>, per_channel: usize, total: usize) -> Vec<String> {
    let mut out = Vec::new();
    for ch in favourites {
        let mut vids: Vec<&Entry> = feed.iter().filter(|e| &e.channel_id == ch && !e.short && !e.live && !watched.contains(&e.video_id) && !kept.contains(&e.video_id)).collect();
        vids.sort_by(|a, b| b.published.cmp(&a.published).then_with(|| a.video_id.cmp(&b.video_id)));
        for e in vids.into_iter().take(per_channel) {
            if out.len() >= total {
                return out;
            }
            out.push(e.video_id.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(id: &str, ch: &str, t: i64) -> Entry {
        Entry { video_id: id.into(), title: id.into(), channel: ch.into(), channel_id: ch.into(), published: t, views: None, short: false, live: false }
    }

    #[test]
    fn favourites_are_the_most_played_channels_and_unplayed_channels_are_never_favourites() {
        let feed = vec![e("a1", "A", 1), e("a2", "A", 2), e("b1", "B", 3), e("c1", "C", 4)];
        let mut s = Store::default();
        s.record("a1");
        s.record("a2");
        s.record("b1");
        s.record("b1");
        s.record("b1");
        assert_eq!(favourite_channels(&s, &feed, 5), ["B", "A"], "B has 3 plays, A has 2, C none");
        assert_eq!(favourite_channels(&s, &feed, 1), ["B"]);
        assert!(favourite_channels(&Store::default(), &feed, 3).is_empty());
    }

    #[test]
    fn the_overnight_plan_takes_the_newest_unwatched_unkept_videos_of_favourites_in_rank_order() {
        let mut feed = vec![e("b1", "B", 10), e("b2", "B", 30), e("b3", "B", 20), e("a1", "A", 5), e("a2", "A", 6)];
        feed.push(Entry { short: true, ..e("bs", "B", 99) });
        feed.push(Entry { live: true, ..e("bl", "B", 98) });
        let watched: HashSet<String> = ["b2".to_string()].into();
        let kept: HashSet<String> = ["a2".to_string()].into();
        let plan = precache_plan(&feed, &["B".into(), "A".into()], &watched, &kept, 2, 10);
        assert_eq!(plan, ["b3", "b1", "a1"], "b2 watched, a2 kept, the Short and the live one skipped");
        assert_eq!(precache_plan(&feed, &["B".into(), "A".into()], &watched, &kept, 2, 1), ["b3"], "the total caps it");
    }

    #[test]
    fn the_counter_survives_a_restart_and_forgets_the_least_played_when_full() {
        let dir = std::env::temp_dir().join(format!("nv-plays-{}", std::process::id()));
        let p = dir.join("plays.json");
        let mut s = Store::default();
        s.record("x");
        s.record("x");
        s.save(&p).unwrap();
        assert_eq!(Store::load(&p).plays("x"), 2);
        let mut big = Store::default();
        for i in 0..(MAX_VIDEOS + 5) {
            big.record(&format!("v{i}"));
            if i % 2 == 0 {
                big.record(&format!("v{i}"));
            }
        }
        assert!(big.plays.len() <= MAX_VIDEOS);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
