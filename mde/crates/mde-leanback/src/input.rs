//! Input hygiene: one press, one action (rule R4), and long-press detection.
//!
//! All times are caller-supplied milliseconds so tests are deterministic.

use crate::action::Action;

/// Where a press came from. A USB remote shows up both as evdev and as a GTK keyboard; the same
/// physical press must not act twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Evdev,
    Gtk,
    Gamepad,
    Mpris,
}

/// Drops the second copy of a press that arrives from a *different* source within a short window.
/// A genuine repeat from the same source (key repeat, a quick double press) always passes.
#[derive(Debug)]
pub struct Dedupe {
    window_ms: u64,
    last: Option<(Action, Source, u64)>,
}

impl Dedupe {
    pub fn new(window_ms: u64) -> Self {
        Self { window_ms, last: None }
    }

    /// True when this press should be acted on.
    pub fn accept(&mut self, action: Action, source: Source, now_ms: u64) -> bool {
        let dup = matches!(self.last, Some((a, s, t)) if a == action && s != source && now_ms.saturating_sub(t) <= self.window_ms);
        if !dup {
            self.last = Some((action, source, now_ms));
        }
        !dup
    }
}

/// Turns OK down/up into `Ok` (short) or `OkLong` (held ≥ threshold). Every other action passes
/// straight through. `OkLong` is emitted from [`LongPress::tick`] while the key is still down, so
/// the UI reacts at the threshold rather than on release.
#[derive(Debug)]
pub struct LongPress {
    threshold_ms: u64,
    down_at: Option<u64>,
    fired: bool,
}

impl LongPress {
    pub fn new(threshold_ms: u64) -> Self {
        Self { threshold_ms, down_at: None, fired: false }
    }

    pub fn down(&mut self, action: Action, now_ms: u64) -> Option<Action> {
        if action != Action::Ok {
            return Some(action);
        }
        if self.down_at.is_none() {
            self.down_at = Some(now_ms);
            self.fired = false;
        }
        None
    }

    /// Call periodically (and on key repeat) while a key may be held.
    pub fn tick(&mut self, now_ms: u64) -> Option<Action> {
        match self.down_at {
            Some(t) if !self.fired && now_ms.saturating_sub(t) >= self.threshold_ms => {
                self.fired = true;
                Some(Action::OkLong)
            }
            _ => None,
        }
    }

    pub fn up(&mut self, action: Action) -> Option<Action> {
        if action != Action::Ok {
            return None;
        }
        let was_down = self.down_at.take().is_some();
        let fired = std::mem::take(&mut self.fired);
        (was_down && !fired).then_some(Action::Ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_press_from_two_sources_acts_once_and_real_rep_and_a_later_press_from_another_source_passes_and_short() {
        // Merged from `same_press_from_two_sources_acts_once_and_real_repeats_from_one_source_pass` and `a_later_press_from_another_source_passes_and_short_ok_press_is_ok`; each runs in its own closure.
        (|| {
        // Merged from `same_press_from_two_sources_acts_once` and `real_repeats_from_one_source_pass`; each runs in its own closure.
        (|| {
        let mut d = Dedupe::new(80);
        assert!(d.accept(Action::ChannelUp, Source::Evdev, 1000));
        assert!(!d.accept(Action::ChannelUp, Source::Gtk, 1010), "the GTK copy of the same press is dropped");
    })();
        (|| {
        let mut d = Dedupe::new(80);
        assert!(d.accept(Action::Right, Source::Gtk, 1000));
        assert!(d.accept(Action::Right, Source::Gtk, 1020), "key repeat from one source is not a duplicate");
    })();
    })();
        (|| {
        // Merged from `a_later_press_from_another_source_passes` and `short_ok_press_is_ok`; each runs in its own closure.
        (|| {
        let mut d = Dedupe::new(80);
        assert!(d.accept(Action::Right, Source::Evdev, 1000));
        assert!(d.accept(Action::Right, Source::Gtk, 1300), "outside the window it is a new press");
        assert!(d.accept(Action::Left, Source::Gtk, 1305), "different action is never a duplicate");
    })();
        (|| {
        let mut l = LongPress::new(500);
        assert_eq!(l.down(Action::Ok, 0), None);
        assert_eq!(l.tick(200), None);
        assert_eq!(l.up(Action::Ok), Some(Action::Ok));
    })();
    })();
    }

    #[test]
    fn held_ok_fires_once_at_the_threshold_and_not_on_rel_and_other_actions_pass_through() {
        // Merged from `held_ok_fires_once_at_the_threshold_and_not_on_release_and_key_repeat_down_events_do_not_restart_the_hold` and `other_actions_pass_through`; each runs in its own closure.
        (|| {
        // Merged from `held_ok_fires_once_at_the_threshold_and_not_on_release` and `key_repeat_down_events_do_not_restart_the_hold`; each runs in its own closure.
        (|| {
        let mut l = LongPress::new(500);
        l.down(Action::Ok, 0);
        assert_eq!(l.tick(499), None);
        assert_eq!(l.tick(500), Some(Action::OkLong));
        assert_eq!(l.tick(900), None, "only once per hold");
        assert_eq!(l.up(Action::Ok), None, "release after a long press is silent");
    })();
        (|| {
        let mut l = LongPress::new(500);
        l.down(Action::Ok, 0);
        l.down(Action::Ok, 300);
        assert_eq!(l.tick(500), Some(Action::OkLong));
    })();
    })();
        (|| {
        let mut l = LongPress::new(500);
        assert_eq!(l.down(Action::Left, 0), Some(Action::Left));
        assert_eq!(l.up(Action::Left), None);
    })();
    }
}
