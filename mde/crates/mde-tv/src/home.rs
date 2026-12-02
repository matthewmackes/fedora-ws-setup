//! The default Home of the box (W1124c, phase 1): the left rail with Video, Music and Power. Video and Music still run
//! as their own processes (`neighbourhood-video --leanback`, `neighbourhood-music --leanback`), so their rail
//! entries are external: OK on one asks the window layer to launch it. Embedding them in this window replaces
//! those entries with hosted apps later. The Power entry opens the Sleep / Restart / Power off prompt.

use crate::tv::{Tv, ROUTE_LEAVE, ROUTE_SETTINGS};
use leanback::app::{AppId, Host, RailEntry};
use leanback::rail::Rail;
use leanback::screen::Route;

pub fn host() -> Host {
    let mut h = Host::new();
    h.add_external(vec![
        RailEntry { id: "video".into(), label: "Video".into(), app: AppId::Video, route: Route::Home, allowed_when_restricted: true },
        RailEntry { id: "music".into(), label: "Music".into(), app: AppId::Music, route: Route::Home, allowed_when_restricted: true },
    ]);
    h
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
    let mut tv = Tv::new(host, Box::new(Rail::new(entries)));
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

    #[test]
    fn power_opens_the_prompt_and_sleep_comes_out_as_a_power_effect() {
        let mut tv = build(false, true);
        for _ in 0..3 {
            tv.handle(Action::Down, 0);
        }
        assert!(tv.handle(Action::Ok, 1).is_empty());
        assert_eq!(tv.top().route(), Route::Other("tv.leave".into()));
        assert_eq!(tv.handle(Action::Ok, 2), [Effect::Custom("power:sleep".into())]);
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
