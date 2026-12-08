//! The Movies page: one film at a time, large, with everything the server knows about it. Left and Right move to the next and the
//! previous film; Up and Down jump ten; Red, Page Up and Page Down jump a letter. OK (or Green) plays, Yellow plays the trailer, Info goes
//! to the next film in the same collection. Films Radarr is fetching come last, marked with where they stand.

use crate::jf::{Movie, MovieList, PlaySpec};
use leanback::action::Action;
use crate::discover::{self, Standing};
use leanback::screen::{Banner, BannerTile, Card, CardSection, Effect, Legend, Route, Screen};
use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};

const JUMP: usize = 10;
/// Posters per row of the Discover banner (the same grid `card_view` draws).
const COLS: usize = 8;

pub struct MovieScreen {
    index: Cell<usize>,
    /// The film the cursor is on (the list can be replaced under it when the server answers), and whether the saved one was looked up yet.
    focus_id: RefCell<Option<String>>,
    restored: Cell<bool>,
    started: Cell<bool>,
    list: Arc<Mutex<MovieList>>,
    /// The Discover page before the first film: on it, and whether the cursor is on a poster (the banner stops drifting) and which.
    on_discover: Cell<bool>,
    engaged: Cell<bool>,
    tile: Cell<usize>,
}

impl MovieScreen {
    pub fn new() -> Self {
        Self { index: Cell::new(0), focus_id: RefCell::new(None), restored: Cell::new(false), started: Cell::new(false), list: Arc::new(Mutex::new(MovieList::default())), on_discover: Cell::new(false), engaged: Cell::new(false), tile: Cell::new(0) }
    }

    fn ensure_loaded(&self) {
        if self.started.replace(true) {
            return;
        }
        let list = self.list.clone();
        std::thread::spawn(move || crate::jf::load_movies(&list));
    }

    #[cfg(test)]
    fn discover_nav_check(&mut self) {
        assert!(!self.on_discover.get());
        self.handle(Action::Left, 0);
        assert!(self.on_discover.get(), "Left at film 1 opens Discover");
        assert!(self.card().unwrap().banner.is_some());
        assert!(self.captures_back() == false, "not browsing yet, so Back leaves");
        self.handle(Action::Right, 0);
        assert!(!self.on_discover.get() && self.index.get() == 0, "Right returns to the first film");
        self.handle(Action::Left, 0);
        self.handle(Action::Previous, 0);
        assert!(!self.on_discover.get() && self.index.get() == 1, "Previous goes to the last film");
    }

    fn enter_discover(&self) {
        discover::start_load();
        self.on_discover.set(true);
        self.engaged.set(false);
    }

    /// Leave Discover for the first (or the last) film of the library.
    fn leave_discover(&self, last: bool) {
        self.on_discover.set(false);
        self.engaged.set(false);
        let n = self.count();
        self.go(if last { n.saturating_sub(1) } else { 0 });
    }

