//! The closed set of things a remote, keyboard or gamepad can ask for (rule R1).
//!
//! Screens never see key codes: every source is mapped to an [`Action`] first.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    Ok,
    /// OK held for 500 ms or more (see [`crate::input::LongPress`]).
    OkLong,
    Back,
    Home,
    Menu,
    Info,
    Guide,
    ChannelUp,
    ChannelDown,
    VolumeUp,
    VolumeDown,
    Mute,
    PlayPause,
    Play,
    Pause,
    Stop,
    SeekBack,
    SeekForward,
    Next,
    Previous,
    /// A number key, 0–9.
    Digit(u8),
    Red,
    Green,
    Yellow,
    Blue,
    Search,
    Subtitles,
    Audio,
    /// The remote's sleep button: fade out and pause (W1071).
    Sleep,
    PageUp,
    PageDown,
    /// Toggle Lean Back (keyboard Ctrl+L, gamepad Guide button).
    ToggleLeanBack,
}

impl Action {
    /// True for the four colour keys.
    pub fn is_colour(self) -> bool {
        matches!(self, Action::Red | Action::Green | Action::Yellow | Action::Blue)
    }

    /// True for the four directions.
    pub fn is_direction(self) -> bool {
        matches!(self, Action::Up | Action::Down | Action::Left | Action::Right)
    }

    /// Volume actions are shown but never stepped twice (rule R4): see [`crate::volume`].
    pub fn is_volume(self) -> bool {
        matches!(self, Action::VolumeUp | Action::VolumeDown | Action::Mute)
    }

    /// The name used in the remap JSON file and in test scripts.
    pub fn name(self) -> String {
        match self {
            Action::Digit(n) => format!("Digit{n}"),
            other => format!("{other:?}"),
        }
    }
}

impl FromStr for Action {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(d) = s.strip_prefix("Digit") {
            return match d.parse::<u8>() {
                Ok(n) if n <= 9 => Ok(Action::Digit(n)),
                _ => Err(format!("bad digit action `{s}`")),
            };
        }
        Ok(match s {
            "Up" => Action::Up,
            "Down" => Action::Down,
            "Left" => Action::Left,
            "Right" => Action::Right,
            "Ok" => Action::Ok,
            "OkLong" => Action::OkLong,
            "Back" => Action::Back,
            "Home" => Action::Home,
            "Menu" => Action::Menu,
            "Info" => Action::Info,
            "Guide" => Action::Guide,
            "ChannelUp" => Action::ChannelUp,
            "ChannelDown" => Action::ChannelDown,
            "VolumeUp" => Action::VolumeUp,
            "VolumeDown" => Action::VolumeDown,
            "Mute" => Action::Mute,
            "PlayPause" => Action::PlayPause,
            "Play" => Action::Play,
            "Pause" => Action::Pause,
            "Stop" => Action::Stop,
            "SeekBack" => Action::SeekBack,
            "SeekForward" => Action::SeekForward,
            "Next" => Action::Next,
            "Previous" => Action::Previous,
            "Red" => Action::Red,
            "Green" => Action::Green,
            "Yellow" => Action::Yellow,
            "Blue" => Action::Blue,
            "Search" => Action::Search,
            "Subtitles" => Action::Subtitles,
            "Audio" => Action::Audio,
            "Sleep" => Action::Sleep,
            "PageUp" => Action::PageUp,
            "PageDown" => Action::PageDown,
            "ToggleLeanBack" => Action::ToggleLeanBack,
            _ => return Err(format!("unknown action `{s}`")),
        })
    }
}

