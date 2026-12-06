//! The buffering screen: a full-screen black cover with animated bars that appears the moment playback is
//! waiting on the network, says what step it is on, counts down to giving up, and fades away when playback
//! resumes. This is the model: timing, steps and texts, with no GTK, so every rule is tested headless.
//!
//! Decisions (asked of the user):
//! * appears at once on any wait; fades in over 250 ms, stays at least 600 ms, fades out over 400 ms;
//! * steps are named, not numbered: Reaching Source, Capturing Buffer, Starting Playback (and Reconnecting);
//! * after 12 s of one wait it gives up and goes back to the previous channel (or screen);
//! * the sound fades with the picture;
//! * Back cancels, OK retries now, Channel up/down switches away, Info shows the details.

pub const FADE_IN_MS: f64 = 250.0;
pub const HOLD_MIN_MS: f64 = 600.0;
pub const FADE_OUT_MS: f64 = 400.0;
pub const TIMEOUT_MS: u64 = 12_000;
/// A stream that was already playing and lost its connection is given much longer before the viewer is sent back: a network blip is
/// not a dead channel, and buffering is better than a drop out.
pub const PATIENT_TIMEOUT_MS: u64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    ReachingSource,
    CapturingBuffer,
    StartingPlayback,
    Reconnecting,
}

impl Step {
    pub fn label(self) -> &'static str {
        match self {
            Step::ReachingSource => "Reaching Source",
            Step::CapturingBuffer => "Capturing Buffer",
            Step::StartingPlayback => "Starting Playback",
            Step::Reconnecting => "Reconnecting",
        }
    }
}

/// What the player knows right now.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Signals {
    /// A reconnect is under way: (this attempt, most attempts).
    pub reconnect: Option<(u32, u32)>,
    /// The pipeline reached PAUSED (the source answered and was parsed).
    pub prerolled: bool,
    /// Playback has run at least once.
    pub started: bool,
    /// Seconds buffered ahead, when known.
    pub buffered: Option<f64>,
    /// The picture is frozen or the player is refilling its buffer.
    pub stalled: bool,
}

/// Which step to show.
pub fn pick_step(s: &Signals) -> Step {
    if s.reconnect.is_some() {
        return Step::Reconnecting;
    }
    if !s.prerolled {
        return Step::ReachingSource;
    }
    if s.stalled || s.started {
        return Step::CapturingBuffer;
    }
    // Source answered, nothing has played yet: filling, then starting.
    match s.buffered {
        Some(b) if b >= 1.0 => Step::StartingPlayback,
        _ => Step::CapturingBuffer,
    }
}

/// The line under the step name: what is happening, in plain words.
pub fn detail(step: Step, host: &str, buffered: Option<f64>, goal: Option<u32>, reconnect: Option<(u32, u32)>) -> String {
    match step {
        Step::ReachingSource => if host.is_empty() { "Contacting the source".into() } else { format!("Contacting {host}") },
        Step::CapturingBuffer => match (buffered, goal) {
            (Some(b), Some(g)) => format!("Filling the buffer: {b:.0} of {g} seconds"),
            (Some(b), None) => format!("Filling the buffer: {b:.0} seconds"),
            _ => "Filling the buffer".into(),
        },
        Step::StartingPlayback => "The picture is about to start".into(),
        Step::Reconnecting => match reconnect {
            Some((n, m)) => format!("The connection dropped: attempt {n} of {m}"),
            None => "The connection dropped".into(),
        },
    }
}

#[derive(Debug, Clone, Default)]
pub struct BufferScreen {
    /// Reduce motion: no fades (the cover and the sound change at once).
    pub reduce_motion: bool,
    /// 0 = invisible, 1 = fully shown.
    level: f64,
    last_ms: Option<u64>,
    /// When the wait began (the 12 s run from here).
    wait_since: Option<u64>,
    /// When the screen reached full opacity (the minimum hold runs from here).
    full_since: Option<u64>,
    waiting: bool,
    timeout_fired: bool,
    /// Set by `cancel`: the caller is leaving; fade out regardless of the wait.
    cancelled: bool,
    pub step: Option<Step>,
    /// The highest buffer percentage seen in this wait: a wait that is still filling is not given up on.
    best_pct: i32,
    /// The stream was playing before it stalled (a reconnect): the longer patience applies.
    patient: bool,
}