    fn handle_discover(&self, action: Action) -> Vec<Effect> {
        discover::start_load();
        discover::poll_if_due();
        let entries = discover::entries();
        let n = entries.len();
        let engaged = self.engaged.get() && n > 0;
        let at = self.tile.get().min(n.saturating_sub(1));
        let film = entries.get(at).cloned();
        match action {
            Action::Previous => self.leave_discover(true),
            Action::Next => self.leave_discover(false),
            Action::Left if !engaged => self.leave_discover(true),
            Action::Right if !engaged => self.leave_discover(false),
            Action::Left => self.tile.set((at + n - 1) % n),
            Action::Right => self.tile.set((at + 1) % n),
            // The banner is a grid that drifts up: Up and Down step a row; Up from the top row (or Back) lets it drift again.
            Action::Up if engaged && at >= COLS => self.tile.set(at - COLS),
            Action::Down if engaged => self.tile.set((at + COLS).min(n - 1)),
            Action::Up | Action::Back if engaged => self.engaged.set(false),
            Action::Ok | Action::Down | Action::Play | Action::PlayPause if !engaged => {
                if n > 0 {
                    self.engaged.set(true);
                }
            }
            Action::Ok | Action::Play | Action::PlayPause => {
                if let Some(e) = film {
                    return vec![Effect::Open(leanback::app::AppId::Video, Route::Other(format!("{}{}", super::film_screen::ROUTE_PREFIX, e.film.tmdb)))];
                }
            }
            Action::Green if engaged => {
                if let Some(e) = film {
                    return vec![Effect::Toast(match (e.standing, discover::radarr_ok()) {
                        (_, false) => "Radarr is offline".to_string(),
                        (Standing::Requested(_), _) => format!("{} is already requested", e.film.title),
                        (Standing::Free, true) => {
                            discover::grab(&e.film.tmdb);
                            format!("Asking Radarr for {}\u{2026}", e.film.title)
                        }
                    })];
                }
            }
            Action::Red if engaged => {
                if let Some(e) = film {
                    return vec![Effect::Toast(match (e.standing, discover::radarr_ok()) {
                        (_, false) => "Radarr is offline".to_string(),
                        (Standing::Free, _) => "That one is not requested".to_string(),
                        (Standing::Requested(_), true) => {
                            discover::cancel(&e.film.tmdb);
                            format!("Cancelling {}\u{2026}", e.film.title)
                        }
                    })];
                }
            }
            _ => {}
        }
        vec![]
    }

    fn discover_card(&self) -> Card {
        discover::start_load();
        discover::poll_if_due();
        let entries = discover::entries();
        let n = entries.len();
        let engaged = self.engaged.get() && n > 0;
        let at = self.tile.get().min(n.saturating_sub(1));
        let tiles = entries
            .iter()
            .map(|e| BannerTile { title: e.film.title.clone(), subtitle: e.film.year.map(|y| y.to_string()).unwrap_or_default(), art_url: e.film.poster.clone(), badge: e.standing.badge() })
            .collect();
        let mut card = Card {
            kicker: if n > 0 { format!("DISCOVER  \u{b7}  {n} ENGLISH FILMS OUT ON DIGITAL OR DISC") } else { "DISCOVER".into() },
            title: format!("Discover {}", discover::year()),
            banner: Some(Banner { tiles, focus: engaged.then_some(at) }),
            ..Default::default()
        };
        let offline = if discover::radarr_ok() { "" } else { "Radarr is offline: Grab is off.  " };
        if n == 0 {
            card.status = discover::problem().unwrap_or_else(|| if discover::loading() { "Loading this year's films\u{2026}".into() } else { "Nothing new to show".into() });
            card.keys = vec!["\u{25C0} \u{25B6}  Your films".into(), "Back  Home".into()];
            return card;
        }
        if let (true, Some(e)) = (engaged, entries.get(at)) {
            let f = &e.film;
            card.subtitle = [Some(f.title.clone()), f.year.map(|y| y.to_string()), (f.rating > 0.0).then(|| format!("\u{2605} {:.1}", f.rating)), (!f.release.is_empty()).then(|| format!("out {}", f.release))].into_iter().flatten().collect::<Vec<_>>().join("  \u{b7}  ");
            card.body = if f.overview.trim().is_empty() { "No description.".into() } else { f.overview.clone() };
            let standing = e.standing.badge();
            card.status = format!("{offline}{}", if standing.is_empty() { discover::note().unwrap_or_default() } else { standing });
            card.keys = vec!["OK  Details".into(), if e.standing == Standing::Free { "Green  Grab with Radarr".into() } else { "Red  Cancel request".into() }, "\u{25C0} \u{25B6} \u{25B2} \u{25BC}  Move".into(), "Back  Keep drifting".into()];
        } else {
            card.status = format!("{offline}Press OK to stop the banner and pick a film.");
            card.keys = vec!["OK  Browse".into(), "\u{25C0} \u{25B6}  Your films".into(), "Back  Home".into()];
        }
        card
    }

    /// The films so far and how many there will be.
    fn count(&self) -> usize {
        self.list.lock().map(|g| g.movies.len()).unwrap_or(0)
    }

