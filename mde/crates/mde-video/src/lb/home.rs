//! W860 / W861: Lean Back Home (Kodi Estuary layout) and the tile model shared by every browse
//! screen. A left menu, widget rows on the right, the focused tile's fanart behind everything.
//!
//! R7: with `allow_external == false` (a restricted profile, W716) there is no Live TV or YouTube
//! menu entry and no Pluto/YouTube tile anywhere: the filter lives in `build_rows`, `menu` and
//! [`Tile::allowed`], so no screen can forget it.

use crate::model::{Item, ItemKind};
use leanback::focus::{Dir, FocusGraph, NodeId, Rect};
use leanback::screen::{Effect, Legend, Route, Screen};
use leanback::Action;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    Jellyfin,
    Local,
    Pluto,
    YouTube,
    /// Not in the library yet: a show or film Sonarr/Radarr can fetch on request.
    Request,
}

impl Source {
    pub fn from_backend(id: &str) -> Source {
        match id {
            crate::pluto::BACKEND_ID => Source::Pluto,
            crate::youtube::BACKEND_ID => Source::YouTube,
            crate::offline::BACKEND_ID => Source::Local,
            "arr" => Source::Request,
            _ => Source::Jellyfin,
        }
    }

    /// The badge text on a tile.
    pub fn label(self) -> &'static str {
        match self {
            Source::Jellyfin => "Jellyfin",
            Source::Local => "Downloaded",
            Source::Pluto => "Pluto",
            Source::YouTube => "YouTube",
            Source::Request => "Request",
        }
    }

    /// Sources the server cannot rating-filter (W716).
    pub fn is_external(self) -> bool {
        matches!(self, Source::Pluto | Source::YouTube)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub backend_id: String,
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub source: Source,
    pub art_url: Option<String>,
    pub fanart_url: Option<String>,
    pub summary: String,
    /// 0.0-1.0 watched fraction (Continue Watching).
    pub progress: Option<f32>,
    pub live: bool,
    /// Disc / picture badges for the poster corner (DVD, Blu-ray, 4K, HDR...): what the server reports about the file.
    pub brands: Vec<leanback::brand::Brand>,
    /// Already watched: shown dimmed with a check mark (YouTube).
    pub played: bool,
    /// Published within the last day: a small NEW badge on the YouTube card.
    pub is_new: bool,
}

impl Tile {
    /// The shared tile (W1128), so Home, Search and the host treat a Video tile like any other.
    pub fn into_shared(&self) -> leanback::tile::Tile {
        use leanback::tile::TileKind;
        leanback::tile::Tile {
            backend_id: self.backend_id.clone(),
            id: self.id.clone(),
            kind: if self.live { TileKind::Channel } else { TileKind::Video },
            title: self.title.clone(),
            subtitle: self.subtitle.clone().unwrap_or_default(),
            art_url: self.art_url.clone(),
            fanart_url: self.fanart_url.clone(),
            summary: self.summary.clone(),
            progress: self.progress,
            live: self.live,
            badge: None,
            brands: self.brands.clone(),
            on_this_box: self.source == Source::Local,
        }
    }

    pub fn from_item(it: &Item, art_url: Option<String>, fanart_url: Option<String>) -> Tile {
        Tile {
            backend_id: it.backend_id.clone(),
            id: it.id.clone(),
            title: it.display_title(),
            subtitle: it.series_name.clone().filter(|_| it.kind != ItemKind::Episode).or_else(|| it.year.map(|y| y.to_string())),
            source: Source::from_backend(&it.backend_id),
            art_url,
            fanart_url,
            summary: it.overview.clone(),
            progress: it.progress(),
            live: it.live || it.kind == ItemKind::Channel,
            brands: it.media.brands().into_iter().filter(|b| matches!(b.family, leanback::brand::Family::Disc | leanback::brand::Family::Picture)).take(3).collect(),
            played: it.kind == ItemKind::YouTube && it.played,
            is_new: false,
        }
    }

    /// The key a host action carries: `<backend>|<id>`.
    pub fn key(&self) -> String {
        format!("{}|{}", self.backend_id, self.id)
    }