/// Linux input key codes (`linux/input-event-codes.h`) → actions. Defaults for evdev remotes.
pub fn default_evdev(code: u16) -> Option<Action> {
    use Action::*;
    Some(match code {
        103 => Up,
        108 => Down,
        105 => Left,
        106 => Right,
        28 | 352 | 353 => Ok, // KEY_ENTER, KEY_OK, KEY_SELECT
        158 | 174 | 111 => Back, // KEY_BACK, KEY_EXIT, KEY_DELETE
        172 | 226 | 393 => Home, // KEY_HOMEPAGE, KEY_MEDIA (the green Windows button), KEY_VIDEO ("My Videos")
        139 => Menu,           // KEY_MENU
        358 | 130 => Info,     // KEY_INFO, KEY_PROPS (the Media Center remote's More / Details, seen on real hardware)
        365 | 377 | 362 => Guide, // KEY_EPG, KEY_TV ("Live TV"), KEY_PROGRAM (the Guide button, seen on real hardware)
        167 => Red,            // KEY_RECORD (MCE remote's red dot: "Record" in the guide)
        369 | 389 => Menu,     // KEY_TITLE, KEY_DVD ("DVD menu")
        402 => ChannelUp,      // KEY_CHANNELUP
        403 => ChannelDown,    // KEY_CHANNELDOWN
        115 => VolumeUp,
        114 => VolumeDown,
        113 => Mute,
        164 | 200 => PlayPause,
        207 => Play,
        119 | 201 => Pause,
        166 | 128 => Stop,
        168 => SeekBack,    // KEY_REWIND
        208 => SeekForward, // KEY_FASTFORWARD
        163 | 407 => Next,
        165 | 412 => Previous,
        398 => Red,
        399 => Green,
        400 => Yellow,
        401 => Blue,
        217 => Search, // KEY_SEARCH
        370 => Subtitles,
        142 => Sleep, // KEY_SLEEP (the remote's power key)
        143 => Play,  // KEY_WAKEUP: coming back from standby resumes
        392 => Audio,
        104 => PageUp,
        109 => PageDown,
        // KEY_1..KEY_9, KEY_0
        2..=10 => Digit((code - 1) as u8),
        11 => Digit(0),
        // KEY_NUMERIC_0..KEY_NUMERIC_9
        512..=521 => Digit((code - 512) as u8),
        _ => return None,
    })
}

/// Gamepad buttons (evdev `BTN_*`) → actions (W882). The D-pad usually arrives as hat axes, see
/// [`gamepad_hat`].
pub fn default_gamepad_button(code: u16) -> Option<Action> {
    use Action::*;
    Some(match code {
        0x130 => Ok,                // BTN_SOUTH (A)
        0x131 => Back,              // BTN_EAST (B)
        0x133 => Info,              // BTN_NORTH (X)
        0x134 => Search,            // BTN_WEST (Y)
        0x136 => ChannelDown,       // BTN_TL (LB)
        0x137 => ChannelUp,         // BTN_TR (RB)
        0x138 => SeekBack,          // BTN_TL2
        0x139 => SeekForward,       // BTN_TR2
        0x13b => Menu,              // BTN_START
        0x13a => Guide,             // BTN_SELECT
        0x13c => ToggleLeanBack,    // BTN_MODE (Guide button)
        0x220 => Up,                // BTN_DPAD_UP
        0x221 => Down,              // BTN_DPAD_DOWN
        0x222 => Left,              // BTN_DPAD_LEFT
        0x223 => Right,             // BTN_DPAD_RIGHT
        _ => return None,
    })
}

/// A D-pad hat axis (`ABS_HAT0X`/`ABS_HAT0Y`) value → direction. `axis_y` is true for HAT0Y.
pub fn gamepad_hat(axis_y: bool, value: i32) -> Option<Action> {
    match (axis_y, value.signum()) {
        (false, -1) => Some(Action::Left),
        (false, 1) => Some(Action::Right),
        (true, -1) => Some(Action::Up),
        (true, 1) => Some(Action::Down),
        _ => None,
    }
}

/// A user remap file: `{"<evdev code>": "<ActionName>"}`. Overrides the defaults; an unknown action
/// name is an error rather than a silent no-op, and `"None"` disables a key.
#[derive(Debug, Clone, Default)]
pub struct KeyMap {
    overrides: HashMap<u16, Option<Action>>,
}

impl KeyMap {
    pub fn from_json(json: &str) -> Result<Self, String> {
        let raw: HashMap<String, String> = serde_json::from_str(json).map_err(|e| format!("remap file: {e}"))?;
        let mut overrides = HashMap::new();
        for (code, name) in raw {
            let code: u16 = code.parse().map_err(|_| format!("remap file: `{code}` is not a key code"))?;
            let action = if name == "None" { None } else { Some(name.parse::<Action>()?) };
            overrides.insert(code, action);
        }
        Ok(Self { overrides })
    }

    pub fn map(&self, code: u16) -> Option<Action> {
        match self.overrides.get(&code) {
            Some(over) => *over,
            None => default_evdev(code),
        }
    }
}

