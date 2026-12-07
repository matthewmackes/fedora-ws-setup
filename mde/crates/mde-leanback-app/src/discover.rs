//! The Discover page of Movies (it sits before the first film of the library): this year's English-language films out on digital or
//! physical release, from TMDB, as a scrolling banner. A film Radarr already has a file for is left out; one Radarr is fetching stays,
//! with its progress. Grab asks Radarr (monitored, search at once, the profile and folder in `arr.json`); Cancel takes it out again.
//!
//! The list comes from `mde_media_core::tmdb` (kept six hours, an old copy is used offline); Radarr's state is polled every 15 s
//! while the page is on screen. Nothing is written anywhere except Radarr, and only by Grab and Cancel.

use mde_media_core::arr::{self, FilmState};
use mde_media_core::tmdb::{self, NewFilm};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How many films the banner holds.
pub const MAX: usize = 100;
/// How many TMDB asks for, so that hiding the films you own still leaves [`MAX`].
const FETCH: usize = 160;
const POLL: Duration = Duration::from_secs(15);

#[derive(Default)]
struct Store {
    films: Vec<NewFilm>,
    states: HashMap<String, FilmState>,
    loading: bool,
    /// Why there is no list (no key, no network and no cache).
    problem: Option<String>,
    /// Radarr answered the last time it was asked.
    radarr_ok: bool,
    polled: Option<Instant>,
    polling: bool,
    /// What the last Grab or Cancel said.
    note: Option<String>,
}

static STORE: std::sync::LazyLock<Mutex<Store>> = std::sync::LazyLock::new(|| Mutex::new(Store::default()));

/// What a film on the banner is, for the badge and the keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// Not in Radarr: Grab is on offer.
    Free,
    /// Radarr has it and is after it (or downloading: the percentage).
    Requested(Option<u8>),
}