    fn step(&self, delta: i64) {
        let n = self.count() as i64;
        if n > 0 {
            self.index.set((self.index.get() as i64 + delta).rem_euclid(n) as usize);
            self.remember();
        }
    }

    fn go(&self, i: usize) {
        if i < self.count() {
            self.index.set(i);
            self.remember();
        }
    }

    /// Note which film the cursor is on, and keep it for next time.
    fn remember(&self) {
        let id = self.list.lock().ok().and_then(|g| g.movies.get(self.index.get()).map(|m| m.id.clone()));
        if let Some(id) = id {
            if self.focus_id.borrow().as_deref() != Some(id.as_str()) {
                crate::jf::remember_movie(&id);
                *self.focus_id.borrow_mut() = Some(id);
            }
        }
    }

    /// Start on the film you were last on, and stay on it when the list is replaced by a fresher one.
    fn settle(&self) {
        let found = {
            let Ok(g) = self.list.lock() else { return };
            if g.movies.is_empty() {
                return;
            }
            let want = if self.restored.get() { self.focus_id.borrow().clone() } else { crate::jf::last_movie() };
            want.filter(|w| g.movies.get(self.index.get()).map(|m| &m.id) != Some(w)).and_then(|w| g.movies.iter().position(|m| m.id == w))
        };
        if !self.restored.replace(true) {
            if let Some(i) = found {
                self.index.set(i);
            }
            self.remember();
        } else if let Some(i) = found {
            self.index.set(i);
        }
    }
}

/// The letter a film files under: its first letter or digit; digits and the rest share "#".
pub fn letter_of(title: &str) -> char {
    let t = title.trim_start();
    let t = ["the ", "a ", "an "].iter().find_map(|a| t.to_lowercase().strip_prefix(a).map(|_| &t[a.len()..])).unwrap_or(t);
    t.chars().find(|c| c.is_alphanumeric()).map(|c| if c.is_alphabetic() { c.to_ascii_uppercase() } else { '#' }).unwrap_or('#')
}

/// Page Down / Page Up: the first film of the next (or previous) letter. Only your own films, A to Z, count; from the ones in
/// progress or the extras at the end it goes to the nearest end of the A-Z run.
pub fn letter_jump(movies: &[Movie], from: usize, forward: bool) -> Option<usize> {
    let az: Vec<usize> = movies.iter().enumerate().filter(|(_, m)| !m.continuing && m.pending.is_none() && m.source.is_empty()).map(|(i, _)| i).collect();
    if az.is_empty() {
        return None;
    }
    // Where each letter's run starts.
    let mut starts: Vec<usize> = Vec::new();
    for (k, &i) in az.iter().enumerate() {
        if k == 0 || letter_of(&movies[az[k - 1]].title) != letter_of(&movies[i].title) {
            starts.push(i);
        }
    }
    if forward {
        starts.iter().copied().find(|s| *s > from).or_else(|| starts.first().copied())
    } else {
        starts.iter().rev().copied().find(|s| *s < from).or_else(|| starts.last().copied())
    }
}

/// Info: the next film in the same collection (by place in it), wrapping round.
pub fn next_in_collection(movies: &[Movie], from: usize) -> Option<usize> {
    let c = movies.get(from)?.collection.as_ref()?;
    let mut members: Vec<(usize, usize)> = movies.iter().enumerate().filter_map(|(i, m)| m.collection.as_ref().filter(|x| x.id == c.id).map(|x| (x.part, i))).collect();
    members.sort();
    members.iter().find(|(p, _)| *p > c.part).or_else(|| members.first()).map(|(_, i)| *i)
}

/// "1 h 50 min" / "48 min".
pub fn runtime_text(min: u64) -> String {
    if min >= 60 {
        format!("{} h {:02} min", min / 60, min % 60)
    } else {
        format!("{min} min")
    }
}

