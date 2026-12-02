//! The safe-mode screen model (W1193): shown after the host crashed three times in ten minutes (the session's
//! crash counter, W1133). It offers the few things that can get the box working again, in the order a person
//! would try them: carry on normally, open diagnostics, roll back the last update, reset the settings. The two
//! that change the box ask for the admin PIN when one is set and for a second OK to confirm (so a stray press
//! never wipes anything). Pure: the host carries out the chosen option.

use leanback::action::Action;
use leanback::screen::{Effect, Route, Screen};

pub const ROUTE_KEY: &str = "tv.safemode";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Option_ {
    /// Clear the flag and start the normal TV session again.
    Continue,
    Diagnostics,
    /// Revert to the snapshot taken before the last update (only offered when there is one).
    Rollback,
    /// Back to default settings; media and the PIN-protected data stay.
    ResetSettings,
}

impl Option_ {
    pub fn label(self) -> &'static str {
        match self {
            Option_::Continue => "Try starting normally",
            Option_::Diagnostics => "View diagnostics",
            Option_::Rollback => "Undo the last update",
            Option_::ResetSettings => "Reset settings",
        }
    }

    pub fn changes_the_box(self) -> bool {
        matches!(self, Option_::Rollback | Option_::ResetSettings)
    }

    pub fn key(self) -> &'static str {
        match self {
            Option_::Continue => "continue",
            Option_::Diagnostics => "diagnostics",
            Option_::Rollback => "rollback",
            Option_::ResetSettings => "reset",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Choosing,
    /// Waiting for the PIN screen (the host sends `pin_ok` when it passes).
    NeedsPin(Option_),
    /// Asked "Are you sure?" for a changing option.
    Confirming(Option_),
}

pub struct SafeMode {
    options: Vec<Option_>,
    focus: usize,
    phase: Phase,
    has_pin: bool,
}

impl SafeMode {
    /// `snapshot_available`: there is a pre-update snapshot to roll back to. `has_pin`: an admin PIN is set.
    pub fn new(snapshot_available: bool, has_pin: bool) -> Self {
        let mut options = vec![Option_::Continue, Option_::Diagnostics];
        if snapshot_available {
            options.push(Option_::Rollback);
        }
        options.push(Option_::ResetSettings);
        SafeMode { options, focus: 0, phase: Phase::Choosing, has_pin }
    }

    pub fn options(&self) -> &[Option_] {
        &self.options
    }

    pub fn focused_option(&self) -> Option_ {
        self.options[self.focus]
    }

    pub fn is_confirming(&self) -> bool {
        matches!(self.phase, Phase::Confirming(_))
    }

    pub fn waiting_for_pin(&self) -> bool {
        matches!(self.phase, Phase::NeedsPin(_))
    }

    /// The PIN screen passed for the pending option: move on to the confirmation.
    pub fn pin_ok(&mut self) {
        if let Phase::NeedsPin(o) = self.phase {
            self.phase = Phase::Confirming(o);
        }
    }

    /// The PIN screen was cancelled or failed.
    pub fn pin_cancelled(&mut self) {
        if matches!(self.phase, Phase::NeedsPin(_)) {
            self.phase = Phase::Choosing;
        }
    }
}

impl Screen for SafeMode {
    fn route(&self) -> Route {
        Route::Other(ROUTE_KEY.into())
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        match self.phase {
            Phase::NeedsPin(_) => Vec::new(),
            Phase::Confirming(o) => match action {
                Action::Ok => {
                    self.phase = Phase::Choosing;
                    vec![Effect::Custom(format!("safemode:{}", o.key()))]
                }
                Action::Back => {
                    self.phase = Phase::Choosing;
                    Vec::new()
                }
                _ => Vec::new(),
            },
            Phase::Choosing => match action {
                Action::Up => {
                    self.focus = self.focus.saturating_sub(1);
                    Vec::new()
                }
                Action::Down => {
                    self.focus = (self.focus + 1).min(self.options.len() - 1);
                    Vec::new()
                }
                Action::Ok => {
                    let o = self.focused_option();
                    if !o.changes_the_box() {
                        return vec![Effect::Custom(format!("safemode:{}", o.key()))];
                    }
                    self.phase = if self.has_pin { Phase::NeedsPin(o) } else { Phase::Confirming(o) };
                    if self.has_pin {
                        vec![Effect::Custom("safemode:ask-pin".into())]
                    } else {
                        Vec::new()
                    }
                }
                _ => Vec::new(),
            },
        }
    }

