//! For You from your own listening (W1005): the albums of the artists you play and like the most come first, then the server's own
//! picks. The affinity scores come from the local taste profile (likes and plays); the server's lists fill the rest.

use crate::model::Album;
use std::collections::HashSet;

/// Most albums on the For You tab.
pub const LIMIT: usize = 24;
/// Most albums taken from your top artists before the server's picks.
pub const TASTE_SHARE: usize = 12;

/// `library`: every album the server lists. `top_artists`: (name, score), best first. `server_picks`: the server's own suggestions.
/// Each album appears once. Taste picks go in artist order, the artist with the highest score first, and at most three albums per
/// artist so one favourite does not fill the shelf.
pub fn pick(library: &[Album], top_artists: &[(String, f64)], server_picks: Vec<Album>) -> Vec<Album> {
    let mut seen = HashSet::new();
    let mut out: Vec<Album> = Vec::new();
    for (artist, score) in top_artists {
        if *score <= 0.0 {
            continue;
        }
        let name = artist.trim().to_lowercase();
        if name.is_empty() {
            continue;
        }
        for a in library.iter().filter(|a| a.artist.trim().to_lowercase() == name).take(3) {
            if out.len() < TASTE_SHARE && seen.insert(a.id.clone()) {
                out.push(a.clone());
            }
        }
    }
    for a in server_picks {
        if out.len() < LIMIT && seen.insert(a.id.clone()) {
            out.push(a);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str, artist: &str) -> Album {
        Album { id: id.into(), name: id.into(), artist: artist.into(), ..Default::default() }
    }

    #[test]
    fn albums_by_the_artists_you_play_most_come_first_then_the_servers_picks_each_once() {
        let lib = vec![album("a1", "Heart"), album("a2", "Queen"), album("a3", "Heart"), album("a4", "Cream")];
        let top = vec![("Heart".to_string(), 9.0), ("queen".to_string(), 4.0)];
        let server = vec![album("a4", "Cream"), album("a1", "Heart")];
        let ids: Vec<String> = pick(&lib, &top, server).into_iter().map(|a| a.id).collect();
        assert_eq!(ids, ["a1", "a3", "a2", "a4"], "Heart's two, Queen's one, then the server's Cream; a1 is not repeated");
    }

    #[test]
    fn one_favourite_cannot_fill_the_shelf_and_a_zero_score_counts_for_nothing() {
        let lib: Vec<Album> = (0..8).map(|i| album(&format!("h{i}"), "Heart")).collect();
        let top = vec![("Heart".to_string(), 50.0), ("Cream".to_string(), 0.0)];
        assert_eq!(pick(&lib, &top, vec![]).len(), 3, "three albums per artist");
        assert!(pick(&[album("c", "Cream")], &[("Cream".to_string(), 0.0)], vec![]).is_empty());
    }

    #[test]
    fn the_shelf_is_capped_and_with_no_taste_it_is_just_the_servers_picks() {
        let server: Vec<Album> = (0..40).map(|i| album(&format!("s{i}"), "X")).collect();
        assert_eq!(pick(&[], &[], server).len(), LIMIT);
    }
}