/// The page for one film. `i` and `n` are its place in the list; `prev` and `next` the neighbours' titles.
pub fn card_for(m: &Movie, i: usize, n: usize, prev: &str, next: &str) -> Card {
    let from = if m.source.is_empty() { String::new() } else { format!("  \u{b7}  ON {}", m.source.to_uppercase()) };
    let kicker = if m.continuing { format!("CONTINUE WATCHING  \u{b7}  {} OF {n}", i + 1) } else { format!("MOVIE  \u{b7}  {} OF {n}{from}", i + 1) };
    let subtitle = [m.year.map(|y| y.to_string()), m.runtime_min.map(runtime_text), m.rating.clone()].into_iter().flatten().collect::<Vec<_>>().join("  \u{b7}  ");
    let mut facts: Vec<String> = Vec::new();
    if let Some(c) = &m.collection {
        facts.push(format!("{}  \u{b7}  part {} of {}", c.name, c.part, c.of));
    }
    if !m.genres.is_empty() {
        facts.push(m.genres.join(", "));
    }
    if let Some(r) = m.community {
        facts.push(format!("\u{2605} {r:.1}"));
    }
    if let Some(s) = m.studios.first() {
        facts.push(s.clone());
    }
    let mut people = Vec::new();
    if !m.directors.is_empty() {
        people.push(format!("Directed by {}", m.directors.join(", ")));
    }
    if !m.writers.is_empty() {
        people.push(format!("Written by {}", m.writers.iter().take(3).cloned().collect::<Vec<_>>().join(", ")));
    }
    let mut sections = Vec::new();
    if !people.is_empty() {
        sections.push(CardSection { title: "CREDITS".into(), rows: people.into_iter().map(|t| (t, false)).collect() });
    }
    if !m.cast.is_empty() {
        sections.push(CardSection { title: "CAST".into(), rows: m.cast.iter().take(5).map(|t| (t.clone(), false)).collect() });
    }
    let kicker = match &m.pending {
        Some(_) => format!("ON ITS WAY  \u{b7}  {} OF {n}", i + 1),
        None => kicker,
    };
    let (progress, status) = match (m.resume_secs, m.runtime_min) {
        _ if m.pending.is_some() => (None, m.pending.clone().unwrap_or_default()),
        (r, Some(rt)) if r >= 30 && rt > 0 => (Some((r as f64 / (rt * 60) as f64, format!("{} of {}", runtime_text(r / 60), runtime_text(rt)))), "Resume where you left off".to_string()),
        _ if m.played => (None, "Watched".to_string()),
        _ => (None, String::new()),
    };
    Card {
        kicker,
        title: m.title.clone(),
        subtitle,
        facts,
        art_url: m.art.clone(),
        art_label: m.title.chars().next().map(|c| c.to_string()).unwrap_or_default(),
        progress,
        status,
        body: if m.overview.trim().is_empty() { "No description on the server.".into() } else { m.overview.clone() },
        sections,
        badges: m.badges.iter().cloned().chain(m.also.iter().map(|(s, _)| format!("Also on {s}"))).collect(),
        keys: movie_keys(m),
        prev: prev.to_string(),
        next: next.to_string(),
        portrait: true,
        ..Default::default()
    }
}

/// The "on its way" row every film's page carries while Radarr is fetching films: what is downloading first, then what is wanted.
/// Not shown on the pages of those films themselves (they say it already).
pub fn on_its_way(movies: &[Movie], at: usize) -> Option<CardSection> {
    if movies.get(at).is_some_and(|m| m.pending.is_some()) {
        return None;
    }
    let waiting: Vec<&Movie> = movies.iter().filter(|m| m.pending.is_some()).collect();
    if waiting.is_empty() {
        return None;
    }
    let mut rows: Vec<(String, bool)> = waiting.iter().take(3).map(|m| (format!("{}  \u{b7}  {}", m.title, m.pending.clone().unwrap_or_default()), m.pending.as_deref().is_some_and(|p| p.starts_with("Downloading")))).collect();
    if waiting.len() > 3 {
        rows.push((format!("and {} more at the end of the list", waiting.len() - 3), false));
    }
    Some(CardSection { title: format!("ON ITS WAY ({})", waiting.len()), rows })
}

