//! Music as a hosted LeanbackApp (screens from `nm::leanback`).

use leanback::action::Action;
use leanback::app::{AppId, LeanbackApp, RailEntry};
use leanback::screen::{Effect, Legend, Route, Screen};
use nm::leanback::home::MusicHome;

const MUSIC_ROOT: &str = "music.root";

struct HostedMusicHome(MusicHome);

impl Screen for HostedMusicHome {
    fn route(&self) -> Route {
        Route::Other(MUSIC_ROOT.into())
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        self.0.handle(action, now_ms)
    }

    fn focused(&self) -> Option<u32> {
        Screen::focused(&self.0)
    }

    fn legend(&self) -> Legend {
        self.0.legend()
    }

    fn captures_back(&self) -> bool {
        self.0.captures_back()
    }

    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        let labels: Vec<String> = nm::leanback::home::Section::ALL.iter().map(|s| s.tab_label().to_string()).collect();
        let focus = labels.iter().position(|l| l == self.0.section().tab_label());
        Some((labels, focus))
    }
}

pub struct MusicApp;

impl MusicApp {
    pub fn new() -> Self {
        Self
    }
}

impl Default for MusicApp {
    fn default() -> Self {
        Self::new()
    }
}

impl LeanbackApp for MusicApp {
    fn id(&self) -> AppId {
        AppId::Music
    }

    fn root_screen(&mut self) -> Box<dyn Screen> {
        Box::new(HostedMusicHome(MusicHome::new(5)))
    }

    fn open(&mut self, route: &Route) -> Option<Box<dyn Screen>> {
        let section = match route {
            Route::Other(k) if k.contains("radio") => Some(nm::leanback::home::Section::Radio),
            Route::Other(k) if k.contains("podcast") => Some(nm::leanback::home::Section::Podcasts),
            _ => None,
        };
        let mut home = MusicHome::new(5);
        if let Some(s) = section {
            home.start_in(s);
        }
        Some(Box::new(HostedMusicHome(home)))
    }

    fn rail_entries(&self) -> Vec<RailEntry> {
        vec![
            RailEntry { id: "music".into(), label: "Music".into(), app: AppId::Music, route: Route::MusicHome, allowed_when_restricted: true },
            RailEntry { id: "radio".into(), label: "Radio".into(), app: AppId::Music, route: Route::Other("music:radio".into()), allowed_when_restricted: true },
            RailEntry { id: "podcasts".into(), label: "Podcasts".into(), app: AppId::Music, route: Route::Other("music:podcasts".into()), allowed_when_restricted: true },
        ]
    }
}
