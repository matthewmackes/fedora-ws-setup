//! Frame-time statistics for the performance budget (W1155 Diagnostics, W1198 soak): rule R9 says the median
//! frame is at most 16 ms and the 99th percentile at most 33 ms on the T480, and the box is idle under 3 % CPU.
//! [`FrameStats`] keeps the last N frame times and answers p50/p99; [`Budget`] says whether they pass. Pure.

pub const MEDIAN_BUDGET_MS: f64 = 16.0;
pub const P99_BUDGET_MS: f64 = 33.0;
pub const IDLE_CPU_BUDGET_PCT: f64 = 3.0;

pub struct FrameStats {
    cap: usize,
    times: std::collections::VecDeque<f64>,
}

impl FrameStats {
    pub fn new(cap: usize) -> Self {
        Self { cap: cap.max(1), times: std::collections::VecDeque::new() }
    }

    /// Add one frame time in milliseconds (NaN and negative values are ignored).
    pub fn push(&mut self, ms: f64) {
        if !ms.is_finite() || ms < 0.0 {
            return;
        }
        if self.times.len() == self.cap {
            self.times.pop_front();
        }
        self.times.push_back(ms);
    }

    pub fn len(&self) -> usize {
        self.times.len()
    }

    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }

    /// The `q`-quantile (0.0..=1.0) by the nearest-rank method; None with no samples.
    pub fn quantile(&self, q: f64) -> Option<f64> {
        if self.times.is_empty() {
            return None;
        }
        let mut v: Vec<f64> = self.times.iter().copied().collect();
        v.sort_by(|a, b| a.total_cmp(b));
        let rank = ((q.clamp(0.0, 1.0) * v.len() as f64).ceil() as usize).clamp(1, v.len());
        Some(v[rank - 1])
    }

    pub fn p50(&self) -> Option<f64> {
        self.quantile(0.5)
    }

    pub fn p99(&self) -> Option<f64> {
        self.quantile(0.99)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Budget {
    Pass,
    /// Which limit was missed, as a sentence for Diagnostics.
    Fail(&'static str),
    NoData,
}

pub fn check(stats: &FrameStats) -> Budget {
    let (Some(p50), Some(p99)) = (stats.p50(), stats.p99()) else { return Budget::NoData };
    if p50 > MEDIAN_BUDGET_MS {
        Budget::Fail("median frame time is over 16 ms")
    } else if p99 > P99_BUDGET_MS {
        Budget::Fail("99th percentile frame time is over 33 ms")
    } else {
        Budget::Pass
    }
}

pub fn idle_cpu_ok(pct: f64) -> bool {
    pct.is_finite() && pct < IDLE_CPU_BUDGET_PCT
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(vals: &[f64]) -> FrameStats {
        let mut s = FrameStats::new(1000);
        vals.iter().for_each(|v| s.push(*v));
        s
    }

    #[test]
    fn quantiles_use_nearest_rank() {
        let s = stats(&(1..=100).map(|i| i as f64).collect::<Vec<_>>());
        assert_eq!((s.p50(), s.p99(), s.quantile(1.0), s.quantile(0.0)), (Some(50.0), Some(99.0), Some(100.0), Some(1.0)));
        assert_eq!(stats(&[7.0]).p99(), Some(7.0));
        assert_eq!(FrameStats::new(5).p50(), None);
    }

    #[test]
    fn the_window_keeps_only_the_latest_frames() {
        let mut s = FrameStats::new(3);
        for v in [100.0, 1.0, 2.0, 3.0] {
            s.push(v);
        }
        assert_eq!(s.len(), 3);
        assert_eq!(s.quantile(1.0), Some(3.0), "the old 100 ms frame has rolled out");
    }

    #[test]
    fn bad_samples_are_ignored() {
        let mut s = FrameStats::new(10);
        s.push(f64::NAN);
        s.push(-1.0);
        s.push(f64::INFINITY);
        assert!(s.is_empty());
    }

    #[test]
    fn the_budget_passes_fails_on_the_right_limit_or_has_no_data() {
        assert_eq!(check(&FrameStats::new(5)), Budget::NoData);
        assert_eq!(check(&stats(&vec![10.0; 100])), Budget::Pass);
        // Mostly fine, 2 slow frames in 100: p99 over 33.
        let mut v = vec![10.0; 98];
        v.extend([50.0, 60.0]);
        assert_eq!(check(&stats(&v)), Budget::Fail("99th percentile frame time is over 33 ms"));
        assert_eq!(check(&stats(&vec![20.0; 100])), Budget::Fail("median frame time is over 16 ms"));
        // A single slow frame in 100 does not fail p99 (nearest rank 99 is the 99th value).
        let mut one = vec![10.0; 99];
        one.push(500.0);
        assert_eq!(check(&stats(&one)), Budget::Pass);
    }

    #[test]
    fn idle_cpu_must_be_under_three_percent() {
        assert!(idle_cpu_ok(2.9) && !idle_cpu_ok(3.0) && !idle_cpu_ok(f64::NAN));
    }
}