/// The keys that work on this film's page, as the bottom line shows them.
fn movie_keys(m: &Movie) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    if m.pending.is_none() {
        keys.push("OK  Play".into());
    }
    keys.push("Yellow  Trailer".into());
    keys.push(if matches!(m.play, PlaySpec::Service(..)) { "Red  Record".to_string() } else { "Red  Next letter".to_string() });
    if let Some((svc, _)) = m.also.first() {
        keys.push(format!("Blue  Watch on {svc}"));
    }
    if m.collection.is_some() {
        keys.push("Info  Next in collection".into());
    }
    keys.push("\u{25C0} \u{25B6}  Previous / next film (Discover before the first)".into());
    keys.push("\u{25B2} \u{25BC}  Ten films".into());
    keys.push("Page \u{25B2}\u{25BC}  A to Z".into());
    keys.push("Back  Home".into());
    keys
}

impl Screen for MovieScreen {
    fn route(&self) -> Route {
        Route::Movies
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        self.ensure_loaded();
        self.settle();
        if self.on_discover.get() {
            return self.handle_discover(action);
        }
        match action {
            Action::PageDown | Action::PageUp => {
                let to = self.list.lock().ok().and_then(|g| letter_jump(&g.movies, self.index.get(), action == Action::PageDown));
                if let Some(i) = to {
                    self.go(i);
                    let letter = self.list.lock().ok().and_then(|g| g.movies.get(i).map(|m| letter_of(&m.title)));
                    return letter.map(|l| vec![Effect::Toast(l.to_string())]).unwrap_or_default();
                }
                vec![]
            }
            Action::Info => {
                let to = self.list.lock().ok().and_then(|g| next_in_collection(&g.movies, self.index.get()));
                match to {
                    Some(i) => {
                        self.go(i);
                        vec![]
                    }
                    None => vec![Effect::Toast("Not part of a collection".into())],
                }
            }
            Action::Yellow => {
                let film = self.list.lock().ok().and_then(|g| g.movies.get(self.index.get()).cloned());
                match film {
                    Some(m) => vec![Effect::Toast(format!("Finding the trailer for {}\u{2026}", m.title)), Effect::Custom(format!("trailer\u{1e}{}\u{1e}{}\u{1e}{}", m.title, m.year.map(|y| y.to_string()).unwrap_or_default(), if m.source.is_empty() && m.pending.is_none() { m.id.as_str() } else { "" }))],
                    None => vec![],
                }
            }
            // Left from the first film is the Discover page.
            Action::Left | Action::Previous if self.index.get() == 0 => {
                self.enter_discover();
                vec![]
            }
            Action::Left | Action::Previous => {
                self.step(-1);
                vec![]
            }
            Action::Right | Action::Next => {
                self.step(1);
                vec![]
            }
            Action::Up => {
                self.step(-(JUMP as i64));
                vec![]
            }
            Action::Down => {
                self.step(JUMP as i64);
                vec![]
            }
            // Red: record a film that streams from a service and is not on your server; on one of your own, jump to the next letter.
            Action::Red => {
                let film = self.list.lock().ok().and_then(|g| g.movies.get(self.index.get()).cloned());
                match film {
                    Some(m) => match &m.play {
                        PlaySpec::Service(source, id) if m.pending.is_none() => vec![Effect::Toast(format!("Recording {}\u{2026}", m.title)), Effect::Custom(format!("recordvod\u{1e}{source}\u{1e}{id}\u{1e}{}", m.title))],
                        _ => self.handle(Action::PageDown, 0),
                    },
                    None => vec![],
                }
            }
            // Blue: the streamed copy of a film you also own.
            Action::Blue => {
                let film = self.list.lock().ok().and_then(|g| g.movies.get(self.index.get()).cloned());
                match film.and_then(|m| m.also.first().cloned().map(|a| (m.title, a))) {
                    Some((title, (source, id))) => vec![Effect::Toast(format!("Loading {title} from {source}\u{2026}")), Effect::Custom(format!("vodplay\u{1e}{source}\u{1e}{id}\u{1e}{title}"))],
                    None => vec![],
                }
            }
            Action::Ok | Action::Green | Action::Play | Action::PlayPause => {
                let film = self.list.lock().ok().and_then(|g| g.movies.get(self.index.get()).cloned());
                match film {
                    Some(m) if m.pending.is_some() => vec![Effect::Toast(format!("{}: {}", m.title, m.pending.clone().unwrap_or_default()))],
                    Some(m) => {
                        let effect = match &m.play {
                            PlaySpec::Local => format!("jfplay\u{1e}{}\u{1e}{}", m.id, m.title),
                            PlaySpec::Service(source, id) => format!("vodplay\u{1e}{source}\u{1e}{id}\u{1e}{}", m.title),
                        };
                        vec![Effect::Toast(format!("Loading {}\u{2026}", m.title)), Effect::Custom(effect)]
                    }
                    None => vec![Effect::Toast("Loading\u{2026}".into())],
                }
            }
            _ => vec![],
        }
    }