impl BufferScreen {
    pub fn set_patient(&mut self, patient: bool) {
        self.patient = patient;
    }

    fn timeout_ms(&self) -> u64 {
        if self.patient {
            PATIENT_TIMEOUT_MS
        } else {
            TIMEOUT_MS
        }
    }

    /// Advance to `now_ms`. `waiting` says whether playback is waiting right now.
    pub fn update(&mut self, now_ms: u64, waiting: bool, step: Step) {
        let dt = self.last_ms.map(|l| now_ms.saturating_sub(l) as f64).unwrap_or(0.0);
        // With reduced motion a single frame is a whole fade.
        let dt = if self.reduce_motion { dt.max(1.0).max(FADE_IN_MS.max(FADE_OUT_MS)) } else { dt };
        self.last_ms = Some(now_ms);
        self.step = Some(step);
        let raw_waiting = waiting;
        let waiting = waiting && !self.cancelled;
        if waiting && !self.waiting && self.level <= 0.0 {
            // A new wait: the countdown starts now. (A wait that resumes while the screen is still fading out keeps
            // the old countdown, so flapping cannot postpone the give-up forever.)
            self.wait_since = Some(now_ms);
            self.timeout_fired = false;
            self.best_pct = 0;
        }
        if waiting && self.wait_since.is_none() {
            self.wait_since = Some(now_ms);
        }
        self.waiting = waiting;

        if waiting {
            self.level = (self.level + dt / FADE_IN_MS).min(1.0);
            if self.level >= 1.0 && self.full_since.is_none() {
                self.full_since = Some(now_ms);
            }
        } else {
            let held = self.full_since.map(|f| now_ms.saturating_sub(f) as f64 >= HOLD_MIN_MS).unwrap_or(true);
            if held || self.level < 1.0 {
                self.level = (self.level - dt / FADE_OUT_MS).max(0.0);
                if self.level < 1.0 {
                    self.full_since = None;
                }
            }
            if self.level <= 0.0 {
                self.wait_since = None;
                // A cancel holds until the player itself stops waiting (it has been told to go back).
                if !raw_waiting {
                    self.cancelled = false;
                }
            }
        }
    }

    pub fn opacity(&self) -> f64 {
        // Ease so the fades start and end gently.
        let l = self.level.clamp(0.0, 1.0);
        l * l * (3.0 - 2.0 * l)
    }

    /// The screen covers the picture (clicks and keys are for it).
    pub fn is_active(&self) -> bool {
        self.level > 0.02
    }

    /// Volume factor: the sound goes down as the screen comes up.
    pub fn audio_gain(&self) -> f64 {
        1.0 - self.opacity()
    }

    pub fn waiting(&self) -> bool {
        self.waiting
    }

    /// Seconds left before giving up, while a wait is going on.
    pub fn countdown_secs(&self, now_ms: u64) -> Option<u64> {
        if !self.waiting {
            return None;
        }
        let since = self.wait_since?;
        let left = self.timeout_ms().saturating_sub(now_ms.saturating_sub(since));
        Some(left.div_ceil(1000))
    }

    /// True exactly once per wait, when the 12 s are used up.
    pub fn take_timeout(&mut self, now_ms: u64) -> bool {
        if self.waiting && !self.timeout_fired && self.wait_since.is_some_and(|s| now_ms.saturating_sub(s) >= self.timeout_ms()) {
            self.timeout_fired = true;
            return true;
        }
        false
    }

    /// The buffer is at `pct` percent. While it keeps rising the wait is making headway, so the give-up countdown starts over:
    /// buffering is better than dropping out (a film from a slow link fills in its own time; only a stalled one is given up on).
    pub fn note_progress(&mut self, pct: i32, now_ms: u64) {
        if self.waiting && pct > self.best_pct {
            self.best_pct = pct;
            self.wait_since = Some(now_ms);
            self.timeout_fired = false;
        }
    }

    /// OK: try again now. The countdown starts over.
    pub fn retry(&mut self, now_ms: u64) {
        self.wait_since = Some(now_ms);
        self.timeout_fired = false;
    }

    /// Back: the caller is going back; fade out and forget the wait.
    pub fn cancel(&mut self) {
        self.cancelled = true;
        self.waiting = false;
        self.timeout_fired = true;
        self.full_since = None; // leaving: no minimum hold
    }
}

