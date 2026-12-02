//! Global search results (W1145): matches from every app grouped by what they are, in a fixed order, each group
//! limited, duplicates (the same item from two sources) kept once, and every tile carries its source badge (Q32).
//! Pure: the apps run the queries; this arranges the answer.

use crate::tile::{Shelf, Tile, TileKind};

pub const GROUP_LIMIT: usize = 12;

fn group_of(k: TileKind) -> (usize, &'static str, &'static str) {
    match k {
        TileKind::Movie => (0, "movies", "Movies"),
        TileKind::Series | TileKind::Episode => (1, "shows", "TV shows"),
        TileKind::Channel => (2, "channels", "Live TV"),
        TileKind::Album => (3, "albums", "Albums"),
        TileKind::Artist => (4, "artists", "Artists"),
        TileKind::Track => (5, "songs", "Songs"),
        TileKind::Playlist => (6, "playlists", "Playlists"),
        TileKind::Station => (7, "radio", "Radio"),
        TileKind::Podcast => (8, "podcasts", "Podcasts"),
        TileKind::Video | TileKind::Other => (9, "videos", "Videos"),
    }
}

/// Group `results` (already ranked best-first by their app). A tile keeps its place within its group; the first
/// occurrence of a key wins.
pub fn group(results: Vec<Tile>) -> Vec<Shelf> {
    let mut seen: Vec<String> = Vec::new();
    let mut groups: Vec<(usize, Shelf)> = Vec::new();
    for t in results {
        let key = t.key();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let (rank, id, title) = group_of(t.kind);
        match groups.iter_mut().find(|(r, _)| *r == rank) {
            Some((_, s)) => s.tiles.push(t),
            None => groups.push((rank, Shelf::new(id, title, vec![t]))),
        }
    }
    groups.sort_by_key(|(r, _)| *r);
    groups.into_iter().map(|(_, s)| s.limited(GROUP_LIMIT)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str, kind: TileKind) -> Tile {
        Tile { id: id.into(), title: id.into(), kind, badge: Some("LIB".into()), ..Default::default() }
    }

    #[test]
    fn results_group_in_a_fixed_order_whatever_order_they_arrive() {
        let g = group(vec![t("song", TileKind::Track), t("film", TileKind::Movie), t("band", TileKind::Artist), t("show", TileKind::Series), t("ep", TileKind::Episode)]);
        let ids: Vec<_> = g.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["movies", "shows", "artists", "songs"]);
        assert_eq!(g[1].tiles.len(), 2, "series and episodes share TV shows");
        assert_eq!(g[0].title, "Movies");
    }

    #[test]
    fn the_same_item_from_two_sources_appears_once_and_keeps_its_rank() {
        let mut a = t("x", TileKind::Movie);
        a.backend_id = "jf".into();
        let mut b = a.clone();
        b.badge = Some("YT".into());
        let other = Tile { backend_id: "pluto".into(), ..t("x", TileKind::Movie) };
        let g = group(vec![a, b, other, t("y", TileKind::Movie)]);
        assert_eq!(g[0].tiles.len(), 3, "jf:x once, pluto:x is a different source, y");
        assert_eq!(g[0].tiles[0].badge.as_deref(), Some("LIB"), "the first occurrence wins");
    }

    #[test]
    fn each_group_is_limited_and_nothing_gives_nothing() {
        let many: Vec<_> = (0..40).map(|i| t(&i.to_string(), TileKind::Track)).collect();
        assert_eq!(group(many)[0].tiles.len(), GROUP_LIMIT);
        assert!(group(vec![]).is_empty());
    }

    #[test]
    fn unknown_kinds_land_in_videos_last() {
        let g = group(vec![t("odd", TileKind::Other), t("film", TileKind::Movie)]);
        assert_eq!(g.last().map(|s| s.id.as_str()), Some("videos"));
    }
}
