//! Real-time refresh and health (Q13, Q14): every camera refreshes as fast as its source allows,
//! but never faster than that source's minimum interval and never more than a global budget per
//! tick; a camera that keeps failing is hidden, retried with backoff, and shown again when it
//! recovers. Pure scheduling logic with the clock passed in; the app does the fetching.

use std::collections::HashMap;

/// A source's limits. `min_interval_secs` is the fastest it may be polled per camera; `max_parallel`
/// caps requests in flight to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub min_interval_secs: f64,
    pub max_parallel: usize,
}

impl Default for Limits {
    fn default() -> Self {
        // A cautious default for a source we have no published limit for.
        Limits { min_interval_secs: 5.0, max_parallel: 2 }
    }
}

/// Failures before a camera is hidden.
pub const HIDE_AFTER: u32 = 3;
/// Retry backoff for a hidden camera: 30 s, doubling, capped at 15 minutes.
pub fn backoff_secs(fails: u32) -> f64 {
    let n = fails.saturating_sub(HIDE_AFTER).min(5);
    (30.0 * 2f64.powi(n as i32)).min(900.0)
}

#[derive(Debug, Clone, Default)]
struct State {
    last_started: Option<f64>,
    fails: u32,
    in_flight: bool,
    last_ok: Option<f64>,
}

#[derive(Debug, Default)]
pub struct Scheduler {
    limits: HashMap<String, Limits>,
    cams: HashMap<String, (String, State)>, // id -> (source, state)
}

