//! The shelves on Home (W1142): what is on the right of the rail, in the order a viewer expects. Pure composition:
//! the apps hand over their lists, this orders them, titles them, trims each to a glance, drops empty ones, and
//! applies the two rules that change what Home shows: a restricted profile (R7: no Live TV, YouTube, cameras or
//! bookmarks) and offline mode (only what is stored on this box, W1187/W1194).

use crate::tile::{Shelf, Tile};

/// A shelf shows at most this many tiles.
pub const LIMIT: usize = 20;

#[derive(Debug, Clone, Default)]
pub struct Inputs {
    pub continue_watching: Vec<Tile>,
    pub continue_listening: Vec<Tile>,
    pub live_now: Vec<Tile>,
    pub new_episodes: Vec<Tile>,
    pub recent_movies: Vec<Tile>,
    pub recent_music: Vec<Tile>,
    pub radio: Vec<Tile>,
    pub youtube_new: Vec<Tile>,
    pub on_this_box: Vec<Tile>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Rules {
    /// R7: hide what a restricted profile may not see.
    pub restricted: bool,
    /// Servers unreachable: show only what is stored here.
    pub offline: bool,
}

pub fn compose(i: Inputs, rules: Rules) -> Vec<Shelf> {
    let mut shelves = vec![
        Shelf::new("continue-watching", "Continue Watching", i.continue_watching),
        Shelf::new("continue-listening", "Continue Listening", i.continue_listening),
        Shelf::new("live-now", "Live now", if rules.restricted { Vec::new() } else { i.live_now }),
        Shelf::new("new-episodes", "New episodes", i.new_episodes),
        Shelf::new("recent-movies", "Recently added movies", i.recent_movies),
        Shelf::new("recent-music", "Recently added music", i.recent_music),
        Shelf::new("radio", "Radio", i.radio),
        Shelf::new("youtube", "New on YouTube", if rules.restricted { Vec::new() } else { i.youtube_new }),
        Shelf::new("on-this-box", "On this box", i.on_this_box),
    ];
    if rules.offline {
        // Live TV, radio and YouTube need the network; everything else keeps only tiles that are stored here.
        for s in &mut shelves {
            if matches!(s.id.as_str(), "live-now" | "radio" | "youtube") {
                s.tiles.clear();
            } else {
                s.tiles.retain(|t| t.on_this_box);
            }
        }
    }
    crate::tile::visible(shelves.into_iter().map(|s| s.limited(LIMIT)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str, on_box: bool) -> Tile {
        Tile { id: id.into(), title: id.into(), on_this_box: on_box, ..Default::default() }
    }

    fn inputs() -> Inputs {
        Inputs {
            continue_watching: vec![t("cw1", false), t("cw2", true)],
            continue_listening: vec![t("cl1", false)],
            live_now: vec![t("tv1", false)],
            new_episodes: vec![t("ep1", true)],
            radio: vec![t("r1", false)],
            youtube_new: vec![t("yt1", false)],
            on_this_box: vec![t("box1", true)],
            ..Default::default()
        }
    }

    fn ids(s: &[Shelf]) -> Vec<&str> {
        s.iter().map(|x| x.id.as_str()).collect()
    }

    #[test]
    fn the_order_is_continue_first_and_empty_shelves_are_dropped() {
        let s = compose(inputs(), Rules::default());
        assert_eq!(ids(&s), ["continue-watching", "continue-listening", "live-now", "new-episodes", "radio", "youtube", "on-this-box"]);
        assert!(s.iter().all(|x| !x.is_empty()));
        assert_eq!(s[0].title, "Continue Watching");
    }

    #[test]
    fn a_restricted_profile_loses_live_tv_and_youtube_only() {
        let s = compose(inputs(), Rules { restricted: true, offline: false });
        let got = ids(&s);
        assert!(!got.contains(&"live-now") && !got.contains(&"youtube"));
        assert!(got.contains(&"continue-watching") && got.contains(&"radio") && got.contains(&"on-this-box"));
    }

    #[test]
    fn offline_keeps_only_what_is_stored_on_the_box() {
        let s = compose(inputs(), Rules { restricted: false, offline: true });
        assert_eq!(ids(&s), ["continue-watching", "new-episodes", "on-this-box"]);
        assert_eq!(s[0].tiles.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["cw2"], "the streamed one is gone");
    }

    #[test]
    fn each_shelf_is_cut_to_a_glance() {
        let many = Inputs { recent_movies: (0..50).map(|i| t(&i.to_string(), true)).collect(), ..Default::default() };
        let s = compose(many, Rules::default());
        assert_eq!(s[0].tiles.len(), LIMIT);
        assert!(compose(Inputs::default(), Rules::default()).is_empty());
    }
}
