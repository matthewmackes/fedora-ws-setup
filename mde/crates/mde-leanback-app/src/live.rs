//! Live TV guide for the settop host: Pluto timeline model + slot for the GTK TimelineView.

use leanback::guide_model::TimelineGuide;
use leanback::host::tv::SharedScreen;
use leanback::screen::{Route, Screen};
use nv::lb::guide_src::{PlutoGuide, PlutoLoader};
use nv::pluto::{self, Channel, Session};
use nv::plutocache::{DiskCache, Stats};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Mutex;

thread_local! {
    static SLOT: RefCell<Option<LiveSlot>> = const { RefCell::new(None) };
}

pub struct LiveSlot {
    pub guide: Rc<RefCell<TimelineGuide>>,
    session: RefCell<Option<Session>>,
    channels: RefCell<Vec<Channel>>,
    last: RefCell<Option<usize>>,
}

static PENDING: Mutex<Option<(Session, pluto::LiveSnapshot)>> = Mutex::new(None);
static NOTE: Mutex<Option<String>> = Mutex::new(None);
/// A Samsung TV Plus or Tubi refresh finished: the guide on screen should be rebuilt with it.
static FAST_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Pluto's lineup with Samsung TV Plus's and Tubi's (from their disk caches) mixed in. A service that has not been fetched yet
/// is skipped quietly; it joins when its refresh finishes.
pub(crate) fn merged(mut snap: pluto::LiveSnapshot) -> pluto::LiveSnapshot {
    if let Some(sam) = nv::samsungtv::load_cached(nv::samsungtv::DEFAULT_REGION) {
        nv::fastchannels::merge_into(&mut snap.channels, &mut snap.categories, &mut snap.guide, sam);
    }
    if let Some(tubi) = nv::tubitv::load_cached() {
        nv::fastchannels::merge_into(&mut snap.channels, &mut snap.categories, &mut snap.guide, tubi);
    }
    // The house channel, when the commercials library is installed.
    if !crate::commercials::library().is_empty() {
        nv::fastchannels::merge_into(&mut snap.channels, &mut snap.categories, &mut snap.guide, nv::mbo::snapshot(chrono::Utc::now().timestamp()));
    }
    // One lineup in channel-number order, so the services are intermixed (unnumbered channels stay last, in their order).
    snap.channels.sort_by_key(|c| if c.number == 0 { u32::MAX } else { c.number });
    snap
}

impl LiveSlot {
    pub fn with<R>(f: impl FnOnce(&LiveSlot) -> R) -> Option<R> {
        SLOT.with(|s| s.borrow().as_ref().map(f))
    }

    /// Drop the slot only when LiveGuide is no longer anywhere on the stack (Playback may sit above it).
    pub fn clear_if_closed(routes: &[Route]) {
        if !routes.iter().any(|r| matches!(r, Route::LiveGuide)) {
            SLOT.with(|s| *s.borrow_mut() = None);
        }
    }

    /// Resolve a channel id or number to an HLS URI (starts a Pluto session if needed).
    pub fn stream_uri(&self, spec: &str) -> Result<String, String> {
        let ch = self
            .channels
            .borrow()
            .iter()
            .find(|c| c.id == spec || c.number.to_string() == spec || (c.number > 0 && format!("{}", c.number) == spec))
            .cloned()
            .ok_or_else(|| format!("No channel {spec}"))?;
        if let Some(i) = self.channels.borrow().iter().position(|c| c.id == ch.id) {
            *self.last.borrow_mut() = Some(i);
        }
        // Samsung TV Plus plays from its own redirect; there is no Pluto session to start.
        if nv::samsungtv::is_samsung(&ch.id) {
            return Ok(nv::samsungtv::stream_url(&ch.id));
        }
        // The MBO house channel plays from the local library.
        if nv::mbo::is_mbo(&ch.id) {
            return Ok(nv::mbo::STREAM.to_string());
        }
        // A Tubi channel carries its own stream address.
        if nv::tubitv::is_tubi(&ch.id) {
            return Ok(ch.slug.clone());
        }
        let mut sess = self.session.borrow_mut();
        if sess.is_none() {
            let now = chrono::Utc::now().timestamp();
            *sess = Some(pluto::start_session_retry(now).map_err(|e| e.to_string())?);
        }
        let s = sess.as_ref().ok_or_else(|| "no Pluto session".to_string())?;
        Ok(s.stream_url(&ch.id))
    }

