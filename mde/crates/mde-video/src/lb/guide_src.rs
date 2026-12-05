//! W857 / W858 / W859: the three concrete `leanback::guide::GuideSource`s.
//!
//! * [`PlutoGuide`] (Timeline): channels from the Pluto lineup, programmes loaded lazily per
//!   2-hour window and cached; [`PlutoGuide::prefetch`] loads one window for the *visible* channels
//!   in a single request, so no full 24 h fetch for all channels ever happens (W857).
//! * [`YouTubeShelf`] (Shelf): subscription channels as rows, newest videos by publish date,
//!   watched marks from the imported history; OK on a row plays its newest unwatched (W858).
//! * [`JellyfinLiveGuide`] (Timeline): the server's tuner channels with a source badge; Record
//!   where the server has DVR (W859). `merge_timeline` sorts server channels beside Pluto.
//!
//! The sources take their data/loaders as plain values and closures so tests need no network.

use crate::model::Item;
use crate::pluto;
use crate::ytaccount::Account;
use crate::ytfeed::Entry;
use leanback::guide::{Badges, GuideChannel, GuideLayout, GuideProgramme, GuideSource};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// Programme window size for lazy loading (seconds).
pub const WINDOW_SECS: i64 = 2 * 3600;

fn window_of(t: i64) -> i64 {
    t.div_euclid(WINDOW_SECS) * WINDOW_SECS
}

// ------------------------------------------------------------------ Pluto ---

/// Whether a film of this title is on the household's own server (set by the window, which owns that library): given the title and the
/// length of the slot in minutes. Only film-length slots are asked.
pub type LocalMatcher = Box<dyn Fn(&str, u64) -> bool + Send + Sync>;
static LOCAL_MATCHER: std::sync::OnceLock<LocalMatcher> = std::sync::OnceLock::new();

pub fn set_local_matcher(m: LocalMatcher) {
    let _ = LOCAL_MATCHER.set(m);
}

/// A slot this long or longer can be a film.
pub const FILM_SLOT_MIN: u64 = 75;

fn local_copy(title: &str, start: i64, stop: i64) -> bool {
    let minutes = ((stop - start).max(0) / 60) as u64;
    minutes >= FILM_SLOT_MIN && LOCAL_MATCHER.get().is_some_and(|m| m(title, minutes))
}

pub fn pluto_programme(p: &pluto::Program, now: i64) -> GuideProgramme {
    GuideProgramme {
        id: format!("{}-{}", p.start, p.title),
        title: p.title.clone(),
        start: p.start,
        end: p.stop,
        description: Some(p.description.clone()).filter(|d| !d.trim().is_empty()),
        description_from: Default::default(),
        poster_url: p.thumbnail.clone(),
        poster_from: Default::default(),
        // Pluto marks nothing as new/repeat; "live" is whatever airs now.
        badges: Badges { live: p.start <= now && now < p.stop, local: local_copy(&p.title, p.start, p.stop), ..Default::default() },
        watched: false,
    }
}

pub fn pluto_channels(chs: &[pluto::Channel]) -> Vec<GuideChannel> {
    chs.iter()
        .map(|c| GuideChannel { id: c.id.clone(), number: (c.number > 0).then_some(c.number), name: c.name.clone(), logo_url: c.logo_url.clone(), streamable: c.stitched, source: crate::fastchannels::source_tag(&c.id).into() })
        .collect()
}

/// Fetches programmes for these channel ids in `[from, to)` (one network request in production).
pub type PlutoLoader = Box<dyn Fn(&[String], i64, i64) -> HashMap<String, Vec<pluto::Program>> + Send + Sync>;

pub struct PlutoGuide {
    channels: Vec<GuideChannel>,
    loader: PlutoLoader,
    now: Box<dyn Fn() -> i64 + Send + Sync>,
    /// (channel, window start) -> programmes overlapping that window.
    cache: Mutex<HashMap<(String, i64), Vec<GuideProgramme>>>,
}

