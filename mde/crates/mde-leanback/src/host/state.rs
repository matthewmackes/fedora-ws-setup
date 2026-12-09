//! What the appliance is showing, as data (end-to-end testing and support). `mde-tv` writes this JSON next to its
//! other runtime files whenever the screen changes, so a test (or a person over ssh) can ask "which screen, what is
//! focused" without a camera pointed at the TV. Pure: [`snapshot`] builds the value, the window writes it.

use crate::host::tv::Tv;
use crate::screen::Route;
use serde_json::{json, Value};

pub const FILE: &str = "mde-leanback-state.json";
pub const SCREENSHOT: &str = "mde-leanback-screenshot.png";

/// The directory for runtime files: `$XDG_RUNTIME_DIR`, else `/tmp`.
pub fn runtime_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()).map(Into::into).unwrap_or_else(|| "/tmp".into())
}

pub fn snapshot(tv: &Tv, status: &str) -> Value {
    let top = tv.top().route();
    let screen = match &top {
        Route::Settings => "settings",
        Route::LiveGuide => "live",
        Route::Playback => "playback",
        Route::YouTubeGuide => "youtube",
        Route::Movies => "movies",
        Route::Shows => "shows",
        Route::Bookmarks => "bookmarks",
        Route::Search => "search",
        Route::MusicHome => "music",
        Route::Other(k) if k == "music.radio" => "music-radio",
        Route::Other(k) if k == "music.podcasts" => "music-podcasts",
        Route::Other(k) if k == crate::leave::ROUTE_KEY => "leave",
        Route::Other(k) if k == "tv.safemode" => "safemode",
        Route::Other(k) if k == "tv.net-menu" => "net-menu",
        Route::Other(k) if k == "tv.net-keep" => "net-keep",
        Route::Other(k) if k == "tv.wifi" => "wifi",
        Route::Other(k) if k == crate::host::btscreen::ROUTE => "bluetooth",
        Route::Other(k) if k == crate::host::remap::ROUTE => "remap",
        Route::Other(k) if k == "tv.vpn" => "vpn",
        Route::Other(k) if k == "tv.vpn-files" => "vpn-files",
        Route::Other(k) if k == "tv.diag" => "diagnostics",
        Route::Other(k) if k == "tv.setup-list" => "setup",
        Route::Other(k) if k == crate::keytest::ROUTE => "keytest",
        Route::Other(k) if k == crate::settings::pin_entry::ROUTE => "pin",
        Route::Other(k) if k == "video.root" => "video",
        Route::Other(k) if k == "music.root" => "music",
        Route::Other(k) if k == "wny.root" || k == "cameras" => "wny",
        Route::Keyboard => "keyboard",
        _ => "home",
    };
    let focus = tv.top().focused().map(|f| f as usize);
    let mut v = json!({
        "screen": screen,
        "depth": tv.depth(),
        "focus": focus,
        "rail": tv.home_labels(),
        "rail_display": tv.home_labels().iter().map(|l| crate::host::home::rail_display(l)).collect::<Vec<_>>(),
        "status": status,
    });
    if screen == "home" {
        v["focused_label"] = json!(focus.and_then(|i| tv.home_labels().get(i).cloned()));
        v["focused_display"] = json!(focus.and_then(|i| tv.home_labels().get(i).map(|l| crate::host::home::rail_display(l).to_string())));
    }
    if let Some((lines, focus)) = tv.shelf_view() {
        v["shelf"] = json!({ "items": lines, "focus": focus });
    }
    if let Some((lines, focus)) = tv.top().browse_lines() {
        v["browse"] = json!({
            "items": lines.iter().take(24).cloned().collect::<Vec<_>>(),
            "focus": focus,
            "count": lines.len(),
        });
    }
    if let Some(b) = tv.bluetooth_view() {
        v["bluetooth"] = json!({
            "title": b.title,
            "subtitle": b.subtitle,
            "focus": b.focus,
            "rows": b.rows.iter().map(|r| r.title.clone()).collect::<Vec<_>>(),
        });
    }
    if let Some(s) = tv.settings_view() {
        v["settings"] = json!({
            "category": s.categories.get(s.category),
            "in_rows": s.in_rows,
            "row": if s.in_rows { s.rows.get(s.row).map(|r| r.0.clone()) } else { None },
            "rows": s.rows.iter().map(|r| r.0.clone()).collect::<Vec<_>>(),
            "values": s.rows.iter().map(|r| r.1.clone()).collect::<Vec<_>>(),
        });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::home;
    use crate::action::Action;

    #[test]
    fn home_reports_the_rail_and_the_focused_entry() {
        let tv = home::build(false, true);
        let v = snapshot(&tv, "");
        assert_eq!(v["screen"], "home");
        assert_eq!(v["rail"], json!(["Video", "Music"]));
        assert_eq!(v["focused_label"], "Video");
        assert!(v.get("settings").is_none());
    }

    #[test]
    fn the_bluetooth_screen_reports_itself_and_leaves_with_back() {
        let mut tv = home::build(false, true);
        tv.open_bluetooth();
        assert!(tv.bluetooth_on_top());
        let v = snapshot(&tv, "");
        assert_eq!(v["screen"], "bluetooth");
        assert_eq!(v["bluetooth"]["title"], "Bluetooth");
        tv.open_bluetooth();
        assert_eq!(tv.depth(), 2, "opening twice does not stack");
        tv.handle(Action::Back, 5);
        assert!(!tv.bluetooth_on_top() && snapshot(&tv, "")["screen"] == "home");
    }

    #[test]
    fn remap_waits_for_a_button_and_takes_the_next_code() {
        let mut tv = home::build(false, true);
        tv.open_remap();
        assert_eq!(snapshot(&tv, "")["screen"], "remap");
        assert!(!tv.remap_waiting());
        tv.handle(Action::Ok, 1);
        assert!(tv.remap_waiting());
        assert!(tv.remap_capture(305).is_empty(), "nothing is written under test");
        assert!(!tv.remap_waiting());
        assert_eq!(tv.remap_view().unwrap().0, "Saved");
    }

    #[test]
    fn moving_and_opening_settings_shows_up_in_the_state() {
        let mut tv = home::build(false, true);
        tv.handle(Action::Down, 0);
        assert_eq!(snapshot(&tv, "")["focused_label"], "Music");
        tv.handle(Action::Menu, 2); // the fixed Settings key
        let v = snapshot(&tv, "");
        assert_eq!(v["screen"], "settings");
        assert_eq!(v["settings"]["category"], "Network & Internet");
        assert_eq!(v["settings"]["in_rows"], false);
        tv.handle(Action::Right, 3);
        let v = snapshot(&tv, "");
        assert_eq!(v["settings"]["in_rows"], true);
        assert_eq!(v["settings"]["row"], "Wi-Fi");
    }

    #[test]
    fn the_keyboard_and_the_pin_screen_are_named_not_reported_as_home() {
        let mut tv = home::build(false, true);
        tv.handle(Action::Menu, 2); // Settings
        assert_eq!(snapshot(&tv, "")["screen"], "settings");
        let mut with_kbd = tv;
        with_kbd.test_open_keyboard("system.hostname");
        assert_eq!(snapshot(&with_kbd, "")["screen"], "keyboard");
        with_kbd.handle(Action::Back, 3);
        with_kbd.test_open_pin("privacy.ssh");
        assert_eq!(snapshot(&with_kbd, "")["screen"], "pin");
    }

    #[test]
    fn settings_state_carries_each_rows_value_next_to_its_label() {
        let mut tv = home::build(false, true);
        tv.handle(Action::Menu, 2);
        let v = snapshot(&tv, "");
        let (rows, values) = (v["settings"]["rows"].as_array().unwrap(), v["settings"]["values"].as_array().unwrap());
        assert_eq!(rows.len(), values.len());
        assert!(rows.len() >= 4);
    }

    #[test]
    fn the_power_prompt_and_the_status_line_are_reported() {
        let mut tv = home::build(false, true);
        tv.handle(Action::Back, 0);
        let v = snapshot(&tv, "Opening Video\u{2026}");
        assert_eq!(v["screen"], "leave");
        assert_eq!(v["status"], "Opening Video\u{2026}");
        assert_eq!(v["focus"], 3, "the prompt opens on Stay here, the last choice, so a stray OK does nothing");
    }
}