#[cfg(test)]
mod tests {
    /// The Windows Vista "Media Center" remote (Microsoft multimedia remote, made by Zotac and others) as the Linux
    /// MCE keymap reports it. Every button a viewer uses must do something sensible.
    #[test]
    fn the_vista_media_center_remote_is_fully_mapped() {
        use super::Action::*;
        let table: [(u16, super::Action, &str); 33] = [
            (103, Up, "Up"), (108, Down, "Down"), (105, Left, "Left"), (106, Right, "Right"), (352, Ok, "OK"), (174, Back, "Back"),
            (358, Info, "More / Info"), (365, Guide, "Guide"), (377, Guide, "Live TV"), (226, Home, "Green Windows button"), (393, Home, "My Videos"),
            (402, ChannelUp, "Ch +"), (403, ChannelDown, "Ch -"), (115, VolumeUp, "Vol +"), (114, VolumeDown, "Vol -"), (113, Mute, "Mute"),
            (207, Play, "Play"), (119, Pause, "Pause"), (166, Stop, "Stop"), (168, SeekBack, "Rewind"), (208, SeekForward, "Fast forward"),
            (165, Previous, "Skip back"), (163, Next, "Skip forward"), (167, Red, "Record"), (369, Menu, "DVD menu"),
            (2, Digit(1), "1"), (11, Digit(0), "0"), (130, Info, "More (KEY_PROPS, captured)"), (362, Guide, "Guide (KEY_PROGRAM, captured)"), (512, Digit(0), "0 (NUMERIC)"), (521, Digit(9), "9 (NUMERIC)"), (111, Back, "Clear"), (28, Ok, "Enter"),
        ];
        for (code, want, name) in table {
            assert_eq!(super::default_evdev(code), Some(want), "{name} (code {code})");
        }
    }

    use super::*;

    #[test]
    fn digits_map_from_both_key_ranges_and_core_remote_ke_and_every_action_name_round_trips_and_remap_overrides_() {
        // Merged from `digits_map_from_both_key_ranges_and_core_remote_keys` and `every_action_name_round_trips_and_remap_overrides_defaults_and_can_disable`; each runs in its own closure.
        (|| {
        // Merged from `digits_map_from_both_key_ranges` and `core_remote_keys`; each runs in its own closure.
        (|| {
        assert_eq!(default_evdev(2), Some(Action::Digit(1)));
        assert_eq!(default_evdev(10), Some(Action::Digit(9)));
        assert_eq!(default_evdev(11), Some(Action::Digit(0)));
        assert_eq!(default_evdev(512), Some(Action::Digit(0)));
        assert_eq!(default_evdev(521), Some(Action::Digit(9)));
        assert_eq!(default_evdev(522), None);
    })();
        (|| {
        for (code, want) in [(103, Action::Up), (28, Action::Ok), (158, Action::Back), (172, Action::Home), (402, Action::ChannelUp), (403, Action::ChannelDown), (398, Action::Red), (401, Action::Blue), (365, Action::Guide)] {
            assert_eq!(default_evdev(code), Some(want), "code {code}");
        }
        assert_eq!(default_evdev(30), None, "letters are not remote keys");
    })();
    })();
        (|| {
        // Merged from `every_action_name_round_trips` and `remap_overrides_defaults_and_can_disable`; each runs in its own closure.
        (|| {
        for n in 0..=9u8 {
            let a = Action::Digit(n);
            assert_eq!(a.name().parse::<Action>(), Ok(a));
        }
        for a in [Action::Up, Action::OkLong, Action::ChannelUp, Action::ToggleLeanBack, Action::Blue, Action::PageDown, Action::Subtitles] {
            assert_eq!(a.name().parse::<Action>(), Ok(a));
        }
        assert!("Digit10".parse::<Action>().is_err());
        assert!("Nope".parse::<Action>().is_err());
    })();
        (|| {
        let km = KeyMap::from_json(r#"{"402":"Next","158":"None","30":"Search"}"#).unwrap();
        assert_eq!(km.map(402), Some(Action::Next));
        assert_eq!(km.map(158), None);
        assert_eq!(km.map(30), Some(Action::Search));
        assert_eq!(km.map(103), Some(Action::Up), "untouched keys keep their default");
    })();
    })();
    }

    #[test]
    fn bad_remap_files_are_errors_and_gamepad_maps() {
        // Merged from `bad_remap_files_are_errors` and `gamepad_maps`; each runs in its own closure.
        (|| {
        assert!(KeyMap::from_json("{\"x\":\"Up\"}").is_err());
        assert!(KeyMap::from_json("{\"1\":\"Sideways\"}").is_err());
        assert!(KeyMap::from_json("not json").is_err());
    })();
        (|| {
        assert_eq!(default_gamepad_button(0x130), Some(Action::Ok));
        assert_eq!(default_gamepad_button(0x131), Some(Action::Back));
        assert_eq!(default_gamepad_button(0x136), Some(Action::ChannelDown));
        assert_eq!(default_gamepad_button(0x137), Some(Action::ChannelUp));
        assert_eq!(gamepad_hat(false, -1), Some(Action::Left));
        assert_eq!(gamepad_hat(true, 1), Some(Action::Down));
        assert_eq!(gamepad_hat(true, 0), None);
    })();
    }
}
