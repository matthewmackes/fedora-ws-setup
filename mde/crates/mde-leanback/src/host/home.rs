//! Settop Home rail. The appliance uses [`host_with`] (in-process Video, Music, WNY). [`host`] remains
//! the spawn fallback for tests and a desktop that has not embedded the apps.
//! Power opens the Sleep / Restart / Power off prompt.

use crate::host::tv::{Tv, ROUTE_LEAVE, ROUTE_SETTINGS, ROUTE_SETUP};
use crate::app::{AppId, Host, RailEntry};
use crate::rail::Rail;
use crate::screen::{Effect, Route, Screen};
use crate::action::Action;
use crate::host::preview::Item;

/// Spawn-fallback host (tests / desktop). Prefer [`host_with`] on the settop.
pub fn host() -> Host {
    let mut h = Host::new();
    h.add_external(vec![
        RailEntry { id: "video".into(), label: "Video".into(), app: AppId::Video, route: Route::Home, allowed_when_restricted: true },
        RailEntry { id: "music".into(), label: "Music".into(), app: AppId::Music, route: Route::Home, allowed_when_restricted: true },
    ]);
    h
}

/// In-process host: Video/Music (and later WNY) are [`crate::app::LeanbackApp`]s — no spawn.
pub fn host_with(apps: Vec<Box<dyn crate::app::LeanbackApp>>) -> Host {
    let mut h = Host::new();
    for app in apps {
        h.add(app);
    }
    h
}

/// Home: the rail, plus a column of the newest videos beside the Video entry that the viewer can move into (Right) and
/// open (OK). Everything else is the rail's own behaviour.
pub struct HomeScreen {
    rail: Rail,
    shelf: Vec<Item>,
    in_shelf: bool,
    idx: usize,
}

impl HomeScreen {
    pub fn new(rail: Rail) -> Self {
        Self { rail, shelf: Vec::new(), in_shelf: false, idx: 0 }
    }

    pub fn set_shelf(&mut self, items: Vec<Item>) {
        self.idx = self.idx.min(items.len().saturating_sub(1));
        if items.is_empty() {
            self.in_shelf = false;
        }
        self.shelf = items;
    }

    /// The shelf beside the focused entry: its lines and which one holds the focus (`None` while the rail has it).
    /// Only the first entry (Video) has one.
    pub fn shelf_view(&self) -> Option<(Vec<String>, Option<usize>)> {
        if !self.video_focused() || self.shelf.is_empty() {
            return None;
        }
        Some((self.shelf.iter().map(|i| i.label.clone()).collect(), self.in_shelf.then_some(self.idx)))
    }

    /// YouTube (or legacy Video) holds the focus — that is the subscriptions shelf column.
    fn video_focused(&self) -> bool {
        Rail::focused(&self.rail).is_some_and(|e| e.id == "youtube" || e.id == "video")
    }

    /// Take the "Set up this TV" entry off the rail (setup finished). Returns the labels now showing.
    pub fn remove_entry(&mut self, id: &str) -> Vec<String> {
        let entries: Vec<RailEntry> = self.rail.entries().iter().filter(|e| e.id != id).cloned().collect();
        self.rail.set_entries(entries);
        self.rail.entries().iter().map(|e| e.label.clone()).collect()
    }

    /// Put "Set up this TV" back, last on the rail (factory reset). No-op when it is already there.
    pub fn ensure_setup_entry(&mut self) -> Vec<String> {
        if self.rail.entries().iter().any(|e| e.id == "setup") {
            return self.rail.entries().iter().map(|e| e.label.clone()).collect();
        }
        let mut entries = self.rail.entries().to_vec();
        entries.push(setup_entry());
        entries.sort_by_key(|e| rail_rank(&e.label));
        self.rail.set_entries(entries);
        self.rail.entries().iter().map(|e| e.label.clone()).collect()
    }

    pub fn in_shelf(&self) -> bool {
        self.in_shelf
    }
}

