//! W832: every input source becomes a `leanback::Action` here (R1), de-duplicated (R4).
//!
//! Sources: GTK keys (by key name), evdev remotes/CEC/IR, a gamepad (evdev `BTN_*` and hat axes, no
//! SDL) and MPRIS. The hub holds the `Dedupe` and `LongPress` state; callers pass a millisecond
//! clock, so all of it is tested without devices.

use leanback::action::{default_gamepad_button, gamepad_hat, KeyMap};
use leanback::input::{Dedupe, LongPress, Source};
use leanback::Action;
use std::path::PathBuf;

/// R4 window: the same press arriving from two sources within this is one press.
pub const DEDUPE_MS: u64 = 80;
/// OK held this long is `OkLong`.
pub const LONG_PRESS_MS: u64 = 500;

/// `~/.config/neighbourhood-video/leanback-keys.json`: `{"<evdev code>": "<ActionName>"}`.
pub fn remap_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("leanback-keys.json")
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

/// A raw `struct input_event` (64-bit) split into type, code, value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawEvent {
    pub ty: u16,
    pub code: u16,
    pub value: i32,
}

pub fn parse_raw(buf: &[u8; 24]) -> RawEvent {
    RawEvent { ty: u16::from_le_bytes([buf[16], buf[17]]), code: u16::from_le_bytes([buf[18], buf[19]]), value: i32::from_le_bytes([buf[20], buf[21], buf[22], buf[23]]) }
}

pub const EV_KEY: u16 = 1;
const KEY_LEFTCTRL: u16 = 29;
const KEY_RIGHTCTRL: u16 = 97;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_RIGHTSHIFT: u16 = 54;
const KEY_LEFTMETA: u16 = 125;
const KEY_RIGHTMETA: u16 = 126;

/// Buttons a Windows Media Center remote (the Vista era Microsoft multimedia remote, made by Zotac and others) sends
/// as Ctrl (+Shift) + a letter when its receiver is in HID keyboard mode. `code` is the letter's evdev key code.
pub fn mce_hid(shift: bool, code: u16) -> Option<Action> {
    Some(match (shift, code) {
        (false, 34) => Action::Guide,         // Ctrl+G  Guide
        (false, 32) => Action::Info,          // Ctrl+D  Details / More
        (false, 19) => Action::Red,           // Ctrl+R  Record
        (true, 20) => Action::Guide,          // Ctrl+Shift+T  Live TV
        (false, 24) => Action::Menu,          // Ctrl+O  Recorded TV
        (false, 25) => Action::Pause,         // Ctrl+P  Pause
        (true, 25) => Action::Play,           // Ctrl+Shift+P  Play
        (true, 31) => Action::Stop,           // Ctrl+Shift+S  Stop
        (true, 33) => Action::SeekForward,    // Ctrl+Shift+F  Fast forward
        (true, 48) => Action::SeekBack,       // Ctrl+Shift+B  Rewind
        (false, 33) => Action::Next,          // Ctrl+F  Skip forward
        (false, 48) => Action::Previous,      // Ctrl+B  Replay (skip back)
        _ => return None,
    })
}

/// Plain keys the same remotes send in keyboard mode that the standard evdev map leaves out.
pub fn mce_plain(code: u16) -> Option<Action> {
    Some(match code {
        1 | 14 => Action::Back, // Esc, Backspace (Back / Clear)
        66 => Action::Mute,     // F8
        67 => Action::VolumeDown, // F9
        68 => Action::VolumeUp, // F10
        _ => return None,
    })
}
pub const EV_ABS: u16 = 3;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
/// Left stick deflection (of ±32767) that counts as a D-pad press.
const STICK_THRESHOLD: i32 = 16_000;

/// Does an input device name look like a gamepad?
pub fn looks_like_gamepad(name: &str) -> bool {
    let n = name.to_lowercase();
    ["gamepad", "controller", "joystick", "xbox", "dualshock", "dualsense", "8bitdo", "pro controller", "steam deck"].iter().any(|k| n.contains(k)) && !n.contains("motion") && !n.contains("touchpad") && !n.contains("keyboard") && !n.contains("mouse")
}