impl PlutoGuide {
    pub fn new(channels: &[pluto::Channel], loader: PlutoLoader, now: Box<dyn Fn() -> i64 + Send + Sync>) -> Self {
        Self { channels: pluto_channels(channels), loader, now, cache: Mutex::new(HashMap::new()) }
    }

    fn missing(&self, ids: &[String], from: i64, to: i64) -> Vec<(String, i64)> {
        let cache = self.cache.lock().unwrap();
        let mut out = vec![];
        let mut w = window_of(from);
        while w < to {
            for id in ids {
                if !cache.contains_key(&(id.clone(), w)) {
                    out.push((id.clone(), w));
                }
            }
            w += WINDOW_SECS;
        }
        out
    }

    /// Load `[from, to)` for the visible channels, one request per missing window (W857).
    pub fn prefetch(&self, ids: &[String], from: i64, to: i64) {
        let missing = self.missing(ids, from, to);
        let mut windows: Vec<i64> = missing.iter().map(|(_, w)| *w).collect();
        windows.sort_unstable();
        windows.dedup();
        for w in windows {
            let need: Vec<String> = missing.iter().filter(|(_, mw)| *mw == w).map(|(id, _)| id.clone()).collect();
            let got = (self.loader)(&need, w, w + WINDOW_SECS);
            let now = (self.now)();
            let mut cache = self.cache.lock().unwrap();
            for id in need {
                let progs: Vec<GuideProgramme> = got.get(&id).map(|v| v.iter().filter(|p| p.stop > w && p.start < w + WINDOW_SECS).map(|p| pluto_programme(p, now)).collect()).unwrap_or_default();
                cache.insert((id, w), progs);
            }
        }
    }

    pub fn cached_windows(&self) -> usize {
        self.cache.lock().unwrap().len()
    }
}

impl GuideSource for PlutoGuide {
    fn layout(&self) -> GuideLayout {
        GuideLayout::Timeline
    }

    fn name(&self) -> &str {
        "Pluto"
    }

    fn channels(&self) -> Vec<GuideChannel> {
        self.channels.clone()
    }

    fn programmes(&self, channel_id: &str, from: i64, to: i64, _limit: usize) -> Vec<GuideProgramme> {
        self.prefetch(&[channel_id.to_string()], from, to);
        let cache = self.cache.lock().unwrap();
        let mut seen = HashSet::new();
        let mut out = vec![];
        let mut w = window_of(from);
        while w < to {
            if let Some(v) = cache.get(&(channel_id.to_string(), w)) {
                for p in v {
                    if p.end > from && p.start < to && seen.insert((p.start, p.title.clone())) {
                        out.push(p.clone());
                    }
                }
            }
            w += WINDOW_SECS;
        }
        out.sort_by_key(|p| p.start);
        out
    }
}

// ---------------------------------------------------------------- YouTube ---

pub struct YouTubeShelf {
    channels: Vec<GuideChannel>,
    entries: Vec<Entry>,
    watched: HashSet<String>,
}

impl YouTubeShelf {
    /// Rows are the channels that have videos (Shorts are hidden), the channel with the newest video first, numbered by
    /// position like TV channels. A channel with nothing new is simply not a channel on this TV.
    pub fn new(account: &Account, entries: Vec<Entry>) -> Self {
        let entries: Vec<Entry> = entries.into_iter().filter(|e| !e.short).collect();
        let mut newest: HashMap<&str, i64> = HashMap::new();
        for e in &entries {
            let t = newest.entry(e.channel_id.as_str()).or_insert(i64::MIN);
            *t = (*t).max(e.published);
        }
        let mut active: Vec<(i64, &crate::ytaccount::Channel)> = account.channels.iter().filter_map(|c| newest.get(c.id.as_str()).map(|t| (*t, c))).collect();
        active.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        let channels = active
            .into_iter()
            .enumerate()
            .map(|(i, (_, c))| GuideChannel { id: c.id.clone(), number: Some(i as u32 + 1), name: c.name.clone(), logo_url: None, streamable: true, source: "YouTube".into() })
            .collect();
        Self { channels, entries, watched: account.watched.iter().cloned().collect() }
    }

