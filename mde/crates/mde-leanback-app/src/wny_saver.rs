//! Screensaver tour: WNY stop labels cycling with the tour clock (Q8 tour screensaver).
//! Full map paint stays in the WNY LeanbackApp; here the idle screen shows the same stop sequence.

use nv::cameras::tour::{Inputs, Stop, Tour};

pub struct TourSaver {
    tour: Tour,
    label: String,
}

impl Default for TourSaver {
    fn default() -> Self {
        Self::new()
    }
}

impl TourSaver {
    pub fn new() -> Self {
        Self {
            tour: Tour::new(),
            label: "Western New York".into(),
        }
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    /// Advance the tour clock; updates the on-screen stop caption.
    pub fn tick(&mut self, now_ms: u64) {
        let inputs = Inputs::default();
        let _ = self.tour.tick(now_ms, &inputs);
        if let Some((planned, _)) = self.tour.current(now_ms) {
            self.label = stop_label(&planned.stop);
        }
    }
}

fn stop_label(stop: &Stop) -> String {
    match stop {
        Stop::Intro => "Western New York".into(),
        Stop::Overview => "Around the lakes".into(),
        Stop::Weather => "Weather".into(),
        Stop::Aircraft(hex) => format!("Aircraft {hex}"),
        Stop::Bridges => "Border crossings".into(),
        Stop::Alert(id) => format!("Alert {id}"),
        Stop::LakeEffect => "Lake-effect snow".into(),
        Stop::Headline(i) => format!("Headline {}", i + 1),
        Stop::Camera(id) => format!("Camera {id}"),
        Stop::Bridge(name) => name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intro_then_overview_cycle_on_empty_inputs() {
        let mut s = TourSaver::new();
        s.tick(0);
        assert_eq!(s.label(), "Western New York");
        // Intro is 8s; jump past it.
        s.tick(9_000);
        assert_eq!(s.label(), "Around the lakes");
    }
}
