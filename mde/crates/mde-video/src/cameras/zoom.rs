//! Zoom for the WNY Now scope (W966): four steps (5 / 10 / 25 / 50 miles from the centre to the
//! nearer window edge), eased over 600 ms, remembered from every path that changes it (keys, the
//! Menu, the mouse wheel) and never closer than keeps the user's Home in view. The tour can fly to
//! any distance without touching the saved step.
//!
//! Pure: callers pass the time, and save `persist()` into the config when a method returns `Some`.

use super::motion::{Ease, Tween};
use super::theme::DUR_ZOOM;

/// The zoom steps, in miles of view radius.
pub const STEPS: [f64; 4] = [5.0, 10.0, 25.0, 50.0];

/// The default step: the first ring (10 mi).
pub const DEFAULT: f64 = 10.0;

/// Wheel events closer together than this are one flick, not several steps.
pub const WHEEL_DEBOUNCE_MS: u64 = 250;

/// Which control changed the zoom (kept for the tests and the hint line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Key,
    Menu,
    Wheel,
}

/// The nearest step that still holds a place `home_miles` from the centre, with 15 % margin. `None`
/// (no Home set) allows every step.
pub fn closest_allowed(home_miles: Option<f64>) -> f64 {
    let need = home_miles.unwrap_or(0.0) * 1.15;
    STEPS.iter().copied().find(|z| *z >= need).unwrap_or(STEPS[STEPS.len() - 1])
}

fn is_step(v: f64) -> bool {
    STEPS.iter().any(|s| (s - v).abs() < 1e-9)
}

#[derive(Debug, Clone)]
pub struct Zoom {
    /// The step the user chose (what is saved). During a tour fly-to the view can differ from it.
    step: f64,
    /// The view the tween is heading for (equals `step` except during a tour fly-to).
    view: Tween,
    min_step: f64,
    last_wheel_ms: Option<u64>,
}

impl Zoom {
    /// Start at `saved` when it is a valid step that keeps Home in view; otherwise the default step,
    /// or the closest one that holds Home when the default is too close.
    pub fn new(saved: Option<f64>, home_miles: Option<f64>) -> Self {
        let min_step = closest_allowed(home_miles);
        let step = match saved {
            Some(s) if is_step(s) && s >= min_step => s,
            _ => DEFAULT.max(min_step),
        };
        // The tween runs on ln(miles), so each step feels the same size.
        Zoom { step, view: Tween::at_rest(step.ln()), min_step, last_wheel_ms: None }
    }

    /// The radius to draw at `now_ms` (eased, in miles).
    pub fn shown(&self, now_ms: u64) -> f64 {
        // Eased in log space so each step feels the same size (5->10 and 25->50 are both a doubling).
        // Snapped to a millionth of a mile so a view at rest is exactly its step (the canvas keys its
        // cached static layers on this number, and float noise would rebuild them for nothing).
        (self.view.value(now_ms).exp() * 1e6).round() / 1e6
    }

    pub fn animating(&self, now_ms: u64) -> bool {
        !self.view.done(now_ms)
    }

    /// The step to save into the config; `None` is never returned for a user step.
    pub fn persist(&self) -> f64 {
        self.step
    }

    pub fn step_miles(&self) -> f64 {
        self.step
    }

    /// Re-check the Home constraint (Home was set, moved or cleared): a step now too close moves out.
    pub fn set_home(&mut self, home_miles: Option<f64>, now_ms: u64) -> Option<f64> {
        self.min_step = closest_allowed(home_miles);
        if self.step < self.min_step {
            return self.go(self.min_step, now_ms);
        }
        None
    }

    fn go(&mut self, to: f64, now_ms: u64) -> Option<f64> {
        let to = to.max(self.min_step);
        if (to - self.step).abs() < 1e-9 && !self.view_is_off_step() {
            return None;
        }
        self.step = to;
        self.view = self.view.retarget(to.ln(), now_ms, DUR_ZOOM, Ease::InOutCubic);
        Some(self.step)
    }

    fn view_is_off_step(&self) -> bool {
        (self.view.to.exp() - self.step).abs() > 1e-6
    }

    /// One step in (`closer`) or out, from the `+`/`-` keys or the wheel. Returns the step to save when
    /// it changed; at an end (or at the Home limit) nothing happens.
    pub fn step(&mut self, closer: bool, now_ms: u64) -> Option<f64> {
        let i = STEPS.iter().position(|s| (s - self.step).abs() < 1e-9).unwrap_or(1);
        let j = if closer { i.saturating_sub(1) } else { (i + 1).min(STEPS.len() - 1) };
        self.go(STEPS[j], now_ms)
    }