    /// The stream address of a channel without choosing it (no change to the channel that Ch+/Ch- steps from, no new session).
    pub fn peek_uri(&self, id: &str) -> Option<String> {
        let ch = self.channels.borrow().iter().find(|c| c.id == id).cloned()?;
        if nv::mbo::is_mbo(&ch.id) {
            return None;
        }
        if nv::samsungtv::is_samsung(&ch.id) {
            return Some(nv::samsungtv::stream_url(&ch.id));
        }
        if nv::tubitv::is_tubi(&ch.id) {
            return Some(ch.slug.clone());
        }
        self.session.borrow().as_ref().map(|s| s.stream_url(&ch.id))
    }

    /// A channel's number and name, for the cache popup.
    pub fn label(&self, id: &str) -> Option<(u32, String)> {
        self.channels.borrow().iter().find(|c| c.id == id).map(|c| (c.number, c.name.clone()))
    }

    /// The channels worth having ready after tuning `id`: the favourites just before and after it, and the guide channels just
    /// before and after it (EPIC-CACHE Q9-13).
    pub fn warm_targets(&self, id: &str, favourites: &[String]) -> Vec<String> {
        let channels = self.channels.borrow();
        let ids: Vec<&str> = channels.iter().map(|c| c.id.as_str()).collect();
        neighbours(&ids, id, favourites)
    }

    /// Throw away the Pluto session so the next stream address starts a fresh one (a session can go stale in a bad connection).
    pub fn reset_session(&self) {
        *self.session.borrow_mut() = None;
    }

    pub fn channel_for_tune(&self, n: u32) -> Option<Channel> {
        self.channels.borrow().iter().find(|c| c.number == n).cloned()
    }

    /// Next or previous channel in the Pluto lineup. Wraps. Desktop Channel Up/Down.
    pub fn step(&self, delta: i32) -> Option<Channel> {
        let channels = self.channels.borrow();
        let n = channels.len();
        if n == 0 {
            return None;
        }
        let i = self.last.borrow().unwrap_or(0).min(n - 1);
        let j = (i as i32 + delta).rem_euclid(n as i32) as usize;
        drop(channels);
        *self.last.borrow_mut() = Some(j);
        self.channels.borrow().get(j).cloned()
    }

    /// A background refresh finished: swap in the new lineup and schedule, keeping the focused channel.
    fn apply(&self, session: Session, snap: pluto::LiveSnapshot) -> bool {
        *self.session.borrow_mut() = Some(session);
        self.apply_snapshot(merged(snap))
    }

    /// Rebuild the guide from what is on disk (after the Samsung lineup arrived), keeping the focused channel.
    fn reapply_from_disk(&self) -> bool {
        let now = chrono::Utc::now().timestamp();
        let Some(snap) = pluto::load_from_disk(&DiskCache::default_location(), &Stats::default(), now) else { return false };
        self.apply_snapshot(merged(snap))
    }

    fn apply_snapshot(&self, snap: pluto::LiveSnapshot) -> bool {
        let tz = self.guide.borrow().timezone();
        let rows = self.guide.borrow().viewport_rows();
        let cols = self.guide.borrow().cols();
        let number = self.guide.borrow().focused_channel().and_then(|c| c.number);
        let now = chrono::Utc::now().timestamp();
        let mut guide = guide_from_snapshot(&snap, now);
        guide.set_timezone(tz);
        guide.set_viewport(rows, cols);
        if let Some(n) = number {
            guide.focus_number(n);
        }
        *self.guide.borrow_mut() = guide;
        let stitched: Vec<Channel> = snap.channels.into_iter().filter(|c| c.stitched).collect();
        *self.channels.borrow_mut() = stitched;
        true
    }
}

/// Apply a finished Pluto refresh, if one is waiting. Returns true when the guide on screen changed.
pub fn poll() -> bool {
    if FAST_DONE.swap(false, std::sync::atomic::Ordering::Relaxed) && LiveSlot::with(|s| s.reapply_from_disk()).unwrap_or(false) {
        return true;
    }
    let pending = PENDING.lock().ok().and_then(|mut g| g.take());
    match pending {
        Some((session, snap)) => LiveSlot::with(|s| s.apply(session, snap)).unwrap_or(false),
        None => false,
    }
}

