//! A show or film that Sonarr/Radarr can fetch but the library does not have (W1330, Q20): a full-screen page with its poster and
//! summary, and one action: OK requests it. Opened from a Request tile in Search.

use leanback::action::Action;
use leanback::screen::{Card, Effect, Legend, Route, Screen};
use mde_media_core::arr::{self, Candidate};
use std::cell::Cell;
use std::sync::{Arc, Mutex};

pub const ROUTE_PREFIX: &str = "arr:request:";

#[derive(Default)]
struct Shared {
    found: Option<Candidate>,
    failed: Option<String>,
    /// What the last request said.
    result: Option<String>,
    sending: bool,
}

pub struct RequestScreen {
    route: Route,
    /// `movie:<tmdb>` or `show:<tvdb>`.
    what: String,
    started: Cell<bool>,
    shared: Arc<Mutex<Shared>>,
}

impl RequestScreen {
    pub fn new(route: Route, what: &str) -> Self {
        Self { route, what: what.to_string(), started: Cell::new(false), shared: Arc::new(Mutex::new(Shared::default())) }
    }

    fn ensure_loaded(&self) {
        if self.started.replace(true) {
            return;
        }
        let (what, shared) = (self.what.clone(), self.shared.clone());
        std::thread::spawn(move || {
            let (kind, id) = what.split_once(':').unwrap_or(("", ""));
            let term = if kind == "movie" { format!("tmdb:{id}") } else { format!("tvdb:{id}") };
            let client = arr::Client::new(arr::Config::load(&arr::config_path()));
            let found = client.lookup(&term, 5).into_iter().find(|c| c.id == id && c.movie == (kind == "movie"));
            if let Ok(mut g) = shared.lock() {
                match found {
                    Some(c) => g.found = Some(c),
                    None => g.failed = Some("Sonarr/Radarr could not find that title any more".into()),
                }
            }
        });
    }
}

impl Screen for RequestScreen {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        self.ensure_loaded();
        match action {
            Action::Ok | Action::Play | Action::PlayPause => {
                let Ok(mut g) = self.shared.lock() else { return vec![] };
                if g.found.is_none() || g.sending || g.result.is_some() {
                    return vec![];
                }
                g.sending = true;
                let (what, shared) = (self.what.clone(), self.shared.clone());
                std::thread::spawn(move || {
                    let client = arr::Client::new(arr::Config::load(&arr::config_path()));
                    let res = match what.split_once(':') {
                        Some(("movie", id)) => client.request_movie(id).map_err(|e| format!("{e:#}")),
                        Some(("show", id)) => client.queue_show(id).map_err(|e| format!("{e:#}")),
                        _ => Err("Nothing to request".to_string()),
                    };
                    if let (Ok(_), Some(("show", id))) = (&res, what.split_once(':')) {
                        // Sonarr has it now: it leaves the Hero's list of new shows.
                        crate::hero::remove(id);
                    }
                    if let Ok(mut g) = shared.lock() {
                        g.sending = false;
                        g.result = Some(res.unwrap_or_else(|e| format!("Request failed: {e}")));
                    }
                });
                vec![Effect::Toast("Asking\u{2026}".into())]
            }
            _ => vec![],
        }
    }

    fn focused(&self) -> Option<u32> {
        Some(0)
    }

    fn legend(&self) -> Legend {
        Legend { green: Some("Request".into()), ..Default::default() }
    }

    fn card(&self) -> Option<Card> {
        self.ensure_loaded();
        let g = self.shared.lock().ok()?;
        let Some(c) = g.found.as_ref() else {
            return Some(Card { kicker: "REQUEST".into(), title: "Looking it up".into(), status: g.failed.clone().unwrap_or_else(|| "Asking Sonarr and Radarr\u{2026}".into()), keys: vec!["Back  Search".into()], ..Default::default() });
        };
        let (word, service) = if c.movie { ("FILM", "Radarr") } else { ("SHOW", "Sonarr") };
        let status = if let Some(r) = &g.result {
            r.clone()
        } else if g.sending {
            format!("Asking {service}\u{2026}")
        } else {
            format!("Not in your library. OK asks {service} to find and download it.")
        };
        Some(Card {
            kicker: format!("NOT IN YOUR LIBRARY  \u{b7}  {word}"),
            title: c.title.clone(),
            subtitle: c.year.map(|y| y.to_string()).unwrap_or_default(),
            art_url: c.poster.clone(),
            art_label: c.title.chars().next().map(|x| x.to_string()).unwrap_or_default(),
            status,
            body: if c.overview.trim().is_empty() { "No description.".into() } else { c.overview.clone() },
            keys: vec![format!("OK  Request in {service}"), "Back  Search".into()],
            portrait: true,
            ..Default::default()
        })
    }

    fn captures_back(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen_with(c: Option<Candidate>) -> RequestScreen {
        let s = RequestScreen::new(Route::Other(format!("{ROUTE_PREFIX}movie:603")), "movie:603");
        s.started.set(true); // no network in tests
        s.shared.lock().unwrap().found = c;
        s
    }

    fn film() -> Candidate {
        Candidate { movie: true, title: "The Matrix".into(), year: Some(1999), id: "603".into(), overview: "A hacker learns.".into(), poster: None }
    }

    #[test]
    fn the_page_says_what_it_is_and_what_ok_does() {
        let c = screen_with(Some(film())).card().unwrap();
        assert!(c.kicker.contains("NOT IN YOUR LIBRARY") && c.kicker.contains("FILM"));
        assert_eq!((c.title.as_str(), c.subtitle.as_str()), ("The Matrix", "1999"));
        assert!(c.keys[0].contains("Radarr") && c.status.contains("OK asks Radarr"));
    }

    #[test]
    fn ok_does_nothing_until_the_title_is_found_and_a_second_ok_never_asks_twice() {
        let mut s = screen_with(None);
        assert!(s.handle(Action::Ok, 0).is_empty(), "nothing to request yet");
        let mut s = screen_with(Some(film()));
        s.shared.lock().unwrap().result = Some("Requested in Radarr".into());
        assert!(s.handle(Action::Ok, 0).is_empty(), "already requested");
        assert_eq!(s.card().unwrap().status, "Requested in Radarr");
    }
}
