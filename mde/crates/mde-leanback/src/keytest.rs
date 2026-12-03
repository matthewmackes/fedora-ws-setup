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

/// Linux names for keys a media remote sends that the TV has nothing assigned to (from `linux/input-event-codes.h`),
/// so the tester can say which button it was instead of staying silent.
pub fn code_name(code: u16) -> &'static str {
    match code {
        167 => "Record", 168 => "Rewind", 163 => "Next track", 165 => "Previous track", 164 => "Play/Pause", 166 => "Stop",
        207 => "Play", 208 => "Fast forward", 200 => "Play", 201 => "Pause", 226 => "Media", 365 => "Guide (EPG)", 377 => "TV",
        385 => "Radio", 370 => "Subtitle", 372 => "Zoom", 389 => "DVD menu", 392 => "Audio", 393 => "Video", 398 => "Red",
        399 => "Green", 400 => "Yellow", 401 => "Blue", 402 => "Channel up", 403 => "Channel down", 407 => "Next",
        412 => "Previous", 358 => "Info", 362 => "Programs", 353 => "OK/Select", 352 => "OK", 369 => "Language",
        212 => "Camera/Pictures", 217 => "Search", 174 => "Exit", 172 => "Home", 113 => "Mute", 114 => "Volume down",
        115 => "Volume up", 142 => "Sleep", 128 => "Stop", 130 => "Again", 138 => "Help", 139 => "Menu", 28 => "Enter",
        10 => "9", 11 => "0", 2..=9 => "Number", 14 => "Backspace", 15 => "Tab", 1 => "Esc",
        // 0x160/0x161 duplicate 352/353 (OK / OK/Select) above — keep decimal arms only.
        521 => "Context menu", 0x1a1 => "Recorded TV", 0x1a2 => "Playlist",
        0x1a5 => "Photos", 0x1a6 => "Music", 0x1a7 => "Movies",
        _ => "unknown button",
    }
}

/// The line for a key the TV has no action for.
pub fn unassigned_line(code: u16) -> String {
    if let Some(t) = crate::hidremote::pseudo_text(code) {
        return format!("{t}  \u{2192}  nothing assigned yet");
    }
    format!("{}  \u{2192}  nothing assigned yet   [code {code}]", code_name(code))
}

/// The line for a key that arrived as a keyboard key (not a raw remote code) with nothing assigned: its name and keycode.
pub fn unassigned_key_line(name: &str, keycode: u32) -> String {
    format!("{name}  \u{2192}  nothing assigned yet   [key {keycode}]")
}

/// Like [`describe`], but when the raw code that arrived is known the button is named by that code, so two buttons that do
/// the same thing (Record and the Red key both act as Red) are told apart.
pub fn describe_with_code(a: Action, code: Option<u16>) -> String {
    let by_code = code.and_then(|c| BUTTONS.iter().find(|b| b.action == a && (b.consumer.contains(&c) || b.plain.contains(&c))));
    match by_code {
        Some(b) => format!("{}  \u{2192}  {}", b.name, a.name()),
        None => describe(a),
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

    /// A key was pressed that the TV has nothing assigned to: list it anyway, with its code, so it can be assigned.
    pub fn note_unassigned(&mut self, code: u16) {
        self.raw = None;
        self.seen.push(unassigned_line(code));
        if self.seen.len() > KEEP {
            self.seen.remove(0);
        }
    }

    /// A keyboard-style key with nothing assigned (the receiver's keyboard interface sends many remote buttons this way).
    pub fn note_unassigned_key(&mut self, name: &str, keycode: u32) {
        self.raw = None;
        self.seen.push(unassigned_key_line(name, keycode));
        if self.seen.len() > KEEP {
            self.seen.remove(0);
        }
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
        let raw = self.raw.take();
        let code = raw.as_deref().and_then(|r| r.strip_prefix("code ")).and_then(|n| n.parse::<u16>().ok());
        let mut line = describe_with_code(action, code);
        if let Some(raw) = raw {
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

    #[test]
    fn a_key_with_nothing_assigned_is_still_listed_with_its_name_and_code() {
        let mut t = KeyTester::new();
        t.note_unassigned(167);
        t.note_unassigned(9999);
        assert_eq!(t.lines(), ["unknown button  \u{2192}  nothing assigned yet   [code 9999]", "Record  \u{2192}  nothing assigned yet   [code 167]"]);
        for i in 0..12 {
            t.note_unassigned(1000 + i);
        }
        assert_eq!(t.count(), KEEP, "only the newest are kept");
    }

    #[test]
    fn a_keyboard_style_key_with_nothing_assigned_is_listed_with_its_name_and_keycode() {
        let mut t = KeyTester::new();
        t.note_unassigned_key("XF86Red", 232);
        assert_eq!(t.lines(), ["XF86Red  \u{2192}  nothing assigned yet   [key 232]"]);
    }

    #[test]
    fn two_buttons_that_do_the_same_are_told_apart_by_the_code_that_arrived() {
        assert!(describe_with_code(Action::Red, Some(398)).starts_with("Red  "), "{}", describe_with_code(Action::Red, Some(398)));
        assert!(describe_with_code(Action::Red, Some(167)).starts_with("Record  "));
        assert_eq!(describe_with_code(Action::Red, None), describe(Action::Red), "no code known: as before");
        assert_eq!(describe_with_code(Action::Red, Some(9999)), describe(Action::Red));
        let mut t = KeyTester::new();
        t.note_raw("code 398".into());
        t.handle(Action::Red, 0);
        assert_eq!(t.lines()[0], "Red  \u{2192}  Red   [code 398]");
    }
}
