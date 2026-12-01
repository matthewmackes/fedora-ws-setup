//! Idle behaviour (W843) and "Still watching?" (W844).

/// Overlays fade after this much quiet while playing.
pub const FADE_AFTER_MS: u64 = 5_000;
/// On menus, return to the fanart screensaver after this long (Q33).
pub const SCREENSAVER_AFTER_MS: u64 = 10 * 60 * 1000;

/// User-chosen delay in minutes (0 = use the default / environment, u64::MAX = never). Set from the options menu.
static SAVER_MINUTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn set_screensaver_minutes(m: u64) {
    SAVER_MINUTES.store(m, std::sync::atomic::Ordering::Relaxed);
}

/// The next delay in the cycle 10 -> 30 -> 60 -> off -> 5 -> 10 (minutes; `u64::MAX` = off).
pub fn next_saver_minutes(cur: u64) -> u64 {
    match cur {
        0 | 10 => 30,
        30 => 60,
        60 => u64::MAX,
        u64::MAX => 5,
        _ => 10,
    }
}

pub fn saver_label(m: u64) -> String {
    match m {
        0 => "10 minutes".into(),
        u64::MAX => "off".into(),
        n => format!("{n} minutes"),
    }
}

/// How long the screen must be quiet before the screensaver (ambient mode) starts: the chosen delay, else 10 minutes or
/// `NV_SCREENSAVER_SECS` seconds when that is set (never under 5 seconds); `u64::MAX` when switched off.
pub fn screensaver_after_ms() -> u64 {
    match SAVER_MINUTES.load(std::sync::atomic::Ordering::Relaxed) {
        0 => {}
        u64::MAX => return u64::MAX,
        m => return m * 60_000,
    }
    std::env::var("NV_SCREENSAVER_SECS").ok().and_then(|v| v.trim().parse::<u64>().ok()).map(|s| s.max(5) * 1000).unwrap_or(SCREENSAVER_AFTER_MS)
}
/// Unattended playback this long triggers the prompt (Q34, W844).
pub const STILL_WATCHING_AFTER_MS: u64 = 3 * 60 * 60 * 1000;
/// The countdown on the prompt.
pub const STILL_WATCHING_COUNTDOWN_MS: u64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleState {
    Active,
    /// Playback overlays and the focus ring are hidden.
    Faded,
    Screensaver,
}

#[derive(Debug)]
pub struct Idle {
    last_input_ms: u64,
    playing: bool,
    /// The first key after a fade or screensaver only wakes the UI (it must not also act).
    woke_by_last: bool,
}

impl Idle {
    pub fn new(now_ms: u64) -> Self {
        Self { last_input_ms: now_ms, playing: false, woke_by_last: false }
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    pub fn state(&self, now_ms: u64) -> IdleState {
        let quiet = now_ms.saturating_sub(self.last_input_ms);
        if self.playing {
            if quiet >= FADE_AFTER_MS {
                IdleState::Faded
            } else {
                IdleState::Active
            }
        } else if quiet >= screensaver_after_ms() {
            IdleState::Screensaver
        } else {
            IdleState::Active
        }
    }

    /// Record a key. Returns true if the key should be acted on; false if it only woke the UI from
    /// the screensaver (a faded playback overlay still acts on the first key, as pausing should).
    pub fn input(&mut self, now_ms: u64) -> bool {
        let was = self.state(now_ms);
        self.last_input_ms = now_ms;
        self.woke_by_last = was == IdleState::Screensaver;
        !self.woke_by_last
    }

    /// True once playback has been unattended long enough to ask "Still watching?".
    pub fn should_ask_still_watching(&self, now_ms: u64) -> bool {
        self.playing && now_ms.saturating_sub(self.last_input_ms) >= STILL_WATCHING_AFTER_MS
    }
}

/// The "Still watching?" prompt countdown.
#[derive(Debug)]
pub struct StillWatching {
    started_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StillWatchingResult {
    Waiting { seconds_left: u64 },
    /// Nobody answered: pause (on-demand) or stop (live, to save bandwidth).
    TimedOut,
}

impl StillWatching {
    pub fn start(now_ms: u64) -> Self {
        Self { started_ms: now_ms }
    }

