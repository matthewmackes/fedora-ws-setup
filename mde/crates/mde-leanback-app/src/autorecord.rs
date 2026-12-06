//! Automatic recording of favourite channels (EPIC-CACHE C6): every half hour, the programmes coming up in the next few hours on
//! the channels you starred are scheduled, except anything you already have on your server. The rule is [`pick`] (all tested);
//! [`start`] runs it. Turn it off by creating the file `autorecord-off` beside the queue.

use crate::{cachework, jf, live};
use mde_media_core::cachejobs::Queue;
use nv::pluto::{Channel, Program};
use nv::plutocache::{DiskCache, Stats};
use std::collections::HashMap;
use std::time::Duration;

/// How far ahead programmes are scheduled.
pub const HORIZON_SECS: i64 = 6 * 3600;
/// Shorter than this is not worth recording (idents, trailers, filler).
pub const MIN_SECS: i64 = 5 * 60;
/// Longer than this is a block of filler, not a programme.
pub const MAX_SECS: i64 = 4 * 3600;
/// At most this many scheduled recordings waiting at once.
pub const MAX_WAITING: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub channel: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
}

/// The programmes to schedule: on favourite channels, still to come (or on now with at least [`MIN_SECS`] left), within the
/// horizon, long enough, and not a film that `on_server` says you already have. Soonest first.
pub fn pick(channels: &[Channel], guide: &HashMap<String, Vec<Program>>, favourites: &[String], now: i64, on_server: &dyn Fn(&str) -> bool) -> Vec<Pick> {
    let mut out = Vec::new();
    for ch in channels.iter().filter(|c| c.stitched && favourites.iter().any(|f| *f == c.id)) {
        for p in guide.get(&ch.id).map(Vec::as_slice).unwrap_or(&[]) {
            let (start, end) = (p.start, p.stop);
            // The start stays the programme's own (that is what tells one showing from another across runs).
            if p.start > now + HORIZON_SECS || end - start.max(now) < MIN_SECS || end - start < MIN_SECS || end - start > MAX_SECS {
                continue;
            }
            let is_film = (p.stop - p.start) / 60 >= nv::lb::guide_src::FILM_SLOT_MIN as i64;
            if is_film && on_server(&p.title) {
                continue;
            }
            out.push(Pick { channel: ch.id.clone(), title: p.title.clone(), start, end });
        }
    }
    out.sort_by_key(|p| (p.start, p.channel.clone()));
    out
}