/// What to do when the countdown ends or the viewer presses Back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GiveUp {
    /// Tune this channel again (the one watched before) and say why.
    PreviousChannel(String),
    /// Leave the player (no earlier channel, or on-demand video).
    LeavePlayer,
}

pub fn give_up_action(is_live_channel: bool, previous_channel: Option<&str>) -> GiveUp {
    match (is_live_channel, previous_channel) {
        (true, Some(p)) => GiveUp::PreviousChannel(p.to_string()),
        _ => GiveUp::LeavePlayer,
    }
}

/// "Returning to Movies 24/7 in 9 s" / "Going back in 9 s".
pub fn countdown_text(secs: u64, back_to: Option<&str>) -> String {
    match back_to {
        Some(n) => format!("Returning to {n} in {secs} s"),
        None => format!("Going back in {secs} s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(b: &mut BufferScreen, from: u64, to: u64, waiting: bool) {
        let mut t = from;
        while t <= to {
            b.update(t, waiting, Step::CapturingBuffer);
            t += 16;
        }
    }

    #[test]
    fn it_appears_at_once_and_fades_in_over_250_ms_and_reduced_motion_cuts_instead_of_fading_but_keeps_the_hold() {
        // Merged from `it_appears_at_once_and_fades_in_over_250_ms` and `reduced_motion_cuts_instead_of_fading_but_keeps_the_hold`; each runs in its own closure.
        (|| {
        let mut b = BufferScreen::default();
        b.update(0, true, Step::ReachingSource);
        assert!(!b.is_active(), "nothing yet at t=0");
        run(&mut b, 16, 128, true);
        let half = b.opacity();
        assert!(half > 0.2 && half < 0.8, "halfway through the fade: {half}");
        run(&mut b, 144, 300, true);
        assert_eq!(b.opacity(), 1.0);
        assert!(b.is_active());
    })();
        (|| {
        let mut b = BufferScreen { reduce_motion: true, ..Default::default() };
        b.update(0, true, Step::ReachingSource);
        b.update(16, true, Step::ReachingSource);
        assert_eq!(b.opacity(), 1.0, "in at once");
        b.update(32, false, Step::ReachingSource);
        assert_eq!(b.opacity(), 1.0, "the minimum hold still applies, so it does not flash");
        b.update(700, false, Step::ReachingSource);
        assert_eq!(b.opacity(), 0.0, "out at once after the hold");
    })();
    }

    #[test]
    fn it_stays_at_least_600_ms_even_if_the_wait_ends_at__and_a_very_short_wait_never_shows_a_half_faded_flash_t() {
        // Merged from `it_stays_at_least_600_ms_even_if_the_wait_ends_at_once` and `a_very_short_wait_never_shows_a_half_faded_flash_that_sticks`; each runs in its own closure.
        (|| {
        let mut b = BufferScreen::default();
        run(&mut b, 0, 260, true); // fully in at ~250
        let full = b.full_since.unwrap();
        // the wait ends right away
        b.update(full + 16, false, Step::CapturingBuffer);
        b.update(full + 300, false, Step::CapturingBuffer);
        assert_eq!(b.opacity(), 1.0, "still held at 300 ms after full");
        b.update(full + 590, false, Step::CapturingBuffer);
        assert_eq!(b.opacity(), 1.0, "still held at 590 ms");
        run(&mut b, full + 600, full + 600 + 420, false);
        assert_eq!(b.opacity(), 0.0, "gone after the 400 ms fade");
        assert!(!b.is_active());
    })();
        (|| {
        let mut b = BufferScreen::default();
        run(&mut b, 0, 100, true); // only 100 ms in: partly faded in
        let mid = b.opacity();
        assert!(mid > 0.0 && mid < 1.0);
        run(&mut b, 116, 900, false);
        assert_eq!(b.opacity(), 0.0, "it fades back out, nothing stays on screen");
    })();
    }

    #[test]
    fn the_fade_out_takes_400_ms_and_audio_goes_down_with_the_picture_and_comes_back() {
        // Merged from `the_fade_out_takes_400_ms` and `audio_goes_down_with_the_picture_and_comes_back`; each runs in its own closure.
        (|| {
        let mut b = BufferScreen::default();
        run(&mut b, 0, 1500, true);
        assert_eq!(b.opacity(), 1.0);
        b.update(1500, false, Step::CapturingBuffer);
        run(&mut b, 1516, 1700, false);
        let o = b.opacity();
        assert!(o > 0.1 && o < 0.9, "partway out at ~200 ms: {o}");
        run(&mut b, 1716, 1950, false);
        assert_eq!(b.opacity(), 0.0);
    })();
        (|| {
        let mut b = BufferScreen::default();
        assert_eq!(b.audio_gain(), 1.0);
        run(&mut b, 0, 400, true);
        assert_eq!(b.audio_gain(), 0.0);
        run(&mut b, 416, 2000, false);
        assert_eq!(b.audio_gain(), 1.0);
    })();
    }

    #[test]
    fn the_countdown_runs_from_the_start_of_the_wait_and_gives_up_once_at_12_s_and_ok_restarts_the_countdown() {
        // Merged from `the_countdown_runs_from_the_start_of_the_wait_and_gives_up_once_at_12_s` and `ok_restarts_the_countdown`; each runs in its own closure.
        (|| {
        let mut b = BufferScreen::default();
        b.update(1000, true, Step::ReachingSource);
        assert_eq!(b.countdown_secs(1000), Some(12));
        assert_eq!(b.countdown_secs(4500), Some(9));
        assert_eq!(b.countdown_secs(12_999), Some(1));
        b.update(12_999, true, Step::ReachingSource);
        assert!(!b.take_timeout(12_999));
        b.update(13_000, true, Step::ReachingSource);
        assert!(b.take_timeout(13_000));
        assert!(!b.take_timeout(13_500), "fires once per wait");
    })();
        (|| {
        let mut b = BufferScreen::default();
        b.update(0, true, Step::ReachingSource);
        b.update(9000, true, Step::ReachingSource);
        b.retry(9000);
        assert_eq!(b.countdown_secs(9000), Some(12));
        b.update(20_000, true, Step::ReachingSource);
        assert!(!b.take_timeout(20_000), "11 s since the retry");
        b.update(21_100, true, Step::ReachingSource);
        assert!(b.take_timeout(21_100));
    })();
    }

    #[test]
    fn a_stream_that_was_already_playing_is_given_a_minute_not_twelve_seconds() {
        let mut b = BufferScreen::default();
        b.set_patient(true);
        b.update(1000, true, Step::CapturingBuffer);
        assert_eq!(b.countdown_secs(1000), Some(60));
        b.update(14_000, true, Step::CapturingBuffer);
        assert!(!b.take_timeout(14_000), "past twelve seconds, still waiting");
        b.update(61_100, true, Step::CapturingBuffer);
        assert!(b.take_timeout(61_100), "a minute with nothing");
        let mut fresh = BufferScreen::default();
        fresh.update(1000, true, Step::CapturingBuffer);
        assert_eq!(fresh.countdown_secs(1000), Some(12), "a new load keeps the short patience");
    }

    #[test]
    fn a_wait_that_is_still_filling_is_not_given_up_on_but_a_stalled_one_is() {
        let mut b = BufferScreen::default();
        b.update(1000, true, Step::CapturingBuffer);
        b.note_progress(10, 1000);
        assert_eq!(b.countdown_secs(1000), Some(12));
        // The buffer keeps rising every few seconds: the countdown keeps starting over.
        for (t, pct) in [(8000, 20), (16_000, 35), (24_000, 50)] {
            b.update(t, true, Step::CapturingBuffer);
            assert!(!b.take_timeout(t), "still filling at {t}");
            b.note_progress(pct, t);
        }
        // It stops rising: the 12 s run out.
        b.update(35_999, true, Step::CapturingBuffer);
        assert!(!b.take_timeout(35_999));
        b.update(36_100, true, Step::CapturingBuffer);
        assert!(b.take_timeout(36_100), "stalled for 12 s");
        assert!(!b.take_timeout(36_200), "once");
    }

    #[test]
    fn flapping_does_not_postpone_the_give_up_and_a_new_wait_after_the_screen_left_gets_a_fresh_countdown() {
        // Merged from `flapping_does_not_postpone_the_give_up` and `a_new_wait_after_the_screen_left_gets_a_fresh_countdown`; each runs in its own closure.
        (|| {
        let mut b = BufferScreen::default();
        run(&mut b, 0, 5000, true);
        // a brief recovery (shorter than the hold) and the wait comes back; the screen never fully left
        run(&mut b, 5016, 5100, false);
        assert!(b.is_active());
        run(&mut b, 5116, 11_990, true);
        assert!(!b.take_timeout(11_990));
        b.update(12_000, true, Step::CapturingBuffer);
        assert!(b.take_timeout(12_000), "still counted from the first moment");
    })();
        (|| {
        let mut b = BufferScreen::default();
        run(&mut b, 0, 3000, true);
        run(&mut b, 3016, 6000, false);
        assert!(!b.is_active());
        b.update(20_000, true, Step::CapturingBuffer);
        assert_eq!(b.countdown_secs(20_000), Some(12));
    })();
    }

    #[test]
    fn cancel_fades_out_and_does_not_time_out_and_steps_follow_what_the_player_has_done() {
        // Merged from `cancel_fades_out_and_does_not_time_out` and `steps_follow_what_the_player_has_done`; each runs in its own closure.
        (|| {
        let mut b = BufferScreen::default();
        run(&mut b, 0, 1000, true);
        b.cancel();
        assert!(!b.take_timeout(99_999));
        run(&mut b, 1016, 1500, true); // even if the player still says "waiting"
        assert_eq!(b.opacity(), 0.0);
        run(&mut b, 1516, 1700, true);
        assert_eq!(b.opacity(), 0.0, "stays gone while the old wait is still being reported");
        run(&mut b, 1716, 1800, false);
        run(&mut b, 1816, 2000, true);
        assert!(b.waiting() && b.is_active(), "a later wait is a new episode");
    })();
        (|| {
        let none = Signals::default();
        assert_eq!(pick_step(&none), Step::ReachingSource);
        assert_eq!(pick_step(&Signals { prerolled: true, ..none }), Step::CapturingBuffer);
        assert_eq!(pick_step(&Signals { prerolled: true, buffered: Some(3.0), ..none }), Step::StartingPlayback);
        assert_eq!(pick_step(&Signals { prerolled: true, started: true, stalled: true, ..none }), Step::CapturingBuffer, "a stall mid-playback refills the buffer");
        assert_eq!(pick_step(&Signals { prerolled: true, started: true, reconnect: Some((2, 4)), ..none }), Step::Reconnecting);
        assert_eq!(pick_step(&Signals { reconnect: Some((1, 4)), ..none }), Step::Reconnecting);
    })();
    }

    #[test]
    fn the_names_are_the_requested_ones_without_numbers_and_the_detail_lines_say_what_is_happening() {
        // Merged from `the_names_are_the_requested_ones_without_numbers` and `the_detail_lines_say_what_is_happening`; each runs in its own closure.
        (|| {
        for s in [Step::ReachingSource, Step::CapturingBuffer, Step::StartingPlayback, Step::Reconnecting] {
            assert!(!s.label().chars().any(|c| c.is_ascii_digit()), "{}", s.label());
        }
        assert_eq!(Step::ReachingSource.label(), "Reaching Source");
        assert_eq!(Step::CapturingBuffer.label(), "Capturing Buffer");
        assert_eq!(Step::StartingPlayback.label(), "Starting Playback");
    })();
        (|| {
        assert_eq!(detail(Step::ReachingSource, "172.20.0.2", None, None, None), "Contacting 172.20.0.2");
        assert_eq!(detail(Step::ReachingSource, "", None, None, None), "Contacting the source");
        assert_eq!(detail(Step::CapturingBuffer, "", Some(6.0), Some(20), None), "Filling the buffer: 6 of 20 seconds");
        assert_eq!(detail(Step::Reconnecting, "", None, None, Some((2, 4))), "The connection dropped: attempt 2 of 4");
    })();
    }

    #[test]
    fn give_up_returns_to_the_previous_channel_or_leaves() {
        assert_eq!(give_up_action(true, Some("c7")), GiveUp::PreviousChannel("c7".into()));
        assert_eq!(give_up_action(true, None), GiveUp::LeavePlayer);
        assert_eq!(give_up_action(false, Some("c7")), GiveUp::LeavePlayer, "on-demand video never jumps to a channel");
        assert_eq!(countdown_text(9, Some("Movies 24/7")), "Returning to Movies 24/7 in 9 s");
        assert_eq!(countdown_text(3, None), "Going back in 3 s");
    }
}
