//! Shared evdev input (W832, W882): remotes (CEC, IR, MCE, Flirc, USB/RF) and gamepads straight from
//! `/dev/input`, translated to [`Action`] edges. Used by Music; Video has an equivalent reader in
//! `mde-video/src/lb/input.rs` that can move onto this one.
//! (W1125: the hub, the raw reader thread and the device rules all live here now; Video re-exports them.)
//!
//! A remote that also presents as a keyboard reaches the app twice (GTK and evdev): consumers run
//! both through [`crate::input::Dedupe`] (rule R4).

use crate::action::{default_gamepad_button, gamepad_hat, Action, KeyMap};
use std::collections::HashMap;
use std::io::Read;
use std::sync::mpsc::Sender;

pub const EV_KEY: u16 = 1;
pub const EV_ABS: u16 = 3;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Remote,
    Gamepad,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub path: String,
    pub name: String,
    pub kind: DeviceKind,
}

/// One decoded kernel event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawEvent {
    pub ty: u16,
    pub code: u16,
    pub value: i32,
}

/// What a consumer receives: an action going down (or repeating) or coming up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    pub action: Action,
    pub down: bool,
    /// Key auto-repeat (value 2). Held directions/seek/volume repeat; OK must not.
    pub repeat: bool,
}

/// Decode one 24-byte 64-bit `struct input_event`.
pub fn decode(buf: &[u8; 24]) -> RawEvent {
    RawEvent {
        ty: u16::from_le_bytes([buf[16], buf[17]]),
        code: u16::from_le_bytes([buf[18], buf[19]]),
        value: i32::from_le_bytes([buf[20], buf[21], buf[22], buf[23]]),
    }
}

pub fn looks_like_remote(name: &str) -> bool {
    let n = name.to_lowercase();
    // Many IR receivers (Philips/Microsoft MCE, eHome) register as a HID "Keyboard": the name says remote first.
    // (This rule lived only in Video's copy; the shared reader used to ignore such a remote, W1125.)
    if ["ir receiver", "mce usb", "mceusb", "ehome", "infrared"].iter().any(|k| n.contains(k)) {
        return true;
    }
    if ["keyboard", "mouse", "touchpad", "trackpoint", "power button", "sleep button", "lid switch", "video bus", "webcam", "headset", "hdmi", "pc speaker"].iter().any(|bad| n.contains(bad)) && !n.contains("cec") {
        return false;
    }
    ["cec", "remote", "lirc", "mceusb", "flirc", "ir receiver", "infrared", "rc-", "consumer control"].iter().any(|k| n.contains(k)) || n.split(|c: char| !c.is_alphanumeric()).any(|w| w == "rc" || w == "ir")
}

pub fn looks_like_gamepad(name: &str) -> bool {
    let n = name.to_lowercase();
    // Motion sensors, touchpads, keyboards and mice of controllers show up as separate devices: skip them.
    if n.contains("motion") || n.contains("touchpad") || n.contains("keyboard") || n.contains("mouse") {
        return false;
    }
    ["gamepad", "controller", "joystick", "xbox", "x-box", "dualshock", "dualsense", "8bitdo", "pro controller", "joy-con", "steam deck"].iter().any(|k| n.contains(k))
}

/// Remote and gamepad devices, from the text of `/proc/bus/input/devices`.
pub fn discover(proc_devices: &str) -> Vec<Device> {
    proc_devices
        .split("\n\n")
        .filter_map(|block| {
            let name = block.lines().find_map(|l| l.strip_prefix("N: Name=\""))?.trim_end_matches('"').to_string();
            let kind = if looks_like_gamepad(&name) {
                DeviceKind::Gamepad
            } else if looks_like_remote(&name) {
                DeviceKind::Remote
            } else {
                return None;
            };
            let handlers = block.lines().find_map(|l| l.strip_prefix("H: Handlers="))?;
            let ev = handlers.split_whitespace().find(|h| h.starts_with("event"))?;
            Some(Device { path: format!("/dev/input/{ev}"), name, kind })
        })
        .collect()
}

/// Turns raw events into [`Edge`]s for one device. Gamepad hats are edge-triggered (a hat axis has
/// no key-up), so the translator remembers which direction is currently held.
#[derive(Debug)]
pub struct Translator {
    kind: DeviceKind,
    map: KeyMap,
    held_hat: HashMap<bool, Action>,
}

impl Translator {
    pub fn new(kind: DeviceKind, map: KeyMap) -> Self {
        Self { kind, map, held_hat: HashMap::new() }
    }