/// One status line from the refresh ("Updating the guide…", then "Guide updated").
pub fn take_note() -> Option<String> {
    NOTE.lock().ok().and_then(|mut n| n.take())
}

/// The channel before and after `id` in the whole lineup, and before and after it among the `favourites` (wrapping round).
fn neighbours(all: &[&str], id: &str, favourites: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |c: &str| {
        if c != id && !out.iter().any(|o| o == c) {
            out.push(c.to_string());
        }
    };
    let favs: Vec<&str> = all.iter().copied().filter(|c| favourites.iter().any(|f| f == c)).collect();
    // Among the favourites: the next one up and down from where `id` sits in the lineup order.
    if !favs.is_empty() {
        let at = all.iter().position(|c| *c == id).unwrap_or(0);
        let after = all.iter().cycle().skip(at + 1).take(all.len()).find(|c| favs.contains(c));
        let before = all.iter().rev().cycle().skip(all.len() - at).take(all.len()).find(|c| favs.contains(c));
        for c in [before, after].into_iter().flatten() {
            push(c);
        }
    }
    if let Some(at) = all.iter().position(|c| *c == id) {
        if !all.is_empty() {
            push(all[(at + 1) % all.len()]);
            push(all[(at + all.len() - 1) % all.len()]);
        }
    }
    out
}

fn favourites_path() -> std::path::PathBuf {
    dirs::data_dir().unwrap_or_else(|| std::path::PathBuf::from(".")).join("neighbourhood-video").join("live-favourites.json")
}

/// The channels starred in the Live guide (a missing or damaged file is an empty list).
pub fn load_favourites() -> Vec<String> {
    read_favourites(&favourites_path())
}

