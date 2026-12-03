//! Video as a hosted LeanbackApp (screens from `nv::lb`).

use leanback::action::Action;
use leanback::app::{AppId, LeanbackApp, RailEntry};
use leanback::screen::{Effect, Legend, Route, Screen};
use nv::lb::home::{BrowseScreen, HomeInputs, HomeScreen};
use nv::lb::playback::{Context, PlaybackScreen};
use nv::lb::search::SearchScreen;
use nv::lb::yt_screen::YouTubeScreen;

/// Distinct from the host's [`Route::Home`] so the GTK host can tell them apart.
const VIDEO_ROOT: &str = "video.root";

struct HostedVideoHome(HomeScreen);

impl Screen for HostedVideoHome {
    fn route(&self) -> Route {
        Route::Other(VIDEO_ROOT.into())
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
        let labels: Vec<String> = self.0.menu().iter().map(|m| m.label().to_string()).collect();
        let focus = self.0.graph().focused().map(|id| id as usize);
        let focus = focus.filter(|&i| i < labels.len());
        Some((labels, focus))
    }
}

struct HostedBrowse(BrowseScreen);
impl Screen for HostedBrowse {
    fn route(&self) -> Route {
        self.0.route()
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
    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        Some((vec![format!("{:?}", self.0.route()), "Browse (tiles load when libraries connect)".into()], Some(0)))
    }
}

struct HostedPlayback(PlaybackScreen);
impl Screen for HostedPlayback {
    fn route(&self) -> Route {
        Route::Playback
    }
    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        let mut fx = self.0.handle(action, now_ms);
        if action == Action::Stop {
            fx.insert(0, Effect::Custom("stop:media".into()));
        }
        fx
    }
    fn focused(&self) -> Option<u32> {
        Screen::focused(&self.0)
    }
    fn legend(&self) -> Legend {
        self.0.legend()
    }
    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        let kind = match self.0.context() {
            Context::Live => "Live / Pluto",
            Context::Episode => "Episode",
            Context::Bookmark => "Bookmark",
            Context::Feed => "YouTube / feed",
            Context::Film => "Film",
        };
        let state = if self.0.is_playing() { "Playing" } else { "Paused" };
        Some((vec![format!("{state} · {kind}"), "OK pause · Back stop · Ch± live".into()], Some(0)))
    }
}

struct HostedYouTube(YouTubeScreen);
impl Screen for HostedYouTube {
    fn route(&self) -> Route {
        Route::YouTubeGuide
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
    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        Some((vec!["YouTube".into(), "Subscriptions load when the feed is ready".into()], Some(0)))
    }
}

struct HostedSearch(SearchScreen);
impl Screen for HostedSearch {
    fn route(&self) -> Route {
        Route::Search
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
    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        Some((vec!["Search".into(), "Type with the on-screen keyboard".into()], Some(0)))
    }
}

pub struct VideoApp {
    allow_external: bool,
}

impl VideoApp {
    pub fn new(allow_external: bool) -> Self {
        Self { allow_external }
    }
}

impl LeanbackApp for VideoApp {
    fn id(&self) -> AppId {
        AppId::Video
    }

    fn root_screen(&mut self) -> Box<dyn Screen> {
        Box::new(HostedVideoHome(HomeScreen::new(&HomeInputs::default(), self.allow_external)))
    }

    fn open(&mut self, route: &Route) -> Option<Box<dyn Screen>> {
        Some(match route {
            Route::Home => self.root_screen(),
            Route::Movies | Route::Shows | Route::Bookmarks => {
                Box::new(HostedBrowse(BrowseScreen::new(route.clone(), Vec::new(), 5)))
            }
            Route::LiveGuide => Box::new(HostedPlayback(PlaybackScreen::new(Context::Live))),
            Route::YouTubeGuide => Box::new(HostedYouTube(YouTubeScreen::new(Vec::new()))),
            Route::Search => Box::new(HostedSearch(SearchScreen::new(Box::new(|_q| Vec::new()), self.allow_external))),
            Route::Playback => Box::new(HostedPlayback(PlaybackScreen::new(Context::Film))),
            Route::Other(s) if s.starts_with("youtube:watch:") => {
                Box::new(HostedPlayback(PlaybackScreen::new(Context::Feed)))
            }
            Route::Other(_) => self.root_screen(),
            _ => self.root_screen(),
        })
    }

    fn rail_entries(&self) -> Vec<RailEntry> {
        // Full rail (Q5–7): no Photos. Search / Movies / Shows / Live / YouTube open Video routes.
        vec![
            RailEntry { id: "search".into(), label: "Search".into(), app: AppId::Video, route: Route::Search, allowed_when_restricted: true },
            RailEntry { id: "movies".into(), label: "Movies".into(), app: AppId::Video, route: Route::Movies, allowed_when_restricted: true },
            RailEntry { id: "shows".into(), label: "TV".into(), app: AppId::Video, route: Route::Shows, allowed_when_restricted: true },
            RailEntry { id: "live".into(), label: "Live TV".into(), app: AppId::Video, route: Route::LiveGuide, allowed_when_restricted: true },
            RailEntry { id: "youtube".into(), label: "YouTube".into(), app: AppId::Video, route: Route::YouTubeGuide, allowed_when_restricted: true },
        ]
    }
}
