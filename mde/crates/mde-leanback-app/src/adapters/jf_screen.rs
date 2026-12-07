//! The Movies and TV screens: shelves of posters from the household's Jellyfin (see `crate::jf`), laid out like the Music library.

use leanback::action::Action;
use leanback::screen::{Effect, Legend, Route, Screen, Shelf, ShelfCard};
use std::cell::Cell;

/// How long each Hero show stays up before the banner moves to the next one on its own.
const HERO_SECS: u64 = 10;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum What {
    Movies,
    Tv,
}

pub struct JfScreen {
    what: What,
    row: Cell<usize>,
    col: Cell<usize>,
    started: Cell<bool>,
    /// The Hero (TV only): the show on the banner, when it last changed, and whether the page has already moved down to the shelves.
    hero_i: Cell<usize>,
    hero_at: Cell<u64>,
    hero_seen: Cell<bool>,
    /// None while loading; Ok(shelves) or the reason it failed.
    loaded: Arc<Mutex<Option<Result<Vec<Shelf>, String>>>>,
}

impl JfScreen {
    pub fn new(what: What) -> Self {
        Self { what, row: Cell::new(0), col: Cell::new(0), started: Cell::new(false), hero_i: Cell::new(0), hero_at: Cell::new(0), hero_seen: Cell::new(false), loaded: Arc::new(Mutex::new(None)) }
    }

    fn ensure_loaded(&self) {
        if self.started.replace(true) {
            return;
        }
        let (what, slot) = (self.what, self.loaded.clone());
        if what == What::Tv {
            crate::hero::start_load();
        }
        std::thread::spawn(move || {
            let r = match what {
                What::Movies => crate::jf::movie_shelves(),
                What::Tv => crate::jf::tv_shelves(),
            };
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
        });
    }

    /// The Hero's shelf, TV only (row 0 when there is one).
    fn hero_shelf(&self) -> Option<Shelf> {
        if self.what == What::Tv {
            crate::hero::shelf()
        } else {
            None
        }
    }

    fn shelves_now(&self) -> Vec<Shelf> {
        let mut v = self.loaded.lock().ok().and_then(|g| g.clone()).and_then(|r| r.ok()).unwrap_or_default();
        if let Some(h) = self.hero_shelf() {
            v.insert(0, h);
        }
        v
    }

    fn on_hero(&self) -> bool {
        self.row.get() == 0 && self.hero_shelf().is_some()
    }

    /// The TVDB id of the show on the banner.
    fn hero_tvdb(&self) -> Option<String> {
        let h = self.hero_shelf()?;
        let i = self.hero_i.get().min(h.cards.len().saturating_sub(1));
        h.cards.get(i)?.play.as_deref()?.strip_prefix(crate::hero::PLAY_PREFIX).map(str::to_string)
    }

    fn move_hero(&self, step: isize, now_ms: u64) {
        let n = self.hero_shelf().map(|h| h.cards.len()).unwrap_or(0);
        if n > 0 {
            self.hero_i.set(((self.hero_i.get() as isize + step).rem_euclid(n as isize)) as usize);
        }
        self.hero_at.set(now_ms);
    }

    fn cards_in(&self, row: usize) -> usize {
        self.shelves_now().get(row).map(|s| s.cards.len()).unwrap_or(0)
    }

    fn focused_card(&self) -> Option<ShelfCard> {
        self.shelves_now().get(self.row.get())?.cards.get(self.col.get()).cloned()
    }
}

