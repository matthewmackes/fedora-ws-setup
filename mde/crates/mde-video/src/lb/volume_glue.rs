//! W842 / R4: system volume from the remote, one press = one step.
//!
//! A volume key from a remote reaches us through evdev *and* the desktop (a panel volume plugin
//! usually acts on it globally). Stepping again would double it. So an evdev volume press is
//! *settled*: read the level, wait a moment (the caller's timer), read again; if the desktop already
//! changed it, only show the bar, otherwise step once ourselves. A key that arrived through GTK was
//! not taken by the desktop (it would have been grabbed globally), so it steps at once.

use leanback::input::Source;
use leanback::volume::{Vol, VolumeBackend, VolumeController};

/// How long the caller waits between `press` and `settle` for the desktop to act first.
pub const SETTLE_MS: u64 = 120;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Press {
    /// Act now: the result is final (show the bar with it).
    Done(Vol),
    /// Call `settle` after [`SETTLE_MS`].
    Settle,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    Steps(i32),
    Mute,
}

pub struct VolumeGlue<B: VolumeBackend> {
    ctl: VolumeController<B>,
    pending: Option<(Vol, Want)>,
}

impl<B: VolumeBackend> VolumeGlue<B> {
    pub fn new(backend: B) -> Self {
        Self { ctl: VolumeController::new(backend), pending: None }
    }

    fn start(&mut self, source: Source, want: Want) -> Press {
        match source {
            Source::Gtk | Source::Gamepad => self.apply(want),
            Source::Evdev | Source::Mpris => match self.ctl.read() {
                Ok(before) => {
                    // A second press while one is settling is applied to the first reading too.
                    let want = match (self.pending.take(), want) {
                        (Some((b, Want::Steps(a))), Want::Steps(c)) => {
                            self.pending = Some((b, Want::Steps(a + c)));
                            return Press::Settle;
                        }
                        _ => want,
                    };
                    self.pending = Some((before, want));
                    Press::Settle
                }
                Err(_) => Press::Failed,
            },
        }
    }

    fn apply(&mut self, want: Want) -> Press {
        let r = match want {
            Want::Steps(n) => self.ctl.step(n),
            Want::Mute => self.ctl.toggle_mute(),
        };
        r.map(Press::Done).unwrap_or(Press::Failed)
    }

    pub fn press(&mut self, source: Source, steps: i32) -> Press {
        self.start(source, Want::Steps(steps))
    }

    pub fn press_mute(&mut self, source: Source) -> Press {
        self.start(source, Want::Mute)
    }

    /// After [`SETTLE_MS`]: show what the desktop did, or do the step ourselves.
    pub fn settle(&mut self) -> Option<Press> {
        let (before, want) = self.pending.take()?;
        let now = match self.ctl.read() {
            Ok(v) => v,
            Err(_) => return Some(Press::Failed),
        };
        let changed = (now.level - before.level).abs() > 0.001 || now.muted != before.muted;
        Some(if changed { Press::Done(now) } else { self.apply(want) })
    }

    pub fn read(&self) -> Option<Vol> {
        self.ctl.read().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leanback::volume::FakeVolume;
    use std::{cell::RefCell, rc::Rc};

    /// A backend two parties can poke: the glue and "the desktop plugin".
    #[derive(Clone)]
    struct Shared(Rc<RefCell<FakeVolume>>);
    impl VolumeBackend for Shared {
        fn get(&self) -> Result<Vol, String> {
            self.0.borrow().get()
        }
        fn set_level(&mut self, l: f32) -> Result<(), String> {
            self.0.borrow_mut().set_level(l)
        }
        fn set_muted(&mut self, m: bool) -> Result<(), String> {
            self.0.borrow_mut().set_muted(m)
        }
    }
    fn glue(level: f32) -> (VolumeGlue<Shared>, Shared) {
        let s = Shared(Rc::new(RefCell::new(FakeVolume::new(level, false))));
        (VolumeGlue::new(s.clone()), s)
    }

    #[test]
    fn a_gtk_press_steps_exactly_once_and_an_evdev_press_the_desktop_already_handled_only_shows_the_bar() {
        // Merged from `a_gtk_press_steps_exactly_once` and `an_evdev_press_the_desktop_already_handled_only_shows_the_bar`; each runs in its own closure.
        (|| {
        let (mut g, _d) = glue(0.50);
        match g.press(Source::Gtk, 1) {
            Press::Done(v) => assert!((v.level - 0.55).abs() < 1e-4),
            p => panic!("{p:?}"),
        }
    })();
        (|| {
        let (mut g, mut desk) = glue(0.50);
        assert_eq!(g.press(Source::Evdev, 1), Press::Settle);
        // The desktop plugin acts in between.
        desk.set_level(0.55).unwrap();
        match g.settle() {
            Some(Press::Done(v)) => assert!((v.level - 0.55).abs() < 1e-4, "one step, not two: {v:?}"),
            p => panic!("{p:?}"),
        }
    })();
    }

    #[test]
    fn an_evdev_press_nobody_handled_steps_once_ourselves_and_mute_is_settled_the_same_way() {
        // Merged from `an_evdev_press_nobody_handled_steps_once_ourselves` and `mute_is_settled_the_same_way`; each runs in its own closure.
        (|| {
        let (mut g, _d) = glue(0.50);
        assert_eq!(g.press(Source::Evdev, -1), Press::Settle);
        match g.settle() {
            Some(Press::Done(v)) => assert!((v.level - 0.45).abs() < 1e-4),
            p => panic!("{p:?}"),
        }
        assert_eq!(g.settle(), None, "nothing pending any more");
    })();
        (|| {
        let (mut g, _d) = glue(0.5);
        g.press_mute(Source::Evdev);
        match g.settle() {
            Some(Press::Done(v)) => assert!(v.muted),
            p => panic!("{p:?}"),
        }
        let (mut g, mut desk) = glue(0.5);
        g.press_mute(Source::Evdev);
        desk.set_muted(true).unwrap();
        match g.settle() {
            Some(Press::Done(v)) => assert!(v.muted, "desktop muted: still muted, not toggled back"),
            p => panic!("{p:?}"),
        }
    })();
    }

    #[test]
    fn two_quick_remote_presses_are_two_steps() {
        let (mut g, _d) = glue(0.50);
        g.press(Source::Evdev, 1);
        g.press(Source::Evdev, 1);
        match g.settle() {
            Some(Press::Done(v)) => assert!((v.level - 0.60).abs() < 1e-4, "{v:?}"),
            p => panic!("{p:?}"),
        }
    }
}

