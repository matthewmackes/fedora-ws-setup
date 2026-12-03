//! WNY Now as a hosted LeanbackApp: tour stop list until the full map canvas is embedded.

use leanback::action::Action;
use leanback::app::{AppId, LeanbackApp, RailEntry};
use leanback::screen::{Effect, Legend, Route, Screen};
use nv::cameras::tour::{Inputs, Stop, Tour};

const WNY_ROOT: &str = "wny.root";

struct WnyHome {
    tour: Tour,
    focus: usize,
    labels: Vec<String>,
}

impl WnyHome {
    fn new() -> Self {
        let mut tour = Tour::new();
        let inputs = Inputs::default();
        let _ = tour.tick(0, &inputs);
        let labels = Self::labels_from(&tour, 0);
        Self { tour, focus: 0, labels }
    }

    fn labels_from(tour: &Tour, now_ms: u64) -> Vec<String> {
        let mut out = Vec::new();
        if let Some((p, _)) = tour.current(now_ms) {
            out.push(format!("Now · {}", stop_caption(&p.stop)));
        } else {
            out.push("WNY Now".into());
        }
        out.push("Tour runs on the screensaver when idle".into());
        out.push("Full map canvas lands with the WNY paint pass".into());
        out
    }

    fn refresh(&mut self, now_ms: u64) {
        let inputs = Inputs::default();
        let _ = self.tour.tick(now_ms, &inputs);
        self.labels = Self::labels_from(&self.tour, now_ms);
        if self.focus >= self.labels.len() {
            self.focus = self.labels.len().saturating_sub(1);
        }
    }
}

fn stop_caption(stop: &Stop) -> String {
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

impl Screen for WnyHome {
    fn route(&self) -> Route {
        Route::Other(WNY_ROOT.into())
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        self.refresh(now_ms);
        match action {
            Action::Up => {
                self.focus = self.focus.saturating_sub(1);
                vec![]
            }
            Action::Down => {
                self.focus = (self.focus + 1).min(self.labels.len().saturating_sub(1));
                vec![]
            }
            Action::Right | Action::Ok => {
                let inputs = Inputs::default();
                self.tour.skip(now_ms, &inputs);
                self.refresh(now_ms);
                vec![Effect::Toast(format!("Tour: {}", self.labels.first().cloned().unwrap_or_default()))]
            }
            Action::PlayPause => {
                self.tour.toggle(now_ms);
                let state = if self.tour.is_touring() { "Tour on" } else { "Tour off" };
                vec![Effect::Toast(state.into())]
            }
            _ => vec![],
        }
    }

    fn focused(&self) -> Option<u32> {
        Some(self.focus as u32)
    }

    fn legend(&self) -> Legend {
        Legend {
            green: Some("Next stop".into()),
            ..Default::default()
        }
    }

    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        Some((self.labels.clone(), Some(self.focus)))
    }
}

pub struct WnyApp;

impl WnyApp {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WnyApp {
    fn default() -> Self {
        Self::new()
    }
}

impl LeanbackApp for WnyApp {
    fn id(&self) -> AppId {
        AppId::Wny
    }

    fn root_screen(&mut self) -> Box<dyn Screen> {
        Box::new(WnyHome::new())
    }

    fn open(&mut self, _route: &Route) -> Option<Box<dyn Screen>> {
        Some(self.root_screen())
    }

    fn rail_entries(&self) -> Vec<RailEntry> {
        vec![RailEntry {
            id: "wny".into(),
            label: "WNY Now".into(),
            app: AppId::Wny,
            route: Route::Home,
            allowed_when_restricted: true,
        }]
    }
}
