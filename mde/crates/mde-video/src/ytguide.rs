//! YouTube as a channel guide: the subscriptions are the channels (the guide's rows) and each channel's posts are its programming.
//!
//! A channel's videos are laid end to end from the moment the guide is built, each as long as the video is, so the grid reads like
//! a TV schedule: what is "on" now is the channel's next video, and what follows is what plays after it. Unwatched videos come
//! first (newest first), then the ones already seen. Video lengths come from yt-dlp's channel listings, fetched in the
//! background and kept on disk, so the guide opens at once from the cache and gets more exact as lengths arrive.

use crate::ytfeed::Entry;
use leanback::guide::{Badges, GuideChannel, GuideLayout, GuideProgramme, GuideSource, Provenance};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

/// Every video takes the same room in the guide (three half-hour columns), so each title has space to read, whatever its length.
pub const SLOT_SECS: u32 = 90 * 60;
/// How far ahead the schedule is laid out.
pub const HORIZON_SECS: i64 = 24 * 3600;
/// How many videos of a channel are scheduled.
pub const PER_CHANNEL: usize = 15;

// ------------------------------------------------------------------ lengths on disk ---

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Durations {
    secs: HashMap<String, u32>,
}

impl Durations {
    pub fn path() -> PathBuf {
        dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("youtube-durations.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string(self) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }

    pub fn get(&self, video_id: &str) -> Option<u32> {
        self.secs.get(video_id).copied()
    }

    pub fn set(&mut self, video_id: &str, secs: u32) {
        if secs > 0 {
            self.secs.insert(video_id.to_string(), secs);
        }
    }

    pub fn len(&self) -> usize {
        self.secs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.secs.is_empty()
    }
}

/// `(video id, seconds)` pairs from yt-dlp's flat listing of a channel (`-J --flat-playlist`).
pub fn parse_listing(json: &serde_json::Value) -> Vec<(String, u32)> {
    json["entries"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    let id = e["id"].as_str()?.to_string();
                    let secs = e["duration"].as_f64().filter(|d| *d > 0.0)? as u32;
                    Some((id, secs))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One channel's recent video lengths (blocking; runs yt-dlp).
pub fn fetch_listing(channel_id: &str) -> Result<Vec<(String, u32)>> {
    let url = format!("https://www.youtube.com/channel/{channel_id}/videos");
    let out = mde_media_core::ytdlp::command()
        .args(["--flat-playlist", "-J", "--no-warnings", "--playlist-end", &PER_CHANNEL.to_string(), "--", &url])
        .output()
        .context("run yt-dlp")?;
    anyhow::ensure!(out.status.success(), "yt-dlp: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or(""));
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).context("read the listing")?;
    Ok(parse_listing(&json))
}

static RUNNING: Mutex<bool> = Mutex::new(false);
/// Set when more lengths have been fetched, so an open guide can rebuild with them.
pub static LENGTHS_UPDATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Fetch the lengths for these channels in the background (a few at a time) and keep them on disk. Channels whose newest videos
/// already have lengths are skipped. Returns at once; a second call while one is running does nothing.
pub fn refresh_in_background(channel_ids: Vec<String>, known_videos: Vec<(String, String)>) {
    {
        let Ok(mut r) = RUNNING.lock() else { return };
        if *r {
            return;
        }
        *r = true;
    }
    std::thread::spawn(move || {
        let have = Durations::load();
        let queue: std::sync::Arc<Mutex<Vec<String>>> = std::sync::Arc::new(Mutex::new(
            channel_ids.into_iter().filter(|c| known_videos.iter().any(|(ch, v)| ch == c && have.get(v).is_none())).rev().collect(),
        ));
        let shared = std::sync::Arc::new(Mutex::new(have));
        let workers: Vec<_> = (0..4)
            .map(|_| {
                let (queue, shared) = (queue.clone(), shared.clone());
                std::thread::spawn(move || loop {
                    let Some(channel) = queue.lock().ok().and_then(|mut q| q.pop()) else { return };
                    match fetch_listing(&channel) {
                        Ok(list) => {
                            if let Ok(mut d) = shared.lock() {
                                for (id, secs) in list {
                                    d.set(&id, secs);
                                }
                                if d.len() % 25 < 4 {
                                    d.save();
                                    LENGTHS_UPDATED.store(true, std::sync::atomic::Ordering::Relaxed);
                                }
                            }
                        }
                        Err(e) => tracing::debug!("lengths for {channel}: {e:#}"),
                    }
                })
            })
            .collect();
        for w in workers {
            let _ = w.join();
        }
        if let Ok(d) = shared.lock() {
            d.save();
        }
        LENGTHS_UPDATED.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut r) = RUNNING.lock() {
            *r = false;
        }
    });
}

// ------------------------------------------------------------------------ scheduling ---

/// A channel's videos in the order they air: unwatched first (newest first), then the watched ones (newest first). Shorts are
/// left out. At most [`PER_CHANNEL`].
pub fn air_order<'a>(entries: &[&'a Entry], watched: &HashSet<String>) -> Vec<&'a Entry> {
    let mut list: Vec<&Entry> = entries.iter().copied().filter(|e| !e.short).collect();
    list.sort_by(|a, b| (watched.contains(&a.video_id)).cmp(&watched.contains(&b.video_id)).then(b.published.cmp(&a.published)));
    list.truncate(PER_CHANNEL);
    list
}

