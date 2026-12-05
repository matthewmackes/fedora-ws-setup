//! The YouTube channel guide: your subscriptions are the channels (rows) and each channel's posts are its programming, drawn on
//! the same time grid as Live TV. The data comes from the cached feed, the cached video lengths and the account file, so it opens
//! at once; lengths are topped up in the background and the grid is rebuilt when they arrive.

use leanback::guide_model::TimelineGuide;
use leanback::host::tv::SharedScreen;
use leanback::screen::{Route, Screen};
use nv::ytguide::{Durations, YouTubeGuide};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

/// What a play request from the guide carries: `yt:play<RS><channel id><RS><video id>` with RS = U+001E.
pub const PLAY_PREFIX: &str = "yt:play\u{1e}";

thread_local! {
    static SLOT: RefCell<Option<Slot>> = const { RefCell::new(None) };
}

pub struct Slot {
    pub guide: Rc<RefCell<TimelineGuide>>,
}

impl Slot {
    pub fn with<R>(f: impl FnOnce(&Slot) -> R) -> Option<R> {
        SLOT.with(|s| s.borrow().as_ref().map(f))
    }

    pub fn clear_if_closed(routes: &[Route]) {
        if !routes.iter().any(|r| matches!(r, Route::YouTubeGuide)) {
            SLOT.with(|s| *s.borrow_mut() = None);
        }
    }
}

fn avatar_url(channel_id: &str) -> Option<String> {
    nv::ytavatar::cached(channel_id).map(|p| format!("file://{}", p.display()))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The guide source from what is on disk.
fn source(anchor: i64) -> Option<YouTubeGuide> {
    let entries = nv::ytfeed::load_cache(&nv::ytfeed::cache_path()).map(|c| c.entries).unwrap_or_default();
    if entries.is_empty() {
        return None;
    }
    let acct = nv::ytaccount::load(&nv::ytaccount::path());
    let names: Vec<(String, String)> = acct.channels.iter().map(|c| (c.id.clone(), c.name.clone())).collect();
    let watched: HashSet<String> = acct.watched.iter().cloned().collect();
    Some(YouTubeGuide::new(&names, entries, watched, Durations::load(), anchor, avatar_url))
}

/// Start fetching what the guide is missing: a fresh feed when the cache is old, the channel avatars, and the video lengths.
fn top_up() {
    let now_s = now();
    let stale = nv::ytfeed::load_cache(&nv::ytfeed::cache_path()).map(|c| !nv::ytfeed::is_fresh(&c, now_s)).unwrap_or(true);
    let acct = nv::ytaccount::load(&nv::ytaccount::path());
    let ids = acct.channel_ids();
    let ids2 = ids.clone();
    std::thread::spawn(move || {
        if stale {
            let _ = nv::ytfeed::refresh_cache(&nv::ytaccount::path(), &nv::ytfeed::cache_path(), now());
        }
        nv::ytavatar::ensure_many(&ids2, 60);
    });
    let known: Vec<(String, String)> = nv::ytfeed::load_cache(&nv::ytfeed::cache_path()).map(|c| c.entries.into_iter().map(|e| (e.channel_id, e.video_id)).collect()).unwrap_or_default();
    nv::ytguide::refresh_in_background(ids, known);
}

fn build() -> Option<TimelineGuide> {
    let anchor = now() - now() % 60;
    let src = source(anchor)?;
    let mut guide = TimelineGuide::new(Box::new(src), anchor);
    guide.set_on_demand(Route::YouTubeGuide, PLAY_PREFIX);
    guide.set_timezone(chrono::Local::now().offset().local_minus_utc());
    Some(guide)
}

/// Open the YouTube guide screen.
pub fn open() -> Box<dyn Screen> {
    top_up();
    let guide = build().unwrap_or_else(|| {
        // Nothing cached yet: an empty guide that fills in once the feed arrives and the screen is opened again.
        let src = YouTubeGuide::new(&[], Vec::new(), HashSet::new(), Durations::default(), now(), |_| None);
        let mut g = TimelineGuide::new(Box::new(src), now());
        g.set_on_demand(Route::YouTubeGuide, PLAY_PREFIX);
        g
    });
    let rc = Rc::new(RefCell::new(guide));
    SLOT.with(|s| *s.borrow_mut() = Some(Slot { guide: rc.clone() }));
    Box::new(SharedScreen(rc))
}

/// More video lengths have arrived: rebuild the grid in place (the focus stays on the same channel).
pub fn refresh_if_lengths_arrived() -> bool {
    if !nv::ytguide::LENGTHS_UPDATED.swap(false, std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    Slot::with(|s| {
        let (tz, rows, cols, number) = {
            let g = s.guide.borrow();
            (g.timezone(), g.viewport_rows(), g.cols(), g.focused_channel().and_then(|c| c.number))
        };
        let Some(mut fresh) = build() else { return false };
        fresh.set_timezone(tz);
        fresh.set_viewport(rows, cols);
        if let Some(n) = number {
            fresh.focus_number(n);
        }
        *s.guide.borrow_mut() = fresh;
        true
    })
    .unwrap_or(false)
}

/// The video that plays after `video_id` on `channel_id`'s schedule, with its title.
pub fn next_after(channel_id: &str, video_id: &str) -> Option<(String, String)> {
    let g = source(now())?;
    let next = g.next_after(channel_id, video_id)?;
    let title = nv::ytfeed::load_cache(&nv::ytfeed::cache_path())?.entries.into_iter().find(|e| e.video_id == next).map(|e| e.title).unwrap_or_default();
    Some((next, title))
}

/// A video's title and channel name from the cached feed.
pub fn describe(video_id: &str) -> Option<(String, String)> {
    nv::ytfeed::load_cache(&nv::ytfeed::cache_path())?.entries.into_iter().find(|e| e.video_id == video_id).map(|e| (e.title, e.channel))
}

/// What the playback bar shows for a video: title, channel, published (unix), thumbnail.
pub fn details(video_id: &str) -> Option<(String, String, i64, String)> {
    nv::ytfeed::load_cache(&nv::ytfeed::cache_path())?.entries.into_iter().find(|e| e.video_id == video_id).map(|e| (e.title, e.channel, e.published, nv::ytguide::thumbnail(&e.video_id)))
}