    fn focused(&self) -> Option<u32> {
        Some(self.index.get() as u32)
    }

    fn legend(&self) -> Legend {
        if self.on_discover.get() {
            let e = discover::entries();
            let cur = e.get(self.tile.get().min(e.len().saturating_sub(1)));
            return match (self.engaged.get(), cur) {
                (true, Some(e)) if e.standing == Standing::Free => Legend { green: Some("Grab".into()), ..Default::default() },
                (true, Some(_)) => Legend { red: Some("Cancel request".into()), ..Default::default() },
                _ => Legend::default(),
            };
        }
        let film = self.list.lock().ok().and_then(|g| g.movies.get(self.index.get()).cloned());
        let Some(m) = film else { return Legend::default() };
        Legend {
            green: m.pending.is_none().then(|| "Play".into()),
            red: Some(if matches!(m.play, PlaySpec::Service(..)) { "Record".into() } else { "Next letter".into() }),
            yellow: Some("Trailer".into()),
            blue: m.also.first().map(|(s, _)| format!("Watch on {s}")),
        }
    }

    fn captures_back(&self) -> bool {
        self.on_discover.get() && self.engaged.get()
    }

    fn card(&self) -> Option<Card> {
        self.ensure_loaded();
        self.settle();
        if self.on_discover.get() {
            return Some(self.discover_card());
        }
        let g = self.list.lock().ok()?;
        if g.movies.is_empty() {
            let status = g.error.clone().unwrap_or_else(|| "Loading your films\u{2026}".into());
            return Some(Card { kicker: "MOVIES".into(), title: "Movies".into(), status, keys: vec!["Back  Home".into()], ..Default::default() });
        }
        let n = g.movies.len();
        let total = g.total.max(n);
        let i = self.index.get().min(n - 1);
        let prev = if n > 1 { g.movies[(i + n - 1) % n].title.clone() } else { String::new() };
        let next = if n > 1 { g.movies[(i + 1) % n].title.clone() } else { String::new() };
        let mut card = card_for(&g.movies[i], i, total, &prev, &next);
        if let Some(row) = on_its_way(&g.movies, i) {
            card.sections.push(row);
        }
        if !g.done {
            card.status = if card.status.is_empty() { format!("Loading more films ({n} of {total})") } else { card.status };
        }
        Some(card)
    }

    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film() -> Movie {
        Movie {
            id: "m1".into(),
            title: "Margin Call".into(),
            year: Some(2011),
            runtime_min: Some(106),
            rating: Some("R".into()),
            community: Some(7.06),
            genres: vec!["Drama".into(), "Thriller".into()],
            studios: vec!["Before The Door Pictures".into()],
            overview: "A young analyst discovers.".into(),
            directors: vec!["J. C. Chandor".into()],
            writers: vec!["J. C. Chandor".into()],
            cast: (1..=9).map(|n| format!("Actor {n} as Role {n}")).collect(),
            resume_secs: 3600,
            ..Default::default()
        }
    }

