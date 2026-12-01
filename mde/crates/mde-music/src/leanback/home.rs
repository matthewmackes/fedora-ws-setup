//! Music home (W870), Estuary layout: a left section menu and rows of large album-art tiles.
//! The focused item's art is the backdrop (Q16).

use super::keys::{self, Jump, NumberJump};
use super::options::{ColourKeys, OptionItem};
use super::Tile;
use ::leanback::focus::{Dir, FocusGraph, Rect};
use ::leanback::osd::OsdModel;
use ::leanback::screen::{Legend, Route, Screen};
use ::leanback::{Action, Effect};

pub const MENU_BASE: u32 = 1000;
/// Layout units (the view scales them with the theme metrics; only relative geometry matters here).
const TILE_W: i32 = 220;
const TILE_H: i32 = 330;
const GAP: i32 = 24;
/// The library tabs run across the top (HF-Player style, W1089); the tiles sit below them.
const TAB_W: i32 = 200;
const TAB_H: i32 = 80;
const TILES_Y: i32 = 120;
/// Rows a Page Up/Down press moves.
const PAGE_ROWS: usize = 3;

/// Which tabs of `total` to show when only `fit` of them fit across the window: the range that keeps `current` on screen (in the
/// middle when it can be), so a narrow window scrolls the tab strip instead of cutting tabs off.
pub fn tab_window(current: usize, total: usize, fit: usize) -> std::ops::Range<usize> {
    let fit = fit.clamp(1, total.max(1));
    if total <= fit {
        return 0..total;
    }
    let start = current.saturating_sub(fit / 2).min(total - fit);
    start..start + fit
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    /// The first page: shelves of what to play next (Continue, Radio, Podcasts, New) and a Browse shelf into the library (W1003).
    Home,
    Artists,
    Albums,
    /// The library's songs, A-Z (the first few hundred), as a track list.
    Songs,
    /// Albums chosen for you by the server from what you play (W1005); opens like any album.
    ForYou,
    Playlists,
    Genres,
    /// Tracks you liked (the taste profile), newest first (W1004).
    Liked,
    /// Tracks played lately on this server (the history), newest first (W1004).
    Recent,
    /// Internet and server radio stations as a tuner list (W1006).
    Radio,
    /// Shows as tiles; OK on a show opens its episodes (W1008).
    Podcasts,
    /// YouTube Music's charts and home albums as channels (W1007).
    YouTube,
    /// Headlines and alerts (shared with Video and WNY Now); OK opens a reading card (W1060).
    News,
}

impl Section {
    pub const ALL: [Section; 13] = [Section::Home, Section::Artists, Section::Albums, Section::Songs, Section::Playlists, Section::Genres, Section::Liked, Section::Recent, Section::Radio, Section::Podcasts, Section::YouTube, Section::ForYou, Section::News];

    pub fn label(self) -> &'static str {
        match self {
            Section::Home => "Home",
            Section::Artists => "Artists",
            Section::Albums => "Albums",
            Section::Songs => "Songs",
            Section::ForYou => "For You",
            Section::Playlists => "Playlists",
            Section::Genres => "Genres",
            Section::Liked => "Liked Songs",
            Section::Recent => "Recently played",
            Section::Radio => "Radio",
            Section::Podcasts => "Podcasts",
            Section::YouTube => "YouTube Music",
            Section::News => "Happening Now",
        }
    }

    /// The short name on the tab strip (the full label is for speech and menus).
    pub fn tab_label(self) -> &'static str {
        match self {
            Section::Liked => "Liked",
            Section::Recent => "Recent",
            Section::YouTube => "YouTube",
            Section::News => "Happening",
            other => other.label(),
        }
    }

    /// The route key prefix a tile in this section opens: `artist:ID`, `album:ID`...
    pub fn key(self) -> &'static str {
        match self {
            Section::Home => "home",
            Section::Artists => "artist",
            Section::Albums | Section::ForYou => "album",
            Section::Playlists => "playlist",
            Section::Genres => "genre",
            Section::Songs => "songs",
            Section::Liked => "liked",
            Section::Recent => "recent",
            Section::Radio => "radio",
            Section::Podcasts => "podcast",
            Section::YouTube => "yt",
            Section::News => "news",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Default)]
pub struct HomeData {
    pub artists: Vec<Tile>,
    pub albums: Vec<Tile>,
    pub for_you: Vec<Tile>,
    pub playlists: Vec<Tile>,
    pub genres: Vec<Tile>,
    pub liked: Vec<Tile>,
    pub recent: Vec<Tile>,
    pub radio: Vec<Tile>,
    pub podcasts: Vec<Tile>,
    pub youtube: Vec<Tile>,
    pub news: Vec<Tile>,
    pub songs: Vec<Tile>,
    /// Recently added albums (the Home page's New shelf).
    pub new_albums: Vec<Tile>,
}