/// How many of each followed channel's newest videos are kept (file `youtube-latest-n` beside the queue; default 3, 0 = none).
fn youtube_latest_n() -> usize {
    std::fs::read_to_string(Queue::default_path().with_file_name("youtube-latest-n")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(3)
}

/// The newest `n` videos of each followed channel that you have not watched yet: `(video id, title for the queue)`.
pub fn pick_youtube(entries: &[nv::ytfeed::Entry], watched: &std::collections::HashSet<String>, n: usize) -> Vec<(String, String)> {
    let mut by_channel: Vec<(&str, Vec<&nv::ytfeed::Entry>)> = Vec::new();
    for e in entries.iter().filter(|e| !e.short && !e.live && !watched.contains(&e.video_id)) {
        match by_channel.iter_mut().find(|(c, _)| *c == e.channel_id) {
            Some((_, v)) => v.push(e),
            None => by_channel.push((&e.channel_id, vec![e])),
        }
    }
    let mut out = Vec::new();
    for (_, mut v) in by_channel {
        v.sort_by_key(|e| std::cmp::Reverse(e.published));
        out.extend(v.into_iter().take(n).map(|e| (e.video_id.clone(), format!("{}: {}", e.channel, e.title))));
    }
    out
}

fn queue_youtube() {
    let n = youtube_latest_n();
    if n == 0 || disabled() {
        return;
    }
    let Some(cache) = nv::ytfeed::load_cache(&nv::ytfeed::cache_path()) else { return };
    let acct = nv::ytaccount::load(&nv::ytaccount::path());
    let watched: std::collections::HashSet<String> = acct.watched.iter().cloned().collect();
    let waiting = cachework::snapshot().iter().filter(|j| j.kind == mde_media_core::cachejobs::Kind::Youtube && matches!(j.state, mde_media_core::cachejobs::State::Queued)).count();
    let have: std::collections::HashSet<String> = cachework::snapshot().into_iter().map(|j| j.source).collect();
    let mut added = 0;
    for (id, title) in pick_youtube(&cache.entries, &watched, n) {
        let source = format!("https://www.youtube.com/watch?v={id}");
        // Anything tried before, even if it failed or was cancelled, is not queued again behind the viewer's back.
        if have.contains(&source) {
            continue;
        }
        if waiting + added >= MAX_WAITING {
            break;
        }
        added += 1;
        cachework::enqueue(mde_media_core::cachejobs::Kind::Youtube, &title, &source, None, None);
    }
}

fn disabled() -> bool {
    Queue::default_path().with_file_name("autorecord-off").exists()
}

fn run_once() {
    queue_youtube();
    let favourites = live::load_favourites();
    if favourites.is_empty() || disabled() {
        return;
    }
    let now = chrono::Utc::now().timestamp();
    let Some(snap) = nv::pluto::load_from_disk(&DiskCache::default_location(), &Stats::default(), now) else { return };
    let snap = live::merged(snap);
    let waiting = cachework::snapshot().iter().filter(|j| j.start_at.is_some() && matches!(j.state, mde_media_core::cachejobs::State::Queued)).count();
    let picks = pick(&snap.channels, &snap.guide, &favourites, now, &|t| jf::local_copy(t, None).is_some());
    let mut session = None;
    let mut added = 0;
    for p in picks {
        if waiting + added >= MAX_WAITING {
            break;
        }
        let Some(ch) = snap.channels.iter().find(|c| c.id == p.channel) else { continue };
        let uri = if nv::mbo::is_mbo(&ch.id) {
            continue;
        } else if nv::samsungtv::is_samsung(&ch.id) {
            nv::samsungtv::stream_url(&ch.id)
        } else if nv::tubitv::is_tubi(&ch.id) {
            ch.slug.clone()
        } else {
            if session.is_none() {
                session = nv::pluto::start_session_retry(now).ok();
            }
            let Some(s) = session.as_ref() else { continue };
            s.stream_url(&ch.id)
        };
        // A showing that was tried before (even if it failed or was cancelled) is not queued again.
        if cachework::snapshot().iter().any(|j| j.source == uri && j.start_at == Some(p.start)) {
            continue;
        }
        let before = cachework::snapshot().len();
        cachework::enqueue_recording(&p.channel, &p.title, &uri, p.start, p.end);
        if cachework::snapshot().len() > before {
            added += 1;
        }
    }
}

/// Start the scheduler. Call once at start-up.
pub fn start() {
    std::thread::Builder::new()
        .name("autorecord".into())
        .spawn(|| {
            std::thread::sleep(Duration::from_secs(120));
            loop {
                run_once();
                std::thread::sleep(Duration::from_secs(1800));
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(id: &str) -> Channel {
        Channel { id: id.into(), name: id.into(), stitched: true, ..Default::default() }
    }
    fn prog(title: &str, start: i64, mins: i64) -> Program {
        Program { title: title.into(), start, stop: start + mins * 60, ..Default::default() }
    }

    #[test]
    fn only_favourites_coming_up_long_enough_and_not_on_your_server() {
        let channels = [ch("a"), ch("b")];
        let mut guide = HashMap::new();
        guide.insert("a".to_string(), vec![prog("Old", -7200, 60), prog("Now", -600, 30), prog("Short", 600, 3), prog("Film you own", 1200, 120), prog("Film new", 9000, 120), prog("Too late", 7 * 3600, 60), prog("Filler block", 100, 600)]);
        guide.insert("b".to_string(), vec![prog("Not a favourite", 100, 60)]);
        let got = pick(&channels, &guide, &["a".to_string()], 0, &|t| t == "Film you own");
        let titles: Vec<&str> = got.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(titles, ["Now", "Film new"], "{got:?}");
        assert_eq!((got[0].start, got[0].end), (-600, 1200), "one already on keeps its own start (the recorder starts at once and runs to the end)");
    }

    #[test]
    fn the_newest_unwatched_videos_of_each_channel_are_picked() {
        let e = |c: &str, v: &str, p: i64| nv::ytfeed::Entry { channel_id: c.into(), video_id: v.into(), title: format!("T{v}"), channel: format!("Ch{c}"), published: p, views: None, short: false, live: false };
        let entries = [e("a", "a1", 10), e("a", "a2", 30), e("a", "a3", 20), e("b", "b1", 5)];
        let watched: std::collections::HashSet<String> = ["a2".to_string()].into();
        let got = pick_youtube(&entries, &watched, 1);
        assert_eq!(got, [("a3".to_string(), "Cha: Ta3".to_string()), ("b1".to_string(), "Chb: Tb1".to_string())]);
        assert_eq!(pick_youtube(&entries, &watched, 5).len(), 3);
        assert!(pick_youtube(&entries, &watched, 0).is_empty());
    }

    #[test]
    fn a_show_is_kept_even_when_a_film_of_the_same_name_is_on_the_server() {
        let channels = [ch("a")];
        let mut guide = HashMap::new();
        guide.insert("a".to_string(), vec![prog("Same Name", 100, 30)]);
        let got = pick(&channels, &guide, &["a".to_string()], 0, &|_| true);
        assert_eq!(got.len(), 1, "a half-hour show is not a film");
    }
}
