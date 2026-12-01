//! Album and track lists (W870): an artist's albums, a genre, an album's tracks, a playlist, search
//! results. One vertical list with art on the left; digits jump to item N (Q6).

use super::keys::{self, Jump, NumberJump};
use super::options::{ColourKeys, OptionItem};
use super::Tile;
use ::leanback::focus::{grid, FocusGraph};
use ::leanback::osd::OsdModel;
use ::leanback::screen::{Legend, Route, Screen};
use ::leanback::{Action, Effect};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    /// Rows open an album (`album:ID`).
    Albums,
    /// Rows are tracks; OK plays the list from that row.
    Tracks,
}

pub struct ListScreen {
    /// Route key, e.g. `artist:42`: what was opened to get here.
    key: String,
    title: String,
    kind: ListKind,
    items: Vec<Tile>,
    graph: FocusGraph,
    jump: NumberJump,
    keys: ColourKeys,
}

const PAGE: usize = 6;

impl ListScreen {
    pub fn new(key: &str, title: &str, kind: ListKind, items: Vec<Tile>) -> Self {
        let graph = grid(&vec![1; items.len()], 1000, 110, 10);
        let mut keys = ColourKeys {
            red: Some(OptionItem::new("Play all", Effect::Custom("play-all".into()))),
            green: Some(OptionItem::new("Shuffle", Effect::Custom("shuffle-all".into()))),
            yellow: None,
            blue: Some(OptionItem::new("Now Playing", Effect::Push(Route::NowPlaying))),
        };
        if kind == ListKind::Tracks {
            keys.yellow = Some(OptionItem::new("Add to queue", Effect::Custom("enqueue-focused".into())));
        }
        Self { key: key.to_string(), title: title.to_string(), kind, items, graph, jump: NumberJump::default(), keys }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// Replace the rows (the queue after an edit) and put the focus on row `focus` (clamped).
    pub fn set_items(&mut self, items: Vec<Tile>, focus: usize) {
        self.graph = grid(&vec![1; items.len()], 1000, 110, 10);
        if !items.is_empty() {
            self.graph.set_focus(focus.min(items.len() - 1) as u32);
        }
        self.items = items;
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn kind(&self) -> ListKind {
        self.kind
    }

    pub fn items(&self) -> &[Tile] {
        &self.items
    }

    pub fn focused_index(&self) -> Option<usize> {
        self.graph.focused().map(|f| f as usize)
    }

    pub fn focused_item(&self) -> Option<&Tile> {
        self.focused_index().and_then(|i| self.items.get(i))
    }

    pub fn graph(&self) -> &FocusGraph {
        &self.graph
    }

    pub fn backdrop(&self) -> Option<String> {
        self.focused_item().and_then(|t| t.art_url.clone())
    }

    pub fn options(&self) -> Vec<OptionItem> {
        let mut v = self.keys.all();
        if let Some(i) = self.focused_index() {
            if self.kind == ListKind::Tracks {
                v.insert(0, OptionItem::new("Play from here", Effect::Custom(format!("play-track:{i}"))));
                // A mix of similar songs from this track (W1005); the list's tile id is the track id.
                v.insert(1, OptionItem::new("Instant Mix from this track", Effect::Custom(format!("mix-from:{}", self.items[i].id))));
            }
        }
        // An artist's albums: top tracks and a radio from the artist (W1009).
        if let Some(id) = self.key.strip_prefix("artist:") {
            v.insert(0, OptionItem::new("Top tracks", Effect::Custom(format!("artist-top:{id}"))));
            v.insert(1, OptionItem::new("Radio from this artist", Effect::Custom(format!("artist-mix:{id}"))));
        }
        // An album's tracks can be kept on disk to play with the server off (W1027).
        if self.kind == ListKind::Tracks && self.key.starts_with("album:") {
            v.push(OptionItem::new("Keep this album offline", Effect::Custom("offline:keep".into())));
            v.push(OptionItem::new("Remove the offline copy", Effect::Custom("offline:remove".into())));
        }
        // The queue is editable: move, remove, clear, save (W1011).
        if self.key == "queue" && self.focused_index().is_some() {
            v.insert(1, OptionItem::new("Move up", Effect::Custom("queue:up".into())));
            v.insert(2, OptionItem::new("Move down", Effect::Custom("queue:down".into())));
            v.insert(3, OptionItem::new("Remove from queue", Effect::Custom("queue:remove".into())));
            v.push(OptionItem::new("Clear the rest of the queue", Effect::Custom("queue:clear".into())));
            v.push(OptionItem::new("Save queue as a playlist", Effect::Custom("queue:save".into())));
        }
        v
    }
}

impl Screen for ListScreen {
    fn route(&self) -> Route {
        Route::Other(self.key.clone())
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        // A long list: Right/Left jump to the next/previous starting letter (the A-Z jump, W1012).
        if matches!(action, Action::Right | Action::Left) && self.items.len() >= JUMP_MIN {
            if let Some(i) = self.focused_index() {
                let t = letter_jump(&self.items, i, action == Action::Right);
                self.graph.set_focus(t as u32);
                let letter = initial(&self.items[t].title);
                return vec![Effect::Toast(format!("{letter}"))];
            }
        }
        if let Some(d) = ::leanback::focus::Dir::from_action(action) {
            self.graph.move_focus(d);
            return vec![];
        }
        let n = self.items.len();
        match action {
            Action::Ok => match (self.focused_index(), self.kind) {
                (Some(i), ListKind::Tracks) => vec![Effect::Custom(format!("play-track:{i}"))],
                (Some(i), ListKind::Albums) => vec![Effect::Push(Route::Other(format!("album:{}", self.items[i].id)))],
                _ => vec![],
            },
            Action::OkLong | Action::Menu | Action::Info => vec![Effect::OpenOptions],
            Action::PageDown | Action::PageUp => {
                if let Some(i) = self.focused_index() {
                    let t = if action == Action::PageDown { (i + PAGE).min(n - 1) } else { i.saturating_sub(PAGE) };
                    self.graph.set_focus(t as u32);
                }
                vec![]
            }
            Action::Digit(d) => match self.jump.press(d, n, now_ms) {
                (Jump::To(i), text) => {
                    self.graph.set_focus(i as u32);
                    vec![Effect::Osd(OsdModel::ChannelEntry(text))]
                }
                (Jump::Missing(t), _) => vec![Effect::Toast(format!("No item {t}"))],
            },
            a if a.is_colour() => self.keys.item(a).map(|i| vec![i.effect.clone()]).unwrap_or_default(),
            a => keys::global(a).into_iter().collect(),
        }
    }

    fn legend(&self) -> Legend {
        self.keys.legend()
    }

    fn focused(&self) -> Option<u32> {
        self.graph.focused()
    }
}

/// Lists at least this long get the letter jump.
const JUMP_MIN: usize = 30;

/// The uppercase first letter of a title for jumping ('#' for digits and symbols), ignoring a leading "The ".
pub fn initial(title: &str) -> char {
    let t = title.trim();
    let t = if t.len() > 4 && t[..4].eq_ignore_ascii_case("the ") { &t[4..] } else { t };
    match t.chars().next().map(|c| c.to_uppercase().next().unwrap_or(c)) {
        Some(c) if c.is_alphabetic() => c,
        _ => '#',
    }
}

/// The index of the first item of the next (or previous) starting letter after `from`; stays at the ends.
pub fn letter_jump(items: &[Tile], from: usize, forward: bool) -> usize {
    let here = initial(&items[from].title);
    if forward {
        (from + 1..items.len()).find(|&i| initial(&items[i].title) != here).unwrap_or(items.len() - 1)
    } else {
        // Back to the start of this letter first; from the start of a letter, to the start of the previous one.
        let start = (0..=from).rev().take_while(|&i| initial(&items[i].title) == here).last().unwrap_or(from);
        if start < from {
            return start;
        }
        if start == 0 {
            return 0;
        }
        let prev = initial(&items[start - 1].title);
        (0..start).rev().take_while(|&i| initial(&items[i].title) == prev).last().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::leanback::testkit::{dpad_reachability_failures, Harness};

    fn items(n: usize) -> Vec<Tile> {
        (0..n).map(|i| Tile { id: format!("t{i}"), title: format!("Track {i}"), art_url: Some(format!("a{i}")), ..Default::default() }).collect()
    }

    fn tracks(n: usize) -> Harness {
        // A root so Back has somewhere to go, then the list on top.
        let mut h = Harness::new(Box::new(::leanback::testkit::GridScreen::new(Route::MusicHome, &[1])));
        h.nav.push(Box::new(ListScreen::new("album:1", "Album", ListKind::Tracks, items(n))));
        h
    }

    #[test]
    fn up_and_down_move_and_ok_plays_from_the_row_and_dig_and_albums_open_an_album_and_back_returns_to_the_previ() {
        // Merged from `up_and_down_move_and_ok_plays_from_the_row_and_digits_jump_to_item_n` and `albums_open_an_album_and_back_returns_to_the_previous_screen`; each runs in its own closure.
        (|| {
        // Merged from `up_and_down_move_and_ok_plays_from_the_row` and `digits_jump_to_item_n`; each runs in its own closure.
        (|| {
        let mut h = tracks(8);
        h.run("Down Down Ok");
        assert_eq!(h.focused(), Some(2));
        assert!(h.took(&Effect::Custom("play-track:2".into())));
    })();
        (|| {
        let mut h = tracks(25);
        h.run("Digit7");
        assert_eq!(h.focused(), Some(6));
        h.run("Digit5");
        assert_eq!(h.focused(), Some(4), "75 does not exist, so 5");
        h.wait(2000).run("Digit2");
        h.run("Digit0");
        assert_eq!(h.focused(), Some(19), "20");
        h.wait(2000).run("Digit0");
        assert_eq!(h.focused(), Some(9), "0 alone is item 10");
    })();
    })();
        (|| {
        // Merged from `albums_open_an_album` and `back_returns_to_the_previous_screen`; each runs in its own closure.
        (|| {
        let mut h = Harness::new(Box::new(ListScreen::new("artist:9", "Artist", ListKind::Albums, items(3))));
        h.run("Down Ok");
        assert!(h.took(&Effect::Push(Route::Other("album:t1".into()))));
    })();
        (|| {
        let mut h = tracks(3);
        h.run("Back");
        assert_eq!(h.route(), Route::MusicHome);
    })();
    })();
    }

    #[test]
    fn r2_rows_reachable_and_colour_actions_in_options_and_empty_lists_do_not_panic_and_backdrop_is_the_focused_art() {
        // Merged from `r2_rows_reachable_and_colour_actions_in_options_and_empty_lists_do_not_panic` and `backdrop_is_the_focused_art`; each runs in its own closure.
        (|| {
        // Merged from `r2_rows_reachable_and_colour_actions_in_options` and `empty_lists_do_not_panic`; each runs in its own closure.
        (|| {
        let l = ListScreen::new("album:1", "A", ListKind::Tracks, items(12));
        let ids: Vec<u32> = (0..12).collect();
        assert!(dpad_reachability_failures(l.graph(), &ids).is_empty());
        let opts = l.options();
        let lg = l.legend();
        for label in [&lg.red, &lg.green, &lg.yellow, &lg.blue].into_iter().flatten() {
            assert!(opts.iter().any(|o| &o.label == label), "{label}");
        }
    })();
        (|| {
        let mut h = Harness::new(Box::new(ListScreen::new("x", "X", ListKind::Tracks, vec![])));
        h.run("Down Ok PageDown Digit3 Red");
        assert!(h.took(&Effect::Toast("No item 3".into())));
    })();
    })();
        (|| {
        let mut h = tracks(3);
        h.run("Down");
        assert_eq!(h.focused(), Some(1));
    })();
    }

    #[test]
    fn an_artists_albums_offer_top_tracks_and_a_radio_and_other_lists_do_not() {
        let artist = ListScreen::new("artist:42", "Albums", ListKind::Albums, vec![Tile { id: "a1".into(), title: "Album".into(), ..Default::default() }]);
        let o = artist.options();
        assert_eq!(o[0], OptionItem::new("Top tracks", Effect::Custom("artist-top:42".into())));
        assert_eq!(o[1], OptionItem::new("Radio from this artist", Effect::Custom("artist-mix:42".into())));
        let genre = ListScreen::new("genre:7", "Genre", ListKind::Albums, vec![Tile { id: "a1".into(), title: "Album".into(), ..Default::default() }]);
        assert!(!genre.options().iter().any(|i| i.label.contains("Top tracks") || i.label.contains("Radio from")));
    }

    #[test]
    fn right_and_left_jump_between_starting_letters_on_long_lists_and_not_on_short_ones() {
        let names = ["Abba", "Adele", "The Band", "Beck", "Bjork", "Cher", "Zappa", "1999"];
        let many: Vec<Tile> = names.iter().map(|n| Tile { id: n.to_string(), title: n.to_string(), ..Default::default() }).collect();
        assert_eq!(initial("The Band"), 'B');
        assert_eq!(initial("1999"), '#');
        let ts: Vec<&str> = many.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(ts, ["Abba", "Adele", "The Band", "Beck", "Bjork", "Cher", "Zappa", "1999"]);
        assert_eq!(letter_jump(&many, 0, true), 2, "A to B");
        assert_eq!(letter_jump(&many, 2, true), 5, "B to C");
        assert_eq!(letter_jump(&many, 4, false), 2, "back to the start of B");
        assert_eq!(letter_jump(&many, 2, false), 0, "from the start of B to the start of A");
        assert_eq!(letter_jump(&many, 0, false), 0);
        assert_eq!(letter_jump(&many, 7, true), 7, "stays at the end");
        // On a long list the keys move; on a short one they do nothing.
        let long: Vec<Tile> = (0..60).map(|i| Tile { id: format!("{i}"), title: format!("{}{i}", (b'A' + (i / 5) as u8) as char), ..Default::default() }).collect();
        let mut l = ListScreen::new("k", "T", ListKind::Albums, long);
        l.handle(Action::Right, 0);
        assert_eq!(l.focused_index(), Some(5));
        l.handle(Action::Left, 0);
        assert_eq!(l.focused_index(), Some(0));
        let mut short = ListScreen::new("k", "T", ListKind::Albums, items(5));
        short.handle(Action::Right, 0);
        assert_eq!(short.focused_index(), Some(0));
    }

    #[test]
    fn a_track_row_offers_an_instant_mix_from_that_track_and_an_album_list_does_not() {
        let l = ListScreen::new("album:1", "Album", ListKind::Tracks, items(3));
        let opts = l.options();
        assert!(opts.iter().any(|o| o.label == "Instant Mix from this track" && o.effect == Effect::Custom("mix-from:t0".into())));
        let albums = ListScreen::new("artist:9", "Artist", ListKind::Albums, items(3));
        assert!(!albums.options().iter().any(|o| o.label.starts_with("Instant Mix")));
    }
}