impl HomeData {
    pub fn tiles(&self, s: Section) -> &[Tile] {
        match s {
            Section::Home => &[],
            Section::Artists => &self.artists,
            Section::Albums => &self.albums,
            Section::Songs => &self.songs,
            Section::ForYou => &self.for_you,
            Section::Playlists => &self.playlists,
            Section::Genres => &self.genres,
            Section::Liked => &self.liked,
            Section::Recent => &self.recent,
            Section::Radio => &self.radio,
            Section::Podcasts => &self.podcasts,
            Section::YouTube => &self.youtube,
            Section::News => &self.news,
        }
    }
}

pub struct MusicHome {
    data: HomeData,
    section: Section,
    graph: FocusGraph,
    cols: usize,
    remembered: [u32; Section::ALL.len()],
    jump: NumberJump,
    keys: ColourKeys,
    /// The Home page's tiles, shelf after shelf, and where each shelf's row starts (title, tile range).
    home_tiles: Vec<Tile>,
    shelves: Vec<(String, std::ops::Range<usize>)>,
}

impl MusicHome {
    /// `cols` is how many tiles fit across at the current size.
    pub fn new(cols: usize) -> Self {
        let keys = ColourKeys {
            red: Some(OptionItem::new("Shuffle all", Effect::Custom("shuffle-all".into()))),
            green: Some(OptionItem::new("Search", Effect::OpenSearch)),
            yellow: Some(OptionItem::new("Now Playing", Effect::Push(Route::NowPlaying))),
            blue: Some(OptionItem::new("Refresh", Effect::Custom("refresh".into()))),
        };
        let mut h = Self { data: HomeData::default(), section: Section::Home, graph: FocusGraph::new(), cols: cols.max(1), remembered: [0; Section::ALL.len()], jump: NumberJump::default(), keys, home_tiles: vec![], shelves: vec![] };
        h.build_shelves();
        h.rebuild(Some(MENU_BASE));
        h
    }

    pub fn set_data(&mut self, data: HomeData) {
        self.data = data;
        self.remembered = [0; Section::ALL.len()];
        self.build_shelves();
        let f = self.graph.focused().filter(|f| *f >= MENU_BASE);
        self.rebuild(f.or(Some(MENU_BASE + self.section.index() as u32)));
        // The Home page has no tab strip: focus starts on its first tile.
        if self.section == Section::Home && !self.home_tiles.is_empty() {
            self.graph.set_focus(0);
        }
    }

    /// New headlines arrived (Happening Now): replace that section's tiles without touching the rest.
    pub fn set_news(&mut self, tiles: Vec<Tile>) {
        self.data.news = tiles;
        self.build_shelves();
        let f = self.graph.focused();
        self.rebuild(f);
    }

    /// Jump to the first tile of the next (or previous) starting letter in this section (W1012); returns the letter to show.
    pub fn jump_letter(&mut self, forward: bool) -> Option<char> {
        let n = self.tiles().len();
        if n == 0 {
            return None;
        }
        let from = self.focused_tile_index().unwrap_or(0);
        let t = super::list::letter_jump(self.tiles(), from, forward);
        self.focus_tile(t);
        Some(super::list::initial(&self.tiles()[t].title))
    }

    pub fn news_tiles(&self) -> Vec<Tile> {
        self.data.news.clone()
    }

