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
