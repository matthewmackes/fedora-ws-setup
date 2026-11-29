//! Frame-time meter (W963). The canvas feeds it the gap between frames; the performance ladder
//! (W998) reads it to decide whether to drop glow, trails and particles, and `--perf` draws it.
//!
//! Pure, with a fixed-size ring so it never grows.

/// How many recent frames are kept (about two seconds at 60 fps).
pub const WINDOW: usize = 120;

#[derive(Debug, Clone)]
pub struct FrameMeter {
    /// Frame gaps in microseconds, oldest first.
    gaps_us: Vec<u64>,
    last_frame_us: Option<i64>,
}

impl Default for FrameMeter {
    fn default() -> Self {
        FrameMeter { gaps_us: Vec::with_capacity(WINDOW), last_frame_us: None }
    }
}

impl FrameMeter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a frame at the clock's `frame_time` (microseconds, monotonic). The first call only
    /// sets the origin. A gap over a second (the window was hidden or the machine slept) is not a
    /// slow frame and is ignored.
    pub fn frame(&mut self, frame_time_us: i64) {
        if let Some(prev) = self.last_frame_us {
            let gap = frame_time_us - prev;
            if gap > 0 && gap <= 1_000_000 {
                if self.gaps_us.len() == WINDOW {
                    self.gaps_us.remove(0);
                }
                self.gaps_us.push(gap as u64);
            }
        }
        self.last_frame_us = Some(frame_time_us);
    }

    pub fn samples(&self) -> usize {
        self.gaps_us.len()
    }

    /// Average frames per second over the window; `None` before two frames.
    pub fn fps(&self) -> Option<f64> {
        if self.gaps_us.is_empty() {
            return None;
        }
        let avg = self.gaps_us.iter().sum::<u64>() as f64 / self.gaps_us.len() as f64;
        Some(1_000_000.0 / avg)
    }

    /// The slowest 5 % of frames, in milliseconds: the number a viewer feels as stutter.
    pub fn p95_ms(&self) -> Option<f64> {
        if self.gaps_us.is_empty() {
            return None;
        }
        let mut v = self.gaps_us.clone();
        v.sort_unstable();
        let idx = ((v.len() as f64 * 0.95).ceil() as usize).clamp(1, v.len()) - 1;
        Some(v[idx] as f64 / 1000.0)
    }

    pub fn worst_ms(&self) -> Option<f64> {
        self.gaps_us.iter().max().map(|g| *g as f64 / 1000.0)
    }

    /// True when the p95 frame is slower than `budget_ms` (33.3 for the 30 fps floor).
    pub fn over_budget(&self, budget_ms: f64) -> bool {
        self.samples() >= 30 && self.p95_ms().is_some_and(|p| p > budget_ms)
    }

    /// "60 fps · p95 16.7 ms" for the `--perf` overlay.
    pub fn summary(&self) -> String {
        match (self.fps(), self.p95_ms()) {
            (Some(f), Some(p)) => format!("{f:.0} fps · p95 {p:.1} ms"),
            _ => "measuring…".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(m: &mut FrameMeter, n: usize, gap_us: i64, start: i64) -> i64 {
        let mut t = start;
        m.frame(t);
        for _ in 0..n {
            t += gap_us;
            m.frame(t);
        }
        t
    }

    #[test]
    fn a_steady_sixty_fps_reads_as_sixty_and_is_inside_the_thirty_fps_budget() {
        let mut m = FrameMeter::new();
        assert_eq!(m.fps(), None);
        assert_eq!(m.summary(), "measuring…");
        feed(&mut m, 100, 16_667, 1_000_000);
        assert!((m.fps().unwrap() - 60.0).abs() < 0.1, "{:?}", m.fps());
        assert!((m.p95_ms().unwrap() - 16.667).abs() < 0.01);
        assert!(!m.over_budget(33.3));
        assert_eq!(m.summary(), "60 fps · p95 16.7 ms");
    }

    #[test]
    fn slow_frames_push_the_p95_over_budget_but_a_single_hitch_does_not() {
        let mut m = FrameMeter::new();
        let t = feed(&mut m, 100, 16_667, 0);
        m.frame(t + 80_000); // one 80 ms hitch in 101 frames
        assert!(!m.over_budget(33.3), "one hitch is not sustained slowness");
        assert!(m.worst_ms().unwrap() > 79.0);
        let mut slow = FrameMeter::new();
        feed(&mut slow, 100, 50_000, 0); // 20 fps
        assert!(slow.over_budget(33.3));
        assert!((slow.fps().unwrap() - 20.0).abs() < 0.1);
    }

    #[test]
    fn it_needs_enough_frames_before_judging_and_the_window_is_bounded() {
        let mut m = FrameMeter::new();
        feed(&mut m, 10, 100_000, 0);
        assert!(!m.over_budget(33.3), "ten frames are too few to judge");
        let mut long = FrameMeter::new();
        feed(&mut long, WINDOW * 3, 16_667, 0);
        assert_eq!(long.samples(), WINDOW, "old frames fall out");
    }

    #[test]
    fn a_pause_or_a_clock_oddity_is_not_a_slow_frame() {
        let mut m = FrameMeter::new();
        let t = feed(&mut m, 40, 16_667, 0);
        m.frame(t + 30_000_000); // the window was hidden for 30 s
        m.frame(t + 30_016_667);
        m.frame(t + 30_016_000); // time going backwards
        assert!(m.worst_ms().unwrap() < 20.0, "{:?}", m.worst_ms());
        assert_eq!(m.samples(), 41, "40 steady gaps plus the one after the pause");
    }
}
