//! W832: GTK keys (by key name) become a `leanback::Action` here, and the remap file loads (R1). The input hub that
//! de-duplicates evdev, gamepad and MPRIS events lives in `leanback::hub` (W1125) and is re-exported below, so
//! existing `nv::lb::input::{InputHub, Raw, ...}` paths keep working.

use leanback::action::KeyMap;
use leanback::Action;
use std::path::PathBuf;

/// The one remap file shared with Music, `~/.config/mde-leanback/keymap.json`: `{"<evdev code>": "<ActionName>"}` (W1126).
/// The first call merges the older `neighbourhood-video/leanback-keys.json` and Music's file into it.
pub fn remap_path() -> PathBuf {
    leanback::keymap_file::migrate_default();
    let cfg = leanback::keymap_file::config_dir().or_else(dirs::config_dir).unwrap_or_else(|| PathBuf::from("."));
    leanback::keymap_file::canonical_path(&cfg)
}

/// Load the remap file. A missing file is the defaults; a broken one is reported and ignored (a
/// typo must never leave the app without a working remote).
pub fn load_keymap(path: &std::path::Path) -> (KeyMap, Option<String>) {
    match std::fs::read_to_string(path) {
        Err(_) => (KeyMap::default(), None),
        Ok(text) => match KeyMap::from_json(&text) {
            Ok(k) => (k, None),
            Err(e) => (KeyMap::default(), Some(e)),
        },
    }
}

/// GTK key name (`gdk::Key::name()`) → action. `ctrl` is the Ctrl modifier. Plain keyboard `Home`
/// stays "jump to first item" (R1), so it maps to nothing here; the remote Home key arrives as
/// `XF86HomePage` or via evdev.
pub fn gtk_action(name: &str, ctrl: bool) -> Option<Action> {
    use Action::*;
    if ctrl {
        return matches!(name, "l" | "L").then_some(ToggleLeanBack);
    }
    Some(match name {
        "Up" | "KP_Up" => Up,
        "Down" | "KP_Down" => Down,
        "Left" | "KP_Left" => Left,
        "Right" | "KP_Right" => Right,
        "Return" | "KP_Enter" | "ISO_Enter" => Ok,
        "Escape" | "BackSpace" | "XF86Back" => Back,
        "XF86HomePage" | "XF86Home" => Home,
        "Menu" | "XF86MenuKB" | "XF86Menu" => Menu,
        "i" | "I" | "XF86Info" => Info,
        "XF86Guide" | "XF86Calendar" => Guide,
        "XF86AudioRaiseVolume" => VolumeUp,
        "XF86AudioLowerVolume" => VolumeDown,
        "XF86AudioMute" => Mute,
        "space" | "XF86AudioPlay" => PlayPause,
        "XF86AudioPause" => Pause,
        "XF86AudioStop" => Stop,
        "XF86AudioNext" => Next,
        "XF86AudioPrev" => Previous,
        "XF86AudioRewind" => SeekBack,
        "XF86AudioForward" => SeekForward,
        "Page_Up" | "Prior" | "KP_Page_Up" => PageUp,
        "Page_Down" | "Next" | "KP_Page_Down" => PageDown,
        "XF86ChannelUp" => ChannelUp,
        "XF86ChannelDown" => ChannelDown,
        "F1" | "XF86Red" => Red,
        "F2" | "XF86Green" => Green,
        "F3" | "XF86Yellow" => Yellow,
        "F4" | "XF86Blue" => Blue,
        "XF86Search" | "slash" => Search,
        "XF86Subtitle" => Subtitles,
        "XF86AudioMedia" => Audio,
        d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => Digit(d.as_bytes()[0] - b'0'),
        d if d.strip_prefix("KP_").is_some_and(|r| r.len() == 1 && r.as_bytes()[0].is_ascii_digit()) => Digit(d.as_bytes()[3] - b'0'),
        _ => return None,
    })
}


// Moved to the shared crate (W1125); every `nv::lb::input::X` path keeps working.
pub use leanback::hub::{gamepad_devices, looks_like_gamepad, mce_hid, mce_plain, parse_raw, InputHub, Raw, RawEvent, DEDUPE_MS, EV_ABS, EV_KEY, LONG_PRESS_MS};

#[cfg(test)]
mod tests {
    use super::*;

    fn hub() -> InputHub {
        InputHub::new(KeyMap::default())
    }

    #[test]
    fn a_broken_remap_file_falls_back_to_defaults_and_says_so_and_gtk_keys_map_and_keyboard_home_stays_a_plain_key() {
        // Merged from `a_broken_remap_file_falls_back_to_defaults_and_says_so` and `gtk_keys_map_and_keyboard_home_stays_a_plain_key`; each runs in its own closure.
        (|| {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("k.json");
        assert_eq!(load_keymap(&p).1, None, "no file is fine");
        std::fs::write(&p, "{\"402\":\"Sideways\"}").unwrap();
        let (km, err) = load_keymap(&p);
        assert!(err.is_some());
        assert_eq!(km.map(402), Some(Action::ChannelUp));
        std::fs::write(&p, "{\"402\":\"Next\"}").unwrap();
        assert_eq!(load_keymap(&p).0.map(402), Some(Action::Next));
    })();
        (|| {
        assert_eq!(gtk_action("Up", false), Some(Action::Up));
        assert_eq!(gtk_action("Return", false), Some(Action::Ok));
        assert_eq!(gtk_action("l", true), Some(Action::ToggleLeanBack));
        assert_eq!(gtk_action("l", false), None);
        assert_eq!(gtk_action("Home", false), None, "R1: keyboard Home jumps to the first item");
        assert_eq!(gtk_action("XF86HomePage", false), Some(Action::Home));
        assert_eq!(gtk_action("5", false), Some(Action::Digit(5)));
        assert_eq!(gtk_action("KP_0", false), Some(Action::Digit(0)));
        assert_eq!(gtk_action("XF86AudioRaiseVolume", false), Some(Action::VolumeUp));
        assert_eq!(gtk_action("F3", false), Some(Action::Yellow));
        assert_eq!(gtk_action("q", false), None);
    })();
    }
}