/// One scheduled video.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub video_id: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
    pub live: bool,
    pub watched: bool,
    pub published: i64,
    /// The length was measured (not the default guess).
    pub exact: bool,
    /// The video's real length in seconds, when known.
    pub secs: Option<u32>,
}

/// Lay a channel's videos end to end from `anchor`, up to the horizon.
pub fn lay_out(videos: &[&Entry], watched: &HashSet<String>, durations: &Durations, anchor: i64) -> Vec<Slot> {
    let mut t = anchor;
    let mut out = Vec::new();
    for e in videos {
        if t >= anchor + HORIZON_SECS {
            break;
        }
        let known = durations.get(&e.video_id);
        let secs = SLOT_SECS as i64;
        out.push(Slot { video_id: e.video_id.clone(), title: e.title.clone(), start: t, end: t + secs, live: e.live, watched: watched.contains(&e.video_id), published: e.published, exact: known.is_some() || e.live, secs: known });
        t += secs;
    }
    out
}

/// The picture for a video.
pub fn thumbnail(video_id: &str) -> String {
    format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg")
}

/// The subscriptions as a channel guide.
pub struct YouTubeGuide {
    channels: Vec<GuideChannel>,
    by_channel: HashMap<String, Vec<Entry>>,
    watched: HashSet<String>,
    durations: Durations,
    anchor: i64,
}

impl YouTubeGuide {
    /// `names` are the subscriptions (id, name) in any order; channels with videos are listed, newest post first, numbered from 1.
    pub fn new(names: &[(String, String)], entries: Vec<Entry>, watched: HashSet<String>, durations: Durations, anchor: i64, avatar_for: impl Fn(&str) -> Option<String>) -> Self {
        let mut by_channel: HashMap<String, Vec<Entry>> = HashMap::new();
        for e in entries.into_iter().filter(|e| !e.short) {
            by_channel.entry(e.channel_id.clone()).or_default().push(e);
        }
        let mut active: Vec<(i64, &String, &String)> = names.iter().filter_map(|(id, name)| by_channel.get(id).map(|v| (v.iter().map(|e| e.published).max().unwrap_or(0), id, name))).collect();
        active.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(b.2)));
        let channels = active
            .into_iter()
            .enumerate()
            .map(|(i, (_, id, name))| leanback::guide::GuideChannel { id: id.clone(), number: Some(i as u32 + 1), name: name.clone(), logo_url: avatar_for(id), streamable: true, source: "YouTube".into() })
            .collect();
        Self { channels, by_channel, watched, durations, anchor }
    }

    pub fn slots(&self, channel_id: &str) -> Vec<Slot> {
        let Some(list) = self.by_channel.get(channel_id) else { return Vec::new() };
        let refs: Vec<&Entry> = list.iter().collect();
        lay_out(&air_order(&refs, &self.watched), &self.watched, &self.durations, self.anchor)
    }

    /// The video that follows `video_id` on its channel's schedule (what plays next, so playback never stops).
    pub fn next_after(&self, channel_id: &str, video_id: &str) -> Option<String> {
        let slots = self.slots(channel_id);
        let i = slots.iter().position(|s| s.video_id == video_id)?;
        slots.get(i + 1).map(|s| s.video_id.clone())
    }
}

impl GuideSource for YouTubeGuide {
    fn layout(&self) -> GuideLayout {
        GuideLayout::Timeline
    }

    fn name(&self) -> &str {
        "YouTube"
    }

    fn channels(&self) -> Vec<GuideChannel> {
        self.channels.clone()
    }

    fn programmes(&self, channel_id: &str, from: i64, to: i64, _limit: usize) -> Vec<GuideProgramme> {
        let now = self.anchor;
        self.slots(channel_id)
            .into_iter()
            .filter(|s| s.end > from && s.start < to)
            .map(|s| {
                let fresh = !s.watched && s.published > 0 && now - s.published < 14 * 24 * 3600;
                GuideProgramme {
                    id: s.video_id.clone(),
                    title: s.title,
                    start: s.start,
                    end: s.end,
                    description: {
                        let len = s.secs.map(|d| if d >= 3600 { format!("{} h {} min", d / 3600, d % 3600 / 60) } else { format!("{} min", (d / 60).max(1)) });
                        let posted = (s.published > 0).then(|| format!("Posted {}", crate::ytguide::ago(now, s.published)));
                        let text = [posted, len, s.live.then(|| "Live".to_string())].into_iter().flatten().collect::<Vec<_>>().join("  \u{b7}  ");
                        (!text.is_empty()).then_some(text)
                    },
                    description_from: Provenance::Provider,
                    poster_url: Some(thumbnail(&s.video_id)),
                    poster_from: Provenance::Provider,
                    badges: Badges { new: fresh, live: s.live, hd: false, repeat: s.watched, ..Default::default() },
                    watched: s.watched,
                }
            })
            .collect()
    }
}