    #[test]
    fn the_page_for_a_film_carries_everything_the_server_knows() {
        let c = card_for(&film(), 4, 214, "Wargames", "Nuremberg");
        assert_eq!(c.kicker, "MOVIE  \u{b7}  5 OF 214");
        assert_eq!(c.subtitle, "2011  \u{b7}  1 h 46 min  \u{b7}  R");
        assert_eq!(c.facts, ["Drama, Thriller", "\u{2605} 7.1", "Before The Door Pictures"]);
        assert_eq!(c.sections[0].title, "CREDITS");
        assert_eq!(c.sections[0].rows.len(), 2);
        assert_eq!((c.sections[1].title.as_str(), c.sections[1].rows.len()), ("CAST", 5), "five cast lines fit with the key hints");
        assert_eq!((c.prev.as_str(), c.next.as_str()), ("Wargames", "Nuremberg"));
        assert!(c.portrait);
        let (fraction, text) = c.progress.unwrap();
        assert!((fraction - 3600.0 / 6360.0).abs() < 1e-9);
        assert_eq!(text, "1 h 00 min of 1 h 46 min");
        assert_eq!(c.status, "Resume where you left off");
    }

    #[test]
    fn a_film_in_progress_says_so_and_a_bare_one_still_makes_a_page() {
        let c = card_for(&Movie { continuing: true, ..film() }, 0, 6, "", "Next");
        assert!(c.kicker.starts_with("CONTINUE WATCHING"));
        let bare = card_for(&Movie { id: "x".into(), title: "Untitled".into(), ..Default::default() }, 0, 1, "", "");
        assert_eq!((bare.subtitle.as_str(), bare.body.as_str(), bare.progress.is_none()), ("", "No description on the server.", true));
        assert!(bare.sections.is_empty());
    }

    #[test]
    fn left_and_right_wrap_around_the_list() {
        let s = MovieScreen::new();
        s.list.lock().unwrap().movies = vec![film(), film(), film()];
        s.started.set(true);
        s.step(-1);
        assert_eq!(s.index.get(), 2, "left of the first film is the last");
        s.step(1);
        assert_eq!(s.index.get(), 0, "right of the last is the first");
        s.step(10);
        assert_eq!(s.index.get(), 1, "ten on wraps too");
    }

    fn titled(t: &str) -> Movie {
        Movie { id: t.into(), title: t.into(), ..Default::default() }
    }

    #[test]
    fn page_down_goes_to_the_next_letter_and_page_up_to_the_one_before() {
        let mut list: Vec<Movie> = ["Alien", "Aliens", "Brazil", "The Birds", "Casablanca", "Dune"].iter().map(|t| titled(t)).collect();
        list.insert(0, Movie { continuing: true, ..titled("Zodiac") });
        list.push(Movie { pending: Some("Wanted, searching".into()), source: "Radarr".into(), ..titled("Aaa") });
        // Films file under their first letter, "The" ignored: Alien, Aliens | Brazil, The Birds | Casablanca | Dune.
        assert_eq!(letter_of("The Birds"), 'B');
        assert_eq!(letter_of("2001: A Space Odyssey"), '#');
        assert_eq!(letter_jump(&list, 1, true), Some(3), "from Alien to Brazil");
        assert_eq!(letter_jump(&list, 0, true), Some(1), "from a film in progress to the first A-Z film");
        assert_eq!(letter_jump(&list, 6, true), Some(1), "past the last letter wraps");
        assert_eq!(letter_jump(&list, 2, false), Some(1), "Aliens back to the start of A");
        assert_eq!(letter_jump(&list, 3, false), Some(1), "Brazil back to A");
        assert_eq!(letter_jump(&list, 1, false), Some(6), "back from the first letter wraps to the last, not Radarr's film");
    }

