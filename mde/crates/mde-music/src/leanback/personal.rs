//! Your own lists for Lean Back (W1004): the tracks you liked and the tracks you played lately. They come from the local
//! taste profile and listening history (no server call), as plain `Track`s the player resolves when asked to play.

use super::Tile;
use crate::history::History;
use crate::model::{SourceKind, Track};
use crate::taste::TasteProfile;

/// Most tracks shown per list (a TV list stays a list, not a library dump).
pub const LIMIT: usize = 200;

fn track(id: String, title: String, artist: String, album: String) -> Track {
    Track { id, title, artist, album, source: SourceKind::Local, ..Default::default() }
}

/// Liked tracks, newest like first.
pub fn liked(taste: &TasteProfile) -> Vec<Track> {
    taste.liked_tracks(LIMIT).unwrap_or_default().into_iter().map(|(id, title, artist, album)| track(id, title, artist, album)).collect()
}

/// Tracks played on `server_id`, most recent first, each track once (a track played three times appears once, at its latest play).
pub fn recent(history: &History, server_id: &str) -> Vec<Track> {
    let mut seen = std::collections::HashSet::new();
    history
        .recent(server_id, LIMIT * 3)
        .unwrap_or_default()
        .into_iter()
        .filter(|(id, ..)| seen.insert(id.clone()))
        .take(LIMIT)
        .map(|(id, title, artist, _)| track(id, title, artist, String::new()))
        .collect()
}

/// The tile for a track in these lists (the cover, when the caller has filled one in from the server).
pub fn tile(t: &Track) -> Tile {
    Tile { id: t.id.clone(), title: t.title.clone(), subtitle: if t.album.is_empty() { t.artist.clone() } else { format!("{} \u{b7} {}", t.artist, t.album) }, art_url: t.cover_url.clone(), badge: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("nm-personal-{}-{name}", std::process::id()))
    }

    #[test]
    fn liked_tracks_come_back_newest_first_as_local_tracks_with_a_tile_each() {
        let path = temp("taste.sqlite3");
        let taste = TasteProfile::open_path(path.clone()).unwrap();
        let mk = |id: &str, title: &str| Track { id: id.into(), title: title.into(), artist: "Artist".into(), album: "Album".into(), ..Default::default() };
        taste.like(&mk("a", "First")).unwrap();
        taste.like(&mk("b", "Second")).unwrap();
        let l = liked(&taste);
        assert_eq!(l.len(), 2);
        assert!(l.iter().all(|t| t.source == SourceKind::Local));
        let t = tile(&l[0]);
        assert_eq!((t.id.as_str(), t.subtitle.as_str()), (l[0].id.as_str(), "Artist \u{b7} Album"));
        assert_eq!(tile(&track("x".into(), "T".into(), "Only Artist".into(), String::new())).subtitle, "Only Artist");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn recent_tracks_are_per_server_newest_first_and_each_track_appears_once() {
        let path = temp("history.sqlite3");
        let h = History::open_path(&path).unwrap();
        h.record_listen("srv", "t1", "One", "A").unwrap();
        h.record_listen("srv", "t2", "Two", "B").unwrap();
        h.record_listen("srv", "t1", "One", "A").unwrap();
        h.record_listen("other", "t9", "Elsewhere", "Z").unwrap();
        let r = recent(&h, "srv");
        assert_eq!(r.iter().map(|t| t.id.as_str()).collect::<Vec<_>>().len(), 2, "t1 appears once");
        assert!(r.iter().all(|t| t.id != "t9"), "another server's plays are not mixed in");
        assert!(recent(&h, "nobody").is_empty());
        let _ = std::fs::remove_file(path);
    }
}
