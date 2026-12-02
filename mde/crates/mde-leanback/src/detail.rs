//! The detail page (W1144) for a movie, a series or an album: what it is, where you left off, and what you can do with it.
//! One model for all three, so the buttons and keys behave the same everywhere. Pure: the app fills in a [`Detail`] from
//! its server's data and reads the `detail:...` effects; nothing here knows a server.
//!
//! Buttons, in order: Resume (only when you are part-way), Play (or Start over when resuming), one per season (series),
//! then Keep on this box / Remove from this box. Up/Down move, OK acts, Back leaves.

use crate::brand::Brand;
use crate::{Action, Effect, Legend, Route, Screen};

pub const ROUTE: &str = "detail";

#[derive(Debug, Clone, PartialEq)]
pub struct Season {
    pub number: u32,
    pub episodes: u32,
    pub unwatched: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Detail {
    pub title: String,
    pub subtitle: String,
    pub overview: String,
    pub backdrop_url: Option<String>,
    pub badges: Vec<Brand>,
    /// Where you stopped, and the length, in seconds.
    pub progress_secs: Option<u64>,
    pub runtime_secs: Option<u64>,
    pub seasons: Vec<Season>,
    /// A copy is stored on this box, and whether it is pinned (kept for good).
    pub on_this_box: bool,
    pub pinned: bool,
}

/// What a button does; the effect it emits is `detail:<what>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Button {
    Resume(u64),
    Play,
    StartOver,
    Season(u32),
    Keep,
    Unkeep,
}

impl Button {
    fn effect(&self) -> String {
        match self {
            Button::Resume(s) => format!("detail:resume:{s}"),
            Button::Play => "detail:play".into(),
            Button::StartOver => "detail:start-over".into(),
            Button::Season(n) => format!("detail:season:{n}"),
            Button::Keep => "detail:keep".into(),
            Button::Unkeep => "detail:unkeep".into(),
        }
    }
}

/// `1:23:45` or `4:05`.
pub fn clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Part-way means after the first 30 seconds and before the last 5 % (or the last minute): outside that you start over.
pub fn resume_point(progress: Option<u64>, runtime: Option<u64>) -> Option<u64> {
    let p = progress?;
    if p < 30 {
        return None;
    }
    match runtime {
        Some(r) if r > 0 && (p >= r.saturating_sub(60).min(r * 95 / 100)) => None,
        _ => Some(p),
    }
}

pub struct DetailScreen {
    pub detail: Detail,
    buttons: Vec<(String, Button)>,
    index: usize,
}

impl DetailScreen {
    pub fn new(detail: Detail) -> Self {
        let mut s = Self { detail, buttons: Vec::new(), index: 0 };
        s.rebuild();
        s
    }

    fn rebuild(&mut self) {
        let d = &self.detail;
        let mut b: Vec<(String, Button)> = Vec::new();
        match resume_point(d.progress_secs, d.runtime_secs) {
            Some(p) => {
                b.push((format!("Resume from {}", clock(p)), Button::Resume(p)));
                b.push(("Start over".into(), Button::StartOver));
            }
            None => b.push(("Play".into(), Button::Play)),
        }
        for s in &d.seasons {
            let new = if s.unwatched > 0 { format!(", {} new", s.unwatched) } else { String::new() };
            b.push((format!("Season {} ({} episodes{new})", s.number, s.episodes), Button::Season(s.number)));
        }
        b.push(if d.pinned { ("Remove from this box".into(), Button::Unkeep) } else { ("Keep on this box".into(), Button::Keep) });
        self.buttons = b;
        self.index = self.index.min(self.buttons.len() - 1);
    }

    pub fn buttons(&self) -> impl Iterator<Item = &str> {
        self.buttons.iter().map(|(l, _)| l.as_str())
    }

    pub fn index(&self) -> usize {
        self.index
    }

    /// The app confirmed a keep/remove: update the page.
    pub fn set_pinned(&mut self, pinned: bool) {
        self.detail.pinned = pinned;
        self.detail.on_this_box = self.detail.on_this_box || pinned;
        self.rebuild();
    }
}

impl Screen for DetailScreen {
    fn route(&self) -> Route {
        Route::Other(ROUTE.into())
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        match action {
            Action::Down => {
                self.index = (self.index + 1).min(self.buttons.len() - 1);
                vec![]
            }
            Action::Up => {
                self.index = self.index.saturating_sub(1);
                vec![]
            }
            Action::Ok => vec![Effect::Custom(self.buttons[self.index].1.effect())],
            // The play key does what the first button does.
            Action::Play | Action::PlayPause => vec![Effect::Custom(self.buttons[0].1.effect())],
            _ => vec![],
        }
    }

