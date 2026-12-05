//! Podcasts in Lean Back (W1008): shows as tiles (your saved shows, your server's, then Apple's trending), and OK on a show
//! opens its episodes as a track list. Episodes are loaded by the same code the desktop uses (`podcast_page::load_episodes`),
//! and playing one resumes where you left off (the player's podcast resume).

use super::Tile;
use crate::podcasts::Show;

/// Merge in order, each show once (by id), dropping any with nowhere to get episodes from.
pub fn merge(saved: Vec<Show>, server: Vec<Show>, trending: Vec<Show>) -> Vec<Show> {
    let mut seen = std::collections::HashSet::new();
    saved.into_iter().chain(server).chain(trending).filter(|s| (s.id.starts_with("server:") || s.feed_url.contains("://")) && seen.insert(s.id.clone())).collect()
}

/// The show list for the Podcasts section. Network calls fail quietly to what is available.
pub fn shows(server: Vec<Show>) -> Vec<Show> {
    merge(crate::podcasts::load_favorites(), server, crate::podcasts::trending().unwrap_or_default())
}

/// The shows on the user's Airsonic server (its `getPodcasts`), in the server's order. An error says why they are missing.
pub fn server_shows() -> Result<Vec<Show>, String> {
    let servers = crate::places::list_servers().map_err(|e| format!("{e:#}"))?;
    let servers: Vec<_> = servers.into_iter().filter(|s| matches!(s.kind, crate::model::BackendKind::Subsonic)).collect();
    let server = crate::places::startup_server(servers, None).ok_or_else(|| "no Airsonic server is set up".to_string())?;
    let be = crate::backend::connect(&server).map_err(|e| format!("{e:#}"))?;
    let list = be.podcasts().map_err(|e| format!("{e:#}"))?;
    Ok(list.iter().map(Show::from_server).collect())
}

/// Playback speeds the Speed key steps through, and sleep-timer lengths (minutes, 0 = off) the Sleep key steps through.
pub const SPEEDS: [f64; 6] = [1.0, 1.25, 1.5, 1.75, 2.0, 0.85];
pub const SLEEP_MINUTES: [u32; 6] = [0, 15, 30, 45, 60, 90];

/// The speed after `current` (wraps to 1.0 after the last, and from anything unknown).
pub fn next_speed(current: f64) -> f64 {
    match SPEEDS.iter().position(|s| (s - current).abs() < 0.01) {
        Some(i) => SPEEDS[(i + 1) % SPEEDS.len()],
        None => SPEEDS[0],
    }
}

/// The sleep length after `current` minutes.
pub fn next_sleep(current: u32) -> u32 {
    match SLEEP_MINUTES.iter().position(|m| *m == current) {
        Some(i) => SLEEP_MINUTES[(i + 1) % SLEEP_MINUTES.len()],
        None => 0,
    }
}

/// "1.25x" (and "1x", "0.85x").
pub fn speed_label(rate: f64) -> String {
    let t = format!("{rate:.2}");
    format!("{}x", t.trim_end_matches('0').trim_end_matches('.'))
}

/// Where the progress bar stands, 0..1, from seconds played and the length (0 when the length is not known yet).
pub fn fraction(pos: u64, dur: u64) -> f64 {
    if dur == 0 {
        0.0
    } else {
        (pos as f64 / dur as f64).clamp(0.0, 1.0)
    }
}

/// An episode counts as finished when the last 30 seconds (or the last 2%, for a long one) are reached.
pub fn is_finished(pos: u64, dur: u64) -> bool {
    dur > 60 && pos + 30.max(dur / 50) >= dur
}

/// A tile for a show: its name, who makes it and where it is from, and its artwork.
pub fn tile(s: &Show) -> Tile {
    let who = if s.author.trim().is_empty() { s.source.trim().to_string() } else { s.author.trim().to_string() };
    Tile { id: s.id.clone(), title: s.title.clone(), subtitle: who, art_url: s.artwork.clone(), badge: Some("PODCAST".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(id: &str, title: &str, feed: &str) -> Show {
        Show { id: id.into(), title: title.into(), author: "Host".into(), feed_url: feed.into(), artwork: Some("http://art/x.jpg".into()), source: "Apple".into(), ..Default::default() }
    }

    #[test]
    fn speed_and_sleep_cycle_and_wrap_and_read_well() {
        assert_eq!(next_speed(1.0), 1.25);
        assert_eq!(next_speed(0.85), 1.0, "wraps");
        assert_eq!(next_speed(3.3), 1.0, "unknown starts over");
        assert_eq!((speed_label(1.0), speed_label(1.25), speed_label(0.85), speed_label(2.0)), ("1x".into(), "1.25x".into(), "0.85x".into(), "2x".into()));
        assert_eq!((next_sleep(0), next_sleep(90), next_sleep(7)), (15, 0, 0));
    }

    #[test]
    fn progress_and_finishing() {
        assert_eq!(fraction(30, 120), 0.25);
        assert_eq!(fraction(10, 0), 0.0);
        assert_eq!(fraction(500, 100), 1.0);
        assert!(!is_finished(100, 3600));
        assert!(is_finished(3580, 3600), "inside the last 30 s");
        assert!(is_finished(3540, 3600) , "the last 2% of an hour is 72 s");
        assert!(!is_finished(30, 40), "a short clip is never 'finished' by this rule");
    }

    #[test]
    fn saved_shows_come_first_then_the_servers_then_trending_each_once_and_feedless_ones_are_dropped() {
        let saved = vec![show("s1", "Saved", "http://f/s1"), show("dup", "Dup", "http://f/dup")];
        let server = vec![show("server:9", "On server", "")];
        let trending = vec![show("dup", "Dup again", "http://f/dup"), show("t1", "Trending", "http://f/t1"), show("nofeed", "No feed", "")];
        let m = merge(saved, server, trending);
        assert_eq!(m.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Saved", "Dup", "On server", "Trending"]);
    }

    #[test]
    fn a_tile_shows_the_host_or_the_source_and_the_artwork() {
        let t = tile(&show("x", "Show", "http://f"));
        assert_eq!((t.id.as_str(), t.title.as_str(), t.subtitle.as_str()), ("x", "Show", "Host"));
        assert_eq!(t.art_url.as_deref(), Some("http://art/x.jpg"));
        let mut no_host = show("y", "Other", "http://f");
        no_host.author = String::new();
        assert_eq!(tile(&no_host).subtitle, "Apple");
    }
}