    pub fn poll(&self, now_ms: u64) -> StillWatchingResult {
        let elapsed = now_ms.saturating_sub(self.started_ms);
        if elapsed >= STILL_WATCHING_COUNTDOWN_MS {
            StillWatchingResult::TimedOut
        } else {
            StillWatchingResult::Waiting { seconds_left: (STILL_WATCHING_COUNTDOWN_MS - elapsed).div_ceil(1000) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_overlays_fade_after_five_seconds_and_menu_and_the_first_key_after_the_screensaver_only_wakes_and() {
        // Merged from `playback_overlays_fade_after_five_seconds_and_menus_go_to_the_screensaver_after_ten_minutes` and `the_first_key_after_the_screensaver_only_wakes_and_still_watching_needs_three_unattended_hours_of_playback`; each runs in its own closure.
        (|| {
        // Merged from `playback_overlays_fade_after_five_seconds` and `menus_go_to_the_screensaver_after_ten_minutes`; each runs in its own closure.
        (|| {
        let mut i = Idle::new(0);
        i.set_playing(true);
        assert_eq!(i.state(4_999), IdleState::Active);
        assert_eq!(i.state(5_000), IdleState::Faded);
        assert!(i.input(6_000), "a faded overlay still acts on the first key");
        assert_eq!(i.state(6_001), IdleState::Active);
    })();
        (|| {
        let i = Idle::new(0);
        assert_eq!(i.state(SCREENSAVER_AFTER_MS - 1), IdleState::Active);
        assert_eq!(i.state(SCREENSAVER_AFTER_MS), IdleState::Screensaver);
    })();
    })();
        (|| {
        // Merged from `the_first_key_after_the_screensaver_only_wakes` and `still_watching_needs_three_unattended_hours_of_playback`; each runs in its own closure.
        (|| {
        let mut i = Idle::new(0);
        assert!(!i.input(SCREENSAVER_AFTER_MS + 5), "wake only");
        assert!(i.input(SCREENSAVER_AFTER_MS + 10), "the next key acts");
    })();
        (|| {
        let mut i = Idle::new(0);
        assert!(!i.should_ask_still_watching(STILL_WATCHING_AFTER_MS), "not playing: no prompt");
        i.set_playing(true);
        assert!(!i.should_ask_still_watching(STILL_WATCHING_AFTER_MS - 1));
        assert!(i.should_ask_still_watching(STILL_WATCHING_AFTER_MS));
        i.input(STILL_WATCHING_AFTER_MS);
        assert!(!i.should_ask_still_watching(STILL_WATCHING_AFTER_MS + 1), "any key resets it");
    })();
    })();
    }

    #[test]
    fn the_countdown_runs_down_then_times_out() {
        let s = StillWatching::start(1000);
        assert_eq!(s.poll(1000), StillWatchingResult::Waiting { seconds_left: 60 });
        assert_eq!(s.poll(31_000), StillWatchingResult::Waiting { seconds_left: 30 });
        assert_eq!(s.poll(61_000), StillWatchingResult::TimedOut);
    }

    #[test]
    fn the_delay_cycles_through_the_choices_and_off_never_starts_the_screensaver() {
        assert_eq!(next_saver_minutes(0), 30);
        let mut m = 10;
        let mut seen = vec![];
        for _ in 0..5 {
            m = next_saver_minutes(m);
            seen.push(m);
        }
        assert_eq!(seen, [30, 60, u64::MAX, 5, 10]);
        assert_eq!((saver_label(0), saver_label(u64::MAX), saver_label(30)), ("10 minutes".into(), "off".into(), "30 minutes".into()));
    }
}
