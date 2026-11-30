//! The load guard (W1084): if the hologram cannot hold a smooth frame rate it must not drag the rest of the app down. After a run
//! of slow frames it drops to a still picture (the facts stay), and after a pause it tries animating again. Pure, with the clock
//! passed in, so it is tested without a window.

/// A frame slower than this (about 22 frames a second) counts as slow.
pub const SLOW_FRAME_MS: f64 = 45.0;
/// This many slow frames in a row drop the model to a still.
pub const SLOW_RUN: u32 = 30;
/// After this long as a still it tries animating again.
pub const RETRY_AFTER_MS: u64 = 20_000;

#[derive(Debug, Clone, Default)]
pub struct LoadGuard {
    slow_run: u32,
    still_since: Option<u64>,
}

impl LoadGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_still(&self) -> bool {
        self.still_since.is_some()
    }

    /// Feed one frame's duration while animating (`now_ms` is any steadily increasing clock). Returns true when the model has just
    /// dropped to a still.
    pub fn observe(&mut self, frame_ms: f64, now_ms: u64) -> bool {
        if self.is_still() {
            return false;
        }
        if frame_ms > SLOW_FRAME_MS {
            self.slow_run += 1;
        } else {
            self.slow_run = 0;
        }
        if self.slow_run >= SLOW_RUN {
            self.still_since = Some(now_ms);
            self.slow_run = 0;
            return true;
        }
        false
    }

    /// While a still, call as time passes: returns true (and leaves the still) when it is time to try animating again.
    pub fn retry_due(&mut self, now_ms: u64) -> bool {
        match self.still_since {
            Some(t) if now_ms.saturating_sub(t) >= RETRY_AFTER_MS => {
                self.still_since = None;
                self.slow_run = 0;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smooth_run_never_drops_to_a_still_and_an_occasional_slow_frame_does_not_either() {
        let mut g = LoadGuard::new();
        for i in 0..1000u64 {
            let ms = if i % 7 == 0 { 120.0 } else { 16.7 };
            assert!(!g.observe(ms, i * 17));
        }
        assert!(!g.is_still());
    }

    #[test]
    fn a_sustained_run_of_slow_frames_drops_to_a_still_and_it_retries_after_the_pause() {
        let mut g = LoadGuard::new();
        let mut dropped_at = None;
        for i in 0..100u64 {
            if g.observe(80.0, i * 80) {
                dropped_at = Some(i);
                break;
            }
        }
        assert_eq!(dropped_at, Some(SLOW_RUN as u64 - 1), "after exactly {SLOW_RUN} slow frames");
        assert!(g.is_still());
        assert!(!g.observe(80.0, 99_999), "frames are ignored while still");
        assert!(!g.retry_due(5_000), "too soon");
        assert!(g.is_still());
        assert!(g.retry_due(2_400 + RETRY_AFTER_MS), "after the pause it tries again");
        assert!(!g.is_still());
        // And it can drop again if the machine is still busy.
        assert!((0..SLOW_RUN).any(|i| g.observe(90.0, 30_000 + i as u64 * 90)));
    }

    #[test]
    fn one_good_frame_resets_the_slow_count() {
        let mut g = LoadGuard::new();
        for i in 0..(SLOW_RUN - 1) as u64 {
            assert!(!g.observe(60.0, i));
        }
        assert!(!g.observe(16.0, 100), "a good frame resets the run");
        for i in 0..(SLOW_RUN - 1) as u64 {
            assert!(!g.observe(60.0, 200 + i));
        }
        assert!(!g.is_still());
    }
}