    pub fn translate(&mut self, ev: RawEvent) -> Vec<Edge> {
        match (ev.ty, self.kind) {
            (EV_KEY, DeviceKind::Remote) => self.key(self.map.map(ev.code), ev.value),
            (EV_KEY, DeviceKind::Gamepad) => self.key(default_gamepad_button(ev.code), ev.value),
            (EV_ABS, DeviceKind::Gamepad) if ev.code == ABS_HAT0X || ev.code == ABS_HAT0Y => self.hat(ev.code == ABS_HAT0Y, ev.value),
            _ => Vec::new(),
        }
    }

    fn key(&self, action: Option<Action>, value: i32) -> Vec<Edge> {
        let Some(action) = action else { return Vec::new() };
        match value {
            1 => vec![Edge { action, down: true, repeat: false }],
            2 => vec![Edge { action, down: true, repeat: true }],
            0 => vec![Edge { action, down: false, repeat: false }],
            _ => Vec::new(),
        }
    }

    fn hat(&mut self, axis_y: bool, value: i32) -> Vec<Edge> {
        let mut out = Vec::new();
        if let Some(prev) = self.held_hat.remove(&axis_y) {
            out.push(Edge { action: prev, down: false, repeat: false });
        }
        if let Some(a) = gamepad_hat(axis_y, value) {
            self.held_hat.insert(axis_y, a);
            out.push(Edge { action: a, down: true, repeat: false });
        }
        out
    }
}

/// The one remap file for every Lean Back app: `~/.config/mde-leanback/keymap.json` (W1126). The older
/// `neighbourhood-leanback/keymap.json` and Video's `leanback-keys.json` are merged into it once by
/// [`crate::keymap_file::migrate`].
pub fn keymap_path() -> Option<std::path::PathBuf> {
    Some(crate::keymap_file::canonical_path(&crate::keymap_file::config_dir()?))
}

/// The user's remap file, or the defaults when there is none. A broken file is reported on stderr
/// and ignored rather than disabling the remote.
pub fn load_keymap() -> KeyMap {
    crate::keymap_file::migrate_default();
    let Some(path) = keymap_path() else { return KeyMap::default() };
    let Ok(text) = std::fs::read_to_string(&path) else { return KeyMap::default() };
    KeyMap::from_json(&text).unwrap_or_else(|e| {
        eprintln!("leanback: ignoring {}: {e}", path.display());
        KeyMap::default()
    })
}

/// Which of the `found` devices are not being read yet.
pub fn new_devices<T: Clone>(found: &[(String, T)], tracked: &std::collections::HashSet<String>) -> Vec<(String, T)> {
    found.iter().filter(|(p, _)| !tracked.contains(p)).cloned().collect()
}

/// Every remote and gamepad now present, with the input source each one is reported as.
pub fn scan_sources(proc_devices: &str) -> Vec<(String, crate::input::Source)> {
    use crate::input::Source;
    discover(proc_devices).into_iter().map(|d| (d.path, if d.kind == DeviceKind::Gamepad { Source::Gamepad } else { Source::Evdev })).collect()
}

/// Forward raw key and axis events (down, repeat AND up) from every remote and gamepad to the input hub
/// ([`crate::hub::InputHub`]). Returns how many devices were opened at once. A supervisor thread rescans every few
/// seconds, so a remote plugged in later, or unplugged and plugged back in, is picked up without restarting the app,
/// and it stops once the receiver is gone.
pub fn start_raw(tx: Sender<crate::hub::Raw>) -> usize {
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};
    let tracked: Arc<Mutex<HashSet<String>>> = Arc::default();
    let open_new = {
        let (tracked, tx) = (tracked.clone(), tx.clone());
        move || -> usize {
            let mut opened = 0;
            let text = std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default();
            let todo = new_devices(&scan_sources(&text), &tracked.lock().unwrap_or_else(|e| e.into_inner()));
            for (path, source) in todo {
                let Ok(mut f) = std::fs::File::open(&path) else { continue };
                opened += 1;
                tracked.lock().unwrap_or_else(|e| e.into_inner()).insert(path.clone());
                let (tx, tracked) = (tx.clone(), tracked.clone());
                std::thread::spawn(move || {
                    let mut buf = [0u8; 24];
                    while f.read_exact(&mut buf).is_ok() {
                        let ev = decode(&buf);
                        // Only key and absolute-axis events matter; skip sync/misc noise here.
                        if (ev.ty == EV_KEY || ev.ty == EV_ABS) && tx.send(crate::hub::Raw { source, ev }).is_err() {
                            break;
                        }
                    }
                    // Unplugged (or the app is closing): forget it so a replug is opened again.
                    tracked.lock().unwrap_or_else(|e| e.into_inner()).remove(&path);
                });
            }
            opened
        }
    };
    let first = open_new();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(3));
        // A harmless no-op event: if the receiver is gone the send fails and the supervisor ends.
        if tx.send(crate::hub::Raw { source: crate::input::Source::Evdev, ev: decode(&[0u8; 24]) }).is_err() {
            return;
        }
        let n = open_new();
        if n > 0 {
            tracing::info!("remote control / gamepad input: {n} device(s) connected");
        }
    });
    first
}

