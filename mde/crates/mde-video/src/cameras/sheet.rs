//! The bottom sheet (W980, W981): one panel that slides up from the bottom with tabs (Menu, Conditions,
//! Scanner, Aircraft, Bridges, Distance, Settings). All the navigation lives here so every tab and every
//! menu action is provably reachable from a remote (rule R-W7): Left/Right switch tabs, Up/Down and Left/Right
//! move inside a tab, OK acts, Back closes, and the colour keys jump straight to a tab.
//!
//! The old Menu looked up each entry's shortcut in a four-element array by position and panicked on the fifth
//! entry. Here a shortcut is part of the entry's own data, so a longer menu cannot index past anything.
//!
//! Pure: the view draws what this says; callers pass the time for the 280 ms slide.

use super::motion::{Ease, Tween};
use super::theme::DUR_BASE;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Menu,
    Conditions,
    Scanner,
    Aircraft,
    Bridges,
    Distance,
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 7] = [Tab::Menu, Tab::Conditions, Tab::Scanner, Tab::Aircraft, Tab::Bridges, Tab::Distance, Tab::Settings];

    /// The tab's Lucide icon (icons replace labels in the strip).
    pub fn icon(self) -> &'static str {
        match self {
            Tab::Menu => "menu",
            Tab::Conditions => "cloud-sun",
            Tab::Scanner => "radio",
            Tab::Aircraft => "plane",
            Tab::Bridges => "landmark",
            Tab::Distance => "list-ordered",
            Tab::Settings => "settings",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Tab::Menu => "Menu",
            Tab::Conditions => "Conditions",
            Tab::Scanner => "Scanner",
            Tab::Aircraft => "Aircraft",
            Tab::Bridges => "Bridges",
            Tab::Distance => "Distance",
            Tab::Settings => "Settings",
        }
    }

    pub fn index(self) -> usize {
        Tab::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// A remote or keyboard key, already named for what it does here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Ok,
    Back,
    /// The Menu / M key.
    Menu,
    Red,
    Green,
    Yellow,
    Blue,
}

/// What a menu tile does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    TourToggle,
    OpenTab(Tab),
    GoHome,
    ZoomCycle,
    TickerToggle,
    Fullscreen,
}

/// One tile of the menu grid. Its shortcut is its own data (`None` when it has none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuItem {
    pub icon: &'static str,
    pub label: &'static str,
    pub action: Action,
    pub shortcut: Option<&'static str>,
}

/// The menu grid, row by row: 5 columns by 2 rows.
pub const MENU: [MenuItem; 10] = [
    MenuItem { icon: "play", label: "Tour on/off", action: Action::TourToggle, shortcut: Some("Space") },
    MenuItem { icon: "cloud-sun", label: "Weather", action: Action::OpenTab(Tab::Conditions), shortcut: Some("Red · F1") },
    MenuItem { icon: "radio", label: "Scanner", action: Action::OpenTab(Tab::Scanner), shortcut: Some("Green · F2") },
    MenuItem { icon: "plane", label: "Aircraft", action: Action::OpenTab(Tab::Aircraft), shortcut: None },
    MenuItem { icon: "landmark", label: "Bridges", action: Action::OpenTab(Tab::Bridges), shortcut: None },
    MenuItem { icon: "list-ordered", label: "Distance list", action: Action::OpenTab(Tab::Distance), shortcut: Some("Blue · F4") },
    MenuItem { icon: "house", label: "Go to Home", action: Action::GoHome, shortcut: Some("H") },
    MenuItem { icon: "zoom-in", label: "Zoom", action: Action::ZoomCycle, shortcut: Some("Z") },
    MenuItem { icon: "newspaper", label: "Ticker on/off", action: Action::TickerToggle, shortcut: None },
    MenuItem { icon: "settings", label: "Settings", action: Action::OpenTab(Tab::Settings), shortcut: None },
];

pub const MENU_COLUMNS: usize = 5;

/// The tab a colour key opens, if any (Yellow is the fullscreen console, not a tab).
pub fn colour_tab(k: Key) -> Option<Tab> {
    match k {
        Key::Red => Some(Tab::Conditions),
        Key::Green => Some(Tab::Scanner),
        Key::Blue => Some(Tab::Distance),
        _ => None,
    }
}

/// What a key press did, for the caller to act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Out {
    /// Nothing for the caller to do (the sheet may have moved its own cursor).
    None,
    /// The sheet opened, closed or changed tab: redraw and re-fetch the tab's content.
    Changed,
    /// A menu action was chosen.
    Action(Action),
    /// OK was pressed on row `n` of a tab (the caller knows what the row is: a feed to open, a camera to show).
    Row(usize),
    /// The key was not for the sheet (it is closed, or the key means nothing here): the map handles it.
    Pass,
}

