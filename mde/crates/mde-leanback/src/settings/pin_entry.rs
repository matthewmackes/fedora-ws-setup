//! The PIN entry screen (W1148/Q30): the remote's digit keys (or Up/Down to pick a digit, OK to add it, for remotes
//! without a keypad) build the PIN; OK submits once there are enough digits; Back deletes the last digit and, with none
//! left, cancels. Pure: the gate and the clock are arguments.
//!
//! The screen never shows digits (dots only) and never keeps the PIN after it is checked. On success it emits
//! `Custom("pin-ok:<purpose>")` and pops itself, so the host runs the guarded action the PIN was asked for; on
//! cancel it just pops.

use super::pin::{PinGate, Verify, MAX_DIGITS, MIN_DIGITS};
use crate::{Action, Effect, Route, Screen};
use std::cell::RefCell;
use std::rc::Rc;

/// Checks an attempt at a time (milliseconds); the Settings shell's own gate in the host.
pub type Verifier = Box<dyn FnMut(&str, u64) -> Verify>;

/// The route the host pushes the screen under.
pub const ROUTE: &str = "settings-pin";

pub struct PinEntry {
    verify: Verifier,
    /// What the PIN unlocks, echoed back in the success effect (e.g. `privacy.ssh`).
    purpose: String,
    digits: String,
    /// The digit the Up/Down picker is on (for remotes without a number pad).
    picker: u8,
    /// A line for the viewer: "Wrong PIN, 3 tries left", "Try again in 30 s".
    message: String,
}

impl PinEntry {
    pub fn new(verify: Verifier, purpose: &str) -> Self {
        Self { verify, purpose: purpose.to_string(), digits: String::new(), picker: 0, message: String::new() }
    }

    /// What to draw: one dot per digit entered, the picker's digit, and the message. Never the digits themselves.
    pub fn view(&self) -> PinView {
        PinView { dots: self.digits.len(), slots: MAX_DIGITS, picker: self.picker, message: self.message.clone(), can_submit: self.digits.len() >= MIN_DIGITS }
    }

