//! Apps hosted by one Lean Back window (W1123, EPIC-MDE-TV R-T1).
//!
//! Neighbourhood Video and Neighbourhood Music each implement [`LeanbackApp`]; the host (`mde-tv` on the set-top
//! box, or a desktop app that only knows its sibling) holds them and asks them for screens. A screen asks to go to
//! another app with `Effect::Open(AppId, Route)`; [`Host::dispatch`] turns that into one of three outcomes: switch
//! in-process (the app is hosted here), spawn the sibling binary (a desktop app that is not the host), or nothing.
//! Pure logic, no toolkit (R5), so the whole flow is tested without a display.
//!
//! Shelves (the Home rows) join the trait with the shared tile model (W1128).

use crate::launch::App;
use crate::screen::{Effect, Route, Screen};

/// Who owns a screen. `Home` and `Settings` are served by the host itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppId {
    Home,
    Video,
    Music,
    /// Western New York Now (cameras, weather, tour).
    Wny,
    Settings,
}

impl AppId {
    pub fn label(self) -> &'static str {
        match self {
            AppId::Home => "Home",
            AppId::Video => "Video",
            AppId::Music => "Music",
            AppId::Wny => "WNY Now",
            AppId::Settings => "Settings",
        }
    }

    /// The sibling desktop binary for the two media apps (used when this process is not the host).
    pub fn launch_app(self) -> Option<App> {
        match self {
            AppId::Video => Some(App::Video),
            AppId::Music => Some(App::Music),
            _ => None,
        }
    }
}

impl From<App> for AppId {
    fn from(a: App) -> Self {
        match a {
            App::Video => AppId::Video,
            App::Music => AppId::Music,
        }
    }
}

/// One entry of the left rail (Home, Movies, Music, Radio, ...). The host merges the entries of all apps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RailEntry {
    /// Stable id, e.g. `video.movies`.
    pub id: String,
    pub label: String,
    pub app: AppId,
    pub route: Route,
    /// Hidden for a restricted profile (R7) when false.
    pub allowed_when_restricted: bool,
}

/// What is playing, for the Now Playing chip on Home (W1143).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NowPlaying {
    pub title: String,
    pub subtitle: String,
    pub playing: bool,
    /// Where to read the cover from (path or URL), if any.
    pub art: Option<String>,
}

/// A page an app contributes to Settings (e.g. Music adds nothing; Video adds Playback defaults).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsPageRef {
    pub id: String,
    pub label: String,
}

/// What an app offers the host.
pub trait LeanbackApp {
    fn id(&self) -> AppId;

    /// The screen shown when the app is opened without a route.
    fn root_screen(&mut self) -> Box<dyn Screen>;

    /// Screen for a route the app owns, or None when it does not know the route.
    fn open(&mut self, route: &Route) -> Option<Box<dyn Screen>>;

    fn rail_entries(&self) -> Vec<RailEntry>;

    fn now_playing(&self) -> Option<NowPlaying> {
        None
    }

    fn settings_pages(&self) -> Vec<SettingsPageRef> {
        Vec::new()
    }
}

/// What the host did with an `Effect::Open`.
pub enum Dispatch {
    /// Switched in-process: push this screen.
    Opened { app: AppId, screen: Box<dyn Screen> },
    /// Not hosted here: start the sibling desktop binary (`launch::launch`).
    Spawn(App),
    /// Not an open request, or nobody can serve it. The reason is a sentence for a toast when it matters.
    Unhandled(Option<String>),
}

impl std::fmt::Debug for Dispatch {
    // Screens are trait objects; show their route instead.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Dispatch::Opened { app, screen } => write!(f, "Opened({app:?}, {:?})", screen.route()),
            Dispatch::Spawn(a) => write!(f, "Spawn({a:?})"),
            Dispatch::Unhandled(m) => write!(f, "Unhandled({m:?})"),
        }
    }
}

/// The apps hosted by this process. Empty on a plain desktop app, which then falls back to spawning.
#[derive(Default)]
pub struct Host {
    apps: Vec<Box<dyn LeanbackApp>>,
    /// Rail entries for apps that are launched as their own process rather than hosted here (Video and Music until
    /// they are embedded, W1124c): Open on one of these gives `Dispatch::Spawn`.
    external: Vec<RailEntry>,
}

/// Turn the old `launch:video` / `launch:music` custom effects into `Open` (kept while apps migrate).
pub fn open_from_effect(effect: &Effect) -> Option<(AppId, Route)> {
    match effect {
        Effect::Open(app, route) => Some((*app, route.clone())),
        Effect::Custom(key) => App::from_effect_key(key).map(|a| (AppId::from(a), Route::Home)),
        _ => None,
    }
}

