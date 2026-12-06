//! The Movies page: one film at a time, large, with everything the server knows about it. Left and Right move to the next and the
//! previous film; Up and Down jump ten. OK plays.

use crate::jf::{Movie, MovieList, PlaySpec};
use leanback::action::Action;
use leanback::screen::{Card, CardSection, Effect, Legend, Route, Screen};
use std::cell::Cell;
use std::sync::{Arc, Mutex};

const JUMP: usize = 10;

pub struct MovieScreen {
    index: Cell<usize>,
    started: Cell<bool>,
    list: Arc<Mutex<MovieList>>,
}

impl MovieScreen {
    pub fn new() -> Self {
        Self { index: Cell::new(0), started: Cell::new(false), list: Arc::new(Mutex::new(MovieList::default())) }
    }

    fn ensure_loaded(&self) {
        if self.started.replace(true) {
            return;
        }
        let list = self.list.clone();
        std::thread::spawn(move || crate::jf::load_movies(&list));
    }

    /// The films so far and how many there will be.
    fn count(&self) -> usize {
        self.list.lock().map(|g| g.movies.len()).unwrap_or(0)
    }

    fn step(&self, delta: i64) {
        let n = self.count() as i64;
        if n > 0 {
            self.index.set((self.index.get() as i64 + delta).rem_euclid(n) as usize);
        }
    }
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
    let (progress, status) = match (m.resume_secs, m.runtime_min) {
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
        badges: m.also.iter().map(|(s, _)| format!("Also on {s}")).collect(),
        keys: [Some("OK  Play".to_string()), matches!(m.play, PlaySpec::Service(..)).then(|| "Red  Record".to_string()), (!m.also.is_empty()).then(|| format!("Blue  Watch on {}", m.also[0].0))].into_iter().flatten().chain(vec![ "\u{25C0} \u{25B6}  Previous / next film".into(), "\u{25B2} \u{25BC}  Ten films".into(), "Back  Home".into()]).collect(),
        prev: prev.to_string(),
        next: next.to_string(),
        portrait: true,
        ..Default::default()
    }
}

impl Screen for MovieScreen {
    fn route(&self) -> Route {
        Route::Movies
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        self.ensure_loaded();
        match action {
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
            // Red: record a film that streams from a service and is not on your server.
            Action::Red => {
                let film = self.list.lock().ok().and_then(|g| g.movies.get(self.index.get()).cloned());
                match film {
                    Some(m) => match (&m.play, m.also.is_empty()) {
                        (PlaySpec::Service(source, id), _) => vec![Effect::Toast(format!("Recording {}\u{2026}", m.title)), Effect::Custom(format!("recordvod\u{1e}{source}\u{1e}{id}\u{1e}{}", m.title))],
                        _ => vec![Effect::Toast("Already on your server".into())],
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
            Action::Ok | Action::Play | Action::PlayPause => {
                let film = self.list.lock().ok().and_then(|g| g.movies.get(self.index.get()).cloned());
                match film {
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
        let streamed = self.list.lock().ok().and_then(|g| g.movies.get(self.index.get()).map(|m| matches!(m.play, PlaySpec::Service(..)))).unwrap_or(false);
        Legend { green: Some("Play".into()), red: streamed.then(|| "Record".into()), ..Default::default() }
    }

    fn card(&self) -> Option<Card> {
        self.ensure_loaded();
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
}