    /// The Menu's "Zoom" and the Z key: the next view, wrapping from the widest back to the closest
    /// step that still shows Home.
    pub fn cycle(&mut self, now_ms: u64) -> Option<f64> {
        let next = STEPS.iter().copied().find(|s| *s > self.step + 1e-9 && *s >= self.min_step).unwrap_or(self.min_step);
        self.go(next, now_ms)
    }

    /// A mouse-wheel event: negative `dy` (wheel up) zooms in. One flick is one step.
    pub fn wheel(&mut self, dy: f64, now_ms: u64) -> Option<f64> {
        if dy == 0.0 {
            return None;
        }
        if self.last_wheel_ms.is_some_and(|t| now_ms.saturating_sub(t) < WHEEL_DEBOUNCE_MS) {
            self.last_wheel_ms = Some(now_ms);
            return None;
        }
        self.last_wheel_ms = Some(now_ms);
        self.step(dy < 0.0, now_ms)
    }

    /// Apply a change from a named source (used by the view, and by the tests to cover every path).
    pub fn apply(&mut self, source: Source, closer: bool, now_ms: u64) -> Option<f64> {
        match source {
            Source::Key => self.step(closer, now_ms),
            Source::Menu => self.cycle(now_ms),
            Source::Wheel => self.wheel(if closer { -1.0 } else { 1.0 }, now_ms),
        }
    }

    /// A tour move: fly to any radius without changing the saved step.
    pub fn fly_to(&mut self, miles: f64, now_ms: u64, dur_ms: u32) {
        self.view = self.view.retarget(miles.max(1.0).ln(), now_ms, dur_ms, Ease::InOutCubic);
    }

    /// Return from a tour fly-to to the user's step.
    pub fn fly_back(&mut self, now_ms: u64, dur_ms: u32) {
        self.view = self.view.retarget(self.step.ln(), now_ms, dur_ms, Ease::InOutCubic);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_are_five_ten_twenty_five_fifty_and_start_at_the_first_ring() {
        assert_eq!(STEPS, [5.0, 10.0, 25.0, 50.0]);
        let z = Zoom::new(None, None);
        assert_eq!(z.step_miles(), 10.0);
        assert_eq!(z.shown(0), 10.0);
        assert!(!z.animating(0));
    }

    #[test]
    fn a_saved_step_is_restored_but_a_junk_one_falls_back() {
        assert_eq!(Zoom::new(Some(25.0), None).step_miles(), 25.0);
        assert_eq!(Zoom::new(Some(5.0), None).step_miles(), 5.0);
        assert_eq!(Zoom::new(Some(17.0), None).step_miles(), 10.0, "not a step");
        assert_eq!(Zoom::new(Some(f64::NAN), None).step_miles(), 10.0);
    }

    #[test]
    fn home_keeps_the_view_wide_enough_at_start_and_when_it_changes() {
        // Home 12 miles out needs 13.8: the 25 mi step.
        assert_eq!(closest_allowed(Some(12.0)), 25.0);
        assert_eq!(closest_allowed(Some(4.0)), 5.0);
        assert_eq!(closest_allowed(Some(60.0)), 50.0, "beyond the area: the widest");
        assert_eq!(closest_allowed(None), 5.0);
        let z = Zoom::new(Some(5.0), Some(12.0));
        assert_eq!(z.step_miles(), 25.0, "a saved 5 would hide Home, so it moves out");
        let mut z = Zoom::new(Some(10.0), None);
        assert_eq!(z.set_home(Some(20.0), 0), Some(25.0), "Home set far away pushes the view out and saves it");
        assert_eq!(z.persist(), 25.0);
        assert_eq!(z.set_home(None, 10), None, "clearing Home does not move the view back");
    }

    #[test]
    fn zooming_steps_in_and_out_and_stops_at_the_ends_and_at_the_home_limit() {
        let mut z = Zoom::new(Some(10.0), None);
        assert_eq!(z.step(true, 0), Some(5.0));
        assert_eq!(z.step(true, 10), None, "already the closest");
        assert_eq!(z.step(false, 20), Some(10.0));
        assert_eq!(z.step(false, 30), Some(25.0));
        assert_eq!(z.step(false, 40), Some(50.0));
        assert_eq!(z.step(false, 50), None, "already the widest");
        let mut h = Zoom::new(Some(25.0), Some(12.0));
        assert_eq!(h.step(true, 0), None, "closer would hide Home");
        assert_eq!(h.step_miles(), 25.0);
    }

    #[test]
    fn the_menu_zoom_cycles_and_wraps_to_the_closest_step_that_shows_home() {
        let mut z = Zoom::new(Some(10.0), None);
        assert_eq!(z.cycle(0), Some(25.0));
        assert_eq!(z.cycle(1), Some(50.0));
        assert_eq!(z.cycle(2), Some(5.0), "wraps");
        let mut h = Zoom::new(Some(50.0), Some(12.0));
        assert_eq!(h.cycle(0), Some(25.0), "wraps to 25, not 5, because Home needs it");
    }

    #[test]
    fn the_wheel_makes_one_step_per_flick() {
        let mut z = Zoom::new(Some(25.0), None);
        assert_eq!(z.wheel(-1.0, 1_000), Some(10.0), "wheel up zooms in");
        assert_eq!(z.wheel(-1.0, 1_050), None, "the same flick");
        assert_eq!(z.wheel(-1.0, 1_200), None, "still within the debounce of the last event");
        assert_eq!(z.wheel(-1.0, 1_600), Some(5.0), "a new flick");
        assert_eq!(z.wheel(1.0, 2_500), Some(10.0), "wheel down zooms out");
        assert_eq!(z.wheel(0.0, 5_000), None);
    }

    #[test]
    fn every_path_that_changes_the_zoom_returns_the_step_to_save_and_it_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        for (i, source) in [Source::Key, Source::Menu, Source::Wheel].into_iter().enumerate() {
            let mut z = Zoom::new(Some(10.0), None);
            let t = 10_000 * (i as u64 + 1);
            let saved = z.apply(source, false, t).unwrap_or_else(|| panic!("{source:?} must change and save"));
            assert_eq!(saved, 25.0, "{source:?}");
            // Persist through the real config file and restart.
            let path = dir.path().join(format!("{i}.json"));
            let cfg = crate::cameras::config::CameraConfig { zoom: Some(z.persist()), ..Default::default() };
            cfg.save(&path).unwrap();
            let back = crate::cameras::config::CameraConfig::load(&path);
            assert_eq!(Zoom::new(back.zoom, None).step_miles(), 25.0, "{source:?} came back after a restart");
        }
    }