impl Scheduler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_limits(&mut self, source: &str, l: Limits) {
        self.limits.insert(source.to_string(), l);
    }

    pub fn add(&mut self, id: &str, source: &str) {
        self.cams.entry(id.to_string()).or_insert_with(|| (source.to_string(), State::default()));
    }

    fn limits_for(&self, source: &str) -> Limits {
        self.limits.get(source).copied().unwrap_or_default()
    }

    /// Hidden cameras (too many failures) are not shown; they are still retried on backoff.
    pub fn is_hidden(&self, id: &str) -> bool {
        self.cams.get(id).map(|(_, s)| s.fails >= HIDE_AFTER).unwrap_or(false)
    }

    pub fn last_ok(&self, id: &str) -> Option<f64> {
        self.cams.get(id).and_then(|(_, s)| s.last_ok)
    }

    /// Cameras to fetch now, at most `budget`, oldest first. The focused camera goes first and is
    /// polled at its source's minimum interval; the others wait at least `others_secs`
    /// (so a long list does not hammer a source). In-flight cameras and sources at their parallel
    /// limit are skipped. Each returned camera is marked in flight.
    pub fn due(&mut self, now: f64, focused: Option<&str>, others_secs: f64, budget: usize) -> Vec<String> {
        let mut in_flight_by_source: HashMap<String, usize> = HashMap::new();
        for (src, s) in self.cams.values() {
            if s.in_flight {
                *in_flight_by_source.entry(src.clone()).or_default() += 1;
            }
        }
        let mut candidates: Vec<(f64, String, String)> = Vec::new();
        for (id, (src, s)) in &self.cams {
            if s.in_flight {
                continue;
            }
            let lim = self.limits_for(src);
            let wait = if s.fails >= HIDE_AFTER {
                backoff_secs(s.fails)
            } else if focused == Some(id.as_str()) {
                lim.min_interval_secs
            } else {
                others_secs.max(lim.min_interval_secs)
            };
            let due_at = s.last_started.map(|t| t + wait).unwrap_or(f64::NEG_INFINITY);
            if now >= due_at {
                // Focused first, then the longest-waiting.
                // The focused camera always sorts first; never-fetched cameras come next (very old).
                let prio = if focused == Some(id.as_str()) { f64::NEG_INFINITY } else { s.last_started.unwrap_or(-1.0e18) };
                candidates.push((prio, id.clone(), src.clone()));
            }
        }
        candidates.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.1.cmp(&b.1)));
        let mut out = Vec::new();
        for (_, id, src) in candidates {
            if out.len() >= budget {
                break;
            }
            let cap = self.limits_for(&src).max_parallel;
            let n = in_flight_by_source.entry(src.clone()).or_default();
            if *n >= cap {
                continue;
            }
            *n += 1;
            if let Some((_, s)) = self.cams.get_mut(&id) {
                s.in_flight = true;
                s.last_started = Some(now);
            }
            out.push(id);
        }
        out
    }

    /// A fetch finished. Success clears the failure count (a hidden camera comes back at once).
    pub fn finished(&mut self, id: &str, ok: bool, now: f64) {
        if let Some((_, s)) = self.cams.get_mut(id) {
            s.in_flight = false;
            if ok {
                s.fails = 0;
                s.last_ok = Some(now);
            } else {
                s.fails = s.fails.saturating_add(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sched() -> Scheduler {
        let mut s = Scheduler::new();
        s.set_limits("511NY", Limits { min_interval_secs: 2.0, max_parallel: 3 });
        for i in 0..5 {
            s.add(&format!("c{i}"), "511NY");
        }
        s
    }

    /// One camera only, so other cameras' requests cannot occupy the source's parallel slots.
    fn solo() -> Scheduler {
        let mut s = Scheduler::new();
        s.set_limits("511NY", Limits { min_interval_secs: 2.0, max_parallel: 3 });
        s.add("c0", "511NY");
        s
    }

    #[test]
    fn nothing_is_polled_faster_than_the_sources_minimum_and_the_source_parallel_limit_and_the_budget_cap_a_burst() {
        // Merged from `nothing_is_polled_faster_than_the_sources_minimum` and `the_source_parallel_limit_and_the_budget_cap_a_burst`; each runs in its own closure.
        (|| {
        let mut s = solo();
        let first = s.due(0.0, Some("c0"), 10.0, 10);
        assert_eq!(first[0], "c0", "the focused camera goes first");
        for id in &first {
            s.finished(id, true, 0.5);
        }
        assert!(s.due(1.0, Some("c0"), 10.0, 10).is_empty(), "1 s later nothing is due: the focused one waits 2 s, the rest 10 s");
        assert_eq!(s.due(2.0, Some("c0"), 10.0, 10), vec!["c0"], "the focused camera is back at the 2 s minimum");
    })();
        (|| {
        let mut s = sched();
        assert_eq!(s.due(0.0, None, 10.0, 10).len(), 3, "max_parallel 3 for this source");
        let mut s = sched();
        assert_eq!(s.due(0.0, None, 10.0, 2).len(), 2, "the global budget wins when smaller");
    })();
    }

    #[test]
    fn in_flight_cameras_are_not_started_twice_and_a_camera_that_keeps_failing_is_hidden_and_comes_ba() {
        // Merged from `in_flight_cameras_are_not_started_twice` and `a_camera_that_keeps_failing_is_hidden_and_comes_back_when_it_recovers`; each runs in its own closure.
        (|| {
        let mut s = sched();
        let a = s.due(0.0, Some("c1"), 1.0, 1);
        assert_eq!(a, vec!["c1"]);
        assert!(!s.due(50.0, Some("c1"), 1.0, 1).contains(&"c1".to_string()), "still in flight");
        s.finished("c1", true, 50.0);
        assert!(s.due(60.0, Some("c1"), 1.0, 5).contains(&"c1".to_string()));
    })();
        (|| {
        let mut s = solo();
        let mut t = 0.0;
        for _ in 0..HIDE_AFTER {
            s.due(t, Some("c0"), 10.0, 10);
            s.finished("c0", false, t);
            t += 3.0;
        }
        assert!(s.is_hidden("c0"), "three failures in a row hide it");
        // Retries come on backoff, not at the normal pace.
        assert!(!s.due(t, Some("c0"), 10.0, 10).contains(&"c0".to_string()));
        t += 31.0;
        assert!(s.due(t, Some("c0"), 10.0, 10).contains(&"c0".to_string()), "retried after the first backoff");
        s.finished("c0", true, t);
        assert!(!s.is_hidden("c0"), "one success shows it again");
        assert_eq!(s.last_ok("c0"), Some(t));
    })();
    }

    #[test]
    fn backoff_doubles_and_is_capped_at_fifteen_minutes_and_unknown_sources_get_cautious_defaults() {
        // Merged from `backoff_doubles_and_is_capped_at_fifteen_minutes` and `unknown_sources_get_cautious_defaults`; each runs in its own closure.
        (|| {
        assert_eq!(backoff_secs(HIDE_AFTER), 30.0);
        assert_eq!(backoff_secs(HIDE_AFTER + 1), 60.0);
        assert_eq!(backoff_secs(HIDE_AFTER + 2), 120.0);
        assert_eq!(backoff_secs(HIDE_AFTER + 40), 900.0);
        assert_eq!(backoff_secs(0), 30.0);
    })();
        (|| {
        let mut s = Scheduler::new();
        s.add("x", "somewhere");
        s.add("y", "somewhere");
        s.add("z", "somewhere");
        assert_eq!(s.due(0.0, None, 1.0, 10).len(), Limits::default().max_parallel);
    })();
    }
}
