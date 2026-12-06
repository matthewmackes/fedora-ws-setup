//! Overnight pre-cache of the YouTube channels you watch most (W1225). One run, then it exits: `neighbourhood-video --precache-yt`.
//! Nothing starts it by itself; put it on a timer (a systemd user timer at night, for example) when you want it.
//!
//! Safe by default: only your most-played channels (from the local play counter), only the newest few unwatched videos of each, a
//! hard cap on the total size of the folder, the same hardware-decodable streams the player would pick, and every video is kept in
//! `<downloads>/YouTube/Overnight` so you can see and delete them. Videos already there are never fetched twice.

use crate::ytfeed::Entry;
use crate::ytwatchcount as plays;
use anyhow::{bail, Result};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub channels: usize,
    pub per_channel: usize,
    pub total: usize,
    /// Stop fetching once the folder holds this many bytes.
    pub max_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { channels: 5, per_channel: 2, total: 6, max_bytes: 5 * 1024 * 1024 * 1024 }
    }
}

/// The video ids already in the folder, read from `Title [id].mp4` names.
pub fn kept_ids(names: &[String]) -> HashSet<String> {
    names
        .iter()
        .filter_map(|n| {
            let stem = n.strip_suffix(".mp4")?;
            let id = stem.rsplit_once(" [")?.1.strip_suffix(']')?;
            (id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')).then(|| id.to_string())
        })
        .collect()
}

pub fn folder_bytes(dir: &Path) -> u64 {
    std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()).unwrap_or(0)
}

/// What to fetch, given the feed, the play counter, what is watched and what is already kept.
pub fn plan(feed: &[Entry], store: &plays::Store, watched: &HashSet<String>, kept: &HashSet<String>, l: &Limits) -> Vec<String> {
    let fav = plays::favourite_channels(store, feed, l.channels);
    plays::precache_plan(feed, &fav, watched, kept, l.per_channel, l.total)
}

/// Run once. Returns a sentence for the log.
pub fn run(dir: &Path, l: &Limits) -> Result<String> {
    let Some(cached) = crate::ytfeed::load_cache(&crate::ytfeed::cache_path()) else { bail!("no subscription feed yet: open YouTube on the TV once") };
    let store = plays::Store::load(&plays::path());
    let account = crate::ytaccount::load(&crate::ytaccount::path());
    let watched: HashSet<String> = account.watched.iter().cloned().collect();
    std::fs::create_dir_all(dir)?;
    let names: Vec<String> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    let todo = plan(&cached.entries, &store, &watched, &kept_ids(&names), l);
    if todo.is_empty() {
        return Ok("nothing to fetch: no favourite channel has a new unwatched video".into());
    }
    let caps = crate::profile::Capabilities::probe();
    let policy = crate::youtube::HwPolicy::from_caps(&caps, 0);
    let cache = crate::youtube::ResolveCache::default();
    let (mut done, mut failed) = (0usize, 0usize);
    for id in &todo {
        if folder_bytes(dir) >= l.max_bytes {
            return Ok(format!("stopped at the size limit: {done} fetched, {failed} failed"));
        }
        let title = cached.entries.iter().find(|e| &e.video_id == id).map(|e| e.title.clone()).unwrap_or_else(|| id.clone());
        let res = crate::youtube::resolve(&cache, id, &policy).map_err(|e| anyhow::anyhow!(e.message())).and_then(|r| crate::ytdownload::download(id, &r.choice, &title, dir, |_| {}, || false));
        match res {
            Ok(_) => done += 1,
            Err(e) => {
                failed += 1;
                eprintln!("precache: {id}: {e:#}");
            }
        }
    }
    Ok(format!("{done} fetched, {failed} failed, {} in the folder", folder_bytes(dir) / (1024 * 1024)) + " MiB")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_videos_are_found_by_the_id_in_their_names_and_junk_is_ignored() {
        let k = kept_ids(&["A talk [dQw4w9WgXcQ].mp4".into(), "x [short].mp4".into(), "notes.txt".into(), "Half [abcdefghijk].mp4.part".into(), "Odd [a-b_c1d2e3f].mp4".into()]);
        assert_eq!(k.len(), 2);
        assert!(k.contains("dQw4w9WgXcQ") && k.contains("a-b_c1d2e3f"));
    }

    #[test]
    fn the_default_limits_are_small() {
        let l = Limits::default();
        assert!(l.total <= 6 && l.per_channel <= 2 && l.max_bytes == 5 * 1024 * 1024 * 1024);
    }

    #[test]
    fn nothing_is_planned_without_plays() {
        let feed = vec![Entry { video_id: "aaaaaaaaaaa".into(), title: "t".into(), channel: "C".into(), channel_id: "C".into(), published: 1, views: None, short: false, live: false }];
        assert!(plan(&feed, &plays::Store::default(), &HashSet::new(), &HashSet::new(), &Limits::default()).is_empty());
        let mut s = plays::Store::default();
        s.record("aaaaaaaaaaa");
        assert_eq!(plan(&feed, &s, &HashSet::new(), &HashSet::new(), &Limits::default()), ["aaaaaaaaaaa"]);
    }
}
