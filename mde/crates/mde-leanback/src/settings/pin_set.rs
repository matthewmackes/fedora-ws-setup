//! Setting a new admin PIN (W1148): type it, type it again, and only when both match is `pin-set:<digits>` emitted (the
//! host stores a salted hash and forgets the digits). Same keys as the entry screen: digit keys, or Up/Down to pick a digit
//! and Right to add it; Back deletes, then goes back a step, then cancels. Dots only on screen.

use super::pin::{is_valid_pin, MAX_DIGITS, MIN_DIGITS};
use crate::{Action, Effect, Route, Screen};

pub const ROUTE: &str = "settings-pin-set";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Enter,
    Confirm,
}

pub struct PinSet {
    stage: Stage,
    first: String,
    digits: String,
    picker: u8,
    message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetView {
    pub heading: &'static str,
    pub dots: usize,
    pub slots: usize,
    pub picker: u8,
    pub message: String,
}

impl Default for PinSet {
    fn default() -> Self {
        Self::new()
    }
}

impl PinSet {
    pub fn new() -> Self {
        Self { stage: Stage::Enter, first: String::new(), digits: String::new(), picker: 0, message: String::new() }
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    pub fn view(&self) -> SetView {
        SetView { heading: if self.stage == Stage::Enter { "Choose a new PIN (4 to 8 digits)" } else { "Enter it again to confirm" }, dots: self.digits.len(), slots: MAX_DIGITS, picker: self.picker, message: self.message.clone() }
    }

    fn add(&mut self, n: u8) {
        if self.digits.len() < MAX_DIGITS {
            self.digits.push((b'0' + n) as char);
            self.message.clear();
        }
    }

    fn submit(&mut self) -> Vec<Effect> {
        if !is_valid_pin(&self.digits) {
            self.message = format!("A PIN has {MIN_DIGITS} to {MAX_DIGITS} digits");
            return vec![];
        }
        match self.stage {
            Stage::Enter => {
                self.first = std::mem::take(&mut self.digits);
                self.stage = Stage::Confirm;
                self.message.clear();
                vec![]
            }
            Stage::Confirm => {
                let second = std::mem::take(&mut self.digits);
                if second == self.first {
                    let pin = std::mem::take(&mut self.first);
                    vec![Effect::Custom(format!("pin-set:{pin}")), Effect::Pop]
                } else {
                    self.first.clear();
                    self.stage = Stage::Enter;
                    self.message = "The two PINs did not match. Start again".into();
                    vec![]
                }
            }
        }
    }
}

impl Screen for PinSet {
    fn route(&self) -> Route {
        Route::Other(ROUTE.into())
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        match action {
            Action::Digit(n) if n <= 9 => self.add(n),
            Action::Up => self.picker = (self.picker + 1) % 10,
            Action::Down => self.picker = (self.picker + 9) % 10,
            Action::Right => self.add(self.picker),
            Action::Left | Action::Back => {
                if self.digits.pop().is_none() && self.stage == Stage::Confirm {
                    // Nothing typed on the confirm step: go back to choosing.
                    self.stage = Stage::Enter;
                    self.first.clear();
                }
            }
            Action::Ok => return self.submit(),
            _ => {}
        }
        Vec::new()
    }

    /// Back deletes a digit, or steps back from the confirm screen; only on a fresh first step does it cancel.
    fn captures_back(&self) -> bool {
        !self.digits.is_empty() || self.stage == Stage::Confirm
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_pin(s: &mut PinSet, pin: &str) {
        for c in pin.chars() {
            s.handle(Action::Digit(c.to_digit(10).unwrap() as u8), 0);
        }
    }

    #[test]
    fn matching_twice_emits_the_pin_once_and_pops() {
        let mut s = PinSet::new();
        type_pin(&mut s, "4829");
        assert!(s.handle(Action::Ok, 0).is_empty());
        assert_eq!((s.stage(), s.view().dots), (Stage::Confirm, 0));
        type_pin(&mut s, "4829");
        assert_eq!(s.handle(Action::Ok, 0), vec![Effect::Custom("pin-set:4829".into()), Effect::Pop]);
        assert_eq!(s.view().dots, 0, "nothing is kept");
    }

    #[test]
    fn a_mismatch_starts_again_with_a_message_and_too_short_or_empty_is_refused_in_place() {
        let mut s = PinSet::new();
        type_pin(&mut s, "123");
        assert!(s.handle(Action::Ok, 0).is_empty());
        assert!(s.view().message.contains("4 to 8") && s.stage() == Stage::Enter && s.view().dots == 3);
        type_pin(&mut s, "4");
        s.handle(Action::Ok, 0);
        type_pin(&mut s, "9999");
        assert!(s.handle(Action::Ok, 0).is_empty());
        assert_eq!(s.stage(), Stage::Enter);
        assert!(s.view().message.contains("did not match"));
        // And the right pair after that works.
        type_pin(&mut s, "5555");
        s.handle(Action::Ok, 0);
        type_pin(&mut s, "5555");
        assert_eq!(s.handle(Action::Ok, 0)[0], Effect::Custom("pin-set:5555".into()));
    }

    #[test]
    fn back_deletes_then_steps_back_then_cancels_and_the_picker_wraps() {
        let mut s = PinSet::new();
        assert!(!s.captures_back(), "a fresh first step: Back cancels");
        type_pin(&mut s, "12");
        assert!(s.captures_back());
        s.handle(Action::Back, 0);
        s.handle(Action::Back, 0);
        assert!(!s.captures_back());
        type_pin(&mut s, "1234");
        s.handle(Action::Ok, 0);
        assert!(s.captures_back(), "on the confirm step Back goes back instead of cancelling");
        s.handle(Action::Back, 0);
        assert_eq!(s.stage(), Stage::Enter);
        // Picker without a keypad.
        let mut p = PinSet::new();
        p.handle(Action::Down, 0);
        assert_eq!(p.view().picker, 9);
        p.handle(Action::Right, 0);
        assert_eq!(p.view().dots, 1);
        assert_eq!(p.route(), Route::Other(ROUTE.into()));
    }

    #[test]
    fn at_most_eight_digits_and_the_view_never_holds_them() {
        let mut s = PinSet::new();
        type_pin(&mut s, "1234567890123");
        assert_eq!(s.view().dots, 8);
        assert!(!format!("{:?}", s.view()).contains("12345678"));
    }
}