    fn legend(&self) -> Legend {
        Legend::default()
    }

    fn focused(&self) -> Option<u32> {
        Some(self.index as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movie() -> Detail {
        Detail { title: "A Film".into(), runtime_secs: Some(7200), ..Default::default() }
    }

    fn labels(s: &DetailScreen) -> Vec<String> {
        s.buttons().map(String::from).collect()
    }

    #[test]
    fn an_unwatched_film_offers_play_and_keep_and_nothing_else() {
        let s = DetailScreen::new(movie());
        assert_eq!(labels(&s), ["Play", "Keep on this box"]);
    }

    #[test]
    fn part_way_through_offers_resume_first_with_the_time_then_start_over() {
        let s = DetailScreen::new(Detail { progress_secs: Some(5025), ..movie() });
        assert_eq!(labels(&s), ["Resume from 1:23:45", "Start over", "Keep on this box"]);
    }

    #[test]
    fn the_resume_window_ignores_the_first_30_seconds_and_the_last_minute_or_five_percent() {
        assert_eq!(resume_point(Some(29), Some(7200)), None);
        assert_eq!(resume_point(Some(30), Some(7200)), Some(30));
        assert_eq!(resume_point(Some(6839), Some(7200)), Some(6839), "95 % of 7200 is 6840");
        assert_eq!(resume_point(Some(6840), Some(7200)), None);
        assert_eq!(resume_point(Some(100), Some(110)), None, "within the last minute of a short clip");
        assert_eq!(resume_point(Some(500), None), Some(500), "unknown length: trust the position");
        assert_eq!(resume_point(None, Some(100)), None);
        assert_eq!(clock(5025), "1:23:45");
        assert_eq!(clock(245), "4:05");
    }

    #[test]
    fn a_series_lists_its_seasons_with_new_episode_counts() {
        let s = DetailScreen::new(Detail { seasons: vec![Season { number: 1, episodes: 10, unwatched: 0 }, Season { number: 2, episodes: 8, unwatched: 3 }], ..Default::default() });
        assert_eq!(labels(&s), ["Play", "Season 1 (10 episodes)", "Season 2 (8 episodes, 3 new)", "Keep on this box"]);
    }

    #[test]
    fn keys_move_clamp_and_ok_emits_the_buttons_effect_and_play_does_the_first_button() {
        let mut s = DetailScreen::new(Detail { progress_secs: Some(600), seasons: vec![Season { number: 1, episodes: 2, unwatched: 1 }], ..movie() });
        assert_eq!(s.handle(Action::Up, 0), vec![], "clamped at the top");
        assert_eq!(s.handle(Action::Ok, 0), vec![Effect::Custom("detail:resume:600".into())]);
        s.handle(Action::Down, 0);
        assert_eq!(s.handle(Action::Ok, 0), vec![Effect::Custom("detail:start-over".into())]);
        s.handle(Action::Down, 0);
        assert_eq!(s.handle(Action::Ok, 0), vec![Effect::Custom("detail:season:1".into())]);
        for _ in 0..10 {
            s.handle(Action::Down, 0);
        }
        assert_eq!((s.index(), s.focused()), (3, Some(3)), "clamped at the bottom");
        assert_eq!(s.handle(Action::Ok, 0), vec![Effect::Custom("detail:keep".into())]);
        assert_eq!(s.handle(Action::Play, 0), vec![Effect::Custom("detail:resume:600".into())]);
        assert_eq!(s.route(), Route::Other("detail".into()));
    }

    #[test]
    fn keeping_it_turns_the_button_into_remove_and_the_focus_stays_in_range() {
        let mut s = DetailScreen::new(movie());
        s.handle(Action::Down, 0);
        assert_eq!(s.handle(Action::Ok, 0), vec![Effect::Custom("detail:keep".into())]);
        s.set_pinned(true);
        assert_eq!(labels(&s), ["Play", "Remove from this box"]);
        assert!(s.detail.on_this_box && s.index() == 1);
        assert_eq!(s.handle(Action::Ok, 0), vec![Effect::Custom("detail:unkeep".into())]);
        s.set_pinned(false);
        assert_eq!(labels(&s), ["Play", "Keep on this box"]);
    }
}
