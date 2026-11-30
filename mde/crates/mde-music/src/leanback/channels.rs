//! Channels for YouTube Music (W1007): a channel is a chart or home album; Channel Up/Down moves to the next or previous one
//! and plays it from the start, while Next/Previous still skip tracks. Radio needs no extra logic: its stations are the queue,
//! so the same keys step station to station.

use super::Tile;
use crate::model::Album;

/// The channel `n` steps from `cur` among `len` channels, wrapping at both ends. `None` when there are no channels.
pub fn step(cur: usize, n: i32, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some((cur as i64 + n as i64).rem_euclid(len as i64) as usize)
}

/// The channels from the shelves: every album once, in the order the shelves give them.
pub fn dedupe(albums: Vec<Album>) -> Vec<Album> {
    let mut seen = std::collections::HashSet::new();
    albums.into_iter().filter(|a| !a.id.trim().is_empty() && seen.insert(a.id.clone())).collect()
}

pub fn tile(a: &Album) -> Tile {
    Tile { id: a.id.clone(), title: a.name.clone(), subtitle: a.artist.clone(), art_url: a.cover_url.clone(), badge: Some("YT".into()) }
}

/// "Channel 3 of 112 · Album Name".
pub fn announce(index: usize, len: usize, name: &str) -> String {
    format!("Channel {} of {} \u{b7} {}", index + 1, len, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str, name: &str) -> Album {
        Album { id: id.into(), name: name.into(), artist: "Artist".into(), ..Default::default() }
    }

    #[test]
    fn channels_step_up_and_down_and_wrap_and_an_empty_list_has_none() {
        assert_eq!((step(0, 1, 5), step(4, 1, 5), step(0, -1, 5), step(2, -1, 5)), (Some(1), Some(0), Some(4), Some(1)));
        assert_eq!(step(0, 1, 1), Some(0), "a single channel stays put");
        assert_eq!(step(3, 1, 0), None);
        assert_eq!(step(0, -7, 5), Some(3), "big steps wrap too");
    }

    #[test]
    fn albums_become_channels_once_each_with_a_tile_and_an_announcement() {
        let list = dedupe(vec![album("a", "One"), album("b", "Two"), album("a", "One again"), album("", "No id")]);
        assert_eq!(list.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["One", "Two"]);
        let t = tile(&list[0]);
        assert_eq!((t.id.as_str(), t.title.as_str(), t.subtitle.as_str(), t.badge.as_deref()), ("a", "One", "Artist", Some("YT")));
        assert_eq!(announce(2, 112, "Hits"), "Channel 3 of 112 \u{b7} Hits");
    }
}