impl Screen for JfScreen {
    fn route(&self) -> Route {
        match self.what {
            What::Movies => Route::Movies,
            What::Tv => Route::Shows,
        }
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        self.ensure_loaded();
        if self.on_hero() {
            match action {
                Action::Left => {
                    self.move_hero(-1, now_ms);
                    return vec![];
                }
                Action::Right => {
                    self.move_hero(1, now_ms);
                    return vec![];
                }
                Action::Down => {
                    self.row.set(1.min(self.shelves_now().len().saturating_sub(1)));
                    let n = self.cards_in(self.row.get());
                    self.col.set(self.col.get().min(n.saturating_sub(1)));
                    return vec![];
                }
                Action::Ok | Action::Play | Action::PlayPause => {
                    return match self.hero_tvdb() {
                        Some(tvdb) => vec![Effect::Open(leanback::app::AppId::Video, Route::Other(format!("{}show:{tvdb}", super::request_screen::ROUTE_PREFIX)))],
                        None => vec![],
                    };
                }
                Action::Green => {
                    return match self.hero_tvdb() {
                        Some(tvdb) => {
                            crate::hero::add(&tvdb);
                            vec![Effect::Toast("Adding it to Sonarr\u{2026}".into())]
                        }
                        None => vec![],
                    };
                }
                _ => return vec![],
            }
        }
        let rows = self.shelves_now().len();
        match action {
            Action::Up => {
                self.row.set(self.row.get().saturating_sub(1));
                let n = self.cards_in(self.row.get());
                if n > 0 {
                    self.col.set(self.col.get().min(n - 1));
                }
                vec![]
            }
            Action::Down => {
                if rows > 0 {
                    self.row.set((self.row.get() + 1).min(rows - 1));
                    let n = self.cards_in(self.row.get());
                    if n > 0 {
                        self.col.set(self.col.get().min(n - 1));
                    }
                }
                vec![]
            }
            // Channel Up/Down: the next / previous letter shelf ("Shows \u{b7} B"), a fast way through a long library.
            Action::ChannelUp | Action::ChannelDown => {
                let shelves = self.shelves_now();
                let letter = |i: usize| shelves.get(i).is_some_and(|s| s.title.starts_with("Shows \u{b7} "));
                let cur = self.row.get();
                let target = if action == Action::ChannelUp { (cur + 1..shelves.len()).find(|&i| letter(i)) } else { (0..cur).rev().find(|&i| letter(i)) };
                if let Some(t) = target {
                    self.row.set(t);
                    self.col.set(0);
                }
                vec![]
            }
            Action::Left => {
                self.col.set(self.col.get().saturating_sub(1));
                vec![]
            }
            Action::Right => {
                let n = self.cards_in(self.row.get());
                if n > 0 {
                    self.col.set((self.col.get() + 1).min(n - 1));
                }
                vec![]
            }
            Action::Ok | Action::Play | Action::PlayPause => match self.focused_card().and_then(|c| c.play.map(|p| (c.title, p))) {
                Some((title, play)) => match play.strip_prefix(crate::jf::PLAY_PREFIX) {
                    Some(id) => vec![Effect::Toast(format!("Loading {title}\u{2026}")), Effect::Custom(format!("jfplay\u{1e}{id}\u{1e}{title}"))],
                    // A show opens its episode page.
                    None => match play.strip_prefix("show:") {
                        Some(spec) => vec![Effect::Open(leanback::app::AppId::Video, Route::Other(format!("{}{spec}\u{1f}{title}", super::series_screen::ROUTE_PREFIX)))],
                        None => vec![],
                    },
                },
                None => vec![Effect::Toast("Loading\u{2026}".into())],
            },
            _ => vec![],
        }
    }

    fn focused(&self) -> Option<u32> {
        Some(self.row.get() as u32)
    }

    /// The banner moves to the next show by itself while you are looking at the shelves below it (and after a pause on it).
    fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
        let n = self.hero_shelf().map(|h| h.cards.len()).unwrap_or(0);
        if n < 2 || self.hero_at.get() == 0 {
            if n > 0 && self.hero_at.get() == 0 {
                self.hero_at.set(now_ms);
            }
            return vec![];
        }
        if now_ms.saturating_sub(self.hero_at.get()) >= HERO_SECS * 1000 {
            self.move_hero(1, now_ms);
            return vec![Effect::Custom("redraw".into())];
        }
        vec![]
    }

    fn legend(&self) -> Legend {
        if self.on_hero() {
            return Legend { green: Some("Add to Sonarr".into()), ..Default::default() };
        }
        // A notice ("No video server is set up") has nothing to play.
        if !matches!(self.loaded.lock().ok().and_then(|g| g.clone()), Some(Ok(ref v)) if !v.is_empty()) {
            return Legend::default();
        }
        Legend { green: Some("Play".into()), ..Default::default() }
    }

    fn shelves(&self) -> Option<Vec<Shelf>> {
        self.ensure_loaded();
        let state = self.loaded.lock().ok()?.clone();
        let note = |title: &str, hint: String| Shelf { title: title.to_string(), cards: vec![ShelfCard { title: hint, ..Default::default() }], focus: None };
        let what = if self.what == What::Movies { "movies" } else { "TV shows" };
        // What the page shows below the Hero: the shelves, or one card saying why there are none (still loading, or the reason it failed).
        let (mut all, is_note) = match state {
            None => {
                let e = leanback::emptystate::describe(leanback::emptystate::Why::Loading, what, None);
                (vec![note(&e.title, e.hint.unwrap_or_default())], true)
            }
            Some(Err(why)) => (vec![note(if self.what == What::Movies { "Movies" } else { "TV" }, why)], true),
            Some(Ok(shelves)) => (shelves, false),
        };
        // The Hero is drawn in every one of those states, so the keys never act on a banner that is not on screen.
        let has_hero = if let Some(h) = self.hero_shelf() {
            all.insert(0, h);
            true
        } else {
            false
        };
        // The page opens on the shelves; the Hero is one Up away.
        if has_hero && !self.hero_seen.replace(true) && self.row.get() == 0 && all.len() > 1 {
            self.row.set(1);
        }
        let row = self.row.get().min(all.len().saturating_sub(1));
        let col = self.col.get();
        for (i, s) in all.iter_mut().enumerate() {
            s.focus = if has_hero && i == 0 {
                // The banner shows the first card: turn the list so the current show is first.
                let n = s.cards.len();
                s.cards.rotate_left(self.hero_i.get().min(n.saturating_sub(1)));
                (row == 0).then_some(0)
            } else {
                (i == row).then_some(if is_note { 0 } else { col.min(s.cards.len().saturating_sub(1)) })
            };
        }
        Some(all)
    }

    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        None
    }
}
