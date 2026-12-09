//! One row of a Settings page and what the remote does to it. D-pad, OK and Back reach everything (R2).
//!
//! | kind    | Left / Right          | OK                         |
//! |---------|-----------------------|----------------------------|
//! | Choice  | previous / next (stop at the ends) | next, wrapping |
//! | Toggle  | off / on              | flip                       |
//! | Slider  | step down / up (Page keys x5) | nothing            |
//! | Action  | nothing               | run it                     |
//! | Text    | nothing               | open the keyboard          |
//! | Info    | nothing               | nothing                    |
//!
//! A row marked `pin` asks for the PIN before it changes or runs anything (Q30: destructive actions).

use crate::action::Action;

#[derive(Debug, Clone, PartialEq)]
pub enum RowKind {
    Choice { options: Vec<String>, selected: usize },
    Toggle(bool),
    Slider { min: i32, max: i32, step: i32, value: i32, unit: &'static str },
    Action { destructive: bool },
    Text { value: String, secret: bool },
    Info(String),
    /// A group title on a long page (W1408): drawn like a label, never focused, does nothing.
    Heading,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowEvent {
    None,
    /// The value changed; the page saves it.
    Changed,
    /// An Action row was run.
    Activated,
    /// OK on a Text row: open the on-screen keyboard for it.
    EditText,
    /// The row is PIN-protected and the gate is locked: show the PIN screen, then try again.
    NeedsPin,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    pub label: String,
    pub kind: RowKind,
    pub enabled: bool,
    /// Needs the admin PIN before it changes (destructive actions, remote access, formatting).
    pub pin: bool,
    pub hint: Option<String>,
}

impl Row {
    pub fn new(id: &str, label: &str, kind: RowKind) -> Self {
        Self { id: id.into(), label: label.into(), kind, enabled: true, pin: false, hint: None }
    }

    pub fn needs_pin(mut self) -> Self {
        self.pin = true;
        self
    }

    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }

    /// What the row shows on its right: the choice, `On`/`Off`, the number with its unit, the text (masked when secret).
    pub fn value_text(&self) -> String {
        match &self.kind {
            RowKind::Choice { options, selected } => options.get(*selected).cloned().unwrap_or_default(),
            RowKind::Toggle(on) => if *on { "On" } else { "Off" }.into(),
            RowKind::Slider { value, unit, .. } => format!("{value}{unit}"),
            RowKind::Action { .. } => String::new(),
            RowKind::Text { value, secret } => if *secret { "\u{2022}".repeat(value.chars().count()) } else { value.clone() },
            RowKind::Info(s) => s.clone(),
            RowKind::Heading => String::new(),
        }
    }

    pub fn is_heading(&self) -> bool {
        matches!(self.kind, RowKind::Heading)
    }

    /// Put an adjustable row back to the state whose `value_text()` was `shown` (W1410 Undo). False when nothing needed changing or
    /// the row cannot go there.
    pub fn restore(&mut self, shown: &str) -> bool {
        if self.value_text() == shown {
            return false;
        }
        match &mut self.kind {
            RowKind::Choice { options, selected } => match options.iter().position(|o| o == shown) {
                Some(i) => {
                    *selected = i;
                    true
                }
                None => false,
            },
            RowKind::Toggle(on) => {
                *on = shown == "On";
                true
            }
            RowKind::Slider { value, unit, .. } => match shown.strip_suffix(*unit).unwrap_or(shown).trim().parse::<i32>() {
                Ok(v) => {
                    *value = v;
                    true
                }
                Err(_) => false,
            },
            _ => false,
        }
    }

    /// Apply a key. `unlocked` is whether the PIN gate is open (or no PIN is set).
    pub fn handle(&mut self, action: Action, unlocked: bool) -> RowEvent {
        if !self.enabled {
            return RowEvent::None;
        }
        let ev = self.apply(action, false);
        if ev == RowEvent::None {
            return ev;
        }
        if self.pin && !unlocked {
            // Dry-run first so a locked row is not changed; only a key that would act asks for the PIN.
            return RowEvent::NeedsPin;
        }
        self.apply(action, true)
    }

    /// `commit` false = report what would happen without changing the row.
    fn apply(&mut self, action: Action, commit: bool) -> RowEvent {
        match &mut self.kind {
            RowKind::Choice { options, selected } => {
                let n = options.len();
                let next = match action {
                    Action::Left => selected.checked_sub(1),
                    Action::Right if *selected + 1 < n => Some(*selected + 1),
                    Action::Ok if n > 0 => Some((*selected + 1) % n),
                    _ => None,
                };
                match next {
                    Some(i) if i != *selected => {
                        if commit {
                            *selected = i;
                        }
                        RowEvent::Changed
                    }
                    _ => RowEvent::None,
                }
            }
            RowKind::Toggle(on) => {
                let want = match action {
                    Action::Ok => !*on,
                    Action::Left => false,
                    Action::Right => true,
                    _ => return RowEvent::None,
                };
                if want == *on {
                    return RowEvent::None;
                }
                if commit {
                    *on = want;
                }
                RowEvent::Changed
            }
            RowKind::Slider { min, max, step, value, .. } => {
                let delta = match action {
                    Action::Left => -*step,
                    Action::Right => *step,
                    Action::PageUp => *step * 5,
                    Action::PageDown => -*step * 5,
                    _ => return RowEvent::None,
                };
                let v = (*value + delta).clamp(*min, *max);
                if v == *value {
                    return RowEvent::None;
                }
                if commit {
                    *value = v;
                }
                RowEvent::Changed
            }
            RowKind::Action { .. } => {
                if action == Action::Ok {
                    RowEvent::Activated
                } else {
                    RowEvent::None
                }
            }
            RowKind::Text { .. } => {
                if action == Action::Ok {
                    RowEvent::EditText
                } else {
                    RowEvent::None
                }
            }
            RowKind::Info(_) | RowKind::Heading => RowEvent::None,
        }
    }

    /// Set a Text row's value (after the keyboard). False for other kinds.
    pub fn set_text(&mut self, v: &str) -> bool {
        match &mut self.kind {
            RowKind::Text { value, .. } => {
                *value = v.to_string();
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(sel: usize) -> Row {
        Row::new("q", "Quality", RowKind::Choice { options: vec!["Auto".into(), "720p".into(), "1080p".into()], selected: sel })
    }
    fn slider(v: i32) -> Row {
        Row::new("v", "Volume limit", RowKind::Slider { min: 50, max: 90, step: 10, value: v, unit: " %" })
    }

    #[test]
    fn a_choice_steps_stops_at_the_ends_and_ok_wraps() {
        let mut r = choice(0);
        assert_eq!(r.handle(Action::Left, true), RowEvent::None, "no wrap with Left");
        assert_eq!(r.handle(Action::Right, true), RowEvent::Changed);
        assert_eq!(r.value_text(), "720p");
        r.handle(Action::Right, true);
        assert_eq!(r.handle(Action::Right, true), RowEvent::None, "no wrap with Right");
        assert_eq!(r.handle(Action::Ok, true), RowEvent::Changed);
        assert_eq!(r.value_text(), "Auto", "OK wraps round");
    }

    #[test]
    fn a_toggle_flips_with_ok_and_left_right_set_it() {
        let mut r = Row::new("t", "HDR", RowKind::Toggle(false));
        assert_eq!(r.handle(Action::Left, true), RowEvent::None, "already off");
        assert_eq!(r.handle(Action::Ok, true), RowEvent::Changed);
        assert_eq!(r.value_text(), "On");
        assert_eq!(r.handle(Action::Right, true), RowEvent::None, "already on");
        assert_eq!(r.handle(Action::Left, true), RowEvent::Changed);
        assert_eq!(r.value_text(), "Off");
    }

    #[test]
    fn a_slider_steps_clamps_and_pages() {
        let mut r = slider(70);
        r.handle(Action::Right, true);
        assert_eq!(r.value_text(), "80 %");
        assert_eq!(r.handle(Action::PageUp, true), RowEvent::Changed);
        assert_eq!(r.value_text(), "90 %", "clamped to the maximum");
        assert_eq!(r.handle(Action::Right, true), RowEvent::None, "already at the maximum");
        r.handle(Action::PageDown, true);
        assert_eq!(r.value_text(), "50 %");
        assert_eq!(r.handle(Action::Ok, true), RowEvent::None);
    }

    #[test]
    fn actions_and_text_rows_report_what_to_do() {
        let mut a = Row::new("c", "Clear cache", RowKind::Action { destructive: false });
        assert_eq!(a.handle(Action::Ok, true), RowEvent::Activated);
        assert_eq!(a.handle(Action::Right, true), RowEvent::None);
        let mut t = Row::new("n", "Name", RowKind::Text { value: "Living Room".into(), secret: false });
        assert_eq!(t.handle(Action::Ok, true), RowEvent::EditText);
        assert!(t.set_text("Den") && t.value_text() == "Den");
        assert!(!a.set_text("x"));
        let secret = Row::new("p", "Wi-Fi password", RowKind::Text { value: "hunter2".into(), secret: true });
        assert_eq!(secret.value_text(), "\u{2022}".repeat(7), "a secret is never shown");
        let info = Row::new("i", "Version", RowKind::Info("2026.0".into()));
        assert_eq!((info.value_text().as_str(), Row::clone(&info).handle(Action::Ok, true)), ("2026.0", RowEvent::None));
    }

    #[test]
    fn a_bare_right_or_left_never_runs_an_action_row() {
        // W1438: a burst of Right presses reached Settings; only OK may run an action (and a PIN row asks first).
        for kind in [false, true] {
            let mut a = Row::new("system.install", "Install", RowKind::Action { destructive: kind });
            for key in [Action::Right, Action::Left, Action::Up, Action::Down, Action::PageUp, Action::PageDown] {
                assert_eq!(a.handle(key, true), RowEvent::None, "{key:?}");
            }
        }
    }

    #[test]
    fn a_disabled_row_ignores_every_key() {
        let mut r = choice(0).disabled();
        for a in [Action::Ok, Action::Left, Action::Right] {
            assert_eq!(r.handle(a, true), RowEvent::None);
        }
        assert_eq!(r.value_text(), "Auto");
    }

    #[test]
    fn a_pin_row_asks_for_the_pin_and_changes_nothing_until_unlocked() {
        let mut r = Row::new("ssh", "SSH access", RowKind::Toggle(false)).needs_pin();
        assert_eq!(r.handle(Action::Ok, false), RowEvent::NeedsPin);
        assert_eq!(r.value_text(), "Off", "locked: untouched");
        assert_eq!(r.handle(Action::Ok, true), RowEvent::Changed);
        assert_eq!(r.value_text(), "On");
        // A key that would do nothing never asks for the PIN.
        assert_eq!(r.handle(Action::Up, false), RowEvent::None);
        let mut wipe = Row::new("wipe", "Reset", RowKind::Action { destructive: true }).needs_pin();
        assert_eq!(wipe.handle(Action::Ok, false), RowEvent::NeedsPin);
        assert_eq!(wipe.handle(Action::Ok, true), RowEvent::Activated);
    }
}
