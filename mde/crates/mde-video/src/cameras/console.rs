//! The fullscreen console (W988, spec 6.8): F3 / Yellow / Menu → Fullscreen. The window goes fullscreen, the pointer
//! is hidden, the screen is kept awake and the tour is forced on. Any key except a tour control leaves it, and that key
//! is consumed (like waking a screensaver), so leaving never also acts. This replaces the old Dashboard mode, whose
//! camera rotation is now the tour's camera stops, whose banners are the alert takeover (W987), and whose night
//! dimming is the day/night tint.
//!
//! Pure: it decides, the view does the window things.

/// What a key means to a console.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Play/Pause or Space: the tour on or off.
    PlayPause,
    /// Right or Next: on to the next stop.
    Skip,
    /// Anything else.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The console is not up: the key is for the map as usual.
    NotOn,
    /// A tour control: do it and stay in the console.
    TourToggle,
    TourSkip,
    /// Leave the console; the key is consumed.
    Leave,
}

/// What entering and leaving need the view to do with the tour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entered {
    /// The tour was off (or paused by input): switch it on.
    pub force_tour_on: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Left {
    /// The tour was off before the console: put it back off.
    pub restore_tour_off: bool,
}

#[derive(Debug, Default)]
pub struct Console {
    on: bool,
    tour_was_off: bool,
}

impl Console {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Enter the console. `tour_is_off` is whether the user had switched the tour off (a paused one simply resumes).
    pub fn enter(&mut self, tour_is_off: bool) -> Entered {
        if self.on {
            return Entered { force_tour_on: false };
        }
        self.on = true;
        self.tour_was_off = tour_is_off;
        Entered { force_tour_on: true }
    }

    /// A key while the console may be up.
    pub fn key(&self, k: Key) -> Outcome {
        if !self.on {
            return Outcome::NotOn;
        }
        match k {
            Key::PlayPause => Outcome::TourToggle,
            Key::Skip => Outcome::TourSkip,
            Key::Other => Outcome::Leave,
        }
    }

    /// Leave the console (after `Outcome::Leave`, or from the Menu or a second F3).
    pub fn leave(&mut self) -> Left {
        let was_on = std::mem::replace(&mut self.on, false);
        Left { restore_tour_off: was_on && self.tour_was_off }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entering_forces_the_tour_on_and_a_second_enter_changes_nothing() {
        let mut c = Console::new();
        assert!(!c.is_on());
        assert_eq!(c.enter(false), Entered { force_tour_on: true });
        assert!(c.is_on());
        assert_eq!(c.enter(true), Entered { force_tour_on: false }, "already up");
        // The second enter did not overwrite what the tour was before.
        assert_eq!(c.leave(), Left { restore_tour_off: false });
    }

    #[test]
    fn tour_controls_stay_in_and_every_other_key_leaves_and_is_consumed() {
        let mut c = Console::new();
        assert_eq!(c.key(Key::Other), Outcome::NotOn, "not up: the key is the map's");
        c.enter(false);
        assert_eq!(c.key(Key::PlayPause), Outcome::TourToggle);
        assert_eq!(c.key(Key::Skip), Outcome::TourSkip);
        assert_eq!(c.key(Key::Other), Outcome::Leave);
        assert!(c.is_on(), "deciding does not itself leave; the view calls leave()");
        c.leave();
        assert_eq!(c.key(Key::PlayPause), Outcome::NotOn, "after leaving the keys are the map's again");
    }

    #[test]
    fn a_tour_that_was_off_is_put_back_off_when_leaving() {
        let mut c = Console::new();
        c.enter(true);
        assert_eq!(c.leave(), Left { restore_tour_off: true });
        assert!(!c.is_on());
        // Leaving when not up restores nothing.
        assert_eq!(c.leave(), Left { restore_tour_off: false });
        // And a tour that was running stays running.
        c.enter(false);
        assert_eq!(c.leave(), Left { restore_tour_off: false });
    }
}
