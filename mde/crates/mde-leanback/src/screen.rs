//! Screens, effects and the back-stack (W831, rules R3/R5, Q13).

use crate::action::Action;
use crate::osd::OsdModel;

/// Where a screen lives. Used for routing, legends and tests.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Route {
    Home,
    Movies,
    Shows,
    LiveGuide,
    YouTubeGuide,
    Bookmarks,
    Search,
    Keyboard,
    Playback,
    Options,
    MiniGuide,
    MusicHome,
    NowPlaying,
    Settings,
    /// Anything an app adds (detail pages, an artist, an album): a stable string key.
    Other(String),
}

/// What a screen asks the host to do. Screens never touch GTK or the player; the host (the app)
/// carries these out. That separation is what makes the flows testable (R5).
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Push(Route),
    Pop,
    /// Replace the top screen (e.g. channel change keeps one Playback screen).
    Replace(Route),
    /// Back at the root, confirmed: return to the desktop UI.
    LeaveLeanBack,
    /// Back at the root, first press: show "Press Back again to leave Lean Back".
    AskLeave,
    TogglePause,
    Seek { seconds: i64 },
    /// Move to the next/previous channel, episode, bookmark or track (Q11).
    Step(i32),
    /// Tune by channel number (live) after digit entry.
    Tune(u32),
    VolumeStep(i32),
    VolumeMute,
    Osd(OsdModel),
    Toast(String),
    /// Open the options panel (audio, subtitles, quality...).
    OpenOptions,
    OpenGuide,
    OpenSearch,
    /// Go to another app (W1123): the host switches in-process, or a desktop app spawns the sibling.
    /// Replaces the `launch:` strings in `Custom`, which still work for now.
    Open(crate::app::AppId, Route),
    /// A colour-key or item action the app understands, by name (e.g. "bookmark").
    Custom(String),
}

/// What the four colour keys do on the current screen (Q5). `None` = unused here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Legend {
    pub red: Option<String>,
    pub green: Option<String>,
    pub yellow: Option<String>,
    pub blue: Option<String>,
}

impl Legend {
    pub fn is_empty(&self) -> bool {
        self.red.is_none() && self.green.is_none() && self.yellow.is_none() && self.blue.is_none()
    }

    pub fn label(&self, a: Action) -> Option<&str> {
        match a {
            Action::Red => self.red.as_deref(),
            Action::Green => self.green.as_deref(),
            Action::Yellow => self.yellow.as_deref(),
            Action::Blue => self.blue.as_deref(),
            _ => None,
        }
    }
}

pub trait Screen {
    fn route(&self) -> Route;

    /// React to an action. Directions, OK, digits, colours and anything else the screen cares about
    /// arrive here; Back and Home are normally consumed by the [`Navigator`] first.
    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect>;

    /// The legend for the bottom bar. Colour-key actions must also be reachable another way (R2).
    fn legend(&self) -> Legend {
        Legend::default()
    }

    /// The focused item, for fanart/focus panels and for tests.
    fn focused(&self) -> Option<u32> {
        None
    }

    /// Called about 4 times a second with the monotonic clock, so a screen can finish timed work
    /// (digit entry committing after a pause, reminders, previews). Default: nothing.
    fn tick(&mut self, _now_ms: u64) -> Vec<Effect> {
        Vec::new()
    }

    /// Change what a keyboard key (by GTK key name) does while this screen is on top (W1127). `Some(Some(a))` maps it
    /// to `a`, `Some(None)` disables it, `None` leaves it to the app table and the shared map. Default: no change.
    fn override_key(&self, _key_name: &str) -> Option<Option<Action>> {
        None
    }

    /// True when the screen wants Back itself (e.g. the keyboard clears a character first). Even
    /// then Back must eventually leave: a screen returns false once it has nothing left to undo.
    fn captures_back(&self) -> bool {
        false
    }