    #[test]
    fn info_walks_a_collection_in_order_and_wraps() {
        let part = |t: &str, n: usize| Movie { collection: Some(crate::jf::FilmCollection { id: "c".into(), name: "Alien".into(), part: n, of: 3 }), ..titled(t) };
        let list = vec![part("Aliens", 2), titled("Brazil"), part("Alien", 1), part("Alien 3", 3)];
        assert_eq!(next_in_collection(&list, 2), Some(0));
        assert_eq!(next_in_collection(&list, 0), Some(3));
        assert_eq!(next_in_collection(&list, 3), Some(2), "wraps to part 1");
        assert_eq!(next_in_collection(&list, 1), None);
        let c = card_for(&list[0], 0, 4, "", "");
        assert_eq!(c.facts[0], "Alien  \u{b7}  part 2 of 3");
        assert!(c.keys.iter().any(|k| k.contains("Next in collection")));
    }

    #[test]
    fn a_film_radarr_is_fetching_says_where_it_stands_and_cannot_be_played() {
        let m = Movie { pending: Some("Downloading 42%".into()), source: "Radarr".into(), ..titled("Busy") };
        let c = card_for(&m, 5, 6, "", "");
        assert!(c.kicker.starts_with("ON ITS WAY"));
        assert_eq!(c.status, "Downloading 42%");
        assert!(!c.keys.iter().any(|k| k.starts_with("OK")));
        let mut s = MovieScreen::new();
        s.list.lock().unwrap().movies = vec![m];
        s.started.set(true);
        s.restored.set(true);
        assert!(matches!(s.handle(Action::Ok, 0)[0], Effect::Toast(ref t) if t.contains("Downloading 42%")));
        assert_eq!(s.legend().green, None);
    }

    #[test]
    fn the_legend_names_every_key_that_works() {
        let s = MovieScreen::new();
        s.list.lock().unwrap().movies = vec![Movie { also: vec![("Pluto".into(), "p1".into())], ..film() }];
        s.started.set(true);
        s.restored.set(true);
        let l = s.legend();
        assert_eq!((l.green.as_deref(), l.yellow.as_deref(), l.blue.as_deref(), l.red.clone()), (Some("Play"), Some("Trailer"), Some("Watch on Pluto"), Some("Next letter".to_string())));
    }

    #[test]
    fn red_jumps_a_letter_on_your_own_films_and_the_trailer_asks_the_server_first() {
        let mut s = MovieScreen::new();
        s.list.lock().unwrap().movies = ["Alien", "Aliens", "Brazil"].iter().map(|t| titled(t)).collect();
        s.started.set(true);
        s.restored.set(true);
        s.handle(Action::Red, 0);
        assert_eq!(s.index.get(), 2, "Red goes from A to B");
        let fx = s.handle(Action::Yellow, 0);
        assert!(matches!(&fx[1], Effect::Custom(k) if k == "trailer\u{1e}Brazil\u{1e}\u{1e}Brazil"), "the film's own id rides along so the server's trailer is tried first");
    }

    #[test]
    fn every_page_carries_a_row_of_what_radarr_is_fetching() {
        let wait = |t: &str, st: &str| Movie { pending: Some(st.into()), source: "Radarr".into(), ..titled(t) };
        let mut list = vec![titled("Alien")];
        assert!(on_its_way(&list, 0).is_none(), "nothing wanted, no row");
        list.extend([wait("Busy", "Downloading 42%"), wait("Coming", "Wanted, searching"), wait("Later", "Not released yet"), wait("Far", "Not released yet")]);
        let row = on_its_way(&list, 0).unwrap();
        assert_eq!(row.title, "ON ITS WAY (4)");
        assert_eq!(row.rows[0], ("Busy  \u{b7}  Downloading 42%".to_string(), true));
        assert_eq!(row.rows.len(), 4, "three films and a line for the rest");
        assert!(row.rows[3].0.contains("1 more"));
        assert!(on_its_way(&list, 1).is_none(), "a wanted film's own page does not repeat it");
    }

    #[test]
    fn left_from_the_first_film_is_the_discover_page_and_right_comes_back() {
        let mut s = MovieScreen::new();
        s.started.set(true);
        s.restored.set(true);
        s.list.lock().unwrap().movies = vec![film(), Movie { id: "m2".into(), title: "B".into(), ..Default::default() }];
        s.discover_nav_check();
    }
}