#[derive(Debug, Clone)]
pub struct Sheet {
    open: bool,
    tab: Tab,
    /// The cursor inside the tab: a menu tile, or a row of a list.
    cursor: usize,
    /// How many rows the current tab's list has (set by the caller; the menu uses its own grid).
    rows: usize,
    slide: Tween,
}

impl Default for Sheet {
    fn default() -> Self {
        Sheet { open: false, tab: Tab::Menu, cursor: 0, rows: 0, slide: Tween::at_rest(0.0) }
    }
}

impl Sheet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// How far up the sheet is, 0.0 (closed) to 1.0 (open), at `now_ms`.
    pub fn slide(&self, now_ms: u64) -> f64 {
        self.slide.value(now_ms)
    }

    pub fn animating(&self, now_ms: u64) -> bool {
        !self.slide.done(now_ms)
    }

    /// Tell the sheet how many rows the current tab's list has (so the cursor never runs past it).
    pub fn set_rows(&mut self, rows: usize) {
        self.rows = rows;
        if rows > 0 && self.cursor >= rows && self.tab != Tab::Menu {
            self.cursor = rows - 1;
        }
    }

    fn len(&self) -> usize {
        if self.tab == Tab::Menu { MENU.len() } else { self.rows }
    }

    fn open_at(&mut self, tab: Tab, now_ms: u64) {
        if !self.open {
            self.slide = self.slide.retarget(1.0, now_ms, DUR_BASE, Ease::OutCubic);
        }
        self.open = true;
        if self.tab != tab {
            self.cursor = 0;
        }
        self.tab = tab;
    }

    fn close(&mut self, now_ms: u64) {
        self.open = false;
        self.slide = self.slide.retarget(0.0, now_ms, DUR_BASE, Ease::InOutCubic);
    }

    /// Open on a tab directly (the tour, a deep link).
    pub fn show(&mut self, tab: Tab, now_ms: u64) {
        self.open_at(tab, now_ms);
    }

    pub fn hide(&mut self, now_ms: u64) {
        if self.open {
            self.close(now_ms);
        }
    }

    /// Feed a key. While the sheet is closed only the Menu key and the colour keys do anything (they open it);
    /// every other key is `Pass`, for the map.
    pub fn key(&mut self, k: Key, now_ms: u64) -> Out {
        if !self.open {
            return match k {
                Key::Menu => {
                    self.open_at(Tab::Menu, now_ms);
                    Out::Changed
                }
                k => match colour_tab(k) {
                    Some(t) => {
                        self.open_at(t, now_ms);
                        Out::Changed
                    }
                    None => Out::Pass,
                },
            };
        }
        // Open: the colour keys switch tab; pressing the key of the tab already open closes the sheet.
        if let Some(t) = colour_tab(k) {
            if t == self.tab {
                self.close(now_ms);
            } else {
                self.open_at(t, now_ms);
            }
            return Out::Changed;
        }
        match k {
            Key::Back => {
                self.close(now_ms);
                Out::Changed
            }
            Key::Menu => {
                if self.tab == Tab::Menu {
                    self.close(now_ms);
                } else {
                    self.open_at(Tab::Menu, now_ms);
                }
                Out::Changed
            }
            Key::Yellow => Out::Pass, // the fullscreen console is the map's, not a tab
            // Left/Right: inside the menu grid they move across the tiles; at the grid's left or right edge, and in
            // every other tab, they switch tab.
            Key::Left | Key::Right => {
                let right = k == Key::Right;
                if self.tab == Tab::Menu {
                    let (c, n) = (self.cursor, MENU.len());
                    let col = c % MENU_COLUMNS;
                    if right && col + 1 < MENU_COLUMNS && c + 1 < n {
                        self.cursor += 1;
                        return Out::None;
                    }
                    if !right && col > 0 {
                        self.cursor -= 1;
                        return Out::None;
                    }
                }
                let i = self.tab.index();
                let next = if right { (i + 1) % Tab::ALL.len() } else { (i + Tab::ALL.len() - 1) % Tab::ALL.len() };
                self.open_at(Tab::ALL[next], now_ms);
                Out::Changed
            }
            Key::Up | Key::Down => {
                let down = k == Key::Down;
                if self.tab == Tab::Menu {
                    let (c, n) = (self.cursor, MENU.len());
                    if down && c + MENU_COLUMNS < n {
                        self.cursor += MENU_COLUMNS;
                    } else if !down && c >= MENU_COLUMNS {
                        self.cursor -= MENU_COLUMNS;
                    }
                } else if self.rows > 0 {
                    self.cursor = if down { (self.cursor + 1).min(self.rows - 1) } else { self.cursor.saturating_sub(1) };
                }
                Out::None
            }
            Key::Ok => {
                if self.tab == Tab::Menu {
                    let item = MENU[self.cursor.min(MENU.len() - 1)];
                    // Choosing a tab tile switches to it; the other actions leave the sheet open for the caller to decide.
                    if let Action::OpenTab(t) = item.action {
                        self.open_at(t, now_ms);
                        return Out::Changed;
                    }
                    Out::Action(item.action)
                } else if self.len() > 0 {
                    Out::Row(self.cursor)
                } else {
                    Out::None
                }
            }
            Key::Red | Key::Green | Key::Blue => unreachable!("handled by colour_tab above"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sheet_opens_with_menu_and_the_colour_keys_and_a_closed_sheet_passes_other_keys_to_the_map() {
        let mut s = Sheet::new();
        assert!(!s.is_open());
        for k in [Key::Left, Key::Right, Key::Up, Key::Down, Key::Ok, Key::Back, Key::Yellow] {
            assert_eq!(s.key(k, 0), Out::Pass, "{k:?} belongs to the map while the sheet is closed");
        }
        assert_eq!(s.key(Key::Menu, 0), Out::Changed);
        assert!(s.is_open() && s.tab() == Tab::Menu);
        let mut t = Sheet::new();
        assert_eq!(t.key(Key::Red, 0), Out::Changed);
        assert_eq!(t.tab(), Tab::Conditions);
        let mut g = Sheet::new();
        g.key(Key::Green, 0);
        assert_eq!(g.tab(), Tab::Scanner);
        let mut b = Sheet::new();
        b.key(Key::Blue, 0);
        assert_eq!(b.tab(), Tab::Distance);
    }

    #[test]
    fn every_tab_is_reachable_by_left_and_right_alone_and_by_a_colour_key_or_the_menu_grid() {
        // Rule R-W7: reachable with the remote.
        let mut s = Sheet::new();
        s.key(Key::Menu, 0);
        let mut seen = vec![Tab::Menu];
        // From the menu's top-left, Left leaves the grid at once (column 0), and Right at the end of a row.
        for _ in 0..Tab::ALL.len() {
            // Walk to the grid's right edge first when on the menu.
            while s.tab() == Tab::Menu && s.cursor() % MENU_COLUMNS + 1 < MENU_COLUMNS {
                s.key(Key::Right, 0);
            }
            s.key(Key::Right, 0);
            seen.push(s.tab());
        }
        for t in Tab::ALL {
            assert!(seen.contains(&t), "{t:?} not reached by Right: {seen:?}");
        }
        // Left from the menu wraps to the last tab.
        let mut l = Sheet::new();
        l.key(Key::Menu, 0);
        assert_eq!(l.key(Key::Left, 0), Out::Changed);
        assert_eq!(l.tab(), Tab::Settings);
        // The menu grid reaches every tab tile.
        for item in MENU {
            if let Action::OpenTab(t) = item.action {
                let mut m = Sheet::new();
                m.key(Key::Menu, 0);
                let idx = MENU.iter().position(|x| x.action == item.action).unwrap();
                for _ in 0..idx / MENU_COLUMNS {
                    m.key(Key::Down, 0);
                }
                for _ in 0..idx % MENU_COLUMNS {
                    m.key(Key::Right, 0);
                }
                assert_eq!(m.cursor(), idx);
                assert_eq!(m.key(Key::Ok, 0), Out::Changed);
                assert_eq!(m.tab(), t, "{}", item.label);
            }
        }
    }

    #[test]
    fn every_menu_action_is_reachable_by_the_grid_and_ok_and_the_menu_never_panics_for_any_tile() {
        // The old menu crashed on its fifth entry (a four-element shortcut array indexed by position).
        for (i, item) in MENU.iter().enumerate() {
            let mut s = Sheet::new();
            s.key(Key::Menu, 0);
            for _ in 0..i / MENU_COLUMNS {
                s.key(Key::Down, 0);
            }
            for _ in 0..i % MENU_COLUMNS {
                s.key(Key::Right, 0);
            }
            assert_eq!(s.cursor(), i, "tile {i} ({})", item.label);
            let out = s.key(Key::Ok, 0);
            match item.action {
                Action::OpenTab(_) => assert_eq!(out, Out::Changed),
                a => assert_eq!(out, Out::Action(a), "{}", item.label),
            }
            // A shortcut, when there is one, is data of the tile itself.
            if let Some(sc) = item.shortcut {
                assert!(!sc.is_empty());
            }
        }
        assert_eq!(MENU.len() % MENU_COLUMNS, 0, "a full grid");
        // Every action the spec names is a tile.
        let acts: Vec<Action> = MENU.iter().map(|m| m.action).collect();
        for want in [Action::TourToggle, Action::GoHome, Action::ZoomCycle, Action::TickerToggle, Action::OpenTab(Tab::Conditions), Action::OpenTab(Tab::Scanner), Action::OpenTab(Tab::Aircraft), Action::OpenTab(Tab::Bridges), Action::OpenTab(Tab::Distance), Action::OpenTab(Tab::Settings)] {
            assert!(acts.contains(&want), "{want:?}");
        }
        // Every tile's icon exists.
        for m in MENU {
            assert!(super::super::lucide::NAMES.contains(&m.icon), "{}", m.icon);
        }
        for t in Tab::ALL {
            assert!(super::super::lucide::NAMES.contains(&t.icon()), "{}", t.icon());
        }
    }

    #[test]
    fn back_closes_before_anything_else_and_a_colour_key_pressed_twice_closes() {
        let mut s = Sheet::new();
        s.key(Key::Red, 0);
        assert_eq!(s.key(Key::Red, 10), Out::Changed);
        assert!(!s.is_open(), "the same colour key again closes");
        s.key(Key::Green, 20);
        s.key(Key::Blue, 30);
        assert_eq!((s.is_open(), s.tab()), (true, Tab::Distance), "another colour switches");
        assert_eq!(s.key(Key::Back, 40), Out::Changed);
        assert!(!s.is_open(), "the first Back closes the sheet");
        // The Menu key toggles the Menu tab and returns to it from another.
        s.key(Key::Menu, 50);
        s.key(Key::Menu, 60);
        assert!(!s.is_open());
        s.key(Key::Red, 70);
        s.key(Key::Menu, 80);
        assert_eq!((s.is_open(), s.tab()), (true, Tab::Menu));
        assert_eq!(s.key(Key::Yellow, 90), Out::Pass, "Yellow is the map's fullscreen console");
    }

    #[test]
    fn a_list_tab_moves_by_rows_stops_at_the_ends_and_ok_reports_the_row() {
        let mut s = Sheet::new();
        s.key(Key::Green, 0); // Scanner
        s.set_rows(4);
        assert_eq!(s.key(Key::Ok, 0), Out::Row(0));
        s.key(Key::Down, 0);
        s.key(Key::Down, 0);
        assert_eq!(s.key(Key::Ok, 0), Out::Row(2));
        for _ in 0..10 {
            s.key(Key::Down, 0);
        }
        assert_eq!(s.cursor(), 3, "stops at the last row");
        for _ in 0..10 {
            s.key(Key::Up, 0);
        }
        assert_eq!(s.cursor(), 0);
        // An empty list: OK does nothing, and moving does not panic.
        s.set_rows(0);
        assert_eq!(s.key(Key::Ok, 0), Out::None);
        assert_eq!(s.key(Key::Down, 0), Out::None);
        // The cursor is pulled back when the list shrinks.
        s.set_rows(5);
        for _ in 0..4 {
            s.key(Key::Down, 0);
        }
        s.set_rows(2);
        assert_eq!(s.cursor(), 1);
        // Switching tab resets the cursor.
        s.key(Key::Right, 0);
        assert_eq!(s.cursor(), 0);
    }

    #[test]
    fn the_sheet_slides_up_in_280_ms_and_down_again_without_jumping() {
        let mut s = Sheet::new();
        assert_eq!(s.slide(0), 0.0);
        s.key(Key::Menu, 1_000);
        assert!(s.animating(1_000) && s.animating(1_279));
        assert!(!s.animating(1_280));
        assert_eq!(s.slide(1_280), 1.0);
        let mid = s.slide(1_140);
        assert!(mid > 0.5 && mid < 1.0, "an entrance is mostly done by half time: {mid}");
        // Closing partway through opening starts from where it is.
        let mut t = Sheet::new();
        t.key(Key::Menu, 0);
        let at = t.slide(100);
        t.key(Key::Back, 100);
        assert!((t.slide(100) - at).abs() < 1e-9, "no jump");
        assert_eq!(t.slide(100 + 280), 0.0);
        // Hiding a closed sheet is a no-op.
        let mut u = Sheet::new();
        u.hide(5);
        assert!(!u.animating(5));
    }

    #[test]
    fn show_opens_a_tab_directly_and_colour_keys_map_to_the_tabs_the_spec_names() {
        let mut s = Sheet::new();
        s.show(Tab::Bridges, 0);
        assert_eq!((s.is_open(), s.tab()), (true, Tab::Bridges));
        assert_eq!(colour_tab(Key::Red), Some(Tab::Conditions));
        assert_eq!(colour_tab(Key::Green), Some(Tab::Scanner));
        assert_eq!(colour_tab(Key::Blue), Some(Tab::Distance));
        assert_eq!(colour_tab(Key::Yellow), None);
        assert_eq!(colour_tab(Key::Ok), None);
        for (i, t) in Tab::ALL.iter().enumerate() {
            assert_eq!(t.index(), i);
        }
    }
}
