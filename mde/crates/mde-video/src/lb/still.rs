//! W844: "Still watching?". After three hours with no key while a video plays, ask; if nobody answers in 60 s,
//! pause an on-demand video or stop a live channel (a stopped stream stops using the connection). Pure state
//! machine over `leanback::idle`; the view lives in `ui/lb.rs`.

use leanback::idle::{Idle, StillWatching, StillWatchingResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StillAction {
    /// Nothing to do.
    None,
    /// Show (or refresh) the prompt with this many seconds left.
    Show(u64),
    /// A key arrived: take the prompt away.
    Dismiss,
    /// Nobody answered, on-demand video: pause.
    Pause,
    /// Nobody answered, live channel: stop.
    Stop,
}

pub struct StillGuard {
    idle: Idle,
    asking: Option<StillWatching>,
}

impl StillGuard {
    pub fn new(now_ms: u64) -> Self {
        Self { idle: Idle::new(now_ms), asking: None }
    }

    /// Any key from any source. Returns `Dismiss` when it answered the prompt.
    pub fn input(&mut self, now_ms: u64) -> StillAction {
        self.idle.input(now_ms);
        if self.asking.take().is_some() {
            StillAction::Dismiss
        } else {
            StillAction::None
        }
    }

    /// Call every tick with whether a video is playing (not paused) and whether it is a live channel.
    pub fn tick(&mut self, now_ms: u64, playing: bool, live: bool) -> StillAction {
        self.idle.set_playing(playing);
        if !playing {
            // Paused, stopped or in a menu: nothing to ask about, and a half-asked prompt is withdrawn.
            return if self.asking.take().is_some() { StillAction::Dismiss } else { StillAction::None };
        }
        match &self.asking {
            None => {
                if self.idle.should_ask_still_watching(now_ms) {
                    let s = StillWatching::start(now_ms);
                    let left = match s.poll(now_ms) {
                        StillWatchingResult::Waiting { seconds_left } => seconds_left,
                        StillWatchingResult::TimedOut => 0,
                    };
                    self.asking = Some(s);
                    StillAction::Show(left)
                } else {
                    StillAction::None
                }
            }
            Some(s) => match s.poll(now_ms) {
                StillWatchingResult::Waiting { seconds_left } => StillAction::Show(seconds_left),
                StillWatchingResult::TimedOut => {
                    self.asking = None;
                    // Do not ask again at once: count three more hours from now.
                    self.idle.input(now_ms);
                    if live { StillAction::Stop } else { StillAction::Pause }
                }
            },
        }
    }

    /// True while menus have been left alone long enough for the screensaver (10 min, not while playing).
    pub fn screensaver(&self, now_ms: u64) -> bool {
        self.idle.state(now_ms) == leanback::idle::IdleState::Screensaver
    }

    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: u64 = 3 * 60 * 60 * 1000;

    #[test]
    fn it_asks_after_three_hours_of_playback_with_no_key_and_a_key_answers_it_and_restarts_the_three_hours() {
        // Merged from `it_asks_after_three_hours_of_playback_with_no_key` and `a_key_answers_it_and_restarts_the_three_hours`; each runs in its own closure.
        (|| {
        let mut g = StillGuard::new(0);
        assert_eq!(g.tick(H - 1, true, false), StillAction::None);
        assert_eq!(g.tick(H, true, false), StillAction::Show(60));
        assert!(g.is_asking());
        assert_eq!(g.tick(H + 10_000, true, false), StillAction::Show(50));
    })();
        (|| {
        let mut g = StillGuard::new(0);
        g.tick(H, true, false);
        assert_eq!(g.input(H + 5_000), StillAction::Dismiss);
        assert_eq!(g.tick(H + 5_001, true, false), StillAction::None);
        assert_eq!(g.tick(H + 5_000 + H - 1, true, false), StillAction::None);
        assert!(matches!(g.tick(H + 5_000 + H, true, false), StillAction::Show(_)));
    })();
    }

    #[test]
    fn an_unanswered_prompt_pauses_a_video_and_stops_a_li_and_the_screensaver_comes_after_ten_minutes_in_menus_o() {
        // Merged from `an_unanswered_prompt_pauses_a_video_and_stops_a_live_channel` and `the_screensaver_comes_after_ten_minutes_in_menus_only`; each runs in its own closure.
        (|| {
        for (live, want) in [(false, StillAction::Pause), (true, StillAction::Stop)] {
            let mut g = StillGuard::new(0);
            g.tick(H, true, live);
            assert_eq!(g.tick(H + 59_999, true, live), StillAction::Show(1));
            assert_eq!(g.tick(H + 60_000, true, live), want);
            assert!(!g.is_asking());
            assert_eq!(g.tick(H + 60_001, true, live), StillAction::None, "it does not ask again straight away");
        }
    })();
        (|| {
        let mut g = StillGuard::new(0);
        g.tick(1000, false, false);
        assert!(!g.screensaver(10 * 60 * 1000 - 1));
        assert!(g.screensaver(10 * 60 * 1000));
        g.input(10 * 60 * 1000 + 1);
        assert!(!g.screensaver(10 * 60 * 1000 + 2), "a key ends it");
        g.tick(10 * 60 * 1000 + 3, true, false);
        assert!(!g.screensaver(30 * 60 * 1000), "never over a playing video");
    })();
    }

    #[test]
    fn a_paused_video_is_never_asked_about_and_pausing_while_asked_withdraws_the_prompt() {
        // Merged from `a_paused_video_is_never_asked_about` and `pausing_while_asked_withdraws_the_prompt`; each runs in its own closure.
        (|| {
        let mut g = StillGuard::new(0);
        assert_eq!(g.tick(H * 2, false, false), StillAction::None);
        assert!(!g.is_asking());
    })();
        (|| {
        let mut g = StillGuard::new(0);
        g.tick(H, true, false);
        assert_eq!(g.tick(H + 1000, false, false), StillAction::Dismiss, "the viewer paused with the remote's own key");
        assert!(!g.is_asking());
    })();
    }
}
