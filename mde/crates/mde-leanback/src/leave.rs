//! The leave prompt on MDE TV (W1146): Back at Home on the set-top box does not "return to the desktop"; it asks
//! what the viewer wants: Sleep, Restart or Power off. Pure `Screen`; the host carries out `power:<what>`.
//! Focus starts on "Stay here", so an OK pressed by accident only closes the prompt; Sleep, Restart and Power off are chosen
//! with Up and all need a second OK within five seconds, so a stray press never takes the TV down in the middle of something. (Sleep used to act at once; a box with no keyboard
//! cannot always be woken, and one stray OK left the test box unreachable.)

use crate::action::Action;
use crate::screen::{Effect, Route, Screen};

pub const ROUTE_KEY: &str = "tv.leave";
pub const CONFIRM_MS: u64 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Sleep,
    Restart,
    PowerOff,
    Cancel,
}

impl Choice {
    pub const ALL: [Choice; 4] = [Choice::Sleep, Choice::Restart, Choice::PowerOff, Choice::Cancel];

    pub fn label(self) -> &'static str {
        match self {
            Choice::Sleep => "Sleep",
            Choice::Restart => "Restart",
            Choice::PowerOff => "Power off",
            Choice::Cancel => "Stay here",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Choice::Sleep => "sleep",
            Choice::Restart => "restart",
            Choice::PowerOff => "poweroff",
            Choice::Cancel => "cancel",
        }
    }

    fn needs_confirm(self) -> bool {
        matches!(self, Choice::Sleep | Choice::Restart | Choice::PowerOff)
    }
}

pub struct LeavePrompt {
    focus: usize,
    armed: Option<(Choice, u64)>,
}

impl Default for LeavePrompt {
    fn default() -> Self {
        // It opens on "Stay here": pressing OK (even twice, even by accident, even from a remote that repeats keys) must
        // never put the TV to sleep. Sleep, Restart and Power off are one or more deliberate Up presses away.
        Self { focus: Choice::ALL.len() - 1, armed: None }
    }
}

impl LeavePrompt {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn focused(&self) -> Choice {
        Choice::ALL[self.focus]
    }

    /// The choice waiting for its second OK, if any.
    pub fn armed(&self) -> Option<Choice> {
        self.armed.map(|(c, _)| c)
    }
}

impl Screen for LeavePrompt {
    fn route(&self) -> Route {
        Route::Other(ROUTE_KEY.into())
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        match action {
            Action::Up | Action::Left => {
                self.focus = self.focus.saturating_sub(1);
                self.armed = None;
                Vec::new()
            }
            Action::Down | Action::Right => {
                self.focus = (self.focus + 1).min(Choice::ALL.len() - 1);
                self.armed = None;
                Vec::new()
            }
            Action::Back | Action::Home => {
                // Home (and Back) close the prompt without powering anything; the viewer is already "home".
                self.armed = None;
                vec![Effect::Pop]
            }
            Action::Ok => {
                let c = self.focused();
                if c == Choice::Cancel {
                    return vec![Effect::Pop];
                }
                if !c.needs_confirm() {
                    return vec![Effect::Custom(format!("power:{}", c.key()))];
                }
                match self.armed {
                    Some((a, at)) if a == c && now_ms.saturating_sub(at) <= CONFIRM_MS => {
                        self.armed = None;
                        vec![Effect::Custom(format!("power:{}", c.key()))]
                    }
                    _ => {
                        self.armed = Some((c, now_ms));
                        Vec::new()
                    }
                }
            }
            _ => Vec::new(),
        }
    }

    fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
        if self.armed.is_some_and(|(_, at)| now_ms.saturating_sub(at) > CONFIRM_MS) {
            self.armed = None;
        }
        Vec::new()
    }

    fn captures_back(&self) -> bool {
        false
    }

    fn focused(&self) -> Option<u32> {
        Some(self.focus as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom(s: &str) -> Vec<Effect> {
        vec![Effect::Custom(s.into())]
    }

    /// Move the focus from where the prompt opens ("Stay here") up to `choice`.
    fn focus(p: &mut LeavePrompt, choice: Choice) {
        for _ in 0..4 {
            if p.focused() == choice {
                return;
            }
            p.handle(Action::Up, 0);
        }
    }

    #[test]
    fn it_opens_on_stay_here_so_any_number_of_stray_oks_only_close_it_and_never_sleep_the_tv() {
        let mut p = LeavePrompt::new();
        assert_eq!(p.focused(), Choice::Cancel);
        assert_eq!(p.handle(Action::Ok, 0), vec![Effect::Pop]);
        // A remote that repeats OK: every press is Stay here, nothing else.
        for t in 0..10 {
            let mut q = LeavePrompt::new();
            assert!(q.handle(Action::Ok, t).iter().all(|e| !matches!(e, Effect::Custom(_))));
        }
    }

    #[test]
    fn sleep_is_chosen_with_up_and_needs_a_second_ok_like_the_others() {
        let mut p = LeavePrompt::new();
        focus(&mut p, Choice::Sleep);
        assert_eq!(p.focused(), Choice::Sleep);
        assert!(p.handle(Action::Ok, 0).is_empty(), "the first OK only arms it");
        assert_eq!(p.armed(), Some(Choice::Sleep));
        assert_eq!(p.handle(Action::Ok, 500), custom("power:sleep"));
        // Too late: the second OK only arms it again.
        let mut q = LeavePrompt::new();
        focus(&mut q, Choice::Sleep);
        q.handle(Action::Ok, 0);
        assert!(q.handle(Action::Ok, CONFIRM_MS + 1).is_empty());
    }

    #[test]
    fn restart_and_power_off_need_a_second_ok_within_five_seconds() {
        let mut p = LeavePrompt::new();
        focus(&mut p, Choice::Restart);
        assert_eq!(p.focused(), Choice::Restart);
        assert!(p.handle(Action::Ok, 1000).is_empty() && p.armed() == Some(Choice::Restart));
        assert_eq!(p.handle(Action::Ok, 1000 + CONFIRM_MS), custom("power:restart"));
        // Too late: the second OK only arms it again.
        let mut q = LeavePrompt::new();
        focus(&mut q, Choice::PowerOff);
        q.handle(Action::Ok, 0);
        assert!(q.handle(Action::Ok, CONFIRM_MS + 1).is_empty(), "expired");
        assert_eq!(q.handle(Action::Ok, CONFIRM_MS + 2), custom("power:poweroff"));
    }

    #[test]
    fn moving_focus_or_waiting_disarms_and_cancel_and_back_just_close() {
        let mut p = LeavePrompt::new();
        focus(&mut p, Choice::Restart);
        p.handle(Action::Ok, 0);
        p.handle(Action::Down, 1);
        assert_eq!(p.armed(), None, "moving disarms");
        p.handle(Action::Up, 2);
        p.handle(Action::Ok, 3);
        p.tick(3 + CONFIRM_MS + 1);
        assert_eq!(p.armed(), None, "the timer disarms");
        let mut c = LeavePrompt::new();
        for _ in 0..5 {
            c.handle(Action::Down, 0);
        }
        assert_eq!(c.focused(), Choice::Cancel, "focus stops at the last choice");
        assert_eq!(c.handle(Action::Ok, 0), vec![Effect::Pop]);
        assert_eq!(LeavePrompt::new().handle(Action::Back, 0), vec![Effect::Pop]);
        assert_eq!(LeavePrompt::new().handle(Action::Home, 0), vec![Effect::Pop], "Home dismisses without powering off");
        assert_eq!(LeavePrompt::new().route(), Route::Other("tv.leave".into()));
    }
}
