//! The episode page: one episode of a show at a time, large, with its details. Left and Right move through the episodes in order, Up and
//! Down jump a season. OK plays. Opens at the episode to watch next (the one in progress, else the first not yet watched).

use crate::jf::{Episode, PlaySpec};
use leanback::action::Action;
use leanback::screen::{Card, Effect, Legend, Route, Screen};
use leanback::status::{status_for, CardStatus};
use std::cell::Cell;
use std::sync::{Arc, Mutex};

pub const ROUTE_PREFIX: &str = "tv:show:";

#[derive(Default)]
struct Loaded {
    episodes: Vec<Episode>,
    error: Option<String>,
    done: bool,
}

pub struct EpisodeScreen {
    route: Route,
    spec: String,
    show: String,
    index: Cell<usize>,
    started: Cell<bool>,
    placed: Cell<bool>,
    data: Arc<Mutex<Loaded>>,
}

impl EpisodeScreen {
    /// `route_key` is what follows [`ROUTE_PREFIX`]: `<spec>\u{1f}<show title>`.
    pub fn new(route: Route, route_key: &str) -> Self {
        let (spec, show) = route_key.split_once('\u{1f}').unwrap_or((route_key, ""));
        Self { route, spec: spec.to_string(), show: show.to_string(), index: Cell::new(0), started: Cell::new(false), placed: Cell::new(false), data: Arc::new(Mutex::new(Loaded::default())) }
    }

    fn ensure_loaded(&self) {
        if self.started.replace(true) {
            return;
        }
        let (spec, data) = (self.spec.clone(), self.data.clone());
        std::thread::spawn(move || {
            let r = crate::jf::show_episodes(&spec);
            if let Ok(mut g) = data.lock() {
                match r {
                    Ok(list) => g.episodes = list,
                    Err(e) => g.error = Some(e),
                }
                g.done = true;
            }
        });
    }

    /// Put the page on the episode to watch next, once, when the list arrives.
    fn place(&self, list: &[Episode]) {
        if self.placed.replace(true) {
            return;
        }
        self.index.set(next_to_watch(list));
    }

    fn step(&self, delta: i64) {
        let n = self.data.lock().map(|g| g.episodes.len()).unwrap_or(0) as i64;
        if n > 0 {
            self.index.set((self.index.get() as i64 + delta).clamp(0, n - 1) as usize);
        }
    }

    /// Jump to the first episode of the next (or previous) season.
    fn season(&self, dir: i64) {
        let Ok(g) = self.data.lock() else { return };
        let list = &g.episodes;
        let Some(cur) = list.get(self.index.get()) else { return };
        let target = if dir > 0 {
            list.iter().position(|e| e.season > cur.season)
        } else {
            // Back to the start of this season, or if already there, the start of the one before.
            let start = list.iter().position(|e| e.season == cur.season).unwrap_or(0);
            if start < self.index.get() { Some(start) } else { start.checked_sub(1).and_then(|p| list.iter().position(|e| e.season == list[p].season)) }
        };
        if let Some(t) = target {
            self.index.set(t);
        }
    }
}

/// The episode to watch next: one that is part-way, else the first not yet watched, else the first.
pub fn next_to_watch(list: &[Episode]) -> usize {
    list.iter().position(|e| e.resume_secs > 0 && !e.played).or_else(|| list.iter().position(|e| !e.played)).unwrap_or(0)
}

/// "S2 E4".
pub fn code(e: &Episode) -> String {
    match (e.season, e.number) {
        (0, 0) => String::new(),
        (0, n) => format!("E{n}"),
        (s, n) => format!("S{s} E{n}"),
    }
}

pub fn card_for(show: &str, list: &[Episode], i: usize) -> Card {
    let e = &list[i];
    let seasons = list.iter().map(|x| x.season).collect::<std::collections::BTreeSet<_>>().len();
    let in_season = list.iter().filter(|x| x.season == e.season).count();
    let nth = list.iter().filter(|x| x.season == e.season).position(|x| x.id == e.id).unwrap_or(0) + 1;
    let kicker = if seasons > 1 { format!("SEASON {}  \u{b7}  EPISODE {nth} OF {in_season}", e.season) } else { format!("EPISODE {nth} OF {in_season}") };
    let len = (e.runtime_min > 0).then(|| if e.runtime_min >= 60 { format!("{} h {:02} min", e.runtime_min / 60, e.runtime_min % 60) } else { format!("{} min", e.runtime_min) });
    let progress = (e.resume_secs >= 30 && e.runtime_min > 0).then(|| (e.resume_secs as f64 / (e.runtime_min * 60) as f64, format!("{} min of {} min", e.resume_secs / 60, e.runtime_min)));
    let mark = if matches!(e.play, PlaySpec::Local) { status_for(None, e.resume_secs, e.runtime_min * 60, e.played) } else { CardStatus::None };
    let title_of = |x: &Episode| if x.title.is_empty() { code(x) } else { format!("{}  {}", code(x), x.title).trim().to_string() };
    Card {
        kicker,
        title: if e.title.is_empty() { code(e) } else { e.title.clone() },
        subtitle: [Some(show.to_string()).filter(|s| !s.is_empty()), Some(code(e)).filter(|c| !c.is_empty())].into_iter().flatten().collect::<Vec<_>>().join("  \u{b7}  "),
        facts: len.into_iter().collect(),
        art_url: e.art.clone(),
        art_label: show.chars().next().map(|c| c.to_string()).unwrap_or_default(),
        progress,
        body: if e.overview.trim().is_empty() { "No description.".into() } else { e.overview.clone() },
        keys: vec!["OK  Play".into(), "\u{25C0} \u{25B6}  Previous / next episode".into(), "\u{25B2} \u{25BC}  Season".into(), "Back  Shows".into()],
        prev: if i > 0 { title_of(&list[i - 1]) } else { String::new() },
        next: list.get(i + 1).map(title_of).unwrap_or_default(),
        mark,
        ..Default::default()
    }
}