fn read_favourites(path: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Star or un-star a channel and keep the list on disk.
pub fn save_favourite(id: &str, on: bool) {
    write_favourite(&favourites_path(), id, on);
}

fn write_favourite(path: &std::path::Path, id: &str, on: bool) {
    let mut list = read_favourites(path);
    list.retain(|c| c != id);
    if on {
        list.push(id.to_string());
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if serde_json::to_string(&list).ok().and_then(|j| std::fs::write(&tmp, j).ok()).is_some() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn guide_from_snapshot(snap: &pluto::LiveSnapshot, now: i64) -> TimelineGuide {
    let stitched: Vec<Channel> = snap.channels.iter().filter(|c| c.stitched).cloned().collect();
    let guide_map = Mutex::new(snap.guide.clone());
    let loader: PlutoLoader = Box::new(move |ids, _from, _to| {
        let g = guide_map.lock().unwrap();
        ids.iter().filter_map(|id| g.get(id).cloned().map(|p| (id.clone(), p))).collect()
    });
    let src = PlutoGuide::new(&stitched, loader, Box::new(|| chrono::Utc::now().timestamp()));
    let mut guide = TimelineGuide::new(Box::new(src), now);
    guide.set_timezone(chrono::Local::now().offset().local_minus_utc());
    guide.set_favourites(load_favourites());
    let names: HashMap<&str, &str> = snap.categories.iter().map(|c| (c.id.as_str(), c.name.as_str())).collect();
    let map: HashMap<String, String> = snap
        .channels
        .iter()
        .filter(|c| c.stitched)
        .filter_map(|c| c.category_ids.iter().find_map(|id| names.get(id.as_str())).map(|n| (c.id.clone(), (*n).to_string())))
        .collect();
    guide.set_categories(map);
    guide
}

/// Build the Live guide screen (from Pluto disk cache, else a short network refresh).
pub fn open_live_guide() -> Box<dyn Screen> {
    let now = chrono::Utc::now().timestamp();
    let cache = DiskCache::default_location();
    let stats = Stats::default();
    let mut snap = pluto::load_from_disk(&cache, &stats, now);
    let mut session = None;
    if snap.as_ref().map(|s| s.channels.is_empty()).unwrap_or(true) {
        match pluto::refresh(&cache, &stats, now) {
            Ok((sess, s)) => {
                session = Some(sess);
                snap = Some(s);
            }
            Err(e) => {
                eprintln!("mde-leanback: Pluto refresh failed: {e:#}");
            }
        }
    }
    let (channels, guide_map, categories) = match snap {
        Some(s) => (s.channels, s.guide, s.categories),
        None => (Vec::new(), HashMap::new(), Vec::new()),
    };
    let covers_now = guide_map.values().any(|ps| ps.iter().any(|p| p.start <= now && now < p.stop));
    let guide_fresh = cache.load(nv::plutocache::Kind::Guide, now).is_some_and(|c| c.fresh);
    if !covers_now || !guide_fresh {
        if let Ok(mut n) = NOTE.lock() {
            *n = Some("Updating the guide\u{2026}".into());
        }
        std::thread::spawn(|| {
            let now = chrono::Utc::now().timestamp();
            let cache = DiskCache::default_location();
            let stats = Stats::default();
            match pluto::refresh(&cache, &stats, now) {
                Ok((session, snap)) => {
                    tracing::info!(channels = snap.channels.len(), programmes = snap.guide.values().map(|v| v.len()).sum::<usize>(), "live guide refreshed");
                    if let Ok(mut g) = PENDING.lock() {
                        *g = Some((session, snap));
                    }
                    if let Ok(mut n) = NOTE.lock() {
                        *n = Some("Guide updated".into());
                    }
                }
                Err(e) => {
                    tracing::warn!("live guide refresh failed: {e:#}");
                    if let Ok(mut n) = NOTE.lock() {
                        *n = Some("Couldn't update the guide".into());
                    }
                }
            }
        });
    }
    let snap = merged(pluto::LiveSnapshot { channels, categories, guide: guide_map });
    if !nv::samsungtv::is_fresh() {
        std::thread::spawn(|| match nv::samsungtv::refresh(nv::samsungtv::DEFAULT_REGION) {
            Ok(s) => {
                tracing::info!(channels = s.channels.len(), "Samsung TV Plus lineup refreshed");
                FAST_DONE.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            Err(e) => tracing::warn!("Samsung TV Plus refresh failed: {e:#}"),
        });
    }
    if !nv::tubitv::is_fresh() {
        std::thread::spawn(|| match nv::tubitv::refresh() {
            Ok(s) => {
                tracing::info!(channels = s.channels.len(), "Tubi lineup refreshed");
                FAST_DONE.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            Err(e) => tracing::warn!("Tubi refresh failed: {e:#}"),
        });
    }
    let stitched: Vec<Channel> = snap.channels.iter().filter(|c| c.stitched).cloned().collect();
    let guide = guide_from_snapshot(&snap, now);
    let rc = Rc::new(RefCell::new(guide));
    SLOT.with(|s| {
        *s.borrow_mut() = Some(LiveSlot {
            guide: rc.clone(),
            session: RefCell::new(session),
            channels: RefCell::new(stitched),
            last: RefCell::new(None),
        });
    });
    Box::new(SharedScreen(rc))
}

#[cfg(test)]
mod favourite_tests {
    use super::*;

    #[test]
    fn neighbours_are_the_favourites_around_it_then_the_guide_channels_around_it() {
        let all = ["a", "b", "c", "d", "e", "f"];
        let favs = vec!["a".to_string(), "e".to_string()];
        assert_eq!(neighbours(&all, "c", &favs), ["a", "e", "d", "b"], "favourites first, then the plain neighbours");
        assert_eq!(neighbours(&all, "a", &favs), ["e", "b", "f"], "wraps, and never lists itself or repeats");
        assert_eq!(neighbours(&all, "c", &[]), ["d", "b"]);
        assert!(neighbours(&[], "x", &[]).is_empty());
    }

    #[test]
    fn starred_channels_are_kept_in_order_and_unstarring_removes_them() {
        let dir = std::env::temp_dir().join(format!("mde-fav-{}", std::process::id()));
        let path = dir.join("fav.json");
        assert!(read_favourites(&path).is_empty());
        write_favourite(&path, "tubi:1", true);
        write_favourite(&path, "p2", true);
        write_favourite(&path, "tubi:1", true);
        assert_eq!(read_favourites(&path), ["p2", "tubi:1"], "no duplicates; the colon in an id is fine");
        write_favourite(&path, "p2", false);
        assert_eq!(read_favourites(&path), ["tubi:1"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
