//! The remote tester (W1170): every key you press is listed with what the TV understood by it, so a remote that is
//! half-working (or a keymap that is wrong) is easy to see. It leaves with Back pressed twice within two seconds (the first
//! Back is itself a key worth testing, so it is shown too). Pure: the host draws [`KeyTester::lines`].

use crate::mce::BUTTONS;
use crate::{Action, Effect, Route, Screen};

pub const ROUTE: &str = "keytest";
/// The second Back must follow within this long.
pub const LEAVE_WITHIN_MS: u64 = 2_000;
const KEEP: usize = 8;

/// What the TV understood: the Media Center button the action belongs to, then the action itself.
pub fn describe(a: Action) -> String {
    match BUTTONS.iter().find(|b| b.action == a) {
        Some(b) => format!("{}  \u{2192}  {}", b.name, a.name()),
        None => a.name(),
    }
}

#[derive(Default)]
pub struct KeyTester {
    seen: Vec<String>,
    last_back_ms: Option<u64>,
    /// The raw key code that arrived just before the next action (`code 352`), shown beside what the TV made of it.
    raw: Option<String>,
}

impl KeyTester {
    pub fn new() -> Self {
        Self::default()
    }

    /// Newest first, at most eight.
    pub fn lines(&self) -> Vec<String> {
        self.seen.iter().rev().cloned().collect()
    }

    /// The raw code of the key about to be reported (kept until the action for it arrives).
    pub fn note_raw(&mut self, raw: String) {
        self.raw = Some(raw);
    }

    pub fn count(&self) -> usize {
        self.seen.len()
    }
}

impl Screen for KeyTester {
    fn route(&self) -> Route {
        Route::Other(ROUTE.into())
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        let mut line = describe(action);
        if let Some(raw) = self.raw.take() {
            line.push_str(&format!("   [{raw}]"));
        }
        if action == Action::Back {
            if self.last_back_ms.is_some_and(|t| now_ms.saturating_sub(t) <= LEAVE_WITHIN_MS) {
                return vec![Effect::Pop];
            }
            self.last_back_ms = Some(now_ms);
            line.push_str("   (press Back again to leave)");
        } else {
            self.last_back_ms = None;
        }
        self.seen.push(line);
        if self.seen.len() > KEEP {
            self.seen.remove(0);
        }
        Vec::new()
    }

    /// Every key, Back included, is a test: the screen takes it (the double Back leaves).
    fn captures_back(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_key_is_listed_newest_first_with_its_remote_button_name_and_unknown_ones_by_action() {
        let mut t = KeyTester::new();
        t.handle(Action::Ok, 0);
        t.handle(Action::Next, 1);
        t.handle(Action::Digit(5), 2);
        let l = t.lines();
        assert_eq!(l.len(), 3);
        assert!(l[0].contains("Digit5") && !l[0].contains('\u{2192}'), "a digit has no named button: {}", l[0]);
        assert!(l[1].contains("Skip") && l[1].contains("Next"), "{}", l[1]);
        assert!(l[2].contains("OK") && l[2].contains("Ok"), "{}", l[2]);
    }

    #[test]
    fn the_raw_code_is_shown_beside_what_the_tv_understood_and_only_once() {
        let mut t = KeyTester::new();
        t.note_raw("code 352".into());
        t.handle(Action::Ok, 0);
        t.handle(Action::Down, 1); // no raw this time (a keyboard, say)
        let l = t.lines();
        assert!(l[1].contains("OK / Enter") && l[1].ends_with("[code 352]"), "{}", l[1]);
        assert!(!l[0].contains('['), "{}", l[0]);
    }

    #[test]
    fn only_the_last_eight_are_kept() {
        let mut t = KeyTester::new();
        for i in 0..20u64 {
            t.handle(Action::Down, i);
        }
        assert_eq!(t.lines().len(), 8);
        assert_eq!(t.count(), 8);
    }

    #[test]
    fn back_is_shown_once_and_leaves_only_when_pressed_twice_quickly() {
        let mut t = KeyTester::new();
        assert!(t.handle(Action::Back, 0).is_empty());
        assert!(t.lines()[0].contains("press Back again"));
        assert_eq!(t.handle(Action::Back, 1_000), vec![Effect::Pop], "second Back within two seconds leaves");
        // Too slow: the second Back is just another key.
        let mut s = KeyTester::new();
        s.handle(Action::Back, 0);
        assert!(s.handle(Action::Back, 2_001).is_empty());
        // Another key in between starts over.
        let mut u = KeyTester::new();
        u.handle(Action::Back, 0);
        u.handle(Action::Up, 100);
        assert!(u.handle(Action::Back, 200).is_empty());
        assert!(u.captures_back());
        assert_eq!(u.route(), Route::Other(ROUTE.into()));
    }
}