/// "3 hours ago", "2 days ago".
pub fn ago(now: i64, then: i64) -> String {
    let d = (now - then).max(0);
    match d {
        0..=3599 => format!("{} min ago", (d / 60).max(1)),
        3600..=86_399 => format!("{} h ago", d / 3600),
        86_400..=1_209_599 => format!("{} days ago", d / 86_400),
        _ => format!("{} weeks ago", d / 604_800),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, channel: &str, published: i64, short: bool, live: bool) -> Entry {
        Entry { video_id: id.into(), title: format!("Video {id}"), channel: channel.into(), channel_id: channel.into(), published, views: None, short, live }
    }

    #[test]
    fn a_listing_gives_lengths_and_skips_what_has_none() {
        let j = serde_json::json!({"entries": [{"id": "a", "duration": 125.0}, {"id": "b"}, {"id": "c", "duration": 0.0}, {"id": "d", "duration": 3600}]});
        assert_eq!(parse_listing(&j), [("a".to_string(), 125), ("d".to_string(), 3600)]);
        assert!(parse_listing(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn unwatched_air_first_newest_first_then_watched_and_shorts_never() {
        let es = vec![entry("old", "c", 100, false, false), entry("new", "c", 300, false, false), entry("seen", "c", 400, false, false), entry("short", "c", 500, true, false)];
        let refs: Vec<&Entry> = es.iter().collect();
        let watched: HashSet<String> = ["seen".to_string()].into();
        assert_eq!(air_order(&refs, &watched).iter().map(|e| e.video_id.as_str()).collect::<Vec<_>>(), ["new", "old", "seen"]);
    }

    #[test]
    fn every_video_gets_the_same_slot_end_to_end_up_to_the_horizon() {
        let es: Vec<Entry> = (0..40).map(|i| entry(&format!("v{i}"), "c", 1000 - i, false, false)).collect();
        let refs: Vec<&Entry> = es.iter().collect();
        let mut d = Durations::default();
        d.set("v0", 300);
        let slots = lay_out(&refs, &HashSet::new(), &d, 1_000_000);
        assert_eq!((slots[0].start, slots[0].end, slots[0].exact), (1_000_000, 1_000_000 + SLOT_SECS as i64, true));
        assert_eq!(slots[1].end - slots[1].start, SLOT_SECS as i64, "a video of unknown length takes the same room");
        assert!(slots.iter().all(|s| s.start < 1_000_000 + HORIZON_SECS));
        assert!(slots.windows(2).all(|w| w[0].end == w[1].start), "no gaps, no overlaps");
    }

    #[test]
    fn programmes_come_back_for_the_window_with_a_poster_new_and_watched_marks() {
        let es = vec![entry("n", "c", 1_000_000 - 3600, false, false), entry("w", "c", 1_000_000 - 90 * 86_400, false, false)];
        let watched: HashSet<String> = ["w".to_string()].into();
        let names = vec![("c".to_string(), "Chan".to_string())];
        let g = YouTubeGuide::new(&names, es, watched, Durations::default(), 1_000_000, |_| None);
        let all = g.programmes("c", 0, i64::MAX, 10);
        assert_eq!(all.iter().map(|p| (p.id.as_str(), p.badges.new, p.watched)).collect::<Vec<_>>(), [("n", true, false), ("w", false, true)]);
        assert_eq!(all[0].poster_url.as_deref(), Some("https://i.ytimg.com/vi/n/hqdefault.jpg"));
        assert_eq!(all[0].description.as_deref(), Some("Posted 1 h ago"));
        assert!(g.programmes("c", 5_000_000, 6_000_000, 10).is_empty(), "outside the window");
        assert_eq!(ago(100_000, 100_000 - 86_400 * 3), "3 days ago");
    }

    #[test]
    fn a_live_stream_takes_the_same_slot_and_is_marked() {
        let es = vec![entry("live", "c", 5, false, true)];
        let refs: Vec<&Entry> = es.iter().collect();
        let s = lay_out(&refs, &HashSet::new(), &Durations::default(), 0);
        assert_eq!((s[0].end, s[0].live), (SLOT_SECS as i64, true));
    }

    #[test]
    fn the_guide_lists_subscriptions_that_have_posts_newest_first_and_says_what_plays_next() {
        let names = vec![("a".to_string(), "Alpha".to_string()), ("b".to_string(), "Beta".to_string()), ("quiet".to_string(), "Quiet".to_string())];
        let es = vec![entry("a1", "a", 100, false, false), entry("a2", "a", 90, false, false), entry("b1", "b", 500, false, false)];
        let g = YouTubeGuide::new(&names, es, HashSet::new(), Durations::default(), 0, |_| None);
        assert_eq!(g.channels.iter().map(|c| (c.number, c.name.as_str())).collect::<Vec<_>>(), [(Some(1), "Beta"), (Some(2), "Alpha")], "newest post first; a channel with no posts is not a channel");
        assert_eq!(g.next_after("a", "a1").as_deref(), Some("a2"));
        assert_eq!(g.next_after("a", "a2"), None, "the end of the schedule");
        assert_eq!(g.next_after("a", "zzz"), None);
    }
}