    /// Optional simple list for the settop host chrome while full GTK views are still landing:
    /// `(labels, focused_index)`.
    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        None
    }

    /// Poster or thumbnail shelves (YouTube rows, album art, station logos). The host paints these
    /// instead of [`Self::browse_lines`] when a screen has them.
    fn shelves(&self) -> Option<Vec<Shelf>> {
        None
    }

    /// A full-screen card (one item, with everything about it) instead of shelves. The host hides its rail and paints this.
    fn card(&self) -> Option<Card> {
        None
    }

    /// The series page (hero, or episode list under season tabs) instead of a card or shelves.
    fn series_page(&self) -> Option<crate::series::SeriesPage> {
        None
    }
}

/// A titled list on a card: chapters, the next episodes, a cast list. A row is its text and whether it is the current one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CardSection {
    pub title: String,
    pub rows: Vec<(String, bool)>,
}

/// Everything a full-screen card shows. The screen builds it from its own state each time it is drawn (about twice a second),
/// so a progress bar or a clock on it stays current.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Card {
    /// Small caps line above the title ("EPISODE 3 OF 40").
    pub kicker: String,
    pub title: String,
    /// The line under the title in the accent colour (the show, the artist).
    pub subtitle: String,
    /// Dim facts joined with dots (date, length, size).
    pub facts: Vec<String>,
    /// Badges beside the progress ("1.25x", "Sleep 30 min", "Played").
    pub badges: Vec<String>,
    pub art_url: Option<String>,
    /// Initials on the plate while there is no picture.
    pub art_label: String,
    /// Progress 0..1 with the text beside it ("12:30 / 45:00").
    pub progress: Option<(f64, String)>,
    /// What is happening ("Playing", "Paused", "Loading episodes").
    pub status: String,
    /// Notes or description (plain text).
    pub body: String,
    pub sections: Vec<CardSection>,
    /// The keys that work here, as "Key  what" pairs, shown along the bottom.
    pub keys: Vec<String>,
    /// Neighbours: what is before and after this one (empty at the ends).
    pub prev: String,
    pub next: String,
    /// New / In Progress / Watched for this item (drawn as an icon and word in its colour).
    pub mark: crate::status::CardStatus,
    /// The picture is a portrait poster (2:3), not a square cover: it is drawn tall.
    pub portrait: bool,
    /// A scrolling banner of posters (the Movies Discover page): the card is drawn as that page instead of the usual layout.
    pub banner: Option<Banner>,
}

/// One poster on a [`Banner`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BannerTile {
    pub title: String,
    pub subtitle: String,
    pub art_url: Option<String>,
    /// "Downloading 42%", "Requested", or empty.
    pub badge: String,
}

/// A row of posters that drifts by itself until a tile is focused.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Banner {
    pub tiles: Vec<BannerTile>,
    /// The tile with the cursor; `None` lets the banner scroll.
    pub focus: Option<usize>,
}

/// One tile on a hosted shelf.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShelfCard {
    pub title: String,
    pub subtitle: String,
    pub art_url: Option<String>,
    /// What OK should play or open (`play:music:…` is applied by the screen, not the host).
    pub play: Option<String>,
    /// New / In Progress / Watched, drawn as a badge, a bar and (for Watched) dimmed art.
    pub status: crate::status::CardStatus,
    /// A count drawn in the poster's top-right corner (a show's unwatched episodes).
    pub badge: Option<String>,
    /// One line of facts beside a poster ("2024 \u{b7} Drama, Crime \u{b7} 8.1") and a short synopsis; only the poster-shaped shelves draw them.
    pub facts: String,
    pub blurb: String,
}

/// A horizontal row of cards. `focus` is the card index when this row holds the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shelf {
    pub title: String,
    pub cards: Vec<ShelfCard>,
    pub focus: Option<usize>,
}

/// How long the "press Back again" prompt stays armed.
pub const LEAVE_PROMPT_MS: u64 = 3000;

/// The screen stack. Back goes up one level; at the root it asks once, then leaves Lean Back (Q13).
pub struct Navigator {
    stack: Vec<Box<dyn Screen>>,
    leave_armed_at: Option<u64>,
}

impl Navigator {
    pub fn new(root: Box<dyn Screen>) -> Self {
        Self { stack: vec![root], leave_armed_at: None }
    }

    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    pub fn top(&self) -> &dyn Screen {
        self.stack.last().expect("navigator always has a root").as_ref()
    }

