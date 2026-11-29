//! Motion primitives for WNY Now (started in W966 for the eased zoom; digit roll, type-on, flash and
//! blink are added by W984). Pure functions of time, so every animation is tested at fixed instants
//! and a frozen screenshot is just "time = the end".
//!
//! Time is in milliseconds on any monotonic clock the caller chooses.

/// Easing curve for an entrance or exit: fast at the start, settling gently.
pub fn ease_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Easing for a move between two rest positions: gentle at both ends.
pub fn ease_in_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ease {
    Linear,
    OutCubic,
    InOutCubic,
}

impl Ease {
    pub fn apply(self, t: f64) -> f64 {
        match self {
            Ease::Linear => t.clamp(0.0, 1.0),
            Ease::OutCubic => ease_out_cubic(t),
            Ease::InOutCubic => ease_in_out_cubic(t),
        }
    }
}

/// A value moving from `from` to `to` over `dur_ms` starting at `start_ms`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tween {
    pub from: f64,
    pub to: f64,
    pub start_ms: u64,
    pub dur_ms: u32,
    pub ease: Ease,
}

impl Tween {
    pub fn new(from: f64, to: f64, start_ms: u64, dur_ms: u32, ease: Ease) -> Self {
        Tween { from, to, start_ms, dur_ms, ease }
    }

    /// A tween that is already finished at `value`.
    pub fn at_rest(value: f64) -> Self {
        Tween { from: value, to: value, start_ms: 0, dur_ms: 0, ease: Ease::Linear }
    }

    /// Progress 0.0..=1.0 at `now_ms` (1.0 for a zero-length tween).
    pub fn progress(&self, now_ms: u64) -> f64 {
        if self.dur_ms == 0 {
            return 1.0;
        }
        (now_ms.saturating_sub(self.start_ms) as f64 / self.dur_ms as f64).clamp(0.0, 1.0)
    }

    pub fn value(&self, now_ms: u64) -> f64 {
        lerp(self.from, self.to, self.ease.apply(self.progress(now_ms)))
    }

    pub fn done(&self, now_ms: u64) -> bool {
        self.progress(now_ms) >= 1.0
    }

    /// Retarget from wherever the value is now, so a change mid-flight does not jump.
    pub fn retarget(&self, to: f64, now_ms: u64, dur_ms: u32, ease: Ease) -> Tween {
        Tween { from: self.value(now_ms), to, start_ms: now_ms, dur_ms, ease }
    }
}

// ---- text and number animation (W984) -------------------------------------------------------

/// The part of `text` typed on `elapsed_ms` after it began, at `ms_per_char` per character. Counts characters,
/// not bytes, so a "°" is never cut in half.
pub fn type_on(text: &str, elapsed_ms: u64, ms_per_char: u32) -> &str {
    let n = (elapsed_ms / ms_per_char.max(1) as u64) as usize;
    match text.char_indices().nth(n) {
        Some((i, _)) => &text[..i],
        None => text,
    }
}

/// How long typing `text` takes.
pub fn type_on_ms(text: &str, ms_per_char: u32) -> u64 {
    text.chars().count() as u64 * ms_per_char as u64
}

/// One character position of a number that is changing: it rolls from `from` to `to`, `t` going 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Roll {
    pub from: char,
    pub to: char,
    /// Eased progress 0.0..=1.0; a position that does not change is always 1.0.
    pub t: f64,
}

/// The digits of a number changing from `old` to `new` (as text, e.g. "47" to "48"), aligned on the right so
/// the units column stays put: each position that differs rolls over `dur_ms`, the others stay still. A new
/// number with more digits rolls its extra leading digits in from blank.
pub fn digit_roll(old: &str, new: &str, elapsed_ms: u64, dur_ms: u32) -> Vec<Roll> {
    let (o, n): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let t = ease_out_cubic(if dur_ms == 0 { 1.0 } else { elapsed_ms as f64 / dur_ms as f64 });
    let len = n.len();
    (0..len)
        .map(|i| {
            let to = n[i];
            let from = (o.len() + i).checked_sub(len).and_then(|j| o.get(j)).copied().unwrap_or(' ');
            Roll { from, to, t: if from == to { 1.0 } else { t } }
        })
        .collect()
}