    #[test]
    fn the_view_eases_over_six_hundred_milliseconds_in_log_space_and_lands_on_the_step() {
        let mut z = Zoom::new(Some(10.0), None);
        z.step(false, 1_000); // 10 -> 25
        assert!(z.animating(1_000) && z.animating(1_599));
        assert!(!z.animating(1_600));
        assert!((z.shown(1_000) - 10.0).abs() < 1e-9, "starts where it was");
        assert!((z.shown(1_600) - 25.0).abs() < 1e-9, "ends on the step");
        let mid = z.shown(1_300);
        assert!(mid > 10.0 && mid < 25.0);
        assert!((mid - (10.0f64 * 25.0).sqrt()).abs() < 1e-6, "halfway in log space is the geometric mean: {mid}");
        // Never overshoots.
        for t in (1_000..=1_700).step_by(25) {
            let v = z.shown(t);
            assert!((10.0 - 1e-9..=25.0 + 1e-9).contains(&v), "{t}: {v}");
        }
    }

    #[test]
    fn a_second_change_mid_flight_continues_from_where_the_view_is() {
        let mut z = Zoom::new(Some(10.0), None);
        z.step(false, 0); // heading to 25
        let at = z.shown(300);
        z.step(false, 300); // now to 50
        assert!((z.shown(300) - at).abs() < 1e-9, "no jump");
        assert!((z.shown(900) - 50.0).abs() < 1e-9);
    }

    #[test]
    fn a_tour_fly_to_moves_the_view_but_not_the_saved_step() {
        let mut z = Zoom::new(Some(25.0), None);
        z.fly_to(6.0, 0, 1_200);
        assert!((z.shown(1_200) - 6.0).abs() < 1e-9);
        assert_eq!(z.persist(), 25.0, "the saved step is untouched");
        z.fly_back(2_000, 1_200);
        assert!((z.shown(3_200) - 25.0).abs() < 1e-9);
        // A user step right after a fly-to is a real change even if it equals the saved step.
        let mut y = Zoom::new(Some(25.0), None);
        y.fly_to(6.0, 0, 1_200);
        assert_eq!(y.step(false, 1_300), Some(50.0));
    }
}
