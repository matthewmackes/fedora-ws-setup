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