/// The brief underline flash that marks a changed value: full strength at the change, gone by `dur_ms`.
pub fn flash(elapsed_ms: u64, dur_ms: u32) -> f64 {
    if dur_ms == 0 || elapsed_ms >= dur_ms as u64 {
        return 0.0;
    }
    1.0 - elapsed_ms as f64 / dur_ms as f64
}

/// Which way a value moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trend {
    Up,
    Down,
}

/// Watches one live number: remembers when it last changed, which way, and shows a trend arrow for a while
/// afterwards (spec: 60 s) and a flash right at the change.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Watched {
    value: Option<f64>,
    changed_ms: Option<u64>,
    trend: Option<Trend>,
}

impl Watched {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed the latest reading. The first reading is not a change. Moves smaller than `deadband` are ignored
    /// (sensor noise). Returns true when it counted as a change.
    pub fn observe(&mut self, value: f64, now_ms: u64, deadband: f64) -> bool {
        match self.value {
            None => {
                self.value = Some(value);
                false
            }
            Some(old) if (value - old).abs() > deadband => {
                self.trend = Some(if value > old { Trend::Up } else { Trend::Down });
                self.changed_ms = Some(now_ms);
                self.value = Some(value);
                true
            }
            Some(_) => false,
        }
    }

    pub fn flash_at(&self, now_ms: u64, dur_ms: u32) -> f64 {
        self.changed_ms.map(|t| flash(now_ms.saturating_sub(t), dur_ms)).unwrap_or(0.0)
    }

    /// The arrow to show now: the last change's direction for `show_ms` after it, then none.
    pub fn arrow_at(&self, now_ms: u64, show_ms: u64) -> Option<Trend> {
        let t = self.changed_ms?;
        (now_ms.saturating_sub(t) < show_ms).then_some(self.trend?)
    }

    /// How long ago it last changed, in ms.
    pub fn since_change(&self, now_ms: u64) -> Option<u64> {
        self.changed_ms.map(|t| now_ms.saturating_sub(t))
    }
}

/// Where the radar sweep is: degrees clockwise from north, one turn every `period_ms`.
pub fn sweep_deg(now_ms: u64, period_ms: u64) -> f64 {
    (now_ms % period_ms.max(1)) as f64 / period_ms.max(1) as f64 * 360.0
}

/// How much a blip at compass `bearing` glows as the sweep passes: 1.0 as the line crosses it, fading
/// over the 45 degrees behind the line, nothing ahead of it.
pub fn sweep_glow(bearing_deg: f64, sweep_deg: f64) -> f64 {
    let behind = (sweep_deg - bearing_deg).rem_euclid(360.0); // 0 as it passes, growing after
    if behind <= 45.0 { (1.0 - behind / 45.0).powi(2) } else { 0.0 }
}

/// The bearing from the centre of the scope to a point `dx` right and `dy` down of it, degrees
/// clockwise from north (the screen's y runs down).
pub fn bearing_deg(dx: f64, dy: f64) -> f64 {
    dx.atan2(-dy).to_degrees().rem_euclid(360.0)
}

/// A blinking marker: on for half of each cycle at `hz` flashes a second. Returns its opacity (1.0 or
/// 0.25, never fully off so the plane stays findable).
pub fn blink(now_ms: u64, hz: f64) -> f64 {
    let period = (1000.0 / hz.max(0.01)) as u64;
    if (now_ms % period.max(1)) < period / 2 { 1.0 } else { 0.25 }
}