/// `event` paths of gamepad-looking devices from `/proc/bus/input/devices` text.
pub fn gamepad_devices(proc_devices: &str) -> Vec<String> {
    proc_devices
        .split("\n\n")
        .filter_map(|block| {
            let name = block.lines().find_map(|l| l.strip_prefix("N: Name=\""))?.trim_end_matches('"');
            if !looks_like_gamepad(name) {
                return None;
            }
            let handlers = block.lines().find_map(|l| l.strip_prefix("H: Handlers="))?;
            let ev = handlers.split_whitespace().find(|h| h.starts_with("event"))?;
            Some(format!("/dev/input/{ev}"))
        })
        .collect()
}

/// What a reader thread sends to the UI thread: the raw event plus where it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Raw {
    pub source: Source,
    pub ev: RawEvent,
}

/// Converts raw events and GTK/MPRIS actions into de-duplicated `Action`s.
pub struct InputHub {
    keymap: KeyMap,
    dedupe: Dedupe,
    long: LongPress,
    stick: [i32; 2],
    /// (Ctrl, Shift) held on the remote's own keyboard interface.
    mods: (bool, bool),
}

impl InputHub {
    pub fn new(keymap: KeyMap) -> Self {
        Self { keymap, dedupe: Dedupe::new(DEDUPE_MS), long: LongPress::new(LONG_PRESS_MS), stick: [0, 0], mods: (false, false) }
    }

    /// A key-down (`down` true, including auto-repeat) or key-up of a mapped action.
    fn key(&mut self, action: Action, source: Source, down: bool, repeat: bool, now: u64) -> Vec<Action> {
        if !down {
            return self.long.up(action).into_iter().collect();
        }
        // R4: only the first physical press is checked; repeats are the same source by definition.
        if !repeat && !self.dedupe.accept(action, source, now) {
            return vec![];
        }
        if action == Action::Ok {
            // OK acts on release (short) or at the threshold (long).
            let mut out: Vec<Action> = self.long.down(action, now).into_iter().collect();
            out.extend(self.long.tick(now));
            return out;
        }
        self.long.down(action, now).into_iter().collect()
    }

    /// An evdev key event from a remote/CEC/IR device (`value`: 0 up, 1 down, 2 repeat).
    ///
    /// Media Center remotes in HID "keyboard" mode send many buttons as Ctrl (+Shift) + a letter, so the Ctrl and
    /// Shift state of the device is tracked here (see [`mce_hid`]); the Windows key is the green button.
    pub fn evdev(&mut self, code: u16, value: i32, now: u64) -> Vec<Action> {
        match code {
            KEY_LEFTCTRL | KEY_RIGHTCTRL => {
                self.mods.0 = value != 0;
                return vec![];
            }
            KEY_LEFTSHIFT | KEY_RIGHTSHIFT => {
                self.mods.1 = value != 0;
                return vec![];
            }
            KEY_LEFTMETA | KEY_RIGHTMETA => {
                return if value == 1 { self.key(Action::Home, Source::Evdev, true, false, now).into_iter().chain(self.key(Action::Home, Source::Evdev, false, false, now)).collect() } else { vec![] };
            }
            _ => {}
        }
        let action = if self.mods.0 { mce_hid(self.mods.1, code) } else { self.keymap.map(code).or_else(|| mce_plain(code)) };
        match action {
            Some(a) => self.key(a, Source::Evdev, value != 0, value == 2, now),
            None => vec![],
        }
    }

    pub fn gamepad_button(&mut self, code: u16, value: i32, now: u64) -> Vec<Action> {
        match default_gamepad_button(code) {
            Some(a) => self.key(a, Source::Gamepad, value != 0, value == 2, now),
            None => vec![],
        }
    }