/// Open every remote and gamepad and forward their edges. Returns how many devices opened (0 when
/// none exist or this user may not read them: a silent no-op, never an error).
pub fn start(tx: Sender<Edge>, map: KeyMap) -> usize {
    let list = std::fs::read_to_string("/proc/bus/input/devices").map(|t| discover(&t)).unwrap_or_default();
    let mut opened = 0;
    for dev in list {
        let Ok(mut f) = std::fs::File::open(&dev.path) else { continue };
        opened += 1;
        let tx = tx.clone();
        let mut tr = Translator::new(dev.kind, map.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 24];
            while f.read_exact(&mut buf).is_ok() {
                for edge in tr.translate(decode(&buf)) {
                    if tx.send(edge).is_err() {
                        return;
                    }
                }
            }
        });
    }
    opened
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROC: &str = "I: Bus=0019 Vendor=0000 Product=0001 Version=0000\nN: Name=\"Power Button\"\nH: Handlers=kbd event0\n\n\
I: Bus=0003\nN: Name=\"Flirc\"\nH: Handlers=sysrq kbd event5 leds\n\n\
I: Bus=0003\nN: Name=\"Microsoft X-Box 360 pad\"\nH: Handlers=js0 event7\n\n\
I: Bus=0003\nN: Name=\"Sony Interactive Entertainment DualSense Wireless Controller Motion Sensors\"\nH: Handlers=event9\n\n\
I: Bus=0003\nN: Name=\"AT Translated Set 2 keyboard\"\nH: Handlers=sysrq kbd event3 leds\n\n\
I: Bus=0000\nN: Name=\"vc4-hdmi CEC\"\nH: Handlers=kbd event11\n";

    #[test]
    fn finds_remotes_and_gamepads_and_skips_everything_else() {
        let d = discover(PROC);
        let names: Vec<(&str, DeviceKind)> = d.iter().map(|d| (d.name.as_str(), d.kind)).collect();
        assert_eq!(names, vec![("Flirc", DeviceKind::Remote), ("Microsoft X-Box 360 pad", DeviceKind::Gamepad), ("vc4-hdmi CEC", DeviceKind::Remote)]);
        assert!(looks_like_gamepad("Xbox Wireless Controller"));
        assert!(looks_like_gamepad("8BitDo Pro 2"));
        assert!(!looks_like_gamepad("DualSense Wireless Controller Motion Sensors"));
        assert!(!looks_like_gamepad("AT Translated Set 2 keyboard"));
    }

    #[test]
    fn an_mce_ir_receiver_that_calls_itself_a_keyboard_is_still_a_remote() {
        assert!(looks_like_remote("PHILIPS MCE USB IR Receiver- Spinel plus Keyboard"));
        assert!(looks_like_remote("Microsoft eHome Infrared Transceiver"));
        assert!(!looks_like_remote("AT Translated Set 2 keyboard"));
        assert!(!looks_like_remote("Logitech USB Keyboard"));
        assert!(!looks_like_remote("Integrated Camera: Integrated C"));
        // And discovery finds it from a real /proc listing (it used to be skipped as a keyboard).
        let proc_text = "I: Bus=0003\nN: Name=\"PHILIPS MCE USB IR Receiver- Spinel plus Keyboard\"\nH: Handlers=sysrq kbd event6 leds\n\nI: Bus=0011\nN: Name=\"AT Translated Set 2 keyboard\"\nH: Handlers=sysrq kbd event3 leds\n";
        let d = discover(proc_text);
        assert_eq!(d.iter().map(|x| x.path.as_str()).collect::<Vec<_>>(), ["/dev/input/event6"]);
    }

    #[test]
    fn the_gamepad_rules_are_the_union_of_the_two_old_copies() {
        for yes in ["Xbox Wireless Controller", "8BitDo Pro 2", "Microsoft X-Box 360 pad", "Nintendo Joy-Con (R)", "Valve Software Steam Deck Controller", "Sony DualSense Wireless Controller"] {
            assert!(looks_like_gamepad(yes), "{yes}");
        }
        for no in ["DualSense Wireless Controller Motion Sensors", "DualSense Wireless Controller Touchpad", "Steam Deck keyboard", "Logitech Gamepad Mouse", "AT Translated Set 2 keyboard"] {
            assert!(!looks_like_gamepad(no), "{no}");
        }
    }

    #[test]
    fn only_devices_not_already_read_are_opened_and_replugs_are_picked_up_again() {
        let found = vec![("/dev/input/event7".to_string(), 1u8), ("/dev/input/event13".to_string(), 2u8)];
        let mut tracked = std::collections::HashSet::new();
        assert_eq!(new_devices(&found, &tracked).len(), 2);
        tracked.insert("/dev/input/event13".to_string());
        assert_eq!(new_devices(&found, &tracked), vec![("/dev/input/event7".to_string(), 1u8)]);
        tracked.insert("/dev/input/event7".to_string());
        assert!(new_devices(&found, &tracked).is_empty(), "nothing new: nothing to open");
        tracked.remove("/dev/input/event13"); // unplugged and plugged back in
        assert_eq!(new_devices(&found, &tracked).len(), 1);
    }

    #[test]
    fn scanning_reports_remotes_as_evdev_and_gamepads_as_gamepad_sources() {
        use crate::input::Source;
        let got = scan_sources(PROC);
        assert_eq!(got, vec![("/dev/input/event5".to_string(), Source::Evdev), ("/dev/input/event7".to_string(), Source::Gamepad), ("/dev/input/event11".to_string(), Source::Evdev)]);
    }

    fn ev(ty: u16, code: u16, value: i32) -> RawEvent {
        RawEvent { ty, code, value }
    }

    #[test]
    fn decodes_a_kernel_event_and_remote_keys_become_down_and_the_remap_file_applies_to_remotes_and_gamepad_butt() {
        // Merged from `decodes_a_kernel_event_and_remote_keys_become_down_repeat_up_edges` and `the_remap_file_applies_to_remotes_and_gamepad_buttons_and_hat`; each runs in its own closure.
        (|| {
        // Merged from `decodes_a_kernel_event` and `remote_keys_become_down_repeat_up_edges`; each runs in its own closure.
        (|| {
        let mut b = [0u8; 24];
        b[16..18].copy_from_slice(&1u16.to_le_bytes());
        b[18..20].copy_from_slice(&402u16.to_le_bytes());
        b[20..24].copy_from_slice(&1i32.to_le_bytes());
        assert_eq!(decode(&b), ev(1, 402, 1));
    })();
        (|| {
        let mut t = Translator::new(DeviceKind::Remote, KeyMap::default());
        assert_eq!(t.translate(ev(EV_KEY, 402, 1)), vec![Edge { action: Action::ChannelUp, down: true, repeat: false }]);
        assert_eq!(t.translate(ev(EV_KEY, 108, 2)), vec![Edge { action: Action::Down, down: true, repeat: true }]);
        assert_eq!(t.translate(ev(EV_KEY, 28, 0)), vec![Edge { action: Action::Ok, down: false, repeat: false }]);
        assert!(t.translate(ev(EV_KEY, 30, 1)).is_empty(), "letters are not remote keys");
        assert!(t.translate(ev(0, 0, 0)).is_empty(), "sync events are ignored");
    })();
    })();
        (|| {
        // Merged from `the_remap_file_applies_to_remotes` and `gamepad_buttons_and_hat`; each runs in its own closure.
        (|| {
        let km = KeyMap::from_json(r#"{"402":"Next"}"#).unwrap();
        let mut t = Translator::new(DeviceKind::Remote, km);
        assert_eq!(t.translate(ev(EV_KEY, 402, 1))[0].action, Action::Next);
    })();
        (|| {
        let mut t = Translator::new(DeviceKind::Gamepad, KeyMap::default());
        assert_eq!(t.translate(ev(EV_KEY, 0x130, 1))[0].action, Action::Ok);
        assert_eq!(t.translate(ev(EV_KEY, 0x137, 1))[0].action, Action::ChannelUp);
        // Hat: right pressed, then released; the release is synthesised as a key-up.
        assert_eq!(t.translate(ev(EV_ABS, 0x10, 1)), vec![Edge { action: Action::Right, down: true, repeat: false }]);
        assert_eq!(t.translate(ev(EV_ABS, 0x10, 0)), vec![Edge { action: Action::Right, down: false, repeat: false }]);
        // Changing direction without releasing: up for the old, down for the new.
        t.translate(ev(EV_ABS, 0x11, -1));
        let e = t.translate(ev(EV_ABS, 0x11, 1));
        assert_eq!(e.len(), 2);
        assert_eq!((e[0].action, e[0].down), (Action::Up, false));
        assert_eq!((e[1].action, e[1].down), (Action::Down, true));
    })();
    })();
    }

    #[test]
    fn a_remote_translator_ignores_gamepad_axes() {
        let mut t = Translator::new(DeviceKind::Remote, KeyMap::default());
        assert!(t.translate(ev(EV_ABS, 0x10, 1)).is_empty());
    }
}
