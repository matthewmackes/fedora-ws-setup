//! The series page model (EPIC-SERIES Q5–Q16): the show is the hero; Down from its buttons shrinks the hero to a title strip and
//! raises one vertical episode list under season tabs; Up from the top of the list restores the hero. Pure: no widgets, no network.
//! The screen that owns a [`SeriesModel`] feeds it rows and acts on the [`SeriesEvent`]s; the app paints [`SeriesPage`].

use crate::action::Action;

/// What the page knows about one episode.
#[derive(Debug, Clone, PartialEq)]
pub enum EpState {
    /// On the server: playable. `played` = watched; `resume_secs` > 0 = part-way.
    Present { played: bool, resume_secs: u64 },
    /// Aired, not on the server. The chip says why / what Sonarr is doing ("Not in library", "Wanted", "Downloading 42%").
    Missing(String),
    /// Not aired yet ("Airs 2027-03-01").
    Upcoming(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct EpRow {
    pub season: u32,
    pub number: u32,
    pub title: String,
    pub overview: String,
    pub runtime_min: u32,
    pub air_date: String,
    pub thumb: Option<String>,
    pub state: EpState,
    /// The server's id when present (what to play).
    pub item_id: Option<String>,
    /// Sonarr's episode id when known (search for it).
    pub sonarr_id: Option<u64>,
}

impl EpRow {
    pub fn present(&self) -> bool {
        matches!(self.state, EpState::Present { .. })
    }
    pub fn code(&self) -> String {
        if self.season == 0 { format!("S{}", self.number) } else { format!("{}", self.number) }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeriesInfo {
    pub title: String,
    pub backdrop: Option<String>,
    pub logo: Option<String>,
    pub overview: String,
    /// "2019–2024 · Ended · 4 seasons"
    pub meta: String,
    /// "AMC · Bryan Cranston, Aaron Paul, Anna Gunn"
    pub credits: String,
    pub tvdb: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Hero,
    List,
}

/// What a press asks the owner to do.
#[derive(Debug, Clone, PartialEq)]
pub enum SeriesEvent {
    None,
    /// Redraw only.
    Moved,
    Back,
    /// Play this row (index into `rows`).
    Play(usize),
    PlayFromStart,
    Info(usize),
    MarkSeriesWatched,
    QueueUpdate,
    ToggleWatched(usize),
    MarkSeasonWatched(u32),
    SearchEpisode(usize),
    /// Red: ask Sonarr for every missing episode of the season on show (Sonarr's episode ids; empty when nothing is missing).
    SearchSeason(Vec<u64>),
}

/// The pseudo-season of the first tab, "Continue watching": only this show's episodes that are part-way through.
pub const CONTINUE: u32 = u32::MAX;

pub const HERO_BUTTONS: usize = 4;
/// Rows drawn at once in list mode.
pub const WINDOW: usize = 4;

#[derive(Debug, Clone)]
pub struct SeriesModel {
    pub info: SeriesInfo,
    pub rows: Vec<EpRow>,
    mode: Mode,
    button: usize,
    /// Index into [`Self::seasons`].
    tab: usize,
    /// Index into the rows of the current season.
    focus: usize,
    /// Whether the data has arrived (the page shows "Loading" before).
    pub loaded: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub season: u32,
    pub label: String,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    pub label: String,
    pub focused: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RowView {
    pub row: EpRow,
    pub focused: bool,
}

/// Everything the painter needs.
#[derive(Debug, Clone, PartialEq)]
pub struct SeriesPage {
    pub mode: Mode,
    pub info: SeriesInfo,
    pub status: String,
    pub progress: String,
    pub buttons: Vec<Button>,
    pub tabs: Vec<Tab>,
    /// Tabs left out of the row to the left / right of the ones shown (a long show does not run off the screen).
    pub tabs_before: usize,
    pub tabs_after: usize,
    pub rows: Vec<RowView>,
    /// More rows above / below the window.
    pub more_above: bool,
    pub more_below: bool,
    /// The focused episode's full synopsis (list mode).
    pub detail: Option<EpRow>,
    pub keys: Vec<String>,
}

/// The most tabs drawn at once.
pub const TAB_WINDOW: usize = 6;

/// The tab's text: the one you are on in full ("Season 3", "Continue watching"), the others short ("S4", "Continue"), so a show
/// with many seasons keeps its row inside the screen.
pub fn tab_label(season: u32, selected: bool) -> String {
    match (season, selected) {
        (CONTINUE, true) => "Continue watching".into(),
        (CONTINUE, false) => "Continue".into(),
        (0, _) => "Specials".into(),
        (n, true) => format!("Season {n}"),
        (n, false) => format!("S{n}"),
    }
}

/// Which tabs (`from..to`) to draw: at most [`TAB_WINDOW`], with the selected one inside, as centred as the ends allow.
pub fn tab_window(total: usize, selected: usize) -> (usize, usize) {
    if total <= TAB_WINDOW {
        return (0, total);
    }
    let from = selected.saturating_sub(TAB_WINDOW / 2).min(total - TAB_WINDOW);
    (from, from + TAB_WINDOW)
}

impl SeriesModel {
    pub fn new(info: SeriesInfo) -> Self {
        Self { info, rows: Vec::new(), mode: Mode::Hero, button: 0, tab: 0, focus: 0, loaded: false, error: None }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Replace the episodes (when they arrive or change) and park focus on the one to watch next.
    pub fn set_rows(&mut self, rows: Vec<EpRow>) {
        self.rows = rows;
        self.loaded = true;
        self.place_on_next();
    }

    /// Season numbers in display order: 1, 2, 3 … then 0 (Specials) last (Q14).
    /// The "Continue watching" tab (`CONTINUE`) comes first, and only while an episode of this show is part-way through.
    pub fn seasons(&self) -> Vec<u32> {
        let mut s: Vec<u32> = self.rows.iter().map(|r| r.season).collect();
        s.sort_unstable();
        s.dedup();
        if let Some(i) = s.iter().position(|n| *n == 0) {
            let z = s.remove(i);
            s.push(z);
        }
        if self.rows.iter().any(Self::in_progress) {
            s.insert(0, CONTINUE);
        }
        s
    }

    fn in_progress(r: &EpRow) -> bool {
        matches!(r.state, EpState::Present { played: false, resume_secs } if resume_secs > 0)
    }

    fn current_season(&self) -> Option<u32> {
        self.seasons().get(self.tab).copied()
    }

    fn in_season(&self, season: u32) -> Vec<usize> {
        if season == CONTINUE {
            return self.rows.iter().enumerate().filter(|(_, r)| Self::in_progress(r)).map(|(i, _)| i).collect();
        }
        self.rows.iter().enumerate().filter(|(_, r)| r.season == season).map(|(i, _)| i).collect()
    }

    /// Global index of the focused row.
    pub fn focused_row(&self) -> Option<usize> {
        self.in_season(self.current_season()?).get(self.focus).copied()
    }

    /// The episode to watch next (Q12): the one part-way through, else the first unwatched one on the server, else the first on
    /// the server. Regular episodes always win over specials.
    pub fn next_to_watch(&self) -> Option<usize> {
        let regular = |r: &EpRow| r.season != 0;
        let pick = |only_regular: bool| {
            let pool = || self.rows.iter().enumerate().filter(move |(_, r)| r.present() && (!only_regular || regular(r)));
            pool().find(|(_, r)| matches!(r.state, EpState::Present { resume_secs, played: false } if resume_secs > 0)).map(|(i, _)| i)
                .or_else(|| pool().find(|(_, r)| matches!(r.state, EpState::Present { played: false, .. })).map(|(i, _)| i))
                .or_else(|| pool().next().map(|(i, _)| i))
        };
        pick(true).or_else(|| pick(false))
    }

    /// Swap in fresh rows (after a write or a refresh) but keep the focus on the same episode if it is still there.
    pub fn replace_rows(&mut self, rows: Vec<EpRow>) {
        let keep = self.focused_row().map(|i| (self.rows[i].season, self.rows[i].number));
        let (mode, button) = (self.mode, self.button);
        self.set_rows(rows);
        (self.mode, self.button) = (mode, button);
        if let Some((s, n)) = keep {
            if let Some(g) = self.rows.iter().position(|r| (r.season, r.number) == (s, n)) {
                self.tab = self.seasons().iter().position(|x| *x == s).unwrap_or(0);
                self.focus = self.in_season(s).iter().position(|x| *x == g).unwrap_or(0);
            }
        }
    }

    fn place_on_next(&mut self) {
        let Some(i) = self.next_to_watch().or(if self.rows.is_empty() { None } else { Some(0) }) else { return };
        let seasons = self.seasons();
        // With an episode part-way through, the page opens on the Continue watching tab.
        let season = if seasons.first() == Some(&CONTINUE) { CONTINUE } else { self.rows[i].season };
        self.tab = seasons.iter().position(|s| *s == season).unwrap_or(0);
        self.focus = self.in_season(season).iter().position(|g| *g == i).unwrap_or(0);
    }

    fn on_season_change(&mut self) {
        // Land on the first episode on the server in the season (a season you do not own starts at its top).
        let Some(s) = self.current_season() else { return };
        let idx = self.in_season(s);
        self.focus = idx.iter().position(|g| self.rows[*g].present()).unwrap_or(0);
    }

    /// The hero's first button: what Play will do.
    pub fn play_label(&self) -> String {
        match self.next_to_watch().map(|i| &self.rows[i]) {
            Some(r) => {
                let code = if r.season == 0 { format!("Special {}", r.number) } else { format!("S{}E{}", r.season, r.number) };
                match r.state {
                    EpState::Present { resume_secs, played: false } if resume_secs > 0 => format!("Resume {code}"),
                    EpState::Present { played: true, .. } => format!("Watch again {code}"),
                    _ => format!("Play {code}"),
                }
            }
            None => "Play".into(),
        }
    }

    pub fn handle(&mut self, a: Action) -> SeriesEvent {
        match self.mode {
            Mode::Hero => self.hero(a),
            Mode::List => self.list(a),
        }
    }

    fn hero(&mut self, a: Action) -> SeriesEvent {
        match a {
            Action::Left => {
                self.button = self.button.saturating_sub(1);
                SeriesEvent::Moved
            }
            Action::Right => {
                self.button = (self.button + 1).min(HERO_BUTTONS - 1);
                SeriesEvent::Moved
            }
            Action::Down | Action::PageDown | Action::ChannelDown if !self.rows.is_empty() => {
                self.mode = Mode::List;
                SeriesEvent::Moved
            }
            Action::Ok | Action::Play | Action::PlayPause => match self.button {
                0 => self.next_to_watch().map(SeriesEvent::Play).unwrap_or(SeriesEvent::None),
                1 => SeriesEvent::PlayFromStart,
                2 => SeriesEvent::MarkSeriesWatched,
                _ => SeriesEvent::QueueUpdate,
            },
            Action::Back => SeriesEvent::Back,
            _ => SeriesEvent::None,
        }
    }

    fn list(&mut self, a: Action) -> SeriesEvent {
        let season = self.current_season();
        let idx = season.map(|s| self.in_season(s)).unwrap_or_default();
        match a {
            Action::Up => {
                if self.focus == 0 {
                    self.mode = Mode::Hero;
                } else {
                    self.focus -= 1;
                }
                SeriesEvent::Moved
            }
            Action::Down => {
                self.focus = (self.focus + 1).min(idx.len().saturating_sub(1));
                SeriesEvent::Moved
            }
            Action::PageUp | Action::ChannelUp => {
                self.focus = self.focus.saturating_sub(WINDOW);
                SeriesEvent::Moved
            }
            Action::PageDown | Action::ChannelDown => {
                self.focus = (self.focus + WINDOW).min(idx.len().saturating_sub(1));
                SeriesEvent::Moved
            }
            Action::Left | Action::Previous => {
                if self.tab > 0 {
                    self.tab -= 1;
                    self.on_season_change();
                }
                SeriesEvent::Moved
            }
            Action::Right | Action::Next => {
                if self.tab + 1 < self.seasons().len() {
                    self.tab += 1;
                    self.on_season_change();
                }
                SeriesEvent::Moved
            }
            Action::Ok | Action::Play | Action::PlayPause | Action::Green => match self.focused_row() {
                Some(i) if self.rows[i].present() => SeriesEvent::Play(i),
                // A greyed row shows its information, nothing plays (Q4).
                Some(i) => SeriesEvent::Info(i),
                None => SeriesEvent::None,
            },
            Action::Info => self.focused_row().map(SeriesEvent::Info).unwrap_or(SeriesEvent::None),
            Action::Yellow => self.focused_row().filter(|i| self.rows[*i].present()).map(SeriesEvent::ToggleWatched).unwrap_or(SeriesEvent::None),
            Action::Menu => season.filter(|s| *s != CONTINUE).map(SeriesEvent::MarkSeasonWatched).unwrap_or(SeriesEvent::None),
            // Any greyed row answers: the screen searches when Sonarr knows the episode and says why when it does not.
            Action::Blue => self.focused_row().filter(|i| !self.rows[*i].present()).map(SeriesEvent::SearchEpisode).unwrap_or(SeriesEvent::None),
            Action::Red => match season.filter(|s| *s != CONTINUE) {
                Some(s) => SeriesEvent::SearchSeason(self.rows.iter().filter(|r| r.season == s && !r.present()).filter_map(|r| r.sonarr_id).collect()),
                None => SeriesEvent::None,
            },
            Action::Back => {
                self.mode = Mode::Hero;
                SeriesEvent::Moved
            }
            _ => SeriesEvent::None,
        }
    }

    pub fn page(&self) -> SeriesPage {
        let seasons = self.seasons();
        let all: Vec<Tab> = seasons.iter().enumerate().map(|(i, s)| Tab { season: *s, label: tab_label(*s, i == self.tab), selected: i == self.tab }).collect();
        let (from, to) = tab_window(all.len(), self.tab);
        let (tabs_before, tabs_after) = (from, all.len() - to);
        let tabs: Vec<Tab> = all[from..to].to_vec();
        let (mut rows, mut above, mut below) = (Vec::new(), false, false);
        if let Some(s) = self.current_season() {
            let idx = self.in_season(s);
            let start = self.focus.saturating_sub(WINDOW - 2).min(idx.len().saturating_sub(WINDOW));
            above = start > 0;
            below = start + WINDOW < idx.len();
            for (n, g) in idx.iter().enumerate().skip(start).take(WINDOW) {
                rows.push(RowView { row: self.rows[*g].clone(), focused: self.mode == Mode::List && n == self.focus });
            }
        }
        let have = self.rows.iter().filter(|r| r.present()).count();
        let watched = self.rows.iter().filter(|r| matches!(r.state, EpState::Present { played: true, .. })).count();
        let progress = if self.rows.is_empty() { String::new() } else { format!("{watched} of {have} watched \u{b7} {have} in library") };
        let status = if let Some(e) = &self.error {
            e.clone()
        } else if !self.loaded {
            "Loading episodes\u{2026}".into()
        } else {
            String::new()
        };
        let labels = [self.play_label(), "From the start".to_string(), "Mark all watched".to_string(), "Update from Sonarr".to_string()];
        let buttons = labels.into_iter().enumerate().map(|(i, label)| Button { label, focused: self.mode == Mode::Hero && i == self.button }).collect();
        let keys = match self.mode {
            Mode::Hero => vec!["OK  Choose".into(), "Down  Episodes".into(), "Back  Shows".into()],
            Mode::List => vec!["OK  Play".into(), "Info  Details".into(), "Yellow  Watched".into(), "Blue  Search missing".into(), "Red  Pull season".into(), "Menu  Season watched".into(), "Left/Right  Season".into(), "Back  Hero".into()],
        };
        SeriesPage { mode: self.mode, info: self.info.clone(), status, progress, buttons, tabs, tabs_before, tabs_after, detail: self.focused_row().filter(|_| self.mode == Mode::List).map(|i| self.rows[i].clone()), rows, more_above: above, more_below: below, keys }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(season: u32, number: u32, state: EpState) -> EpRow {
        EpRow { season, number, title: format!("E{number}"), overview: String::new(), runtime_min: 40, air_date: String::new(), thumb: None, state, item_id: None, sonarr_id: Some(number as u64) }
    }
    fn have(played: bool, resume: u64) -> EpState {
        EpState::Present { played, resume_secs: resume }
    }

    fn model() -> SeriesModel {
        let mut m = SeriesModel::new(SeriesInfo { title: "Show".into(), ..Default::default() });
        m.set_rows(vec![
            row(0, 1, have(false, 0)),
            row(1, 1, have(true, 0)),
            row(1, 2, have(false, 300)),
            row(1, 3, EpState::Missing("Wanted".into())),
            row(2, 1, EpState::Missing("Not in library".into())),
            row(2, 2, EpState::Upcoming("Airs 2027-03-01".into())),
        ]);
        m
    }

    #[test]
    fn it_opens_on_the_hero_with_the_episode_in_progress_as_the_play_button() {
        let m = model();
        assert_eq!(m.mode(), Mode::Hero);
        assert_eq!(m.play_label(), "Resume S1E2");
        assert_eq!(m.seasons(), [CONTINUE, 1, 2, 0], "Continue watching first (an episode is part-way through), specials last");
        assert_eq!(m.page().tabs.last().unwrap().label, "Specials");
        assert_eq!(m.page().tabs[0].label, "Continue watching");
        assert!(m.page().tabs[0].selected, "the page opens on it");
    }

    #[test]
    fn the_continue_tab_lists_only_this_shows_part_watched_episodes_and_goes_when_there_are_none() {
        let mut m = model();
        m.rows[4].state = have(false, 120);
        m.rows[5].state = have(false, 60);
        m.rows[0].state = have(true, 0);
        let p = m.page();
        let listed: Vec<u32> = p.rows.iter().map(|r| r.row.number).collect();
        assert_eq!(listed, [2, 1, 2], "S1E2, S2E1 and S2E2 are the part-watched ones; nothing else");
        assert_eq!(m.handle(Action::Menu), SeriesEvent::None, "no mark-season-watched on the Continue tab");
        for r in m.rows.iter_mut() {
            if let EpState::Present { resume_secs, .. } = &mut r.state {
                *resume_secs = 0;
            }
        }
        let rows = m.rows.clone();
        m.replace_rows(rows);
        assert_eq!(m.seasons(), [1, 2, 0], "no tab when nothing is part-watched");
    }

    #[test]
    fn a_long_show_draws_a_short_window_of_tabs_with_the_current_one_in_full() {
        assert_eq!(tab_window(4, 3), (0, 4), "few tabs: all of them");
        assert_eq!(tab_window(20, 0), (0, TAB_WINDOW));
        assert_eq!(tab_window(20, 10), (7, 13), "centred");
        assert_eq!(tab_window(20, 19), (14, 20), "stops at the end");
        for sel in 0..20 {
            let (a, b) = tab_window(20, sel);
            assert!(a <= sel && sel < b && b - a == TAB_WINDOW);
        }
        assert_eq!((tab_label(3, true).as_str(), tab_label(4, false).as_str()), ("Season 3", "S4"));
        assert_eq!((tab_label(CONTINUE, true).as_str(), tab_label(CONTINUE, false).as_str()), ("Continue watching", "Continue"));
        let mut m = SeriesModel::new(SeriesInfo::default());
        m.set_rows((1..=12).map(|n| row(n, 1, have(true, 0))).collect());
        m.handle(Action::Down);
        for _ in 0..7 {
            m.handle(Action::Right);
        }
        let p = m.page();
        assert_eq!(p.tabs.len(), TAB_WINDOW);
        assert_eq!(p.tabs_before + p.tabs.len() + p.tabs_after, 12);
        assert!(p.tabs.iter().any(|t| t.selected && t.label == "Season 8"));
    }

    #[test]
    fn next_to_watch_skips_watched_and_missing_and_prefers_regular_over_specials() {
        let mut m = model();
        m.rows[2].state = have(true, 0);
        assert_eq!(m.next_to_watch(), Some(1), "every regular episode is watched: watch again from the first, not an unwatched special");
        assert_eq!(m.play_label(), "Watch again S1E1");
        m.rows[1].state = have(true, 0);
        m.rows[0].state = have(true, 0);
        assert_eq!(m.next_to_watch(), Some(1));
        let none = SeriesModel::new(SeriesInfo::default());
        assert_eq!((none.next_to_watch(), none.play_label().as_str()), (None, "Play"));
    }

    #[test]
    fn down_from_the_hero_raises_the_list_on_the_next_episode_and_up_at_the_top_restores_the_hero() {
        let mut m = model();
        assert_eq!(m.handle(Action::Down), SeriesEvent::Moved);
        assert_eq!(m.mode(), Mode::List);
        assert_eq!(m.focused_row(), Some(2), "S1E2, in progress, on the Continue tab");
        assert_eq!(m.handle(Action::Up), SeriesEvent::Moved);
        assert_eq!(m.mode(), Mode::Hero);
    }

    #[test]
    fn ok_plays_what_is_there_and_only_informs_on_a_greyed_row() {
        let mut m = model();
        m.handle(Action::Down);
        assert_eq!(m.handle(Action::Ok), SeriesEvent::Play(2));
        m.handle(Action::Right);
        m.handle(Action::Down);
        m.handle(Action::Down);
        assert_eq!(m.focused_row(), Some(3));
        assert_eq!(m.handle(Action::Ok), SeriesEvent::Info(3), "nothing plays on a missing episode (Q4)");
        assert_eq!(m.handle(Action::Blue), SeriesEvent::SearchEpisode(3), "Blue searches Sonarr for it (Q15)");
        assert_eq!(m.handle(Action::Yellow), SeriesEvent::None, "a missing episode cannot be marked watched");
        assert!(matches!(m.handle(Action::Red), SeriesEvent::SearchSeason(_)), "Red pulls the season with Sonarr");
        m.handle(Action::Up);
        assert_eq!(m.focused_row(), Some(2));
        assert_eq!(m.handle(Action::Yellow), SeriesEvent::ToggleWatched(2));
        assert_eq!(m.handle(Action::Blue), SeriesEvent::None, "Blue is only for greyed rows");
    }

    #[test]
    fn left_and_right_change_season_and_a_season_you_do_not_own_starts_at_its_top() {
        let mut m = model();
        m.handle(Action::Down);
        m.handle(Action::Right);
        assert_eq!(m.handle(Action::Right), SeriesEvent::Moved);
        assert_eq!(m.page().tabs.iter().find(|t| t.selected).unwrap().season, 2);
        assert_eq!(m.focused_row(), Some(4));
        m.handle(Action::Right);
        assert_eq!(m.focused_row(), Some(0), "the specials tab");
        assert_eq!(m.handle(Action::Right), SeriesEvent::Moved, "stops at the last tab");
        assert_eq!(m.page().tabs.iter().find(|t| t.selected).unwrap().label, "Specials");
    }

    #[test]
    fn hero_buttons_move_and_fire_and_back_leaves_the_list_before_the_page() {
        let mut m = model();
        assert_eq!(m.handle(Action::Ok), SeriesEvent::Play(2));
        m.handle(Action::Right);
        assert_eq!(m.handle(Action::Ok), SeriesEvent::PlayFromStart);
        m.handle(Action::Right);
        assert_eq!(m.handle(Action::Ok), SeriesEvent::MarkSeriesWatched);
        m.handle(Action::Right);
        m.handle(Action::Right);
        assert_eq!(m.handle(Action::Ok), SeriesEvent::QueueUpdate, "the last button, Sonarr (Q7)");
        m.handle(Action::Down);
        assert_eq!(m.handle(Action::Back), SeriesEvent::Moved);
        assert_eq!(m.mode(), Mode::Hero);
        assert_eq!(m.handle(Action::Back), SeriesEvent::Back);
    }

    #[test]
    fn a_refresh_keeps_the_focus_on_the_same_episode() {
        let mut m = model();
        m.handle(Action::Down);
        m.handle(Action::Up);
        m.handle(Action::Down);
        assert_eq!(m.focused_row(), Some(2));
        let mut rows = m.rows.clone();
        rows[2].state = have(true, 0);
        m.replace_rows(rows);
        assert_eq!((m.mode(), m.focused_row()), (Mode::List, Some(2)), "toggling watched does not move you");
    }

    #[test]
    fn the_page_reports_progress_a_window_of_rows_and_loading_before_data() {
        let mut m = model();
        m.handle(Action::Down);
        m.handle(Action::Right);
        let p = m.page();
        assert_eq!(p.progress, "1 of 3 watched \u{b7} 3 in library");
        assert!(p.status.is_empty() && p.rows.len() == 3 && p.detail.is_some());
        let empty = SeriesModel::new(SeriesInfo::default());
        assert_eq!(empty.page().status, "Loading episodes\u{2026}");
        let mut big = SeriesModel::new(SeriesInfo::default());
        big.set_rows((1..=20).map(|n| row(1, n, have(false, 0))).collect());
        big.handle(Action::Down);
        for _ in 0..9 {
            big.handle(Action::Down);
        }
        let p = big.page();
        assert!(p.more_above && p.more_below && p.rows.len() == WINDOW && p.rows.iter().any(|r| r.focused));
    }
}