    /// The top screen's key override, if any (see [`Screen::override_key`]).
    pub fn override_key(&self, key_name: &str) -> Option<Option<Action>> {
        self.top().override_key(key_name)
    }

    pub fn top_mut(&mut self) -> &mut dyn Screen {
        self.stack.last_mut().expect("navigator always has a root").as_mut()
    }

    /// Drive the top screen's timers. A screen asking to `Pop` is honoured like Back.
    pub fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
        let effects = self.top_mut().tick(now_ms);
        self.apply_pop(effects)
    }

    /// A screen may return `Effect::Pop` from `handle`/`tick` to close itself (e.g. an options
    /// panel after a choice). The root is never popped.
    fn apply_pop(&mut self, effects: Vec<Effect>) -> Vec<Effect> {
        if self.stack.len() > 1 && effects.contains(&Effect::Pop) {
            self.stack.pop();
            self.leave_armed_at = None;
        }
        effects
    }

    pub fn routes(&self) -> Vec<Route> {
        self.stack.iter().map(|s| s.route()).collect()
    }

    pub fn push(&mut self, screen: Box<dyn Screen>) {
        self.leave_armed_at = None;
        self.stack.push(screen);
    }

    /// Replace the top screen (never the root away from existing).
    pub fn replace(&mut self, screen: Box<dyn Screen>) {
        self.leave_armed_at = None;
        self.stack.pop();
        if self.stack.is_empty() {
            self.stack.push(screen);
        } else {
            self.stack.push(screen);
        }
    }

    /// Close the top screen (never the root). True when one was closed.
    pub fn pop(&mut self) -> bool {
        if self.stack.len() > 1 {
            self.stack.pop();
            self.leave_armed_at = None;
            true
        } else {
            false
        }
    }

    /// Keep the first `len` screens (at least the root); the rest are closed.
    pub fn truncate_to(&mut self, len: usize) {
        self.stack.truncate(len.max(1));
        self.leave_armed_at = None;
    }

    pub fn pop_to_root(&mut self) {
        self.stack.truncate(1);
    }

    /// Send an action in. Back and Home are handled here; everything else goes to the top screen.
    /// Effects that name a new route (`Push`/`Replace`) are returned for the host to build.
    pub fn dispatch(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        // Any non-Back key disarms the leave prompt.
        if action != Action::Back {
            self.leave_armed_at = None;
        }
        match action {
            Action::Home => {
                if self.stack.len() > 1 {
                    self.pop_to_root();
                    return vec![Effect::Pop];
                }
                self.stack.last_mut().map(|s| s.handle(action, now_ms)).unwrap_or_default()
            }
            Action::Back => {
                let top_wants = self.stack.last().map(|s| s.captures_back()).unwrap_or(false);
                if top_wants {
                    // The screen takes Back itself; if its answer is to close, close it (like any other key).
                    let effects = self.stack.last_mut().map(|s| s.handle(action, now_ms)).unwrap_or_default();
                    return self.apply_pop(effects);
                }
                if self.stack.len() > 1 {
                    self.stack.pop();
                    self.leave_armed_at = None;
                    return vec![Effect::Pop];
                }
                match self.leave_armed_at {
                    Some(t) if now_ms.saturating_sub(t) <= LEAVE_PROMPT_MS => {
                        self.leave_armed_at = None;
                        vec![Effect::LeaveLeanBack]
                    }
                    _ => {
                        self.leave_armed_at = Some(now_ms);
                        vec![Effect::AskLeave]
                    }
                }
            }
            other => {
                let effects = self.stack.last_mut().map(|s| s.handle(other, now_ms)).unwrap_or_default();
                self.apply_pop(effects)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::GridScreen;

    fn nav() -> Navigator {
        Navigator::new(Box::new(GridScreen::new(Route::Home, &[3, 3])))
    }

    #[test]
    fn back_at_root_asks_then_leaves_and_the_leave_prompt_expires_and_any_other_key_disarms_the_prompt() {
        // Merged from `back_at_root_asks_then_leaves_and_the_leave_prompt_expires` and `any_other_key_disarms_the_prompt`; each runs in its own closure.
        (|| {
        // Merged from `back_at_root_asks_then_leaves` and `the_leave_prompt_expires`; each runs in its own closure.
        (|| {
        let mut n = nav();
        assert_eq!(n.dispatch(Action::Back, 1000), vec![Effect::AskLeave]);
        assert_eq!(n.dispatch(Action::Back, 2000), vec![Effect::LeaveLeanBack]);
    })();
        (|| {
        let mut n = nav();
        n.dispatch(Action::Back, 1000);
        assert_eq!(n.dispatch(Action::Back, 1000 + LEAVE_PROMPT_MS + 1), vec![Effect::AskLeave], "too late: asks again");
    })();
    })();
        (|| {
        let mut n = nav();
        n.dispatch(Action::Back, 1000);
        n.dispatch(Action::Right, 1100);
        assert_eq!(n.dispatch(Action::Back, 1200), vec![Effect::AskLeave]);
    })();
    }

    struct Closer;
    impl Screen for Closer {
        fn route(&self) -> Route {
            Route::Options
        }
        fn handle(&mut self, a: Action, _t: u64) -> Vec<Effect> {
            if a == Action::Ok { vec![Effect::Custom("chose".into()), Effect::Pop] } else { vec![] }
        }
        fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
            if now_ms >= 5000 { vec![Effect::Pop] } else { vec![] }
        }
    }

    #[test]
    fn a_screen_that_captures_back_can_still_close_itself_with_pop() {
        struct Closer;
        impl Screen for Closer {
            fn route(&self) -> Route {
                Route::Other("closer".into())
            }
            fn handle(&mut self, _a: Action, _now: u64) -> Vec<Effect> {
                vec![Effect::Pop]
            }
            fn captures_back(&self) -> bool {
                true
            }
        }
        let mut n = nav();
        n.push(Box::new(Closer));
        assert_eq!(n.depth(), 2);
        n.dispatch(Action::Back, 0);
        assert_eq!(n.depth(), 1, "Pop from a Back-capturing screen closes it");
    }

    #[test]
    fn a_screen_can_pop_itself_and_the_root_is_never_popped_by_a_screen_and_back_pops_one_level_and_home_pops_to_root() {
        // Merged from `a_screen_can_pop_itself_and_the_root_is_never_popped_by_a_screen` and `back_pops_one_level_and_home_pops_to_root`; each runs in its own closure.
        (|| {
        // Merged from `a_screen_can_pop_itself` and `the_root_is_never_popped_by_a_screen`; each runs in its own closure.
        (|| {
        let mut n = nav();
        n.push(Box::new(Closer));
        let e = n.dispatch(Action::Ok, 0);
        assert!(e.contains(&Effect::Custom("chose".into())));
        assert_eq!(n.depth(), 1, "the options screen closed itself");
        n.push(Box::new(Closer));
        assert!(n.tick(100).is_empty());
        assert_eq!(n.depth(), 2);
        n.tick(5000);
        assert_eq!(n.depth(), 1, "tick can close a screen too");
    })();
        (|| {
        let mut n = Navigator::new(Box::new(Closer));
        n.dispatch(Action::Ok, 0);
        assert_eq!(n.depth(), 1);
    })();
    })();
        (|| {
        let mut n = nav();
        n.push(Box::new(GridScreen::new(Route::Movies, &[2])));
        n.push(Box::new(GridScreen::new(Route::Other("detail".into()), &[1])));
        assert_eq!(n.depth(), 3);
        assert_eq!(n.dispatch(Action::Back, 0), vec![Effect::Pop]);
        assert_eq!(n.depth(), 2);
        n.push(Box::new(GridScreen::new(Route::Other("detail".into()), &[1])));
        assert_eq!(n.dispatch(Action::Home, 0), vec![Effect::Pop]);
        assert_eq!(n.depth(), 1);
        assert_eq!(n.top().route(), Route::Home);
    })();
    }
}