    fn of_channel(&self, channel_id: &str) -> Vec<&Entry> {
        let mut v: Vec<&Entry> = self.entries.iter().filter(|e| e.channel_id == channel_id).collect();
        v.sort_by(|a, b| b.published.cmp(&a.published));
        v
    }

    /// OK on a channel row plays its newest unwatched video; when everything is watched, the newest.
    pub fn newest_unwatched(&self, channel_id: &str) -> Option<&str> {
        let v = self.of_channel(channel_id);
        v.iter().find(|e| !self.watched.contains(&e.video_id)).or(v.first()).map(|e| e.video_id.as_str())
    }
}

impl GuideSource for YouTubeShelf {
    fn layout(&self) -> GuideLayout {
        GuideLayout::Shelf
    }

    fn name(&self) -> &str {
        "YouTube"
    }

    fn channels(&self) -> Vec<GuideChannel> {
        self.channels.clone()
    }

    fn programmes(&self, channel_id: &str, _from: i64, _to: i64, limit: usize) -> Vec<GuideProgramme> {
        self.of_channel(channel_id)
            .into_iter()
            .take(limit)
            .map(|e| GuideProgramme {
                id: e.video_id.clone(),
                title: e.title.clone(),
                start: e.published,
                end: e.published,
                description: e.views.map(|v| crate::youtube::watching_label(v)),
                description_from: Default::default(),
                poster_url: Some(crate::youtube::thumbnail_url(&e.video_id)),
                poster_from: Default::default(),
                badges: Badges::default(),
                watched: self.watched.contains(&e.video_id),
            })
            .collect()
    }
}

// --------------------------------------------------------- Jellyfin Live TV ---

/// Add the programmes in `extra` to `base`: per channel, sorted by start, a programme already there (same start) is
/// kept as it was. Used to extend the loaded guide with a later window (W857).
pub fn merge_guides(base: &mut HashMap<String, Vec<pluto::Program>>, extra: HashMap<String, Vec<pluto::Program>>) {
    for (ch, progs) in extra {
        let list = base.entry(ch).or_default();
        for p in progs {
            if !list.iter().any(|q| q.start == p.start) {
                list.push(p);
            }
        }
        list.sort_by_key(|p| p.start);
    }
}