impl Screen for HomeScreen {
    fn route(&self) -> Route {
        Route::Home
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        if self.in_shelf {
            return match action {
                Action::Up => {
                    self.idx = self.idx.saturating_sub(1);
                    vec![]
                }
                Action::Down => {
                    self.idx = (self.idx + 1).min(self.shelf.len().saturating_sub(1));
                    vec![]
                }
                Action::Ok => self.shelf.get(self.idx).map(|i| vec![Effect::Open(AppId::Video, Route::Other(format!("youtube:watch:{}", i.video_id)))]).unwrap_or_default(),
                // Left or Back return to the rail.
                Action::Left | Action::Back => {
                    self.in_shelf = false;
                    vec![]
                }
                _ => vec![],
            };
        }
        let fx = self.rail.handle(action, now_ms);
        // Right on the rail: into the shelf when this entry has one, else the rail's own "focus the content" request.
        if fx == [Effect::Custom(crate::rail::FOCUS_CONTENT.into())] && self.video_focused() && !self.shelf.is_empty() {
            self.in_shelf = true;
            return vec![];
        }
        fx
    }

    fn focused(&self) -> Option<u32> {
        Screen::focused(&self.rail)
    }

    /// Inside the shelf Back returns to the rail first (the host must not treat it as "leave").
    fn captures_back(&self) -> bool {
        self.in_shelf
    }
}

/// Where a Home entry sits: the picture group (Movies, TV, Streaming, YouTube), the listening group (Music, Radio, Podcasts), the
/// rest, then Settings and Power, and last, quietly, Search and Set up. Returns `(group, order)`.
pub fn rail_rank(label: &str) -> (u8, u8) {
    match label {
        "Video" => (0, 0),
        "Movies" => (0, 1),
        "TV" => (0, 2),
        "Live TV" => (0, 3),
        "YouTube" => (0, 4),
        "Music" => (1, 0),
        "Radio" => (1, 1),
        "Podcasts" => (1, 2),
        "Settings" => (3, 0),
        "Power" => (3, 1),
        "Search" => (4, 0),
        "Set up this TV" => (4, 1),
        _ => (2, 0),
    }
}

/// The group a Home entry is drawn in (a gap is left between groups).
pub fn rail_group(label: &str) -> u8 {
    rail_rank(label).0
}

/// What the rail calls an entry on screen.
pub fn rail_display(label: &str) -> &str {
    match label {
        "Live TV" => "Streaming",
        "Radio" => "Digital Radio",
        other => other,
    }
}

/// The Power entry belongs to the host itself.
pub fn power_entry() -> RailEntry {
    RailEntry { id: "power".into(), label: "Power".into(), app: AppId::Home, route: Route::Other(ROUTE_LEAVE.into()), allowed_when_restricted: true }
}

/// The Settings entry belongs to the host itself.
pub fn settings_entry() -> RailEntry {
    RailEntry { id: "settings".into(), label: "Settings".into(), app: AppId::Home, route: Route::Other(ROUTE_SETTINGS.into()), allowed_when_restricted: false }
}

/// The first-boot entry: opens Settings, where the network, the name and the PIN are.
pub fn setup_entry() -> RailEntry {
    RailEntry { id: "setup".into(), label: "Set up this TV".into(), app: AppId::Home, route: Route::Other(ROUTE_SETUP.into()), allowed_when_restricted: false }
}

/// A ready Home: the rail (apps, then Power) as the root screen.
pub fn build(restricted: bool, appliance: bool) -> Tv {
    build_with(restricted, appliance, false)
}

/// Like [`build`], with the "Set up this TV" entry first while the TV has not been set up yet.
pub fn build_with(restricted: bool, appliance: bool, first_boot: bool) -> Tv {
    build_with_host(host(), restricted, appliance, first_boot)
}