    /// A D-pad hat axis (`ABS_HAT0X/Y`) or the left stick; both become the four directions.
    pub fn gamepad_axis(&mut self, code: u16, value: i32, now: u64) -> Vec<Action> {
        let (axis_y, v) = match code {
            ABS_HAT0X => (false, value),
            ABS_HAT0Y => (true, value),
            ABS_X | ABS_Y => {
                let i = (code == ABS_Y) as usize;
                let was = self.stick[i];
                self.stick[i] = if value.abs() >= STICK_THRESHOLD { value.signum() } else { 0 };
                // Only the edge into a deflection is a press.
                if self.stick[i] == was {
                    return vec![];
                }
                (i == 1, self.stick[i])
            }
            _ => return vec![],
        };
        match gamepad_hat(axis_y, v) {
            Some(a) => self.key(a, Source::Gamepad, true, false, now),
            None => vec![],
        }
    }

    /// Dispatch one raw event from a reader thread.
    pub fn raw(&mut self, r: Raw, now: u64) -> Vec<Action> {
        match (r.source, r.ev.ty) {
            (Source::Evdev, EV_KEY) => self.evdev(r.ev.code, r.ev.value, now),
            (Source::Gamepad, EV_KEY) => self.gamepad_button(r.ev.code, r.ev.value, now),
            (Source::Gamepad, EV_ABS) => self.gamepad_axis(r.ev.code, r.ev.value, now),
            _ => vec![],
        }
    }

    /// A GTK key press/release already mapped by [`gtk_action`].
    pub fn gtk(&mut self, action: Action, down: bool, repeat: bool, now: u64) -> Vec<Action> {
        self.key(action, Source::Gtk, down, repeat, now)
    }

    /// MPRIS commands (media keys over D-Bus, KDE Connect) are single events, never held.
    pub fn mpris(&mut self, action: Action, now: u64) -> Vec<Action> {
        if self.dedupe.accept(action, Source::Mpris, now) { vec![action] } else { vec![] }
    }