/// Parse `/LiveTv/Programs` into guide programmes (pure).
pub fn parse_programs(v: &serde_json::Value) -> Vec<GuideProgramme> {
    let t = |s: &serde_json::Value| chrono::DateTime::parse_from_rfc3339(s.as_str().unwrap_or("")).ok().map(|d| d.timestamp());
    v["Items"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let (start, end) = (t(&p["StartDate"])?, t(&p["EndDate"])?);
                    Some(GuideProgramme {
                        id: p["Id"].as_str()?.to_string(),
                        title: p["Name"].as_str().unwrap_or("").to_string(),
                        start,
                        end,
                        description: p["Overview"].as_str().filter(|d| !d.trim().is_empty()).map(str::to_string),
                        description_from: Default::default(),
                        poster_url: None,
                        poster_from: Default::default(),
                        badges: Badges { new: p["IsNew"].as_bool().unwrap_or(false), live: p["IsLive"].as_bool().unwrap_or(false), hd: p["IsHD"].as_bool().unwrap_or(false), repeat: p["IsRepeat"].as_bool().unwrap_or(false), ..Default::default() },
                        watched: false,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Loads one channel's programmes for `[from, to)`.
pub type JellyfinLoader = Box<dyn Fn(&str, i64, i64) -> Vec<GuideProgramme> + Send + Sync>;

pub struct JellyfinLiveGuide {
    channels: Vec<GuideChannel>,
    loader: JellyfinLoader,
    pub can_record: bool,
    cache: Mutex<HashMap<(String, i64), Vec<GuideProgramme>>>,
}

impl JellyfinLiveGuide {
    /// `items` are the server's channels (`JellyfinVideo::live_channels`, number in `episode_number`).
    pub fn new(items: &[Item], loader: JellyfinLoader, can_record: bool) -> Self {
        let channels = items
            .iter()
            .map(|c| GuideChannel { id: c.id.clone(), number: c.episode_number, name: c.title.clone(), logo_url: None, streamable: true, source: "Jellyfin".into() })
            .collect();
        Self { channels, loader, can_record, cache: Mutex::new(HashMap::new()) }
    }
}

impl GuideSource for JellyfinLiveGuide {
    fn layout(&self) -> GuideLayout {
        GuideLayout::Timeline
    }

    fn name(&self) -> &str {
        "Jellyfin"
    }

    fn channels(&self) -> Vec<GuideChannel> {
        self.channels.clone()
    }

    fn programmes(&self, channel_id: &str, from: i64, to: i64, _limit: usize) -> Vec<GuideProgramme> {
        let mut out: Vec<GuideProgramme> = vec![];
        let mut w = window_of(from);
        while w < to {
            let hit = self.cache.lock().unwrap().get(&(channel_id.to_string(), w)).cloned();
            let v = match hit {
                Some(v) => v,
                None => {
                    let v = (self.loader)(channel_id, w, w + WINDOW_SECS);
                    self.cache.lock().unwrap().insert((channel_id.to_string(), w), v.clone());
                    v
                }
            };
            for p in v {
                if p.end > from && p.start < to && !out.iter().any(|x| x.id == p.id) {
                    out.push(p);
                }
            }
            w += WINDOW_SECS;
        }
        out.sort_by_key(|p| p.start);
        out
    }
}

/// Server channels sort beside Pluto by channel number (unnumbered last, stable), each keeping its
/// source badge; Channel Up/Down then walks this one list.
pub fn merge_timeline(sources: &[&dyn GuideSource]) -> Vec<GuideChannel> {
    let mut all: Vec<GuideChannel> = sources.iter().filter(|s| s.layout() == GuideLayout::Timeline).flat_map(|s| s.channels()).collect();
    all.sort_by_key(|c| c.number.unwrap_or(u32::MAX));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ytaccount::Channel as YtChannel;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn pch(id: &str, n: u32, stitched: bool) -> pluto::Channel {
        pluto::Channel { id: id.into(), name: id.into(), number: n, stitched, ..Default::default() }
    }

    fn prog(title: &str, start: i64, stop: i64) -> pluto::Program {
        pluto::Program { title: title.into(), start, stop, ..Default::default() }
    }

    type Calls = Arc<Mutex<Vec<(Vec<String>, i64)>>>;

    fn pluto_guide(calls: Calls) -> PlutoGuide {
        let loader: PlutoLoader = Box::new(move |ids, from, _to| {
            calls.lock().unwrap().push((ids.to_vec(), from));
            ids.iter().map(|id| (id.clone(), vec![prog("A", from - 600, from + 3600), prog("B", from + 3600, from + 7200 + 600)])).collect()
        });
        PlutoGuide::new(&[pch("c1", 4, true), pch("c2", 5, true), pch("c3", 6, false)], loader, Box::new(|| 100_000))
    }

    /// What `ui/lb.rs::push_timeline` builds: the Live tab's loaded guide behind a loader, no network.
    #[test]
    fn the_loaded_guide_drives_the_timeline_and_ok_tunes__and_a_later_window_extends_the_guide_without_duplicati() {
        // Merged from `the_loaded_guide_drives_the_timeline_and_ok_tunes_by_number` and `a_later_window_extends_the_guide_without_duplicating`; each runs in its own closure.
        (|| {
        use leanback::screen::{Effect, Screen};
        let now = 100_000i64;
        let mut snapshot: HashMap<String, Vec<pluto::Program>> = HashMap::new();
        snapshot.insert("c1".into(), vec![prog("Now on 4", now - 600, now + 1800)]);
        snapshot.insert("c2".into(), vec![prog("Now on 5", now - 600, now + 1800)]);
        let loader: PlutoLoader = Box::new(move |ids, _f, _t| ids.iter().filter_map(|id| snapshot.get(id).map(|p| (id.clone(), p.clone()))).collect());
        let src = PlutoGuide::new(&[pch("c1", 4, true), pch("c2", 5, true)], loader, Box::new(move || now));
        let mut g = leanback::guide_model::TimelineGuide::new(Box::new(src), now);
        let fx = g.handle(leanback::Action::Ok, 0);
        assert!(fx.contains(&Effect::Tune(4)), "OK on the airing programme of the first channel tunes channel 4: {fx:?}");
        g.handle(leanback::Action::Down, 10);
        let fx = g.handle(leanback::Action::Ok, 20);
        assert!(fx.contains(&Effect::Tune(5)), "{fx:?}");
    })();
        (|| {
        let mut base: HashMap<String, Vec<pluto::Program>> = HashMap::new();
        base.insert("c1".into(), vec![prog("A", 0, 100), prog("B", 100, 200)]);
        let mut extra: HashMap<String, Vec<pluto::Program>> = HashMap::new();
        extra.insert("c1".into(), vec![prog("B again", 100, 200), prog("C", 200, 300)]);
        extra.insert("c2".into(), vec![prog("X", 0, 50)]);
        merge_guides(&mut base, extra);
        let titles: Vec<&str> = base["c1"].iter().map(|p| p.title.as_str()).collect();
        assert_eq!(titles, ["A", "B", "C"], "the overlap keeps the original; the new one is appended in order");
        assert_eq!(base["c2"].len(), 1);
    })();
    }

    #[test]
    fn pluto_channels_keep_numbers_and_mark_unstreamable() {
        let g = pluto_guide(Default::default());
        let c = g.channels();
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].number, Some(4));
        assert!(!c[2].streamable);
        assert_eq!(g.layout(), GuideLayout::Timeline);
    }

    /// W857 acceptance: no full 24 h fetch for all channels at once.
    #[test]
    fn pluto_loads_only_the_visible_window_for_the_visible_channels_and_pluto_caches_windows_and_never_refetches() {
        // Merged from `pluto_loads_only_the_visible_window_for_the_visible_channels` and `pluto_caches_windows_and_never_refetches`; each runs in its own closure.
        (|| {
        let calls: Calls = Default::default();
        let g = pluto_guide(calls.clone());
        let w = window_of(100_000);
        g.prefetch(&["c1".into(), "c2".into()], w, w + 3600);
        let c = calls.lock().unwrap().clone();
        assert_eq!(c.len(), 1, "one request for both channels");
        assert_eq!(c[0].0, vec!["c1".to_string(), "c2".to_string()]);
        assert_eq!(c[0].1, w);
        assert_eq!(g.cached_windows(), 2, "c3 was never asked for");
    })();
        (|| {
        let calls: Calls = Default::default();
        let g = pluto_guide(calls.clone());
        let w = window_of(100_000);
        let a = g.programmes("c1", w, w + 3600, 0);
        let b = g.programmes("c1", w, w + 3600, 0);
        assert_eq!(a, b);
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert!(a.iter().any(|p| p.title == "A"));
    })();
    }

    #[test]
    fn pluto_programmes_are_sorted_deduped_across_window_edges_and_a_far_window_costs_one_more_request_only() {
        // Merged from `pluto_programmes_are_sorted_deduped_across_window_edges` and `a_far_window_costs_one_more_request_only`; each runs in its own closure.
        (|| {
        let calls: Calls = Default::default();
        let g = pluto_guide(calls);
        let w = window_of(100_000);
        let v = g.programmes("c1", w, w + 2 * WINDOW_SECS, 0);
        let starts: Vec<i64> = v.iter().map(|p| p.start).collect();
        let mut sorted = starts.clone();
        sorted.sort();
        assert_eq!(starts, sorted);
        let mut uniq = starts.clone();
        uniq.dedup();
        assert_eq!(uniq, starts, "a programme spanning two windows appears once");
    })();
        (|| {
        let calls: Calls = Default::default();
        let g = pluto_guide(calls.clone());
        let w = window_of(100_000);
        g.programmes("c1", w, w + 600, 0);
        g.programmes("c1", w + 24 * 3600, w + 24 * 3600 + 600, 0);
        assert_eq!(calls.lock().unwrap().len(), 2);
    })();
    }

    fn entry(vid: &str, ch: &str, t: i64) -> Entry {
        Entry { video_id: vid.into(), title: format!("V {vid}"), channel: ch.into(), channel_id: ch.into(), published: t, views: None, short: false, live: false }
    }

    fn shelf() -> YouTubeShelf {
        let acct = Account {
            channels: vec![YtChannel { id: "UC1".into(), name: "One".into() }, YtChannel { id: "UC2".into(), name: "Two".into() }],
            watched: vec!["v3".into()],
            ..Default::default()
        };
        YouTubeShelf::new(&acct, vec![entry("v1", "UC1", 100), entry("v3", "UC1", 300), entry("v2", "UC1", 200), entry("w1", "UC2", 50)])
    }

    #[test]
    fn shelf_rows_are_newest_first_with_positions_as_numb_and_ok_on_a_row_plays_the_newest_unwatched() {
        // Merged from `shelf_rows_are_newest_first_with_positions_as_numbers_and_watched_marks` and `ok_on_a_row_plays_the_newest_unwatched`; each runs in its own closure.
        (|| {
        let s = shelf();
        assert_eq!(s.layout(), GuideLayout::Shelf);
        let ch = s.channels();
        assert_eq!((ch[0].number, ch[1].number), (Some(1), Some(2)));
        let v = s.programmes("UC1", 0, 0, 10);
        assert_eq!(v.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["v3", "v2", "v1"]);
        assert!(v[0].watched && !v[1].watched);
        assert_eq!(s.programmes("UC1", 0, 0, 2).len(), 2, "limit");
    })();
        (|| {
        let s = shelf();
        assert_eq!(s.newest_unwatched("UC1"), Some("v2"), "v3 is newest but watched");
        assert_eq!(s.newest_unwatched("UC2"), Some("w1"));
        assert_eq!(s.newest_unwatched("nope"), None);
    })();
    }

    #[test]
    fn when_everything_is_watched_the_newest_plays_and_jellyfin_programs_parse_with_badges() {
        // Merged from `when_everything_is_watched_the_newest_plays` and `jellyfin_programs_parse_with_badges`; each runs in its own closure.
        (|| {
        let acct = Account { channels: vec![YtChannel { id: "UC1".into(), name: "One".into() }], watched: vec!["a".into(), "b".into()], ..Default::default() };
        let s = YouTubeShelf::new(&acct, vec![entry("a", "UC1", 1), entry("b", "UC1", 2)]);
        assert_eq!(s.newest_unwatched("UC1"), Some("b"));
    })();
        (|| {
        let v = serde_json::json!({"Items":[
            {"Id":"p1","Name":"News","StartDate":"2026-11-28T10:00:00.0000000Z","EndDate":"2026-11-28T11:00:00.0000000Z","Overview":"Top","IsNew":true,"IsHD":true},
            {"Id":"p2","Name":"Bad","StartDate":"nope","EndDate":"x"},
            {"Name":"no id","StartDate":"2026-11-28T10:00:00Z","EndDate":"2026-11-28T11:00:00Z"}]});
        let p = parse_programs(&v);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].end - p[0].start, 3600);
        assert!(p[0].badges.new && p[0].badges.hd && !p[0].badges.repeat);
        assert_eq!(p[0].description.as_deref(), Some("Top"));
    })();
    }

    #[test]
    fn jellyfin_guide_loads_per_channel_window_once_and_m_and_shelf_sources_are_not_part_of_the_timeline_merge() {
        // Merged from `jellyfin_guide_loads_per_channel_window_once_and_merges_beside_pluto` and `shelf_sources_are_not_part_of_the_timeline_merge`; each runs in its own closure.
        (|| {
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        let loader: JellyfinLoader = Box::new(move |id, from, _| {
            n2.fetch_add(1, Ordering::SeqCst);
            vec![GuideProgramme { id: format!("{id}-{from}"), title: "T".into(), start: from, end: from + 3600, description: None, description_from: Default::default(), poster_url: None, poster_from: Default::default(), badges: Default::default(), watched: false }]
        });
        let items = vec![Item { id: "j1".into(), title: "Server One".into(), episode_number: Some(5), ..Default::default() }, Item { id: "j2".into(), title: "Late".into(), episode_number: None, ..Default::default() }];
        let j = JellyfinLiveGuide::new(&items, loader, true);
        let w = window_of(100_000);
        j.programmes("j1", w, w + 600, 0);
        j.programmes("j1", w, w + 600, 0);
        assert_eq!(n.load(Ordering::SeqCst), 1);
        assert!(j.can_record);
        let p = pluto_guide(Default::default());
        let merged = merge_timeline(&[&p, &j]);
        let order: Vec<_> = merged.iter().map(|c| (c.source.as_str(), c.number)).collect();
        assert_eq!(order, vec![("Pluto", Some(4)), ("Pluto", Some(5)), ("Jellyfin", Some(5)), ("Pluto", Some(6)), ("Jellyfin", None)]);
    })();
        (|| {
        let s = shelf();
        let p = pluto_guide(Default::default());
        assert_eq!(merge_timeline(&[&s, &p]).len(), 3);
    })();
    }

    /// Live check against the real Pluto feed: `cargo test -p mde-video live_pluto_guide -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_pluto_guide() {
        let now = chrono::Utc::now().timestamp();
        let sess = pluto::start_session(now).expect("Pluto session");
        let chans = sess.channels().expect("Pluto channels");
        assert!(chans.len() > 50, "got {} channels", chans.len());
        let sess2 = sess.clone();
        let loader: PlutoLoader = Box::new(move |ids, from, to| {
            let start = chrono::DateTime::<chrono::Utc>::from_timestamp(from, 0).unwrap();
            sess2.guide(ids, start, ((to - from) / 60).max(1) as u32)
        });
        let g = PlutoGuide::new(&chans, loader, Box::new(move || now));
        let listed = g.channels();
        let streamable: Vec<_> = listed.iter().filter(|c| c.streamable).take(8).collect();
        assert!(!streamable.is_empty());
        let t0 = std::time::Instant::now();
        let mut with_programmes = 0;
        for c in &streamable {
            let p = g.programmes(&c.id, now, now + 4 * 3600, 50);
            println!("{:>4} {:<28} {} programmes, first: {:?}", c.number.unwrap_or(0), c.name, p.len(), p.first().map(|x| (&x.title, x.end - x.start)));
            if !p.is_empty() {
                assert!(p.windows(2).all(|w| w[0].start <= w[1].start), "sorted by start");
                with_programmes += 1;
            }
        }
        println!("{} channels listed, {} with programmes, {:?}", listed.len(), with_programmes, t0.elapsed());
        assert!(with_programmes >= 4, "most channels should have a guide");
    }

    #[test]
    fn the_shelf_hides_shorts_and_channels_with_nothing_and_puts_the_newest_channel_first() {
        let acct = Account {
            channels: vec![
                YtChannel { id: "old".into(), name: "Old".into() },
                YtChannel { id: "empty".into(), name: "Empty".into() },
                YtChannel { id: "fresh".into(), name: "Fresh".into() },
                YtChannel { id: "shortsonly".into(), name: "Shorts only".into() },
            ],
            ..Default::default()
        };
        let mut sh = entry("s1", "shortsonly", 900);
        sh.short = true;
        let s = YouTubeShelf::new(&acct, vec![entry("o1", "old", 100), entry("f1", "fresh", 500), sh]);
        let ch = s.channels();
        assert_eq!(ch.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Fresh", "Old"], "no empty channel, no channel with only Shorts, newest first");
        assert_eq!((ch[0].number, ch[1].number), (Some(1), Some(2)));
        assert!(s.programmes("shortsonly", 0, 0, 10).is_empty());
    }
}