    pub fn allowed(&self, allow_external: bool) -> bool {
        allow_external || !self.source.is_external()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowKey {
    ContinueWatching,
    LiveNow,
    YouTubeNew,
    Bookmarks,
    RecentlyAdded,
}

impl RowKey {
    pub fn title(self) -> &'static str {
        match self {
            RowKey::ContinueWatching => "Continue Watching",
            RowKey::LiveNow => "Live now",
            RowKey::YouTubeNew => "YouTube new",
            RowKey::Bookmarks => "Bookmarks",
            RowKey::RecentlyAdded => "Recently Added",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub key: RowKey,
    pub tiles: Vec<Tile>,
}

#[derive(Debug, Clone, Default)]
pub struct HomeInputs {
    pub resume: Vec<Tile>,
    pub live_now: Vec<Tile>,
    pub youtube_new: Vec<Tile>,
    pub bookmarks: Vec<Tile>,
    pub recent: Vec<Tile>,
}

/// Maximum tiles per row (a 10-foot row is a short row).
pub const ROW_LIMIT: usize = 20;

/// Build the widget rows in Estuary order. Empty rows vanish; R7 removes every external-source
/// tile and row for a restricted profile.
pub fn build_rows(inp: &HomeInputs, allow_external: bool) -> Vec<Row> {
    let take = |v: &[Tile]| -> Vec<Tile> { v.iter().filter(|t| t.allowed(allow_external)).take(ROW_LIMIT).cloned().collect() };
    let mut rows = vec![];
    for (key, tiles) in [
        (RowKey::ContinueWatching, take(&inp.resume)),
        (RowKey::LiveNow, if allow_external { take(&inp.live_now) } else { vec![] }),
        (RowKey::YouTubeNew, if allow_external { take(&inp.youtube_new) } else { vec![] }),
        (RowKey::Bookmarks, if allow_external { take(&inp.bookmarks) } else { vec![] }),
        (RowKey::RecentlyAdded, take(&inp.recent)),
    ] {
        if !tiles.is_empty() {
            rows.push(Row { key, tiles });
        }
    }
    rows
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuItem {
    Home,
    Movies,
    Shows,
    LiveTv,
    YouTube,
    Cameras,
    Bookmarks,
    Music,
    Search,
    Settings,
}

impl MenuItem {
    pub fn label(self) -> &'static str {
        match self {
            MenuItem::Home => "Home",
            MenuItem::Movies => "Movies",
            MenuItem::Shows => "TV",
            MenuItem::LiveTv => "Live TV",
            MenuItem::YouTube => "YouTube",
            MenuItem::Cameras => "WNY Now",
            MenuItem::Bookmarks => "Bookmarks",
            MenuItem::Music => "Music",
            MenuItem::Search => "Search",
            MenuItem::Settings => "Settings",
        }
    }
}

pub fn menu(allow_external: bool) -> Vec<MenuItem> {
    use MenuItem::*;
    [Home, Movies, Shows, LiveTv, YouTube, Cameras, Bookmarks, Music, Search, Settings].into_iter().filter(|m| allow_external || !matches!(m, LiveTv | YouTube | Cameras | Bookmarks)).collect()
}

const MENU_W: i32 = 260;
const TILE_W: i32 = 200;
const TILE_H: i32 = 300;
const GAP: i32 = 20;
const MENU_H: i32 = 70;
/// Node ids: menu items are 0..n, tiles are `TILE_BASE + row * 100 + col`.
const TILE_BASE: NodeId = 1000;

pub struct HomeScreen {
    menu: Vec<MenuItem>,
    rows: Vec<Row>,
    graph: FocusGraph,
    allow_external: bool,
    /// The menu entry focus returns to on Left from the first column (Estuary).
    last_menu: NodeId,
}

impl HomeScreen {
    pub fn new(inp: &HomeInputs, allow_external: bool) -> Self {
        let menu = menu(allow_external);
        let rows = build_rows(inp, allow_external);
        let mut s = Self { menu, rows, graph: FocusGraph::new(), allow_external, last_menu: 0 };
        s.rebuild();
        s
    }

    fn rebuild(&mut self) {
        let keep = self.graph.focused();
        let mut g = FocusGraph::new();
        for i in 0..self.menu.len() {
            g.add(i as NodeId, Rect::new(0, i as i32 * (MENU_H + 10), MENU_W, MENU_H));
        }
        for (r, row) in self.rows.iter().enumerate() {
            for c in 0..row.tiles.len() {
                g.add(TILE_BASE + (r * 100 + c) as NodeId, Rect::new(MENU_W + 60 + c as i32 * (TILE_W + GAP), r as i32 * (TILE_H + GAP), TILE_W, TILE_H));
            }
        }
        // Start on the first tile when there is one (Estuary), else on the menu.
        let start = if self.rows.is_empty() { 0 } else { TILE_BASE };
        match keep {
            Some(id) if g.set_focus(id) => {}
            _ => {
                g.set_focus(start);
            }
        }
        self.graph = g;
    }

    /// Replace the rows when data arrives (focus is kept when the node still exists).
    pub fn set_inputs(&mut self, inp: &HomeInputs) {
        self.rows = build_rows(inp, self.allow_external);
        self.rebuild();
    }

    pub fn menu(&self) -> &[MenuItem] {
        &self.menu
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn graph(&self) -> &FocusGraph {
        &self.graph
    }

    pub fn all_nodes(&self) -> Vec<NodeId> {
        let mut v: Vec<NodeId> = (0..self.menu.len() as NodeId).collect();
        for (r, row) in self.rows.iter().enumerate() {
            v.extend((0..row.tiles.len()).map(|c| TILE_BASE + (r * 100 + c) as NodeId));
        }
        v
    }

    fn tile_at(&self, id: NodeId) -> Option<&Tile> {
        let n = id.checked_sub(TILE_BASE)? as usize;
        self.rows.get(n / 100)?.tiles.get(n % 100)
    }

    /// The tile under focus, for the fanart backdrop, poster and summary.
    pub fn focused_tile(&self) -> Option<&Tile> {
        self.tile_at(self.graph.focused()?)
    }

    /// Which widget row the focus is in (None on the menu).
    pub fn focused_row(&self) -> Option<RowKey> {
        let id = self.graph.focused()?.checked_sub(TILE_BASE)? as usize;
        self.rows.get(id / 100).map(|r| r.key)
    }

    pub fn focused_menu(&self) -> Option<MenuItem> {
        self.menu.get(self.graph.focused()? as usize).copied()
    }

    fn activate_menu(&self, m: MenuItem) -> Vec<Effect> {
        match m {
            MenuItem::Home => vec![],
            MenuItem::Movies => vec![Effect::Push(Route::Movies)],
            MenuItem::Shows => vec![Effect::Push(Route::Shows)],
            MenuItem::LiveTv => vec![Effect::Push(Route::LiveGuide)],
            MenuItem::YouTube => vec![Effect::Push(Route::YouTubeGuide)],
            MenuItem::Cameras => vec![Effect::Push(Route::Other("cameras".into()))],
            MenuItem::Bookmarks => vec![Effect::Push(Route::Bookmarks)],
            MenuItem::Music => vec![Effect::Custom("launch:music".into())],
            MenuItem::Search => vec![Effect::Push(Route::Search)],
            MenuItem::Settings => vec![Effect::Push(Route::Settings)],
        }
    }
}

pub fn activate_tile(t: &Tile) -> Effect {
    Effect::Custom(format!("{}:{}", if t.live { "tune" } else { "open" }, t.key()))
}

impl Screen for HomeScreen {
    fn route(&self) -> Route {
        Route::Home
    }

    fn handle(&mut self, action: Action, _now: u64) -> Vec<Effect> {
        if let Some(d) = Dir::from_action(action) {
            let f = self.graph.focused();
            match (d, f) {
                // Left from the first column returns to the menu entry last used.
                (Dir::Left, Some(id)) if id >= TILE_BASE && (id - TILE_BASE) % 100 == 0 => {
                    self.graph.set_focus(self.last_menu);
                }
                _ => {
                    self.graph.move_focus(d);
                }
            }
            if let Some(id) = self.graph.focused().filter(|id| *id < TILE_BASE) {
                self.last_menu = id;
            }
            return vec![];
        }
        let f = self.graph.focused();
        match action {
            Action::Ok | Action::PlayPause | Action::Play => match f {
                Some(id) if id < TILE_BASE => self.menu.get(id as usize).map(|m| self.activate_menu(*m)).unwrap_or_default(),
                Some(id) => self.tile_at(id).map(|t| vec![activate_tile(t)]).unwrap_or_default(),
                None => vec![],
            },
            // The no-colour route to "bookmark" (R2): long-press OK on a YouTube tile.
            Action::OkLong => match f.and_then(|id| self.tile_at(id)) {
                Some(t) if t.source == Source::YouTube => vec![Effect::Custom(format!("bookmark:{}", t.key()))],
                _ => vec![],
            },
            // Number keys: item N of the current row (Q6).
            Action::Digit(d) => {
                if let Some(id) = f.filter(|id| *id >= TILE_BASE) {
                    let row = (id - TILE_BASE) / 100;
                    let col = if d == 0 { 9 } else { d as u32 - 1 };
                    self.graph.set_focus(TILE_BASE + row * 100 + col);
                }
                vec![]
            }
            Action::Red if self.allow_external => vec![Effect::Push(Route::LiveGuide)],
            Action::Green => vec![Effect::Push(Route::Search)],
            Action::Yellow => match f.and_then(|id| self.tile_at(id)) {
                Some(t) if t.source == Source::YouTube => vec![Effect::Custom(format!("bookmark:{}", t.key()))],
                _ => vec![],
            },
            Action::Blue => vec![Effect::Push(Route::Settings)],
            Action::Search => vec![Effect::Push(Route::Search)],
            Action::Guide if self.allow_external => vec![Effect::Push(Route::LiveGuide)],
            _ => vec![],
        }
    }

    fn legend(&self) -> Legend {
        Legend {
            red: self.allow_external.then(|| "Live guide".into()),
            green: Some("Search".into()),
            yellow: self.focused_tile().filter(|t| t.source == Source::YouTube).map(|_| "Bookmark".into()),
            blue: Some("Settings".into()),
        }
    }

    fn focused(&self) -> Option<u32> {
        self.graph.focused()
    }
}

/// A plain grid of tiles (Movies, TV, a library, bookmarks as a shelf): the same focus rules.
pub struct BrowseScreen {
    route: Route,
    tiles: Vec<Tile>,
    cols: usize,
    graph: FocusGraph,
}

impl BrowseScreen {
    pub fn new(route: Route, tiles: Vec<Tile>, cols: usize) -> Self {
        let cols = cols.max(1);
        let mut g = FocusGraph::new();
        for i in 0..tiles.len() {
            g.add(i as NodeId, Rect::new((i % cols) as i32 * (TILE_W + GAP), (i / cols) as i32 * (TILE_H + GAP), TILE_W, TILE_H));
        }
        g.set_focus(0);
        Self { route, tiles, cols, graph: g }
    }

    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    pub fn graph(&self) -> &FocusGraph {
        &self.graph
    }

    pub fn columns(&self) -> usize {
        self.cols
    }

    pub fn focused_tile(&self) -> Option<&Tile> {
        self.tiles.get(self.graph.focused()? as usize)
    }
}

impl Screen for BrowseScreen {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn handle(&mut self, action: Action, _now: u64) -> Vec<Effect> {
        if let Some(d) = Dir::from_action(action) {
            self.graph.move_focus(d);
            return vec![];
        }
        match action {
            Action::Ok | Action::PlayPause => self.focused_tile().map(|t| vec![activate_tile(t)]).unwrap_or_default(),
            Action::Digit(d) => {
                self.graph.set_focus(if d == 0 { 9 } else { d as u32 - 1 });
                vec![]
            }
            Action::PageDown => {
                let n = (self.graph.focused().unwrap_or(0) as usize + self.cols * 3).min(self.tiles.len().saturating_sub(1));
                self.graph.set_focus(n as u32);
                vec![]
            }
            Action::PageUp => {
                let n = (self.graph.focused().unwrap_or(0) as usize).saturating_sub(self.cols * 3);
                self.graph.set_focus(n as u32);
                vec![]
            }
            Action::OkLong | Action::Yellow => match self.focused_tile() {
                Some(t) if t.source == Source::YouTube => vec![Effect::Custom(format!("bookmark:{}", t.key()))],
                _ => vec![],
            },
            _ => vec![],
        }
    }

    fn legend(&self) -> Legend {
        Legend { yellow: self.focused_tile().filter(|t| t.source == Source::YouTube).map(|_| "Bookmark".into()), ..Default::default() }
    }

    fn focused(&self) -> Option<u32> {
        self.graph.focused()
    }
}

/// W861: one entry per title across servers for Recently Added (reuses `unify::merge`).
pub fn unified(items: Vec<Item>, on_lan: &dyn Fn(&str) -> bool) -> Vec<Item> {
    crate::unify::merge(items, on_lan, None).into_iter().map(|m| m.item).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_video_tile_converts_to_the_shared_tile() {
        let t = Tile {
            backend_id: "jf:1".into(),
            id: "42".into(),
            title: "Alien".into(),
            subtitle: Some("1979".into()),
            source: Source::Jellyfin,
            art_url: Some("a".into()),
            fanart_url: Some("f".into()),
            summary: "In space".into(),
            progress: Some(0.5),
            live: false,
            brands: vec![],
            played: false,
            is_new: false,
        };
        let s = t.into_shared();
        assert_eq!(s.key(), "jf:1:42");
        assert_eq!((s.title.as_str(), s.subtitle.as_str(), s.summary.as_str()), ("Alien", "1979", "In space"));
        assert_eq!(s.progress_fraction(), Some(0.5));
        assert_eq!(s.kind, leanback::tile::TileKind::Video);
        assert!(!s.on_this_box);
        let live = Tile { live: true, source: Source::Local, subtitle: None, ..t };
        let l = live.into_shared();
        assert_eq!((l.kind, l.subtitle.as_str(), l.on_this_box), (leanback::tile::TileKind::Channel, "", true));
    }

    use super::*;
    use leanback::testkit::{dpad_reachability_failures, Harness};

    fn tile(backend: &str, id: &str) -> Tile {
        Tile { backend_id: backend.into(), id: id.into(), title: id.into(), subtitle: None, source: Source::from_backend(backend), art_url: None, fanart_url: Some(format!("fan-{id}")), summary: format!("about {id}"), progress: None, live: backend == "pluto", brands: vec![], played: false, is_new: false }
    }

    fn inputs() -> HomeInputs {
        HomeInputs {
            resume: vec![tile("jf", "m1"), tile("youtube", "y1"), tile("jf", "m2")],
            live_now: vec![tile("pluto", "p1"), tile("pluto", "p2")],
            youtube_new: vec![tile("youtube", "y2"), tile("youtube", "y3"), tile("youtube", "y4")],
            bookmarks: vec![tile("youtube", "b1")],
            recent: (1..=6).map(|i| tile("jf", &format!("r{i}"))).collect(),
        }
    }

    fn home() -> Harness {
        Harness::new(Box::new(HomeScreen::new(&inputs(), true)))
    }

    #[test]
    fn rows_come_in_estuary_order_and_empty_rows_vanish() {
        let mut i = inputs();
        i.bookmarks.clear();
        let keys: Vec<_> = build_rows(&i, true).iter().map(|r| r.key).collect();
        assert_eq!(keys, vec![RowKey::ContinueWatching, RowKey::LiveNow, RowKey::YouTubeNew, RowKey::RecentlyAdded]);
    }

    /// W861 / R7 acceptance: a restricted user sees no YouTube/Pluto rows or tiles.
    #[test]
    fn r7_a_restricted_user_sees_no_youtube_or_pluto_and_cameras_is_in_the_menu_for_normal_profiles_and_opens_the_map() {
        // Merged from `r7_a_restricted_user_sees_no_youtube_or_pluto` and `cameras_is_in_the_menu_for_normal_profiles_and_opens_the_map`; each runs in its own closure.
        (|| {
        let rows = build_rows(&inputs(), false);
        let keys: Vec<_> = rows.iter().map(|r| r.key).collect();
        assert_eq!(keys, vec![RowKey::ContinueWatching, RowKey::RecentlyAdded]);
        assert!(rows.iter().flat_map(|r| &r.tiles).all(|t| !t.source.is_external()), "the YouTube resume tile is dropped too");
        let labels: Vec<_> = menu(false).iter().map(|m| m.label()).collect();
        assert!(!labels.contains(&"Live TV") && !labels.contains(&"YouTube") && !labels.contains(&"WNY Now") && !labels.contains(&"Bookmarks") && labels.contains(&"Movies"));
        let s = HomeScreen::new(&inputs(), false);
        assert!(s.legend().red.is_none(), "no Live guide shortcut either");
    })();
        (|| {
        let labels: Vec<_> = menu(true).iter().map(|m| m.label()).collect();
        let pos = |l: &str| labels.iter().position(|x| *x == l).unwrap();
        assert!(pos("WNY Now") > pos("YouTube") && pos("WNY Now") < pos("Bookmarks"), "{labels:?}");
        let s = HomeScreen::new(&inputs(), true);
        assert_eq!(s.activate_menu(MenuItem::Cameras), vec![Effect::Push(Route::Other("cameras".into()))]);
    })();
    }

    #[test]
    fn r7_restricted_home_ignores_the_guide_and_live_keys_and_r2_every_tile_and_menu_item_is_reachable_by_dpad() {
        // Merged from `r7_restricted_home_ignores_the_guide_and_live_keys` and `r2_every_tile_and_menu_item_is_reachable_by_dpad`; each runs in its own closure.
        (|| {
        let mut h = Harness::new(Box::new(HomeScreen::new(&inputs(), false)));
        h.run("Red Guide");
        assert!(h.effects.is_empty());
    })();
        (|| {
        for ext in [true, false] {
            let s = HomeScreen::new(&inputs(), ext);
            let ids = s.all_nodes();
            let fails = dpad_reachability_failures(s.graph(), &ids);
            assert!(fails.is_empty(), "ext={ext}: {fails:?}");
        }
    })();
    }

    #[test]
    fn focus_starts_on_the_first_tile_and_left_reaches_the_menu_and_every_row_is_reachable_with_down() {
        // Merged from `focus_starts_on_the_first_tile_and_left_reaches_the_menu` and `every_row_is_reachable_with_down`; each runs in its own closure.
        (|| {
        let mut h = home();
        assert_eq!(h.focused(), Some(TILE_BASE));
        h.run("Left");
        assert_eq!(h.focused(), Some(0), "Home menu entry");
        h.run("Down Down Down");
        assert_eq!(h.focused(), Some(3));
    })();
        (|| {
        let mut h = home();
        h.run("Down Down Down Down");
        assert_eq!(h.focused(), Some(TILE_BASE + 400), "the Recently Added row");
    })();
    }

    #[test]
    fn the_backdrop_follows_focus_and_ok_on_a_tile_opens_or_tunes_and_menu_items_push_screens() {
        // Merged from `the_backdrop_follows_focus` and `ok_on_a_tile_opens_or_tunes_and_menu_items_push_screens`; each runs in its own closure.
        (|| {
        let mut s = HomeScreen::new(&inputs(), true);
        assert_eq!(s.focused_tile().unwrap().fanart_url.as_deref(), Some("fan-m1"));
        s.handle(Action::Right, 0);
        assert_eq!(s.focused_tile().unwrap().summary, "about y1");
        s.handle(Action::Down, 0);
        assert_eq!(s.focused_tile().unwrap().id, "p2", "same column, next row");
    })();
        (|| {
        let mut h = home();
        h.run("Ok");
        assert!(h.took(&Effect::Custom("open:jf|m1".into())));
        h.run("Down Ok");
        assert!(h.took(&Effect::Custom("tune:pluto|p1".into())), "live tiles tune");
        let n = menu(true).iter().position(|m| *m == MenuItem::Search).unwrap();
        h.run("Left");
        for _ in 0..n {
            h.run("Down");
        }
        h.run("Ok");
        assert!(h.took(&Effect::Push(Route::Search)), "{:?}", h.effects);
    })();
    }

    #[test]
    fn digit_keys_pick_the_nth_tile_of_the_row_and_bookmark_has_a_colour_and_a_no_colour_route() {
        // Merged from `digit_keys_pick_the_nth_tile_of_the_row` and `bookmark_has_a_colour_and_a_no_colour_route`; each runs in its own closure.
        (|| {
        let mut s = HomeScreen::new(&inputs(), true);
        s.handle(Action::Digit(3), 0);
        assert_eq!(s.focused_tile().unwrap().id, "m2");
        s.handle(Action::Digit(9), 0);
        assert_eq!(s.focused_tile().unwrap().id, "m2", "no 9th tile: focus stays");
    })();
        (|| {
        let mut s = HomeScreen::new(&inputs(), true);
        s.handle(Action::Right, 0);
        assert_eq!(s.legend().yellow.as_deref(), Some("Bookmark"));
        assert_eq!(s.handle(Action::Yellow, 0), vec![Effect::Custom("bookmark:youtube|y1".into())]);
        assert_eq!(s.handle(Action::OkLong, 0), vec![Effect::Custom("bookmark:youtube|y1".into())], "R2");
        s.handle(Action::Left, 0);
        assert_eq!(s.legend().yellow, None, "legend follows the focused tile");
        assert!(s.handle(Action::Yellow, 0).is_empty());
    })();
    }

    #[test]
    fn back_at_home_asks_then_leaves_and_data_arriving_later_keeps_focus_and_empty_home_still_works() {
        // Merged from `back_at_home_asks_then_leaves` and `data_arriving_later_keeps_focus_and_empty_home_still_works`; each runs in its own closure.
        (|| {
        let mut h = home();
        h.run("Back");
        assert!(h.took(&Effect::AskLeave));
        h.run("Back");
        assert!(h.took(&Effect::LeaveLeanBack));
    })();
        (|| {
        let mut s = HomeScreen::new(&HomeInputs::default(), true);
        assert_eq!(s.focused(), Some(0), "no rows yet: the menu has focus");
        assert!(s.focused_tile().is_none());
        s.set_inputs(&inputs());
        assert!(!s.rows().is_empty());
        s.handle(Action::Right, 0);
        assert!(s.focused_tile().is_some());
    })();
    }

    #[test]
    fn browse_grid_is_reachable_and_pages_and_unified_recently_added_merges_the_same_title_across_servers() {
        // Merged from `browse_grid_is_reachable_and_pages` and `unified_recently_added_merges_the_same_title_across_servers`; each runs in its own closure.
        (|| {
        let tiles: Vec<Tile> = (0..20).map(|i| tile("jf", &format!("t{i}"))).collect();
        let mut b = BrowseScreen::new(Route::Movies, tiles, 5);
        let ids: Vec<u32> = (0..20).collect();
        assert!(dpad_reachability_failures(b.graph(), &ids).is_empty());
        b.handle(Action::PageDown, 0);
        assert_eq!(b.focused(), Some(15));
        b.handle(Action::Digit(2), 0);
        assert_eq!(b.focused(), Some(1));
        assert_eq!(b.handle(Action::Ok, 0), vec![Effect::Custom("open:jf|t1".into())]);
    })();
        (|| {
        let mk = |b: &str, id: &str| Item { id: id.into(), backend_id: b.into(), kind: ItemKind::Movie, title: "Sintel".into(), year: Some(2010), ..Default::default() };
        let merged = unified(vec![mk("a", "1"), mk("b", "2")], &|_| true);
        assert_eq!(merged.len(), 1);
    })();
    }

    #[test]
    fn tiles_carry_a_source_badge_and_progress() {
        let it = Item { id: "x".into(), backend_id: "pluto".into(), kind: ItemKind::Channel, title: "Movies 24/7".into(), ..Default::default() };
        let t = Tile::from_item(&it, None, None);
        assert_eq!(t.source.label(), "Pluto");
        assert!(t.live);
        let ep = Item { id: "e".into(), backend_id: "jf".into(), kind: ItemKind::Episode, title: "Pilot".into(), series_name: Some("Show".into()), season_number: Some(1), episode_number: Some(2), resume_secs: 300, runtime_secs: Some(600), ..Default::default() };
        let t = Tile::from_item(&ep, None, None);
        assert_eq!(t.title, "Show — S1E2 · Pilot");
        assert_eq!(t.progress, Some(0.5));
    }
}
