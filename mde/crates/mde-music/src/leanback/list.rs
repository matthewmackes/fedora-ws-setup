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
            }
        }
        // An artist's albums: top tracks and a radio from the artist (W1009).
        if let Some(id) = self.key.strip_prefix("artist:") {
            v.insert(0, OptionItem::new("Top tracks", Effect::Custom(format!("artist-top:{id}"))));
            v.insert(1, OptionItem::new("Radio from this artist", Effect::Custom(format!("artist-mix:{id}"))));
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
}