impl Standing {
    pub fn badge(&self) -> String {
        match self {
            Standing::Free => String::new(),
            Standing::Requested(Some(p)) => format!("Downloading {p}%"),
            Standing::Requested(None) => "Requested".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub film: NewFilm,
    pub standing: Standing,
}

/// The films to show: TMDB's list in order without those Radarr already has a file for, each marked free or requested, at most `max`. Pure.
pub fn offer(films: &[NewFilm], states: &HashMap<String, FilmState>, max: usize) -> Vec<Entry> {
    films
        .iter()
        .filter_map(|f| match states.get(&f.tmdb) {
            Some(s) if s.has_file => None,
            Some(s) => Some(Entry { film: f.clone(), standing: Standing::Requested(s.percent) }),
            None => Some(Entry { film: f.clone(), standing: Standing::Free }),
        })
        .take(max)
        .collect()
}

pub fn year() -> String {
    chrono::Local::now().format("%Y").to_string()
}

/// Fetch the list in the background (once; the page shows "Loading" until it is there).
pub fn start_load() {
    {
        let Ok(mut g) = STORE.lock() else { return };
        if g.loading || !g.films.is_empty() {
            return;
        }
        g.loading = true;
    }
    std::thread::spawn(|| {
        let cfg = arr::Config::load(&arr::config_path());
        let result = match cfg.tmdb_api_key.as_deref().filter(|k| !k.trim().is_empty()) {
            None => Err("Add a TMDB API key (tmdb_api_key) to ~/.config/mde/arr.json to see this year's films".to_string()),
            Some(key) => {
                let now = chrono::Local::now();
                tmdb::new_films(key.trim(), &now.format("%Y").to_string(), &now.format("%Y-%m-%d").to_string(), FETCH).map_err(|e| format!("{e:#}"))
            }
        };
        if let Ok(mut g) = STORE.lock() {
            match result {
                Ok(list) => {
                    g.films = list;
                    g.problem = None;
                }
                Err(e) => g.problem = Some(e),
            }
            g.loading = false;
        }
        poll_now();
    });
}

/// Ask Radarr where each film stands, now (in the background).
pub fn poll_now() {
    {
        let Ok(mut g) = STORE.lock() else { return };
        if g.polling {
            return;
        }
        g.polling = true;
    }
    std::thread::spawn(|| {
        let r = arr::Client::new(arr::Config::load(&arr::config_path())).film_states();
        if let Ok(mut g) = STORE.lock() {
            match r {
                Ok(s) => {
                    g.states = s;
                    g.radarr_ok = true;
                }
                // Keep the last states: the banner still scrolls, Grab is switched off.
                Err(_) => g.radarr_ok = false,
            }
            g.polled = Some(Instant::now());
            g.polling = false;
        }
    });
}

/// Called while the page is visible: polls Radarr when 15 s have passed.
pub fn poll_if_due() {
    let due = STORE.lock().map(|g| g.polled.is_none_or(|t| t.elapsed() >= POLL)).unwrap_or(false);
    if due {
        poll_now();
    }
}

pub fn entries() -> Vec<Entry> {
    STORE.lock().map(|g| offer(&g.films, &g.states, MAX)).unwrap_or_default()
}

pub fn get(tmdb: &str) -> Option<Entry> {
    entries().into_iter().find(|e| e.film.tmdb == tmdb)
}

pub fn problem() -> Option<String> {
    STORE.lock().ok()?.problem.clone()
}

pub fn loading() -> bool {
    STORE.lock().map(|g| g.loading).unwrap_or(false)
}

pub fn radarr_ok() -> bool {
    STORE.lock().map(|g| g.radarr_ok).unwrap_or(false)
}

pub fn note() -> Option<String> {
    STORE.lock().ok()?.note.clone()
}

fn set_note(s: Option<String>) {
    if let Ok(mut g) = STORE.lock() {
        g.note = s;
    }
}

/// Grab: add the film to Radarr (monitored, search now) in the background.
pub fn grab(tmdb: &str) {
    set_note(Some("Asking Radarr\u{2026}".into()));
    let tmdb = tmdb.to_string();
    std::thread::spawn(move || {
        let r = arr::Client::new(arr::Config::load(&arr::config_path())).request_movie(&tmdb);
        set_note(Some(r.unwrap_or_else(|e| format!("Radarr: {e:#}"))));
        poll_now();
    });
}

/// Cancel a request: out of the queue and out of Radarr.
pub fn cancel(tmdb: &str) {
    set_note(Some("Cancelling\u{2026}".into()));
    let tmdb = tmdb.to_string();
    std::thread::spawn(move || {
        let r = arr::Client::new(arr::Config::load(&arr::config_path())).cancel_movie(&tmdb);
        set_note(Some(r.unwrap_or_else(|e| format!("Radarr: {e:#}"))));
        poll_now();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(id: &str) -> NewFilm {
        NewFilm { tmdb: id.into(), title: format!("F{id}"), ..Default::default() }
    }

    #[test]
    fn films_you_have_are_hidden_films_radarr_is_fetching_stay_with_progress_and_the_list_is_capped() {
        let states: HashMap<String, FilmState> = [
            ("1".to_string(), FilmState { movie_id: 1, has_file: true, percent: None }),
            ("2".to_string(), FilmState { movie_id: 2, has_file: false, percent: Some(40) }),
            ("3".to_string(), FilmState { movie_id: 3, has_file: false, percent: None }),
        ]
        .into();
        let list: Vec<NewFilm> = ["1", "2", "3", "4"].iter().map(|i| film(i)).collect();
        let o = offer(&list, &states, 100);
        let got: Vec<(&str, String)> = o.iter().map(|e| (e.film.tmdb.as_str(), e.standing.badge())).collect();
        assert_eq!(got, vec![("2", "Downloading 40%".to_string()), ("3", "Requested".to_string()), ("4", String::new())]);
        assert_eq!(offer(&list, &HashMap::new(), 2).len(), 2);
    }
}
