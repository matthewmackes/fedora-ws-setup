//! Crash isolation for risky work (W1132, lesson of W1105): the channel preview once aborted the whole app through a
//! `RefCell` double borrow inside a GStreamer callback. A feature that is only a nicety (a muted preview, an artwork
//! decode, a metadata lookup) must never take the app down with it. [`run`] turns a Rust panic into an `Err`; a
//! [`Breaker`] stops trying a feature that keeps failing, so the app degrades (the guide falls back to fetch-only, W1163)
//! instead of looping.
//!
//! Honest limit: this catches Rust panics (the double-borrow kind). A C-level abort inside GStreamer or the driver
//! (a failed assertion that calls `abort()`) cannot be caught in-process; that needs the process isolation of
//! the session's restart and crash counter (W1133, W1193).

use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// What was being done ("channel preview").
    pub what: String,
    /// The panic message.
    pub message: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} failed: {}", self.what, self.message)
    }
}

fn payload_message(p: &(dyn Any + Send)) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// Run `f`; a panic inside it comes back as `Err` and does not propagate.
pub fn run<T>(what: &str, f: impl FnOnce() -> T) -> Result<T, Failure> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|p| Failure { what: what.to_string(), message: payload_message(&*p) })
}

/// Gives up on a feature after `limit` failures inside `window_ms`, and tries again once the window has passed.
#[derive(Debug, Clone)]
pub struct Breaker {
    limit: usize,
    window_ms: u64,
    failures: Vec<u64>,
}

impl Breaker {
    pub fn new(limit: usize, window_ms: u64) -> Self {
        Breaker { limit: limit.max(1), window_ms, failures: Vec::new() }
    }

    fn recent(&self, now: u64) -> usize {
        self.failures.iter().filter(|t| now.saturating_sub(**t) < self.window_ms).count()
    }

    /// Note a failure at `now`. True exactly when this one trips the breaker.
    pub fn record(&mut self, now: u64) -> bool {
        let was_open = self.is_open(now);
        self.failures.retain(|t| now.saturating_sub(*t) < self.window_ms);
        self.failures.push(now);
        !was_open && self.is_open(now)
    }

    /// While open, do not try the feature.
    pub fn is_open(&self, now: u64) -> bool {
        self.recent(now) >= self.limit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_normal_result_passes_through() {
        assert_eq!(run("x", || 41 + 1), Ok(42));
    }

    #[test]
    fn a_panic_becomes_an_error_with_its_message_and_does_not_propagate() {
        let r: Result<(), Failure> = run("channel preview", || panic!("already borrowed"));
        assert_eq!(r, Err(Failure { what: "channel preview".into(), message: "already borrowed".into() }));
        let r2: Result<(), Failure> = run("decode", || panic!("{} bytes", 12));
        assert_eq!(r2.unwrap_err().message, "12 bytes", "a formatted (String) payload too");
        let r3: Result<(), Failure> = run("odd", || std::panic::panic_any(7u32));
        assert_eq!(r3.unwrap_err().message, "unknown panic");
    }

    #[test]
    fn the_real_refcell_double_borrow_that_crashed_the_preview_is_caught() {
        // The W1105 crash: a RefCell borrowed mutably while a borrow is live.
        let cell = std::cell::RefCell::new(Some(1));
        let held = cell.borrow();
        let r = run("channel preview", || {
            *cell.borrow_mut() = Some(2);
        });
        drop(held);
        let f = r.unwrap_err();
        assert!(f.message.to_lowercase().contains("borrow"), "{}", f.message);
        assert_eq!(*cell.borrow(), Some(1), "and the cell was left as it was");
        assert!(f.to_string().starts_with("channel preview failed:"));
    }

    #[test]
    fn the_breaker_trips_at_the_limit_inside_the_window_and_only_once() {
        let mut b = Breaker::new(3, 300_000);
        assert!(!b.is_open(0));
        assert!(!b.record(1_000));
        assert!(!b.record(2_000));
        assert!(!b.is_open(2_500));
        assert!(b.record(3_000), "the third failure trips it");
        assert!(b.is_open(3_001));
        assert!(!b.record(4_000), "already open: not reported as a new trip");
    }

    #[test]
    fn old_failures_age_out_and_the_feature_is_tried_again() {
        let mut b = Breaker::new(3, 60_000);
        b.record(0);
        b.record(10_000);
        b.record(20_000);
        assert!(b.is_open(30_000));
        assert!(!b.is_open(20_000 + 60_000), "a minute after the last failure it may try again");
        assert!(!b.record(200_000), "one new failure among old ones does not trip it");
        assert!(!b.is_open(200_000));
        assert_eq!(Breaker::new(0, 10).limit, 1, "a limit of 0 is treated as 1");
    }
}
