//! The default Home of the box (W1124c, phase 1): the left rail with Video, Music and Power. Video and Music still run
//! as their own processes (`neighbourhood-video --leanback`, `neighbourhood-music --leanback`), so their rail
//! entries are external: OK on one asks the window layer to launch it. Embedding them in this window replaces
//! those entries with hosted apps later. The Power entry opens the Sleep / Restart / Power off prompt.

use crate::tv::{Tv, ROUTE_LEAVE, ROUTE_SETTINGS};
use leanback::app::{AppId, Host, RailEntry};
use leanback::rail::Rail;
use leanback::screen::{Effect, Route, Screen};
use leanback::action::Action;
use crate::preview::Item;

pub fn host() -> Host {
    let mut h = Host::new();
    h.add_external(vec![
        RailEntry { id: "video".into(), label: "Video".into(), app: AppId::Video, route: Route::Home, allowed_when_restricted: true },
        RailEntry { id: "music".into(), label: "Music".into(), app: AppId::Music, route: Route::Home, allowed_when_restricted: true },
    ]);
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
        if self.rail.focus_index() != 0 || self.shelf.is_empty() {
            return None;
        }
        Some((self.shelf.iter().map(|i| i.label.clone()).collect(), self.in_shelf.then_some(self.idx)))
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
        if fx == [Effect::Custom(leanback::rail::FOCUS_CONTENT.into())] && self.rail.focus_index() == 0 && !self.shelf.is_empty() {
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

/// The Power entry belongs to the host itself.
pub fn power_entry() -> RailEntry {
    RailEntry { id: "power".into(), label: "Power".into(), app: AppId::Home, route: Route::Other(ROUTE_LEAVE.into()), allowed_when_restricted: true }
}

/// The Settings entry belongs to the host itself.
pub fn settings_entry() -> RailEntry {
    RailEntry { id: "settings".into(), label: "Settings".into(), app: AppId::Home, route: Route::Other(ROUTE_SETTINGS.into()), allowed_when_restricted: false }
}

/// A ready Home: the rail (apps, then Power) as the root screen.
pub fn build(restricted: bool, appliance: bool) -> Tv {
    let host = host();
    let mut entries = host.rail(restricted);
    // A restricted profile gets no Settings (R7).
    if !restricted {
        entries.push(settings_entry());
    }
    entries.push(power_entry());
    let labels = entries.iter().map(|e| e.label.clone()).collect();
    let home = std::rc::Rc::new(std::cell::RefCell::new(HomeScreen::new(Rail::new(entries))));
    let mut tv = Tv::new(host, Box::new(crate::tv::SharedScreen(home.clone())));
    tv.set_home_screen(home);
    tv.set_home_labels(labels);
    tv.set_restricted(restricted);
    tv.set_appliance(appliance);
    tv
}

#[cfg(test)]
mod tests {
    use super::*;
    use leanback::action::Action;
    use leanback::launch::App;
    use leanback::screen::Effect;

    #[test]
    fn home_lists_video_music_and_power_in_that_order() {
        let tv = build(false, true);
        assert_eq!(tv.rail().iter().map(|e| e.label.as_str()).collect::<Vec<_>>(), ["Video", "Music"], "Settings and Power are added by Home, not by an app");
        assert_eq!(tv.top().focused(), Some(0));
        assert_eq!(tv.home_labels(), ["Video", "Music", "Settings", "Power"], "the view shows the whole rail including Settings and Power");
        assert_eq!(build(true, true).home_labels(), ["Video", "Music", "Power"], "a restricted profile has no Settings");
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
    fn only_the_video_entry_has_a_shelf_and_an_empty_one_leaves_right_alone() {
        let mut tv = build(false, true);
        assert!(tv.shelf_view().is_none(), "nothing fetched yet");
        let fx = tv.handle(Action::Right, 0);
        assert_eq!(fx, [Effect::Custom(leanback::rail::FOCUS_CONTENT.into())], "no shelf: the rail's own request passes through");
        tv.set_shelf(items());
        tv.handle(Action::Down, 1); // Music
        assert!(tv.shelf_view().is_none(), "Music has no shelf");
        assert_eq!(tv.handle(Action::Right, 2), [Effect::Custom(leanback::rail::FOCUS_CONTENT.into())]);
        tv.handle(Action::Up, 3);
        tv.handle(Action::Right, 4);
        tv.set_shelf(vec![]);
        assert!(tv.shelf_view().is_none(), "the feed emptied while the focus was inside: back to the rail");
    }

    #[test]
    fn power_opens_the_prompt_and_sleep_comes_out_as_a_power_effect() {
        let mut tv = build(false, true);
        for _ in 0..3 {
            tv.handle(Action::Down, 0);
        }
        assert!(tv.handle(Action::Ok, 1).is_empty());
        assert_eq!(tv.top().route(), Route::Other("tv.leave".into()));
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