    /// Call every ~50 ms: emits `OkLong` while OK is held.
    pub fn tick(&mut self, now: u64) -> Vec<Action> {
        self.long.tick(now).into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub() -> InputHub {
        InputHub::new(KeyMap::default())
    }

    /// Press `code` with the given modifiers held on the remote's keyboard interface, then release everything.
    fn chord(h: &mut InputHub, ctrl: bool, shift: bool, code: u16, t: u64) -> Vec<Action> {
        if ctrl {
            h.evdev(KEY_LEFTCTRL, 1, t);
        }
        if shift {
            h.evdev(KEY_LEFTSHIFT, 1, t);
        }
        let mut out = h.evdev(code, 1, t + 1);
        out.extend(h.evdev(code, 0, t + 2));
        if shift {
            h.evdev(KEY_LEFTSHIFT, 0, t + 3);
        }
        if ctrl {
            h.evdev(KEY_LEFTCTRL, 0, t + 3);
        }
        out
    }

    #[test]
    fn a_media_center_remote_in_keyboard_mode_does_what_its_buttons_say() {
        let mut h = InputHub::new(KeyMap::default());
        let mut t = 1000u64;
        let mut next = || {
            t += 2000;
            t
        };
        assert_eq!(chord(&mut h, true, false, 34, next()), vec![Action::Guide], "Ctrl+G is Guide");
        assert_eq!(chord(&mut h, true, true, 20, next()), vec![Action::Guide], "Ctrl+Shift+T is Live TV");
        assert_eq!(chord(&mut h, true, false, 32, next()), vec![Action::Info], "Ctrl+D is Details");
        assert_eq!(chord(&mut h, true, false, 19, next()), vec![Action::Red], "Ctrl+R is Record");
        assert_eq!(chord(&mut h, true, true, 25, next()), vec![Action::Play]);
        assert_eq!(chord(&mut h, true, false, 25, next()), vec![Action::Pause]);
        assert_eq!(chord(&mut h, true, true, 31, next()), vec![Action::Stop]);
        assert_eq!(chord(&mut h, true, true, 33, next()), vec![Action::SeekForward]);
        assert_eq!(chord(&mut h, true, true, 48, next()), vec![Action::SeekBack]);
        assert_eq!(chord(&mut h, false, false, 14, next()), vec![Action::Back], "Backspace is Back");
        assert_eq!(chord(&mut h, false, false, 68, next()), vec![Action::VolumeUp], "F10");
        assert_eq!(chord(&mut h, false, false, 67, next()), vec![Action::VolumeDown], "F9");
        assert_eq!(chord(&mut h, false, false, 66, next()), vec![Action::Mute], "F8");
        assert_eq!(h.evdev(KEY_LEFTMETA, 1, next()), vec![Action::Home], "the green Windows button is Home");
        assert!(chord(&mut h, true, false, 30, next()).is_empty(), "Ctrl+A is not a remote button");
        // modifiers do not stick: a plain arrow right after still works
        assert_eq!(chord(&mut h, false, false, 103, next()), vec![Action::Up]);
    }

    /// Codes captured from the user's real remote (2026-11-28), pushed through the whole hub (map, dedupe, long press).
    #[test]
    fn the_real_remote_captured_codes_drive_the_hub_and_a_usb_remote_press_seen_by_evdev_and_gtk_acts_once() {
        // Merged from `the_real_remote_captured_codes_drive_the_hub` and `a_usb_remote_press_seen_by_evdev_and_gtk_acts_once`; each runs in its own closure.
        (|| {
        let mut h = InputHub::new(KeyMap::default());
        let mut t = 0u64;
        for (code, want) in [(362u16, Action::Guide), (130, Action::Info), (167, Action::Red), (119, Action::Pause), (166, Action::Stop), (168, Action::SeekBack), (208, Action::SeekForward), (402, Action::ChannelUp), (403, Action::ChannelDown), (158, Action::Back), (1, Action::Back), (3, Action::Digit(2))] {
            t += 3000;
            let got = chord(&mut h, false, false, code, t);
            assert_eq!(got, vec![want], "code {code}");
        }
        // OK (28) acts when released, once
        t += 3000;
        assert!(h.evdev(28, 1, t).is_empty(), "nothing on the way down");
        assert_eq!(h.evdev(28, 0, t + 80), vec![Action::Ok]);
    })();
        (|| {
        let mut h = hub();
        assert_eq!(h.evdev(402, 1, 1000), vec![Action::ChannelUp]);
        assert!(h.gtk(Action::ChannelUp, true, false, 1012).is_empty(), "R4: the GTK copy is dropped");
        // A real second press later passes.
        assert_eq!(h.gtk(Action::ChannelUp, true, false, 1400), vec![Action::ChannelUp]);
    })();
    }

    #[test]
    fn holding_an_arrow_repeats_through_and_ok_is_short_on_release_and_long_when_held() {
        // Merged from `holding_an_arrow_repeats_through` and `ok_is_short_on_release_and_long_when_held`; each runs in its own closure.
        (|| {
        let mut h = hub();
        assert_eq!(h.evdev(106, 1, 0), vec![Action::Right]);
        assert_eq!(h.evdev(106, 2, 30), vec![Action::Right]);
        assert_eq!(h.evdev(106, 2, 60), vec![Action::Right]);
    })();
        (|| {
        let mut h = hub();
        assert!(h.evdev(28, 1, 0).is_empty(), "OK down alone does nothing yet");
        assert_eq!(h.evdev(28, 0, 200), vec![Action::Ok]);
        h.evdev(28, 1, 1000);
        assert!(h.tick(1400).is_empty());
        assert_eq!(h.tick(1500), vec![Action::OkLong]);
        assert!(h.evdev(28, 0, 1700).is_empty(), "release after a long press is silent");
    })();
    }

    #[test]
    fn ok_from_evdev_and_gtk_at_once_is_one_ok_and_remap_file_changes_what_a_code_does() {
        // Merged from `ok_from_evdev_and_gtk_at_once_is_one_ok` and `remap_file_changes_what_a_code_does`; each runs in its own closure.
        (|| {
        let mut h = hub();
        h.evdev(28, 1, 0);
        h.gtk(Action::Ok, true, false, 8);
        let mut got = h.evdev(28, 0, 120);
        got.extend(h.gtk(Action::Ok, false, false, 125));
        assert_eq!(got, vec![Action::Ok]);
    })();
        (|| {
        let (km, err) = (KeyMap::from_json(r#"{"402":"Next"}"#).unwrap(), None::<String>);
        assert!(err.is_none());
        let mut h = InputHub::new(km);
        assert_eq!(h.evdev(402, 1, 0), vec![Action::Next]);
    })();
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

    #[test]
    fn gamepad_buttons_hat_and_stick_and_gamepads_are_found_and_keyboards_are_not() {
        // Merged from `gamepad_buttons_hat_and_stick` and `gamepads_are_found_and_keyboards_are_not`; each runs in its own closure.
        (|| {
        let mut h = hub();
        assert_eq!(h.gamepad_button(0x137, 1, 0), vec![Action::ChannelUp]);
        assert_eq!(h.gamepad_button(0x13c, 1, 500), vec![Action::ToggleLeanBack], "Guide button toggles");
        assert_eq!(h.gamepad_axis(0x11, -1, 1000), vec![Action::Up], "hat up");
        assert!(h.gamepad_axis(0x11, 0, 1010).is_empty(), "hat release");
        assert_eq!(h.gamepad_axis(0x00, 30000, 2000), vec![Action::Right], "stick edge");
        assert!(h.gamepad_axis(0x00, 31000, 2050).is_empty(), "still deflected: no new press");
        assert!(h.gamepad_axis(0x00, 0, 2100).is_empty());
        assert_eq!(h.gamepad_axis(0x01, -20000, 3000), vec![Action::Up]);
    })();
        (|| {
        let t = "N: Name=\"Microsoft X-Box One pad\"\nH: Handlers=js0 event12\n\nN: Name=\"Logitech Gamepad F310\"\nH: Handlers=js1 event13\n\nN: Name=\"AT Translated Set 2 keyboard\"\nH: Handlers=kbd event3\n\nN: Name=\"Sony Interactive Entertainment DualSense Wireless Controller Motion Sensors\"\nH: Handlers=event15\n";
        assert_eq!(gamepad_devices(t), vec!["/dev/input/event13".to_string()]);
        assert!(looks_like_gamepad("Xbox Wireless Controller"));
        assert!(!looks_like_gamepad("Logitech USB Receiver Keyboard"));
    })();
    }

    #[test]
    fn raw_events_dispatch_by_source_and_mpris_commands_are_deduped_against_a_key_press() {
        // Merged from `raw_events_dispatch_by_source` and `mpris_commands_are_deduped_against_a_key_press`; each runs in its own closure.
        (|| {
        let mut h = hub();
        let ev = |ty, code, value| RawEvent { ty, code, value };
        assert_eq!(h.raw(Raw { source: Source::Evdev, ev: ev(EV_KEY, 103, 1) }, 0), vec![Action::Up]);
        assert!(h.raw(Raw { source: Source::Evdev, ev: ev(0, 103, 1) }, 100).is_empty());
        assert_eq!(h.raw(Raw { source: Source::Gamepad, ev: ev(EV_ABS, 0x10, 1) }, 200), vec![Action::Right]);
        let mut b = [0u8; 24];
        b[16] = 1;
        b[18] = 103;
        b[20] = 1;
        assert_eq!(parse_raw(&b), ev(1, 103, 1));
    })();
        (|| {
        let mut h = hub();
        assert_eq!(h.evdev(164, 1, 0), vec![Action::PlayPause]);
        assert!(h.mpris(Action::PlayPause, 20).is_empty(), "the desktop media-key path and evdev are one press");
        assert_eq!(h.mpris(Action::Next, 40), vec![Action::Next]);
    })();
    }
}