    fn captures_back(&self) -> bool {
        // Back never leaves safe mode (there is nowhere to go back to); it only cancels a confirmation.
        true
    }

    fn focused(&self) -> Option<u32> {
        Some(self.focus as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(s: &str) -> Vec<Effect> {
        vec![Effect::Custom(s.into())]
    }

    #[test]
    fn rollback_is_offered_only_when_there_is_a_snapshot() {
        let with = SafeMode::new(true, false);
        let without = SafeMode::new(false, false);
        assert!(with.options().contains(&Option_::Rollback));
        assert!(!without.options().contains(&Option_::Rollback));
        assert_eq!(without.options(), [Option_::Continue, Option_::Diagnostics, Option_::ResetSettings]);
    }

    #[test]
    fn harmless_options_act_at_once() {
        let mut s = SafeMode::new(true, true);
        assert_eq!(s.handle(Action::Ok, 0), fx("safemode:continue"));
        s.handle(Action::Down, 0);
        assert_eq!(s.handle(Action::Ok, 0), fx("safemode:diagnostics"));
    }

    #[test]
    fn a_changing_option_needs_a_second_ok_and_back_cancels() {
        let mut s = SafeMode::new(false, false); // no PIN set
        s.handle(Action::Down, 0);
        s.handle(Action::Down, 0); // Reset settings
        assert_eq!(s.focused_option(), Option_::ResetSettings);
        assert!(s.handle(Action::Ok, 0).is_empty() && s.is_confirming(), "first OK only asks");
        assert!(s.handle(Action::Back, 0).is_empty() && !s.is_confirming(), "Back cancels");
        s.handle(Action::Ok, 0);
        assert_eq!(s.handle(Action::Ok, 0), fx("safemode:reset"), "second OK does it");
    }

    #[test]
    fn with_a_pin_set_the_pin_comes_before_the_confirmation() {
        let mut s = SafeMode::new(true, true);
        s.handle(Action::Down, 0);
        s.handle(Action::Down, 0); // Rollback
        assert_eq!(s.handle(Action::Ok, 0), fx("safemode:ask-pin"));
        assert!(s.waiting_for_pin());
        assert!(s.handle(Action::Ok, 0).is_empty(), "keys do nothing while the PIN screen is up");
        s.pin_ok();
        assert!(s.is_confirming());
        assert_eq!(s.handle(Action::Ok, 0), fx("safemode:rollback"));
        // A cancelled PIN goes back to the list and nothing happens.
        let mut t = SafeMode::new(true, true);
        t.handle(Action::Down, 0);
        t.handle(Action::Down, 0);
        t.handle(Action::Ok, 0);
        t.pin_cancelled();
        assert!(!t.waiting_for_pin() && !t.is_confirming());
    }

    #[test]
    fn focus_stays_in_range_and_back_never_leaves_safe_mode() {
        let mut s = SafeMode::new(false, false);
        for _ in 0..10 {
            s.handle(Action::Down, 0);
        }
        assert_eq!(s.focused_option(), Option_::ResetSettings);
        for _ in 0..10 {
            s.handle(Action::Up, 0);
        }
        assert_eq!(s.focused_option(), Option_::Continue);
        assert!(s.captures_back());
        assert!(s.handle(Action::Back, 0).is_empty());
        assert_eq!(s.route(), Route::Other("tv.safemode".into()));
    }
}
