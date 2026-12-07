//! A film from the Discover page: poster, synopsis, runtime, genres and cast from TMDB, and the two things Radarr can do with it.
//! OK or Green grabs it (monitored, searched at once); Red cancels a request. Its state is the Discover list's, so the progress
//! badge on the page and on the banner always agree.

use crate::discover::{self, Standing};
use leanback::action::Action;
use leanback::screen::{Card, CardSection, Effect, Legend, Route, Screen};
use mde_media_core::arr;
use mde_media_core::tmdb::{self, FilmDetail};
use std::cell::Cell;
use std::sync::{Arc, Mutex};

pub const ROUTE_PREFIX: &str = "film:";

pub struct FilmScreen {
    route: Route,
    tmdb: String,
    started: Cell<bool>,
    detail: Arc<Mutex<Option<FilmDetail>>>,
}

impl FilmScreen {
    pub fn new(route: Route, tmdb: &str) -> Self {
        Self { route, tmdb: tmdb.to_string(), started: Cell::new(false), detail: Arc::new(Mutex::new(None)) }
    }

    fn ensure_loaded(&self) {
        if self.started.replace(true) {
            return;
        }
        let (id, slot) = (self.tmdb.clone(), self.detail.clone());
        std::thread::spawn(move || {
            let cfg = arr::Config::load(&arr::config_path());
            let Some(key) = cfg.tmdb_api_key.filter(|k| !k.trim().is_empty()) else { return };
            if let Ok(d) = tmdb::film_detail(key.trim(), &id) {
                if let Ok(mut g) = slot.lock() {
                    *g = Some(d);
                }
            }
        });
    }
}

impl Screen for FilmScreen {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        self.ensure_loaded();
        let Some(e) = discover::get(&self.tmdb) else { return vec![] };
        match action {
            Action::Ok | Action::Green | Action::Play | Action::PlayPause => vec![Effect::Toast(match (e.standing, discover::radarr_ok()) {
                (_, false) => "Radarr is offline".to_string(),
                (Standing::Requested(_), _) => "Already requested".to_string(),
                (Standing::Free, true) => {
                    discover::grab(&e.film.tmdb);
                    format!("Asking Radarr for {}\u{2026}", e.film.title)
                }
            })],
            Action::Red => vec![Effect::Toast(match (e.standing, discover::radarr_ok()) {
                (_, false) => "Radarr is offline".to_string(),
                (Standing::Free, _) => "That one is not requested".to_string(),
                (Standing::Requested(_), true) => {
                    discover::cancel(&e.film.tmdb);
                    format!("Cancelling {}\u{2026}", e.film.title)
                }
            })],
            _ => vec![],
        }
    }

    fn focused(&self) -> Option<u32> {
        Some(0)
    }

    fn legend(&self) -> Legend {
        match discover::get(&self.tmdb).map(|e| e.standing) {
            Some(Standing::Free) => Legend { green: Some("Grab".into()), ..Default::default() },
            Some(_) => Legend { red: Some("Cancel request".into()), ..Default::default() },
            None => Legend::default(),
        }
    }

    fn card(&self) -> Option<Card> {
        self.ensure_loaded();
        discover::poll_if_due();
        let Some(e) = discover::get(&self.tmdb) else {
            return Some(Card { kicker: "DISCOVER".into(), title: "Not on the list any more".into(), status: "It is in your library now, or the list changed.".into(), keys: vec!["Back  Discover".into()], ..Default::default() });
        };
        let d = self.detail.lock().ok().and_then(|g| g.clone()).unwrap_or_default();
        let f = &e.film;
        let subtitle = [f.year.map(|y| y.to_string()), (d.runtime_min > 0).then(|| crate::adapters::movie_screen::runtime_text(d.runtime_min as u64)), (f.rating > 0.0).then(|| format!("\u{2605} {:.1}", f.rating))].into_iter().flatten().collect::<Vec<_>>().join("  \u{b7}  ");
        let offline = if discover::radarr_ok() { "" } else { "Radarr is offline: Grab is off.  " };
        let state = match &e.standing {
            Standing::Free => "Not in your library. OK asks Radarr to find and download it.".to_string(),
            s => format!("{}  \u{b7}  {}", s.badge(), discover::note().unwrap_or_default()),
        };
        let mut sections = Vec::new();
        if !d.cast.is_empty() {
            sections.push(CardSection { title: "CAST".into(), rows: d.cast.iter().map(|c| (c.clone(), false)).collect() });
        }
        Some(Card {
            kicker: "DISCOVER  \u{b7}  OUT ON DIGITAL OR DISC".into(),
            title: f.title.clone(),
            subtitle,
            facts: [d.genres.join(", "), d.tagline.clone()].into_iter().filter(|s| !s.is_empty()).collect(),
            art_url: f.poster.clone(),
            art_label: f.title.chars().next().map(|c| c.to_string()).unwrap_or_default(),
            status: format!("{offline}{state}"),
            body: if f.overview.trim().is_empty() { "No description.".into() } else { f.overview.clone() },
            sections,
            keys: vec![if e.standing == Standing::Free { "OK  Grab with Radarr".into() } else { "Red  Cancel request".into() }, "Back  Discover".into()],
            portrait: true,
            ..Default::default()
        })
    }
}
