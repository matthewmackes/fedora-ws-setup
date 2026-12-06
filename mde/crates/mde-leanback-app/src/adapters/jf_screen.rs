//! The Movies and TV screens: shelves of posters from the household's Jellyfin (see `crate::jf`), laid out like the Music library.

use leanback::action::Action;
use leanback::screen::{Effect, Legend, Route, Screen, Shelf, ShelfCard};
use std::cell::Cell;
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
    /// None while loading; Ok(shelves) or the reason it failed.
    loaded: Arc<Mutex<Option<Result<Vec<Shelf>, String>>>>,
}

impl JfScreen {
    pub fn new(what: What) -> Self {
        Self { what, row: Cell::new(0), col: Cell::new(0), started: Cell::new(false), loaded: Arc::new(Mutex::new(None)) }
    }

    fn ensure_loaded(&self) {
        if self.started.replace(true) {
            return;
        }
        let (what, slot) = (self.what, self.loaded.clone());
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

    fn shelves_now(&self) -> Vec<Shelf> {
        self.loaded.lock().ok().and_then(|g| g.clone()).and_then(|r| r.ok()).unwrap_or_default()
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

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        self.ensure_loaded();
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
                        Some(spec) => vec![Effect::Open(leanback::app::AppId::Video, Route::Other(format!("{}{spec}\u{1f}{title}", super::episode_screen::ROUTE_PREFIX)))],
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

    fn legend(&self) -> Legend {
        Legend { green: Some("Play".into()), ..Default::default() }
    }

    fn shelves(&self) -> Option<Vec<Shelf>> {
        self.ensure_loaded();
        let state = self.loaded.lock().ok()?.clone();
        let note = |title: &str, hint: String| {
            Some(vec![Shelf { title: title.to_string(), cards: vec![ShelfCard { title: hint, ..Default::default() }], focus: Some(0) }])
        };
        let what = if self.what == What::Movies { "movies" } else { "TV shows" };
        match state {
            None => {
                let e = leanback::emptystate::describe(leanback::emptystate::Why::Loading, what, None);
                note(&e.title, e.hint.unwrap_or_default())
            }
            Some(Err(why)) => note(if self.what == What::Movies { "Movies" } else { "TV" }, why),
            Some(Ok(mut shelves)) => {
                let row = self.row.get().min(shelves.len().saturating_sub(1));
                let col = self.col.get();
                for (i, s) in shelves.iter_mut().enumerate() {
                    s.focus = (i == row).then_some(col.min(s.cards.len().saturating_sub(1)));
                }
                Some(shelves)
            }
        }
    }

    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        None
    }
}