/// The slow ring that breathes out from a live marker: every `BREATH` ms it grows from the marker's
/// edge to `1 + GROW` times its size while fading out. Returns (scale, opacity).
pub fn breath(now_ms: u64, period_ms: u64) -> (f64, f64) {
    const GROW: f64 = 0.9;
    const PEAK: f64 = 0.5;
    let p = (now_ms % period_ms.max(1)) as f64 / period_ms.max(1) as f64;
    (1.0 + GROW * ease_out_cubic(p), PEAK * (1.0 - p).powf(1.6))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_curves_start_at_zero_end_at_one_and_never_leave_the_range() {
        for f in [ease_out_cubic, ease_in_out_cubic] {
            assert_eq!(f(0.0), 0.0);
            assert_eq!(f(1.0), 1.0);
            assert_eq!(f(-5.0), 0.0, "clamped below");
            assert_eq!(f(9.0), 1.0, "clamped above");
            let mut last = 0.0;
            for i in 0..=100 {
                let v = f(i as f64 / 100.0);
                assert!(v >= last - 1e-12, "monotonic at {i}");
                last = v;
            }
        }
        assert!((ease_in_out_cubic(0.5) - 0.5).abs() < 1e-12, "symmetric about the middle");
        assert!(ease_out_cubic(0.5) > 0.8, "an entrance is mostly done by half time");
        assert!(ease_in_out_cubic(0.25) < 0.1, "a move starts gently");
    }

    #[test]
    fn type_on_reveals_a_character_every_step_and_never_splits_a_multibyte_one() {
        assert_eq!(type_on("LAKE EFFECT", 0, 25), "");
        assert_eq!(type_on("LAKE EFFECT", 24, 25), "");
        assert_eq!(type_on("LAKE EFFECT", 25, 25), "L");
        assert_eq!(type_on("LAKE EFFECT", 100, 25), "LAKE");
        assert_eq!(type_on("LAKE EFFECT", 10_000, 25), "LAKE EFFECT", "all of it once done");
        assert_eq!(type_on("48°F", 75, 25), "48°", "counts characters, so the degree sign is whole");
        assert_eq!(type_on("48°F", 50, 25), "48");
        assert_eq!(type_on("", 100, 25), "");
        assert_eq!(type_on_ms("LAKE", 25), 100);
        assert_eq!(type_on_ms("°F", 25), 50);
        assert_eq!(type_on("abc", 100, 0), "abc", "a zero step does not divide by zero");
    }

    #[test]
    fn a_changing_number_rolls_only_the_digits_that_differ_aligned_on_the_right() {
        let r = digit_roll("47", "48", 0, 400);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].from, r[0].to, r[0].t), ('4', '4', 1.0), "the tens digit does not move");
        assert_eq!((r[1].from, r[1].to), ('7', '8'));
        assert_eq!(r[1].t, 0.0, "just started");
        assert_eq!(digit_roll("47", "48", 400, 400)[1].t, 1.0, "done");
        let mid = digit_roll("47", "48", 200, 400)[1].t;
        assert!(mid > 0.5 && mid < 1.0, "an entrance curve is past half by half time: {mid}");
        // 9 to 10: a new leading digit rolls in from blank, the ones digit rolls 9 to 0.
        let r = digit_roll("9", "10", 100, 400);
        assert_eq!((r[0].from, r[0].to), (' ', '1'));
        assert_eq!((r[1].from, r[1].to), ('9', '0'));
        // 100 to 99: the number got shorter; only the new digits are listed.
        let r = digit_roll("100", "99", 0, 400);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].from, r[0].to), ('0', '9'));
        assert_eq!(digit_roll("5", "5", 0, 400)[0].t, 1.0, "unchanged");
        assert_eq!(digit_roll("5", "6", 0, 0)[0].t, 1.0, "no duration: instantly there");
        assert!(digit_roll("", "", 0, 400).is_empty());
    }

    #[test]
    fn the_change_flash_is_full_at_the_change_and_gone_after_its_duration() {
        assert_eq!(flash(0, 600), 1.0);
        assert!((flash(300, 600) - 0.5).abs() < 1e-9);
        assert_eq!(flash(600, 600), 0.0);
        assert_eq!(flash(5000, 600), 0.0);
        assert_eq!(flash(0, 0), 0.0);
    }

    #[test]
    fn a_watched_value_flashes_and_shows_a_trend_arrow_for_a_while_after_it_moves() {
        let mut w = Watched::new();
        assert!(!w.observe(48.0, 1_000, 0.4), "the first reading is not a change");
        assert_eq!(w.arrow_at(1_000, 60_000), None);
        assert!(!w.observe(48.2, 2_000, 0.4), "within the deadband: sensor noise");
        assert!(w.observe(46.0, 10_000, 0.4), "a real drop");
        assert_eq!(w.arrow_at(10_000, 60_000), Some(Trend::Down));
        assert_eq!(w.arrow_at(69_999, 60_000), Some(Trend::Down), "still showing just under a minute later");
        assert_eq!(w.arrow_at(70_000, 60_000), None, "then gone");
        assert_eq!(w.flash_at(10_000, 600), 1.0);
        assert_eq!(w.flash_at(11_000, 600), 0.0);
        assert!(w.observe(49.0, 100_000, 0.4));
        assert_eq!(w.arrow_at(100_001, 60_000), Some(Trend::Up), "the latest direction wins");
        assert_eq!(w.since_change(130_000), Some(30_000));
        assert_eq!(Watched::new().flash_at(5, 600), 0.0);
        assert_eq!(Watched::new().since_change(5), None);
    }

    #[test]
    fn the_sweep_turns_once_per_period_and_a_blip_glows_as_it_passes() {
        assert_eq!(sweep_deg(0, 8000), 0.0);
        assert_eq!(sweep_deg(2000, 8000), 90.0);
        assert_eq!(sweep_deg(8000, 8000), 0.0, "one turn per period");
        // A blip due east (90 degrees) glows fully as the sweep crosses it, then dims behind it.
        assert_eq!(sweep_glow(90.0, 90.0), 1.0);
        assert!(sweep_glow(90.0, 100.0) < 1.0 && sweep_glow(90.0, 100.0) > 0.4);
        assert_eq!(sweep_glow(90.0, 140.0), 0.0, "more than 45 degrees behind: dark again");
        assert_eq!(sweep_glow(90.0, 80.0), 0.0, "the sweep has not reached it yet");
        // It wraps through north.
        assert_eq!(sweep_glow(355.0, 355.0), 1.0);
        assert!(sweep_glow(355.0, 5.0) > 0.0, "10 degrees past, across 0");
        assert_eq!(bearing_deg(0.0, -10.0), 0.0, "straight up is north");
        assert_eq!(bearing_deg(10.0, 0.0), 90.0);
        assert_eq!(bearing_deg(0.0, 10.0), 180.0);
        assert_eq!(bearing_deg(-10.0, 0.0), 270.0);
    }

    #[test]
    fn a_blinking_marker_is_on_half_the_time_and_never_fully_off() {
        assert_eq!(blink(0, 1.0), 1.0);
        assert_eq!(blink(499, 1.0), 1.0);
        assert_eq!(blink(500, 1.0), 0.25);
        assert_eq!(blink(1000, 1.0), 1.0, "the next flash");
        assert_eq!(blink(100, 2.0), 1.0);
        assert_eq!(blink(300, 2.0), 0.25);
        assert!(blink(5, 0.0).is_finite());
    }

    #[test]
    fn the_breathing_ring_grows_and_fades_each_period_and_starts_over() {
        let (s0, a0) = breath(0, 3000);
        assert_eq!(s0, 1.0, "starts at the marker's own size");
        assert!(a0 > 0.4, "and is at its brightest");
        let (s1, a1) = breath(1500, 3000);
        assert!(s1 > s0 && a1 < a0, "grows and fades: {s1} {a1}");
        let (s2, a2) = breath(2990, 3000);
        assert!(s2 > s1 && a2 < 0.01, "nearly gone at the end: {a2}");
        assert_eq!(breath(3000, 3000), breath(0, 3000), "the next breath is the same");
        for t in (0..9000).step_by(97) {
            let (s, a) = breath(t, 3000);
            assert!((1.0..=1.9 + 1e-9).contains(&s) && (0.0..=0.5).contains(&a));
        }
        assert!(breath(5, 0).0.is_finite(), "a zero period does not divide by zero");
    }

    #[test]
    fn a_tween_runs_from_start_to_end_and_holds() {
        let t = Tween::new(10.0, 50.0, 1000, 600, Ease::Linear);
        assert_eq!(t.value(0), 10.0, "before it starts");
        assert_eq!(t.value(1000), 10.0);
        assert!((t.value(1300) - 30.0).abs() < 1e-9, "halfway");
        assert_eq!(t.value(1600), 50.0);
        assert_eq!(t.value(99_999), 50.0, "holds the end");
        assert!(!t.done(1599) && t.done(1600));
        assert_eq!(Tween::at_rest(7.0).value(123), 7.0);
        assert!(Tween::at_rest(7.0).done(0));
    }

    #[test]
    fn a_retarget_mid_flight_starts_where_the_value_is_so_nothing_jumps() {
        let t = Tween::new(0.0, 100.0, 0, 1000, Ease::Linear);
        let r = t.retarget(0.0, 250, 1000, Ease::Linear);
        assert!((r.from - 25.0).abs() < 1e-9);
        assert!((r.value(250) - 25.0).abs() < 1e-9, "continuous at the change");
        assert!((r.value(1250) - 0.0).abs() < 1e-9);
    }
}