/// Build Home using an already-configured [`Host`] (in-process apps via [`host_with`]).
pub fn build_with_host(host: Host, restricted: bool, appliance: bool, first_boot: bool) -> Tv {
    // Home shows content only. Settings is the Menu key (and Search and Power are rows in Settings > System); Back on Home asks about
    // Power, and the Search key opens Search. So the apps' own "Search" entry is left off the rail.
    let mut entries = host.rail(restricted);
    entries.retain(|e| e.id != "search");
    // A restricted profile never gets the setup entry (it cannot open Settings).
    let first_boot = first_boot && !restricted;
    if first_boot {
        entries.push(setup_entry());
    }
    // Grouped: pictures, listening, the rest, Settings and Power, then Search and Set up at the very bottom (stable within a group).
    entries.sort_by_key(|e| rail_rank(&e.label));
    let labels = entries.iter().map(|e| e.label.clone()).collect();
    let home = std::rc::Rc::new(std::cell::RefCell::new(HomeScreen::new(Rail::new(entries))));
    let mut tv = Tv::new(host, Box::new(crate::host::tv::SharedScreen(home.clone())));
    tv.set_home_screen(home);
    tv.set_home_labels(labels);
    tv.set_restricted(restricted);
    tv.set_appliance(appliance);
    tv.set_first_boot(first_boot);
    tv
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;
    use crate::launch::App;
    use crate::screen::Effect;

    /// Move the rail's focus to the last entry (Set up this TV).
    fn go_to_setup(tv: &mut Tv) {
        let last = tv.home_labels().len() - 1;
        for n in 0..last {
            tv.handle(Action::Down, 100 + n as u64);
        }
    }

    #[test]
    fn home_lists_only_the_apps() {
        let tv = build(false, true);
        assert_eq!(tv.rail().iter().map(|e| e.label.as_str()).collect::<Vec<_>>(), ["Video", "Music"]);
        assert_eq!(tv.top().focused(), Some(0));
        assert_eq!(tv.home_labels(), ["Video", "Music"], "Settings, Power and Search are not on the rail: Menu, Back and the Search key reach them");
        assert_eq!(build(true, true).home_labels(), ["Video", "Music"]);
    }

    #[test]
    fn menu_opens_settings_from_home_but_a_restricted_profile_ignores_it() {
        let mut tv = build(false, true);
        tv.handle(Action::Menu, 0);
        assert_eq!(tv.top().route(), Route::Settings);
        let mut r = build(true, true);
        r.set_restricted(true);
        r.handle(Action::Menu, 0);
        assert_eq!(r.top().route(), Route::Home);
    }

    #[test]
    fn the_search_key_opens_search_from_home() {
        let mut tv = build(false, true);
        let fx = tv.handle(Action::Search, 0);
        assert!(!fx.is_empty(), "the key is taken: Search opens");
    }

    #[test]
    fn ok_on_video_or_music_asks_the_window_to_launch_that_app() {
        let mut tv = build(false, true);
        assert_eq!(tv.handle(Action::Ok, 0), [Effect::Custom(App::Video.effect_key().into())]);
        tv.handle(Action::Down, 1);
        assert_eq!(tv.handle(Action::Ok, 2), [Effect::Custom(App::Music.effect_key().into())]);
        assert_eq!(tv.depth(), 1, "still on Home: the app opens in its own window");
    }

    fn items() -> Vec<Item> {
        vec![Item { video_id: "dQw4w9WgXcQ".into(), label: "A: One".into() }, Item { video_id: "aaaaaaaaaaa".into(), label: "B: Two".into() }]
    }

    #[test]
    fn right_on_video_moves_into_the_shelf_ok_opens_that_video_and_back_returns_to_the_rail_not_the_leave_prompt() {
        let mut tv = build(false, true);
        tv.set_shelf(items());
        let (lines, focus) = tv.shelf_view().expect("a shelf beside Video");
        assert_eq!((lines.len(), focus), (2, None), "visible, but the rail has the focus");
        assert!(tv.handle(Action::Right, 0).is_empty(), "Right goes into the shelf");
        assert_eq!(tv.shelf_view().unwrap().1, Some(0));
        tv.handle(Action::Down, 1);
        tv.handle(Action::Down, 2);
        assert_eq!(tv.shelf_view().unwrap().1, Some(1), "stops at the last");
        tv.handle(Action::Up, 3);
        assert_eq!(tv.handle(Action::Ok, 4), [Effect::Custom("launch:video:youtube:watch:dQw4w9WgXcQ".into())], "the first video opens in Video");
        tv.handle(Action::Down, 5);
        assert_eq!(tv.handle(Action::Ok, 6), [Effect::Custom("launch:video:youtube:watch:aaaaaaaaaaa".into())]);
        // Back from inside the shelf returns to the rail; it does not open the Sleep/Restart prompt.
        assert!(tv.handle(Action::Back, 7).is_empty());
        assert_eq!(tv.top().route(), Route::Home);
        assert_eq!(tv.shelf_view().unwrap().1, None);
        // And Back again, now on the rail, does what it always did.
        tv.handle(Action::Back, 8);
        assert_eq!(tv.top().route(), Route::Other("tv.leave".into()));
    }

    #[test]
    fn on_first_boot_home_starts_on_set_up_this_tv_which_opens_settings_and_the_video_shelf_still_works() {
        let mut tv = build_with(false, true, true);
        assert_eq!(tv.home_labels(), ["Video", "Music", "Set up this TV"]);
        assert!(tv.first_boot());
        assert_eq!(tv.top().focused(), Some(0), "lands on the first entry; Set up is the quiet last one");
        go_to_setup(&mut tv);
        // OK opens the guided checklist.
        tv.handle(Action::Ok, 0);
        assert_eq!(tv.top().route(), Route::Other("tv.setup-list".into()));
        assert_eq!(tv.setup_view().unwrap().0.len(), 5);
        tv.handle(Action::Back, 1);
        assert_eq!(tv.depth(), 1);
        // The shelf belongs to the Video entry, wherever it sits.
        tv.set_shelf(items());
        assert!(tv.shelf_view().is_none(), "no shelf beside the setup entry");
        for n in 0..4 {
            tv.handle(Action::Up, 2 + n);
        }
        assert_eq!(tv.shelf_view().unwrap().0.len(), 2, "Video is first now and still has it");
        assert!(tv.handle(Action::Right, 3).is_empty());
        assert_eq!(tv.shelf_view().unwrap().1, Some(0));
        // Restricted profiles and a finished setup have no such entry.
        assert_eq!(build_with(true, true, true).home_labels(), ["Video", "Music"]);
        assert_eq!(build_with(false, true, false).home_labels(), ["Video", "Music"]);
    }

    #[test]
    fn no_checklist_step_leads_to_a_row_that_says_not_available_yet() {
        for id in ["network.join", "system.hostname", "system.timezone", "privacy.change_pin"] {
            assert!(!crate::host::settings_view::NOT_CONNECTED_YET.contains(&id), "{id}");
        }
    }

    #[test]
    fn each_checklist_item_opens_settings_on_its_row() {
        for (down, row) in [(0usize, "network.join"), (1, "system.hostname"), (2, "system.timezone"), (3, "privacy.change_pin")] {
            let mut tv = build_with(false, true, true);
            go_to_setup(&mut tv);
            tv.handle(Action::Ok, 0); // the checklist
            for i in 0..down {
                tv.handle(Action::Down, 1 + i as u64);
            }
            let fx = tv.handle(Action::Ok, 10);
            let fx = tv.resolve_for_test(fx);
            assert!(fx.is_empty(), "{fx:?}");
            assert_eq!(tv.top().route(), Route::Settings, "{row}");
            assert_eq!(tv.settings_view().unwrap().in_rows, true);
            assert_eq!(tv.focused_settings_row().as_deref(), Some(row));
        }
    }

    #[test]
    fn finish_setup_takes_the_entry_off_home_remembers_it_and_the_row_goes_away() {
        let dir = std::env::temp_dir().join(format!("mde-tv-finish-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let marker = dir.join("setup-done");
        let mut tv = build_with(false, true, true);
        tv.set_setup_marker(Some(marker.clone()));
        go_to_setup(&mut tv);
        tv.handle(Action::Ok, 0); // the checklist
        for n in 1..=4 {
            tv.handle(Action::Down, n);
        }
        let fx = tv.handle(Action::Ok, 5); // "5. Finish setup"
        let fx = tv.resolve_for_test(fx);
        assert_eq!(fx, vec![Effect::Toast("Setup finished".into())]);
        assert!(marker.is_file() && !tv.first_boot());
        assert_eq!(tv.home_labels(), ["Video", "Music"]);
        // Factory reset puts Set up this TV back and clears the marker.
        let _ = std::fs::write(&marker, "1");
        let fx = tv.resolve_for_test(vec![Effect::Custom("settings:run:system.reset".into())]);
        assert!(fx.iter().any(|e| matches!(e, Effect::Toast(t) if t.contains("Set up this TV"))), "{fx:?}");
        assert!(tv.first_boot() && !marker.exists());
        assert_eq!(tv.home_labels().last().map(String::as_str), Some("Set up this TV"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_the_video_entry_has_a_shelf_and_an_empty_one_leaves_right_alone() {
        let mut tv = build(false, true);
        assert!(tv.shelf_view().is_none(), "nothing fetched yet");
        let fx = tv.handle(Action::Right, 0);
        assert_eq!(fx, [Effect::Custom(crate::rail::FOCUS_CONTENT.into())], "no shelf: the rail's own request passes through");
        tv.set_shelf(items());
        tv.handle(Action::Down, 1); // Music
        assert!(tv.shelf_view().is_none(), "Music has no shelf");
        assert_eq!(tv.handle(Action::Right, 2), [Effect::Custom(crate::rail::FOCUS_CONTENT.into())]);
        tv.handle(Action::Up, 3);
        tv.handle(Action::Right, 4);
        tv.set_shelf(vec![]);
        assert!(tv.shelf_view().is_none(), "the feed emptied while the focus was inside: back to the rail");
    }

    #[test]
    fn power_opens_the_prompt_and_sleep_comes_out_as_a_power_effect() {
        let mut tv = build(false, true);
        tv.handle(Action::Back, 1);
        assert_eq!(tv.top().route(), Route::Other("tv.leave".into()));
        for _ in 0..3 {
            tv.handle(Action::Up, 2); // the prompt opens on "Stay here"; Sleep is three Ups away
        }
        assert!(tv.handle(Action::Ok, 2).is_empty(), "Sleep only arms on the first OK");
        assert_eq!(tv.handle(Action::Ok, 3), [Effect::Custom("power:sleep".into())]);
    }

    #[test]
    fn back_on_home_opens_the_prompt_on_the_box() {
        let mut tv = build(false, true);
        tv.handle(Action::Back, 0);
        assert_eq!(tv.top().route(), Route::Other("tv.leave".into()));
        // Cancel ("Stay here") is the last choice and closes it.
        for _ in 0..5 {
            tv.handle(Action::Down, 1);
        }
        assert_eq!(tv.handle(Action::Ok, 2), [Effect::Pop], "Stay here closes the prompt");
        assert_eq!(tv.depth(), 1, "and we are back on Home");
    }
}

#[cfg(test)]
mod hosted_tests {
    use super::*;
    use crate::action::Action;
    use crate::app::LeanbackApp;
    use crate::screen::{Effect, Route, Screen};

    struct StubVideo;
    impl LeanbackApp for StubVideo {
        fn id(&self) -> AppId { AppId::Video }
        fn root_screen(&mut self) -> Box<dyn Screen> {
            Box::new(crate::testkit::GridScreen::new(Route::Other("video.root".into()), &[2, 2]))
        }
        fn open(&mut self, _r: &Route) -> Option<Box<dyn Screen>> { Some(self.root_screen()) }
        fn rail_entries(&self) -> Vec<RailEntry> {
            vec![RailEntry { id: "video".into(), label: "Video".into(), app: AppId::Video, route: Route::Home, allowed_when_restricted: true }]
        }
    }

    #[test]
    fn hosted_video_opens_in_process_without_spawn() {
        let mut tv = build_with_host(host_with(vec![Box::new(StubVideo)]), false, true, false);
        assert!(tv.host_hosts(AppId::Video));
        // Focus Video (index 0) and OK.
        let fx = tv.handle(Action::Ok, 0);
        assert!(!fx.iter().any(|e| matches!(e, Effect::Custom(k) if k.starts_with("launch:"))), "{fx:?}");
        assert_eq!(tv.active(), AppId::Video);
        assert!(tv.depth() > 1);
    }

    #[test]
    fn the_rail_is_grouped_pictures_then_listening_then_the_rest_with_search_and_setup_last() {
        let order = ["Search", "Set up this TV", "Power", "Podcasts", "WNY Now", "Settings", "YouTube", "Music", "Live TV", "Radio", "TV", "Movies"];
        let mut v: Vec<&str> = order.to_vec();
        v.sort_by_key(|l| rail_rank(l));
        assert_eq!(v, ["Movies", "TV", "Live TV", "YouTube", "Music", "Radio", "Podcasts", "WNY Now", "Settings", "Power", "Search", "Set up this TV"]);
        assert_eq!((rail_group("TV"), rail_group("Radio"), rail_group("Search")), (0, 1, 4));
        assert_eq!((rail_display("Live TV"), rail_display("Radio"), rail_display("Movies")), ("Streaming", "Digital Radio", "Movies"));
    }
}