    pub fn set_cols(&mut self, cols: usize) {
        self.cols = cols.max(1);
        self.build_shelves();
        let f = self.graph.focused();
        self.rebuild(f);
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn section(&self) -> Section {
        self.section
    }

    pub fn tiles(&self) -> &[Tile] {
        if self.section == Section::Home {
            return &self.home_tiles;
        }
        self.data.tiles(self.section)
    }

    /// Home page only: the title of the shelf each visual row belongs to (empty for a shelf's later rows).
    pub fn row_titles(&self) -> Vec<String> {
        if self.section != Section::Home {
            return vec![];
        }
        self.shelves.iter().map(|(t, _)| t.clone()).collect()
    }

    /// Tile indices per visual row for the current section.
    pub fn rows(&self) -> Vec<std::ops::Range<usize>> {
        if self.section == Section::Home {
            return self.shelves.iter().map(|(_, r)| r.clone()).collect();
        }
        let n = self.tiles().len();
        (0..n.div_ceil(self.cols)).map(|r| r * self.cols..((r + 1) * self.cols).min(n)).collect()
    }

    pub fn in_menu(&self) -> bool {
        self.graph.focused().map(|f| f >= MENU_BASE).unwrap_or(true)
    }

    pub fn focused_tile_index(&self) -> Option<usize> {
        self.graph.focused().filter(|f| *f < MENU_BASE).map(|f| f as usize)
    }

    pub fn focused_tile(&self) -> Option<&Tile> {
        self.focused_tile_index().and_then(|i| self.tiles().get(i))
    }

    pub fn graph(&self) -> &FocusGraph {
        &self.graph
    }

    /// Art for the backdrop: the focused tile, or the first tile of the section while on the menu.
    pub fn backdrop(&self) -> Option<String> {
        self.focused_tile().or_else(|| self.tiles().first()).and_then(|t| t.art_url.clone())
    }

    pub fn options(&self) -> Vec<OptionItem> {
        let mut v = self.keys.all();
        // An Instant Mix from the focused artist or album (W1005): the server picks similar songs; it plays as a new queue.
        if let (Some(t), true) = (self.focused_tile(), matches!(self.section, Section::Artists | Section::Albums | Section::ForYou)) {
            v.push(OptionItem::new(&format!("Instant Mix from {}", t.title), Effect::Custom(format!("mix-from:{}", t.id))));
        }
        if self.tiles().len() >= 30 {
            v.push(OptionItem::new("Jump to the next letter", Effect::Custom("home-letter:1".into())));
            v.push(OptionItem::new("Jump to the previous letter", Effect::Custom("home-letter:-1".into())));
        }
        v.push(OptionItem::new("Queue", Effect::Custom("open-queue".into())));
        v.push(OptionItem::new("EQ…", Effect::Custom("open-eq".into())));
        v.push(OptionItem::new("Maximum volume (cycle)", Effect::Custom("cycle-volume-cap".into())));
        v.push(OptionItem::new("Output device…", Effect::Custom("settings:outputs".into())));
        v.push(OptionItem::new("Server…", Effect::Custom("settings:servers".into())));
        v.push(OptionItem::new("Open Neighbourhood Video", Effect::Custom(super::launcher::Target::Video.effect_key().into())));
        v.push(OptionItem::new("Back to the desktop", Effect::LeaveLeanBack));
        v
    }

    /// Lay the Home page out: Continue, Radio, Podcasts and New (each one row, as many tiles as fit across), then Browse, whose
    /// tiles open the library sections. An empty shelf is left out.
    fn build_shelves(&mut self) {
        let cols = self.cols.max(1);
        let mut tiles: Vec<Tile> = Vec::new();
        let mut shelves: Vec<(String, std::ops::Range<usize>)> = Vec::new();
        let mut shelf = |title: &str, source: &str, list: &[Tile], tiles: &mut Vec<Tile>| {
            if list.is_empty() {
                return;
            }
            let start = tiles.len();
            for t in list.iter().take(cols) {
                let mut t = t.clone();
                t.id = format!("{source}:{}", t.id);
                tiles.push(t);
            }
            shelves.push((title.to_string(), start..tiles.len()));
        };
        let continue_list = if self.data.recent.is_empty() { &self.data.liked } else { &self.data.recent };
        shelf("Continue", if self.data.recent.is_empty() { "liked" } else { "recent" }, continue_list, &mut tiles);
        shelf("Radio", "radio", &self.data.radio, &mut tiles);
        shelf("Podcasts", "podcast", &self.data.podcasts, &mut tiles);
        shelf("New", "album", &self.data.new_albums, &mut tiles);
        // Browse: one tile per library section, with the section's first cover; several rows if they do not fit across.
        let browse: Vec<Tile> = Section::ALL
            .iter()
            .filter(|s| **s != Section::Home)
            .map(|s| {
                let list = self.data.tiles(*s);
                Tile { id: format!("browse:{}", s.index()), title: s.label().to_string(), subtitle: if list.is_empty() { String::new() } else { format!("{}", list.len()) }, art_url: list.first().and_then(|t| t.art_url.clone()), badge: None }
            })
            .collect();
        for (n, chunk) in browse.chunks(cols).enumerate() {
            let start = tiles.len();
            tiles.extend(chunk.iter().cloned());
            shelves.push((if n == 0 { "Browse".to_string() } else { String::new() }, start..tiles.len()));
        }
        self.home_tiles = tiles;
        self.shelves = shelves;
    }

    /// Open a library section from the Browse shelf (its tab strip shows, with Home first).
    fn goto_section(&mut self, to: Section) {
        self.section = to;
        self.rebuild(Some(MENU_BASE + to.index() as u32));
        if !self.tiles().is_empty() {
            self.enter_tiles();
        }
    }

    /// Tests: start on a library section's tab strip, as the screen did before Home had shelves.
    #[cfg(test)]
    pub fn start_in(&mut self, s: Section) {
        self.section = s;
        self.rebuild(Some(MENU_BASE + s.index() as u32));
    }

    /// Back to the Home page's shelves.
    fn go_home(&mut self) {
        self.section = Section::Home;
        self.rebuild(None);
        if !self.home_tiles.is_empty() {
            self.graph.set_focus(0);
        }
    }

    fn rebuild(&mut self, focus: Option<u32>) {
        self.graph.clear();
        for (i, _) in Section::ALL.iter().enumerate() {
            self.graph.add(MENU_BASE + i as u32, Rect::new(i as i32 * (TAB_W + 10), 0, TAB_W, TAB_H));
        }
        for i in 0..self.tiles().len() {
            let (r, c) = (i / self.cols, i % self.cols);
            self.graph.add(i as u32, Rect::new(c as i32 * (TILE_W + GAP), TILES_Y + r as i32 * (TILE_H + GAP), TILE_W, TILE_H));
        }
        if let Some(f) = focus {
            self.graph.set_focus(f);
        }
    }

    fn move_dir(&mut self, dir: Dir) {
        let Some(from) = self.graph.focused() else { return };
        let from_tab = from >= MENU_BASE;
        if from_tab {
            // On the tab strip: Left/Right change tab (and section), Down enters the tiles, Up has nowhere to go.
            match dir {
                Dir::Down => self.enter_tiles(),
                Dir::Up => {}
                Dir::Left | Dir::Right => {
                    let i = (from - MENU_BASE) as i32 + if dir == Dir::Right { 1 } else { -1 };
                    if (0..Section::ALL.len() as i32).contains(&i) {
                        let to = MENU_BASE + i as u32;
                        self.graph.set_focus(to);
                        self.section = Section::ALL[i as usize];
                        self.rebuild(Some(to));
                        if self.section == Section::Home {
                            self.go_home();
                        }
                    }
                }
            }
            return;
        }
        match self.graph.neighbour(from, dir) {
            Some(to) if to < MENU_BASE => {
                self.graph.set_focus(to);
                self.remembered[self.section.index()] = to;
            }
            // Up from the top row goes back to this section's tab; Left/Right never leave the tiles.
            _ if dir == Dir::Up && self.section != Section::Home => {
                self.graph.set_focus(MENU_BASE + self.section.index() as u32);
            }
            _ => {}
        }
    }

    fn enter_tiles(&mut self) {
        if self.tiles().is_empty() {
            return;
        }
        let want = self.remembered[self.section.index()].min(self.tiles().len() as u32 - 1);
        self.graph.set_focus(want);
        self.remembered[self.section.index()] = want;
    }

    fn focus_tile(&mut self, i: usize) {
        if i < self.tiles().len() {
            self.graph.set_focus(i as u32);
            self.remembered[self.section.index()] = i as u32;
        }
    }
}

impl Screen for MusicHome {
    fn route(&self) -> Route {
        Route::MusicHome
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        if let Some(d) = Dir::from_action(action) {
            self.move_dir(d);
            return vec![];
        }
        match action {
            Action::Ok => {
                if let Some(t) = self.focused_tile() {
                    if self.section == Section::Home {
                        // Home tiles carry their own route ("recent:ID", "radio:ID"...); a Browse tile opens that library section.
                        if let Some(i) = t.id.strip_prefix("browse:").and_then(|n| n.parse::<usize>().ok()) {
                            if let Some(to) = Section::ALL.get(i).copied() {
                                self.goto_section(to);
                            }
                            return vec![];
                        }
                        return vec![Effect::Push(Route::Other(t.id.clone()))];
                    }
                    return vec![Effect::Push(Route::Other(format!("{}:{}", self.section.key(), t.id)))];
                }
                self.enter_tiles();
                vec![]
            }
            Action::OkLong | Action::Menu | Action::Info => vec![Effect::OpenOptions],
            Action::PageDown | Action::PageUp => {
                if let Some(i) = self.focused_tile_index() {
                    let step = PAGE_ROWS * self.cols;
                    let n = self.tiles().len();
                    let target = if action == Action::PageDown { (i + step).min(n - 1) } else { i.saturating_sub(step) };
                    self.focus_tile(target);
                }
                vec![]
            }
            Action::Digit(d) => {
                // Digits jump along the tiles; from the menu they enter the tiles first.
                let (j, text) = self.jump.press(d, self.tiles().len(), now_ms);
                match j {
                    Jump::To(i) => {
                        self.focus_tile(i);
                        vec![Effect::Osd(OsdModel::ChannelEntry(text))]
                    }
                    Jump::Missing(t) => vec![Effect::Toast(format!("No item {t}"))],
                }
            }
            Action::Back if self.section != Section::Home => {
                self.go_home();
                vec![]
            }
            Action::Home => vec![Effect::LeaveLeanBack],
            a if a.is_colour() => self.keys.item(a).map(|i| vec![i.effect.clone()]).unwrap_or_default(),
            a => keys::global(a).into_iter().collect(),
        }
    }