impl Screen for EpisodeScreen {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        self.ensure_loaded();
        match action {
            Action::Left | Action::Previous => self.step(-1),
            Action::Right | Action::Next => self.step(1),
            Action::Up => self.season(-1),
            Action::Down => self.season(1),
            Action::Ok | Action::Play | Action::PlayPause => {
                let ep = self.data.lock().ok().and_then(|g| g.episodes.get(self.index.get()).cloned());
                return match ep {
                    Some(e) => {
                        let effect = match &e.play {
                            PlaySpec::Local => format!("jfplay\u{1e}{}\u{1e}{}", e.id, e.title),
                            PlaySpec::Service(source, id) => format!("vodplay\u{1e}{source}\u{1e}{id}\u{1e}{}", e.title),
                        };
                        vec![Effect::Toast(format!("Loading {}\u{2026}", if e.title.is_empty() { code(&e) } else { e.title.clone() })), Effect::Custom(effect)]
                    }
                    None => vec![Effect::Toast("Loading\u{2026}".into())],
                };
            }
            Action::Red => {
                let ep = self.data.lock().ok().and_then(|g| g.episodes.get(self.index.get()).cloned());
                return match ep {
                    Some(e) => match &e.play {
                        PlaySpec::Service(source, id) => vec![Effect::Toast(format!("Recording {}\u{2026}", e.title)), Effect::Custom(format!("recordvod\u{1e}{source}\u{1e}{id}\u{1e}{}", e.title))],
                        PlaySpec::Local => vec![Effect::Toast("Already on your server".into())],
                    },
                    None => vec![],
                };
            }
            _ => {}
        }
        vec![]
    }

    fn focused(&self) -> Option<u32> {
        Some(self.index.get() as u32)
    }

    fn legend(&self) -> Legend {
        Legend { green: Some("Play".into()), ..Default::default() }
    }

    fn card(&self) -> Option<Card> {
        self.ensure_loaded();
        let g = self.data.lock().ok()?;
        if g.episodes.is_empty() {
            let status = g.error.clone().unwrap_or_else(|| "Loading episodes\u{2026}".into());
            return Some(Card { kicker: "TV".into(), title: self.show.clone(), status, keys: vec!["Back  Shows".into()], ..Default::default() });
        }
        self.place(&g.episodes);
        let i = self.index.get().min(g.episodes.len() - 1);
        Some(card_for(&self.show, &g.episodes, i))
    }

    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(id: &str, season: u32, number: u32, resume: u64, played: bool) -> Episode {
        Episode { id: id.into(), title: format!("Episode {id}"), season, number, overview: "About it.".into(), runtime_min: 40, resume_secs: resume, played, art: None, play: PlaySpec::Local }
    }

    fn show() -> Vec<Episode> {
        vec![ep("a", 1, 1, 0, true), ep("b", 1, 2, 0, true), ep("c", 1, 3, 600, false), ep("d", 2, 1, 0, false), ep("e", 2, 2, 0, false)]
    }

    #[test]
    fn the_page_opens_on_the_episode_in_progress_else_the_first_unwatched_else_the_first() {
        assert_eq!(next_to_watch(&show()), 2, "c is part-way");
        assert_eq!(next_to_watch(&[ep("a", 1, 1, 0, true), ep("b", 1, 2, 0, false)]), 1);
        assert_eq!(next_to_watch(&[ep("a", 1, 1, 0, true)]), 0, "all watched: the start");
        assert_eq!(next_to_watch(&[]), 0);
    }

    #[test]
    fn an_episode_page_says_which_season_and_episode_it_is_and_names_its_neighbours() {
        let l = show();
        let c = card_for("Reno 911!", &l, 2);
        assert_eq!(c.kicker, "SEASON 1  \u{b7}  EPISODE 3 OF 3");
        assert_eq!(c.subtitle, "Reno 911!  \u{b7}  S1 E3");
        assert_eq!((c.prev.as_str(), c.next.as_str()), ("S1 E2  Episode b", "S2 E1  Episode d"));
        let (f, text) = c.progress.unwrap();
        assert!((f - 0.25).abs() < 1e-9);
        assert_eq!(text, "10 min of 40 min");
        assert!(matches!(c.mark, CardStatus::InProgress(_)));
        let first = card_for("X", &l, 0);
        assert_eq!((first.prev.as_str(), first.mark), ("", CardStatus::Watched));
        let one_season = card_for("X", &[ep("a", 1, 1, 0, false)], 0);
        assert_eq!(one_season.kicker, "EPISODE 1 OF 1");
    }

    #[test]
    fn up_and_down_jump_a_season_and_left_and_right_stop_at_the_ends() {
        let s = EpisodeScreen::new(Route::Other("x".into()), "Jellyfin:1\u{1f}Show");
        s.data.lock().unwrap().episodes = show();
        s.started.set(true);
        s.index.set(1);
        s.season(1);
        assert_eq!(s.index.get(), 3, "down: the first episode of season 2");
        s.season(1);
        assert_eq!(s.index.get(), 3, "no season after the last");
        s.index.set(4);
        s.season(-1);
        assert_eq!(s.index.get(), 3, "up: back to the start of this season");
        s.season(-1);
        assert_eq!(s.index.get(), 0, "and then the start of the season before");
        s.step(-1);
        assert_eq!(s.index.get(), 0);
        s.index.set(4);
        s.step(1);
        assert_eq!(s.index.get(), 4);
    }
}