impl Host {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, app: Box<dyn LeanbackApp>) {
        self.apps.retain(|a| a.id() != app.id());
        self.apps.push(app);
    }

    pub fn hosts(&self, id: AppId) -> bool {
        self.apps.iter().any(|a| a.id() == id)
    }

    /// Add rail entries for apps that run as their own process (see [`Host::rail`]).
    pub fn add_external(&mut self, entries: Vec<RailEntry>) {
        self.external.extend(entries);
    }

    /// The merged rail: hosted apps first in the order they were added, then the external entries, minus entries a
    /// restricted profile may not see.
    pub fn rail(&self, restricted: bool) -> Vec<RailEntry> {
        self.apps
            .iter()
            .flat_map(|a| a.rail_entries())
            .chain(self.external.iter().cloned())
            .filter(|e| !restricted || e.allowed_when_restricted)
            .collect()
    }

    /// First app with something playing (the chip shows one thing at a time).
    pub fn now_playing(&self) -> Option<(AppId, NowPlaying)> {
        self.apps.iter().find_map(|a| a.now_playing().map(|n| (a.id(), n)))
    }

    pub fn settings_pages(&self) -> Vec<(AppId, SettingsPageRef)> {
        self.apps.iter().flat_map(|a| a.settings_pages().into_iter().map(|p| (a.id(), p)).collect::<Vec<_>>()).collect()
    }

    /// Carry out an open request. `Route::Home` means the app's root screen.
    pub fn dispatch(&mut self, effect: &Effect) -> Dispatch {
        let Some((id, route)) = open_from_effect(effect) else {
            return Dispatch::Unhandled(None);
        };
        if let Some(app) = self.apps.iter_mut().find(|a| a.id() == id) {
            let screen = if route == Route::Home { Some(app.root_screen()) } else { app.open(&route) };
            return match screen {
                Some(screen) => Dispatch::Opened { app: id, screen },
                None => Dispatch::Unhandled(Some(format!("{} cannot open that", id.label()))),
            };
        }
        match id.launch_app() {
            Some(app) => Dispatch::Spawn(app),
            None => Dispatch::Unhandled(Some(format!("{} is not available here", id.label()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;

    struct Fake(Route);
    impl Screen for Fake {
        fn route(&self) -> Route {
            self.0.clone()
        }
        fn handle(&mut self, _a: Action, _now: u64) -> Vec<Effect> {
            Vec::new()
        }
    }

    struct FakeApp {
        id: AppId,
        playing: Option<NowPlaying>,
    }
    impl FakeApp {
        fn new(id: AppId) -> Box<Self> {
            Box::new(Self { id, playing: None })
        }
    }
    impl LeanbackApp for FakeApp {
        fn id(&self) -> AppId {
            self.id
        }
        fn root_screen(&mut self) -> Box<dyn Screen> {
            Box::new(Fake(Route::Other(format!("{}.root", self.id.label()))))
        }
        fn open(&mut self, route: &Route) -> Option<Box<dyn Screen>> {
            match route {
                Route::Movies | Route::MusicHome => Some(Box::new(Fake(route.clone()))),
                _ => None,
            }
        }
        fn rail_entries(&self) -> Vec<RailEntry> {
            vec![
                RailEntry { id: format!("{}.main", self.id.label()), label: self.id.label().into(), app: self.id, route: Route::Home, allowed_when_restricted: true },
                RailEntry { id: format!("{}.extra", self.id.label()), label: "Extra".into(), app: self.id, route: Route::Search, allowed_when_restricted: false },
            ]
        }
        fn now_playing(&self) -> Option<NowPlaying> {
            self.playing.clone()
        }
    }

    fn both() -> Host {
        let mut h = Host::new();
        h.add(FakeApp::new(AppId::Video));
        h.add(FakeApp::new(AppId::Music));
        h
    }

    #[test]
    fn open_switches_in_process_when_the_app_is_hosted() {
        let mut h = both();
        match h.dispatch(&Effect::Open(AppId::Music, Route::MusicHome)) {
            Dispatch::Opened { app, screen } => {
                assert_eq!(app, AppId::Music);
                assert_eq!(screen.route(), Route::MusicHome);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn home_route_means_the_apps_root_screen() {
        let mut h = both();
        match h.dispatch(&Effect::Open(AppId::Video, Route::Home)) {
            Dispatch::Opened { screen, .. } => assert_eq!(screen.route(), Route::Other("Video.root".into())),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_unknown_route_is_a_sentence_not_a_crash() {
        let mut h = both();
        match h.dispatch(&Effect::Open(AppId::Video, Route::Bookmarks)) {
            Dispatch::Unhandled(Some(msg)) => assert_eq!(msg, "Video cannot open that"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_desktop_app_that_is_not_the_host_spawns_the_sibling() {
        let mut only_video = Host::new();
        only_video.add(FakeApp::new(AppId::Video));
        assert!(matches!(only_video.dispatch(&Effect::Open(AppId::Music, Route::Home)), Dispatch::Spawn(App::Music)));
        // Nothing hosted at all: still the sibling.
        assert!(matches!(Host::new().dispatch(&Effect::Open(AppId::Video, Route::Home)), Dispatch::Spawn(App::Video)));
    }

    #[test]
    fn home_and_settings_are_never_spawned() {
        let mut h = Host::new();
        for id in [AppId::Home, AppId::Settings] {
            assert!(matches!(h.dispatch(&Effect::Open(id, Route::Home)), Dispatch::Unhandled(Some(_))), "{id:?}");
        }
    }

    #[test]
    fn the_old_launch_keys_still_work_during_migration() {
        assert_eq!(open_from_effect(&Effect::Custom("launch:music".into())), Some((AppId::Music, Route::Home)));
        assert_eq!(open_from_effect(&Effect::Custom("launch:video".into())), Some((AppId::Video, Route::Home)));
        assert_eq!(open_from_effect(&Effect::Custom("launch:rm -rf".into())), None);
        assert_eq!(open_from_effect(&Effect::Pop), None);
        let mut h = both();
        assert!(matches!(h.dispatch(&Effect::Custom("launch:music".into())), Dispatch::Opened { app: AppId::Music, .. }));
        assert!(matches!(h.dispatch(&Effect::TogglePause), Dispatch::Unhandled(None)));
    }

    #[test]
    fn the_rail_merges_apps_and_hides_entries_from_a_restricted_profile() {
        let h = both();
        let all: Vec<_> = h.rail(false).into_iter().map(|e| e.id).collect();
        assert_eq!(all, ["Video.main", "Video.extra", "Music.main", "Music.extra"]);
        let restricted: Vec<_> = h.rail(true).into_iter().map(|e| e.id).collect();
        assert_eq!(restricted, ["Video.main", "Music.main"]);
    }

    #[test]
    fn external_entries_join_the_rail_after_hosted_ones_and_open_by_spawning() {
        let mut h = Host::new();
        h.add(FakeApp::new(AppId::Video));
        h.add_external(vec![
            RailEntry { id: "music.home".into(), label: "Music".into(), app: AppId::Music, route: Route::Home, allowed_when_restricted: true },
            RailEntry { id: "music.radio".into(), label: "Radio".into(), app: AppId::Music, route: Route::Other("music:radio".into()), allowed_when_restricted: false },
        ]);
        let ids: Vec<_> = h.rail(false).into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["Video.main", "Video.extra", "music.home", "music.radio"]);
        let restricted: Vec<_> = h.rail(true).into_iter().map(|e| e.id).collect();
        assert_eq!(restricted, ["Video.main", "music.home"], "the restricted filter applies to external entries too");
        assert!(matches!(h.dispatch(&Effect::Open(AppId::Music, Route::Home)), Dispatch::Spawn(App::Music)));
    }

    #[test]
    fn adding_an_app_twice_replaces_it_and_now_playing_comes_from_the_app_that_plays() {
        let mut h = both();
        h.add(FakeApp::new(AppId::Music));
        assert_eq!(h.rail(false).len(), 4);
        assert!(h.now_playing().is_none());
        let mut music = FakeApp::new(AppId::Music);
        music.playing = Some(NowPlaying { title: "So What".into(), subtitle: "Miles Davis".into(), playing: true, art: None });
        h.add(music);
        let (who, np) = h.now_playing().unwrap();
        assert_eq!((who, np.title.as_str()), (AppId::Music, "So What"));
        assert!(h.hosts(AppId::Music) && !h.hosts(AppId::Settings));
    }

    #[test]
    fn app_and_app_id_convert_both_ways() {
        assert_eq!(AppId::from(App::Video), AppId::Video);
        assert_eq!(AppId::Music.launch_app(), Some(App::Music));
        assert_eq!(AppId::Home.launch_app(), None);
    }
}