    fn legend(&self) -> Legend {
        self.keys.legend()
    }

    /// Back inside a library section returns to the Home shelves (only Home itself lets Back leave).
    fn captures_back(&self) -> bool {
        self.section != Section::Home
    }

    fn focused(&self) -> Option<u32> {
        self.graph.focused()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_narrow_window_scrolls_the_tab_strip_and_keeps_the_current_tab_in_view() {
        assert_eq!(super::tab_window(0, 11, 11), 0..11, "everything fits");
        assert_eq!(super::tab_window(0, 11, 5), 0..5);
        assert_eq!(super::tab_window(5, 11, 5), 3..8, "centred");
        assert_eq!(super::tab_window(10, 11, 5), 6..11, "the end stops at the last tab");
        for cur in 0..11 {
            let w = super::tab_window(cur, 11, 4);
            assert!(w.contains(&cur) && w.len() == 4, "{cur}: {w:?}");
        }
    }

    use super::*;
    use ::leanback::testkit::{dpad_reachability_failures, Harness};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn tiles(prefix: &str, n: usize) -> Vec<Tile> {
        (0..n).map(|i| Tile { id: format!("{prefix}{i}"), title: format!("{prefix} {i}"), art_url: Some(format!("http://art/{prefix}{i}")), ..Default::default() }).collect()
    }

    fn data() -> HomeData {
        HomeData { artists: tiles("ar", 12), albums: tiles("al", 7), for_you: vec![], playlists: tiles("pl", 3), genres: vec![], liked: vec![], recent: vec![], radio: vec![], podcasts: vec![], youtube: vec![], news: vec![], songs: vec![], new_albums: vec![] }
    }

    fn home() -> (Harness, Rc<RefCell<MusicHome>>) {
        let h = Rc::new(RefCell::new(MusicHome::new(5)));
        h.borrow_mut().set_data(data());
        h.borrow_mut().start_in(Section::Artists);
        (Harness::new(Box::new(super::super::Shared(h.clone()))), h)
    }

    #[test]
    fn starts_on_the_menu_with_artists_and_menu_moves_swi_and_the_menu_remembers_the_tile_per_section_and_up_and() {
        // Merged from `starts_on_the_menu_with_artists_and_menu_moves_switch_the_section_and_right_enters_the_tiles` and `the_menu_remembers_the_tile_per_section_and_up_and_down_never_jump_between_menu_and_tiles`; each runs in its own closure.
        (|| {
        // Merged from `starts_on_the_menu_with_artists` and `menu_moves_switch_the_section_and_right_enters_the_tiles`; each runs in its own closure.
        (|| {
        let (hn, h) = home();
        assert_eq!(hn.focused(), Some(MENU_BASE + 1));
        assert!(h.borrow().in_menu());
        assert_eq!(h.borrow().section(), Section::Artists);
    })();
        (|| {
        let (mut hn, h) = home();
        hn.run("Right");
        assert_eq!(h.borrow().section(), Section::Albums);
        assert_eq!(h.borrow().tiles().len(), 7);
        hn.run("Down");
        assert_eq!(hn.focused(), Some(0));
        hn.run("Right Right Down");
        assert_eq!(hn.focused(), Some(6));
        hn.run("Left");
        assert_eq!(hn.focused(), Some(5), "row 2 starts at tile 5");
        hn.run("Left");
        assert_eq!(hn.focused(), Some(5), "Left never leaves the tiles");
        hn.run("Up Up");
        assert!(h.borrow().in_menu(), "Up from the top row goes back to the tab strip");
        assert_eq!(h.borrow().section(), Section::Albums, "and stays on the section");
    })();
    })();
        (|| {
        // Merged from `the_menu_remembers_the_tile_per_section` and `up_and_down_never_jump_between_menu_and_tiles`; each runs in its own closure.
        (|| {
        let (mut hn, _h) = home();
        hn.run("Down Right Right Left Left Left Left Up Down");
        assert_eq!(hn.focused(), Some(0), "tile 0 after going back through the tabs");
        hn.run("Right Right Down Up Up Down");
        assert!(hn.focused().unwrap() < MENU_BASE);
    })();
        (|| {
        let (mut hn, h) = home();
        hn.run("Up");
        assert!(h.borrow().in_menu());
        hn.run("Down");
        assert_eq!(hn.focused(), Some(0));
        hn.run("Up");
        assert!(h.borrow().in_menu(), "Up from the top tile row returns to the tab");
        for _ in 0..Section::ALL.len() + 2 {
            hn.run("Right");
        }
        assert_eq!(hn.focused(), Some(MENU_BASE + Section::ALL.len() as u32 - 1), "Happening Now is the last tab and Right at the end stays put");
        assert_eq!(Section::ALL[Section::ALL.len() - 1], Section::News);
        assert!(h.borrow().in_menu());
    })();
    })();
    }

    #[test]
    fn ok_on_a_tile_opens_it_and_on_the_menu_enters_it_an_and_the_backdrop_follows_focus_and_digits_jump_to_item() {
        // Merged from `ok_on_a_tile_opens_it_and_on_the_menu_enters_it_and_an_empty_section_still_navigates` and `the_backdrop_follows_focus_and_digits_jump_to_item_n_and_report_missing_ones`; each runs in its own closure.
        (|| {
        // Merged from `ok_on_a_tile_opens_it_and_on_the_menu_enters_it` and `an_empty_section_still_navigates`; each runs in its own closure.
        (|| {
        let (mut hn, _h) = home();
        hn.run("Ok");
        assert_eq!(hn.focused(), Some(0), "OK on the menu goes into the tiles");
        hn.run("Right Ok");
        assert!(hn.took(&Effect::Push(Route::Other("artist:ar1".into()))));
        hn.run("Left Up Right Down Ok");
        assert!(hn.took(&Effect::Push(Route::Other("album:al0".into()))) || hn.took(&Effect::Push(Route::Other("album:al1".into()))));
    })();
        (|| {
        let (mut hn, h) = home();
        hn.run("Right Right Right Right");
        assert_eq!(h.borrow().section(), Section::Genres);
        hn.run("Down Ok");
        assert_eq!(hn.focused(), Some(MENU_BASE + 5));
        assert_eq!(h.borrow().backdrop(), None);
    })();
    })();
        (|| {
        // Merged from `the_backdrop_follows_focus` and `digits_jump_to_item_n_and_report_missing_ones`; each runs in its own closure.
        (|| {
        let (mut hn, h) = home();
        assert_eq!(h.borrow().backdrop().as_deref(), Some("http://art/ar0"), "menu shows the section's first art");
        hn.run("Down Right Right");
        assert_eq!(h.borrow().backdrop().as_deref(), Some("http://art/ar2"), "the first Down enters tile 0");
    })();
        (|| {
        let (mut hn, h) = home();
        hn.run("Digit4");
        assert_eq!(h.borrow().focused_tile_index(), Some(3));
        hn.wait(3000).run("Digit1");
        hn.run("Digit1");
        assert_eq!(h.borrow().focused_tile_index(), Some(10), "1 then 1 is item 11");
        hn.wait(3000).run("Digit9");
        hn.run("Digit9");
        assert_eq!(h.borrow().focused_tile_index(), Some(8), "99 does not exist, so 9");
        assert!(hn.effects.iter().any(|e| matches!(e, Effect::Osd(OsdModel::ChannelEntry(_)))));
        let (mut hn, _h) = home();
        hn.run("Right Right Right Digit5");
        assert!(hn.took(&Effect::Toast("No item 5".into())), "genres are empty");
    })();
    })();
    }

    #[test]
    fn transport_and_volume_keys_work_from_home_and_page__and_options_open_with_ok_long_menu_and_info_and_back_a() {
        // Merged from `transport_and_volume_keys_work_from_home_and_page_keys_move_three_rows` and `options_open_with_ok_long_menu_and_info_and_back_asks_to_leave_then_leaves_and_home_key_leaves_at_the_root`; each runs in its own closure.
        (|| {
        // Merged from `transport_and_volume_keys_work_from_home` and `page_keys_move_three_rows`; each runs in its own closure.
        (|| {
        let (mut hn, _h) = home();
        hn.run("ChannelUp ChannelDown Next Previous VolumeUp VolumeDown Mute PlayPause Search");
        for e in [Effect::Step(1), Effect::Step(-1), Effect::VolumeStep(1), Effect::VolumeStep(-1), Effect::VolumeMute, Effect::TogglePause, Effect::OpenSearch] {
            assert!(hn.took(&e), "{e:?}");
        }
    })();
        (|| {
        let (mut hn, h) = home();
        hn.run("Down PageDown");
        assert_eq!(h.borrow().focused_tile_index(), Some(11), "clamped to the last tile");
        hn.run("PageUp");
        assert_eq!(h.borrow().focused_tile_index(), Some(0));
    })();
    })();
        (|| {
        // Merged from `options_open_with_ok_long_menu_and_info` and `back_asks_to_leave_then_leaves_and_home_key_leaves_at_the_root`; each runs in its own closure.
        (|| {
        let (mut hn, _h) = home();
        hn.run("OkLong Menu Info");
        assert_eq!(hn.effects.iter().filter(|e| **e == Effect::OpenOptions).count(), 3);
    })();
        (|| {
        let (mut hn, h) = home();
        hn.run("Back");
        assert_eq!(h.borrow().section(), Section::Home, "Back in a library section returns to the Home shelves first");
        assert!(!hn.took(&Effect::AskLeave));
        hn.run("Back Back");
        assert!(hn.took(&Effect::AskLeave) && hn.took(&Effect::LeaveLeanBack));
        let (mut hn, _h) = home();
        hn.run("Home");
        assert!(hn.took(&Effect::LeaveLeanBack));
    })();
    })();
    }

    #[test]
    fn r2_every_tile_and_menu_entry_is_reachable_by_dpad_and_r2_every_colour_action_is_also_in_the_options_panel() {
        // Merged from `r2_every_tile_and_menu_entry_is_reachable_by_dpad` and `r2_every_colour_action_is_also_in_the_options_panel`; each runs in its own closure.
        (|| {
        let (_hn, h) = home();
        let h = h.borrow();
        let mut ids: Vec<u32> = (0..4).map(|i| MENU_BASE + i).collect();
        ids.extend(0..12);
        // The graph is for the current (Artists) section: 12 tiles + 4 menu entries.
        let g = h.graph();
        for s in [0, 5, 11, MENU_BASE, MENU_BASE + 3] {
            assert!(g.unreachable_from(s).is_empty(), "from {s}: {:?}", g.unreachable_from(s));
        }
        assert!(dpad_reachability_failures(g, &ids).is_empty());
    })();
        (|| {
        let h = MusicHome::new(5);
        let opts = h.options();
        let l = h.legend();
        for label in [&l.red, &l.green, &l.yellow, &l.blue].into_iter().flatten() {
            assert!(opts.iter().any(|o| &o.label == label), "{label} missing from options");
        }
        // and the colour key and the option run the same effect
        assert!(opts.iter().any(|o| o.effect == Effect::OpenSearch));
    })();
    }

    #[test]
    fn the_home_options_offer_the_server_menu_before_the_other_apps_and_leaving() {
        let labels: Vec<String> = MusicHome::new(5).options().into_iter().map(|o| o.label).collect();
        let pos = |l: &str| labels.iter().position(|x| x == l).unwrap_or_else(|| panic!("{l} missing in {labels:?}"));
        assert!(pos("Server…") < pos("Open Neighbourhood Video") && pos("Open Neighbourhood Video") < pos("Back to the desktop"));
        let server = MusicHome::new(5).options().into_iter().find(|o| o.label == "Server…").unwrap();
        assert_eq!(server.effect, Effect::Custom("settings:servers".into()), "the host lists the servers on this key");
    }

    #[test]
    fn liked_and_recent_are_menu_sections_whose_tiles_open_liked_and_recent_keys() {
        let (mut hn, h) = home();
        h.borrow_mut().set_data(HomeData { liked: tiles("lk", 3), recent: tiles("rc", 2), ..data() });
        // Menu: Artists, Albums, Songs, Playlists, Genres, Liked Songs, Recently played.
        hn.run("Right Right Right Right Right");
        assert_eq!(h.borrow().section(), Section::Liked);
        assert_eq!(h.borrow().section().label(), "Liked Songs");
        hn.run("Down Ok");
        assert!(hn.took(&Effect::Push(Route::Other("liked:lk0".into()))));
        hn.run("Up Right");
        assert_eq!(h.borrow().section(), Section::Recent);
        assert_eq!(h.borrow().tiles().len(), 2);
    }

    #[test]
    fn the_home_options_offer_a_letter_jump_only_on_long_sections_and_it_moves_the_focus() {
        let tiles: Vec<Tile> = (0..60).map(|i| Tile { id: format!("{i}"), title: format!("{}{i}", (b'A' + (i / 6) as u8) as char), ..Default::default() }).collect();
        let mut h = MusicHome::new(5);
        h.set_data(HomeData { artists: tiles, ..HomeData::default() });
        h.start_in(Section::Artists);
        assert!(h.options().iter().any(|o| o.label == "Jump to the next letter"));
        h.enter_tiles();
        assert_eq!(h.focused_tile_index(), Some(0));
        assert_eq!(h.jump_letter(true), Some('B'));
        assert_eq!(h.focused_tile_index(), Some(6));
        assert_eq!(h.jump_letter(false), Some('A'));
        assert_eq!(h.focused_tile_index(), Some(0));
        let short = MusicHome::new(5);
        assert!(!short.options().iter().any(|o| o.label.starts_with("Jump")));
    }

    #[test]
    fn for_you_is_a_section_whose_tiles_open_as_albums() {
        assert_eq!((Section::ForYou.label(), Section::ForYou.key()), ("For You", "album"));
        assert!(Section::ALL.contains(&Section::ForYou));
        let d = HomeData { for_you: vec![Tile { id: "a1".into(), title: "T".into(), subtitle: String::new(), art_url: None, badge: None }], ..Default::default() };
        assert_eq!(d.tiles(Section::ForYou).len(), 1);
    }

    #[test]
    fn an_artist_or_album_tile_offers_an_instant_mix_and_other_sections_do_not() {
        let (mut hn, h) = home();
        hn.run("Down");
        let labels = |h: &Rc<RefCell<MusicHome>>| h.borrow().options().into_iter().map(|o| (o.label, o.effect)).collect::<Vec<_>>();
        assert!(labels(&h).contains(&("Instant Mix from ar 0".to_string(), Effect::Custom("mix-from:ar0".into()))));
        hn.run("Up Right Right");
        assert!(!labels(&h).iter().any(|(l, _)| l.starts_with("Instant Mix")), "Playlists have no mix");
    }

    #[test]
    fn home_is_shelves_with_a_browse_shelf_that_opens_the_library_and_back_returns() {
        let mut h = MusicHome::new(5);
        h.set_data(HomeData { recent: tiles("re", 8), radio: tiles("ra", 3), podcasts: tiles("po", 2), new_albums: tiles("ne", 6), artists: tiles("ar", 4), albums: tiles("al", 4), ..HomeData::default() });
        assert_eq!(h.section(), Section::Home);
        assert_eq!(h.row_titles()[..4], ["Continue", "Radio", "Podcasts", "New"]);
        let rows = h.rows();
        assert_eq!(rows[0].len(), 5, "a shelf shows as many tiles as fit across");
        assert_eq!(h.focused_tile_index(), Some(0), "Home has no tab strip: focus starts on the first tile");
        // A Continue tile opens like a Recently played tile.
        let e = h.handle(Action::Ok, 0);
        assert_eq!(e, vec![Effect::Push(Route::Other("recent:re0".into()))]);
        // Down walks the shelves, Up at the top stays put.
        h.handle(Action::Up, 0);
        assert_eq!(h.focused_tile_index(), Some(0));
        for _ in 0..4 {
            h.handle(Action::Down, 0);
        }
        let browse_start = h.rows().iter().position(|r| h.tiles()[r.start].id.starts_with("browse:")).unwrap();
        assert!(h.focused_tile_index().unwrap() >= h.rows()[browse_start].start, "reached the Browse shelf");
        // OK on a Browse tile opens that library section; Back goes home.
        let artists = h.tiles().iter().position(|t| t.id == format!("browse:{}", Section::Artists.index())).unwrap();
        h.focus_tile(artists);
        assert!(h.handle(Action::Ok, 0).is_empty());
        assert_eq!(h.section(), Section::Artists);
        assert!(h.handle(Action::Back, 0).is_empty());
        assert_eq!(h.section(), Section::Home);
        assert_eq!(h.focused_tile_index(), Some(0));
    }

    #[test]
    fn an_empty_shelf_is_left_out_and_continue_falls_back_to_liked() {
        let mut h = MusicHome::new(5);
        h.set_data(HomeData { liked: tiles("li", 3), ..HomeData::default() });
        let t = h.row_titles();
        assert_eq!(t[0], "Continue");
        assert!(!t.iter().any(|x| x == "Radio" || x == "Podcasts" || x == "New"));
        assert_eq!(h.tiles()[0].id, "liked:li0");
    }
}