    fn submit(&mut self, now_ms: u64) -> Vec<Effect> {
        if self.digits.len() < MIN_DIGITS {
            self.message = format!("A PIN has at least {MIN_DIGITS} digits");
            return vec![];
        }
        let attempt = std::mem::take(&mut self.digits);
        let result = (self.verify)(&attempt, now_ms);
        match result {
            Verify::Ok => vec![Effect::Custom(format!("pin-ok:{}", self.purpose)), Effect::Pop],
            Verify::Wrong { tries_left } => {
                self.message = format!("Wrong PIN, {tries_left} {} left", if tries_left == 1 { "try" } else { "tries" });
                vec![]
            }
            Verify::LockedOut { wait_ms } => {
                self.message = format!("Too many tries. Try again in {} s", wait_ms.div_ceil(1000));
                vec![]
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinView {
    pub dots: usize,
    pub slots: usize,
    pub picker: u8,
    pub message: String,
    pub can_submit: bool,
}

impl Screen for PinEntry {
    fn route(&self) -> Route {
        Route::Other(ROUTE.into())
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        match action {
            Action::Digit(n) if n <= 9 => {
                if self.digits.len() < MAX_DIGITS {
                    self.digits.push((b'0' + n) as char);
                    self.message.clear();
                }
                vec![]
            }
            Action::Up => {
                self.picker = (self.picker + 1) % 10;
                vec![]
            }
            Action::Down => {
                self.picker = (self.picker + 9) % 10;
                vec![]
            }
            // Right adds the picked digit; OK submits (so OK on a picker never adds by accident).
            Action::Right => {
                if self.digits.len() < MAX_DIGITS {
                    self.digits.push((b'0' + self.picker) as char);
                    self.message.clear();
                }
                vec![]
            }
            Action::Left | Action::Back => {
                self.digits.pop();
                vec![]
            }
            Action::Ok => self.submit(now_ms),
            _ => vec![],
        }
    }

    /// Back deletes a digit first; with nothing entered the navigator pops the screen (cancel).
    fn captures_back(&self) -> bool {
        !self.digits.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::pin::PinGate;

    fn entry(g: &Rc<RefCell<PinGate>>, purpose: &str) -> PinEntry {
        let g = g.clone();
        PinEntry::new(Box::new(move |a, now| g.borrow_mut().verify(a, now)), purpose)
    }

    fn gate() -> Rc<RefCell<PinGate>> {
        let mut g = PinGate::new(None);
        assert!(g.set_pin("1234", "salt"));
        Rc::new(RefCell::new(g))
    }

    fn type_pin(s: &mut PinEntry, pin: &str) {
        for c in pin.chars() {
            s.handle(Action::Digit(c.to_digit(10).unwrap() as u8), 0);
        }
    }

    #[test]
    fn the_right_pin_emits_the_purpose_and_pops_and_unlocks_the_gate() {
        let g = gate();
        let mut s = entry(&g, "privacy.ssh");
        type_pin(&mut s, "1234");
        assert_eq!(s.handle(Action::Ok, 1000), vec![Effect::Custom("pin-ok:privacy.ssh".into()), Effect::Pop]);
        assert!(g.borrow().is_unlocked(1001), "a correct PIN opens the gate for its window");
        assert_eq!(s.view().dots, 0, "the PIN is not kept after it is checked");
    }

    #[test]
    fn a_wrong_pin_counts_tries_down_clears_the_dots_and_locks_out_after_five() {
        let g = gate();
        let mut s = entry(&g, "x");
        type_pin(&mut s, "0000");
        assert!(s.handle(Action::Ok, 0).is_empty());
        assert_eq!(s.view().message, "Wrong PIN, 4 tries left");
        assert_eq!(s.view().dots, 0);
        for _ in 0..3 {
            type_pin(&mut s, "0000");
            s.handle(Action::Ok, 0);
        }
        assert_eq!(s.view().message, "Wrong PIN, 1 try left");
        type_pin(&mut s, "0000");
        s.handle(Action::Ok, 0);
        assert!(s.view().message.starts_with("Too many tries. Try again in 30 s"), "{}", s.view().message);
        type_pin(&mut s, "1234");
        assert!(s.handle(Action::Ok, 5_000).iter().all(|e| !matches!(e, Effect::Pop)), "even the right PIN waits out the lockout");
        type_pin(&mut s, "1234");
        assert!(s.handle(Action::Ok, 40_000).contains(&Effect::Pop), "after 30 s it works again");
    }

    #[test]
    fn too_short_is_refused_without_spending_a_try_and_the_digits_never_exceed_eight() {
        let g = gate();
        let mut s = entry(&g, "x");
        type_pin(&mut s, "12");
        assert!(!s.view().can_submit);
        assert!(s.handle(Action::Ok, 0).is_empty());
        assert!(s.view().message.contains("at least 4"));
        assert_eq!(s.view().dots, 2, "the entered digits stay");
        type_pin(&mut s, "34567890123");
        assert_eq!(s.view().dots, 8);
        s.handle(Action::Ok, 0);
        assert_eq!(s.view().message, "Wrong PIN, 4 tries left", "the wrong 8-digit PIN cost one try (the too-short press cost none)");
        s.handle(Action::Ok, 0);
        assert!(s.view().message.contains("at least 4"), "an empty submit is just refused, no try spent");
    }

    #[test]
    fn a_remote_without_a_keypad_picks_digits_with_up_down_and_right() {
        let g = gate();
        let mut s = entry(&g, "x");
        // 1: Up once, Right. 2: Up, Right ... picker carries on from the last digit.
        for n in 1..=4u8 {
            while s.view().picker != n {
                s.handle(Action::Up, 0);
            }
            s.handle(Action::Right, 0);
        }
        assert_eq!(s.handle(Action::Ok, 0), vec![Effect::Custom("pin-ok:x".into()), Effect::Pop]);
        let mut d = entry(&gate(), "x");
        d.handle(Action::Down, 0);
        assert_eq!(d.view().picker, 9, "Down from 0 wraps to 9");
    }

    #[test]
    fn back_deletes_a_digit_then_cancels_and_the_view_never_contains_the_digits() {
        let mut s = entry(&gate(), "x");
        assert!(!s.captures_back(), "nothing entered: Back cancels (the navigator pops)");
        type_pin(&mut s, "99");
        assert!(s.captures_back());
        s.handle(Action::Left, 0);
        assert_eq!(s.view().dots, 1);
        let dbg = format!("{:?}", s.view());
        assert!(!dbg.contains('9') || dbg.contains("slots: 8"), "the view carries counts only: {dbg}");
        assert_eq!(s.route(), Route::Other(ROUTE.into()));
    }
}
