//! IR / CEC remote control input (W763) through the kernel's input devices.
//!
//! HDMI-CEC remotes (via the kernel `cec` input bridge or a Pulse-Eight adapter), IR receivers (`rc`
//! devices) and USB remotes (MCE, Flirc) all appear as `/dev/input/event*` devices that report key codes.
//! Only devices whose name looks like a remote are opened, never keyboards or mice. With no such device,
//! or no permission, this is a silent no-op.

use std::io::Read;
use std::sync::mpsc::Sender;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteKey {
    Up,
    Down,
    Left,
    Right,
    Select,
    Back,
    Play,
    Pause,
    PlayPause,
    Stop,
    Rewind,
    FastForward,
    Next,
    Previous,
    Menu,
}

/// Linux input key codes (`linux/input-event-codes.h`) → remote actions.
pub fn map_key(code: u16) -> Option<RemoteKey> {
    Some(match code {
        103 => RemoteKey::Up,                // KEY_UP
        108 => RemoteKey::Down,              // KEY_DOWN
        105 => RemoteKey::Left,              // KEY_LEFT
        106 => RemoteKey::Right,             // KEY_RIGHT
        28 | 352 | 353 => RemoteKey::Select, // KEY_ENTER, KEY_OK, KEY_SELECT
        158 | 174 | 111 => RemoteKey::Back,  // KEY_BACK, KEY_EXIT, KEY_DELETE
        207 => RemoteKey::Play,              // KEY_PLAY
        119 | 201 => RemoteKey::Pause,       // KEY_PAUSE, KEY_PAUSECD
        164 | 200 => RemoteKey::PlayPause,   // KEY_PLAYPAUSE, KEY_PLAYCD
        166 | 128 => RemoteKey::Stop,        // KEY_STOP, KEY_STOP(old)
        168 => RemoteKey::Rewind,            // KEY_REWIND
        208 => RemoteKey::FastForward,       // KEY_FASTFORWARD
        163 | 407 => RemoteKey::Next,        // KEY_NEXTSONG, KEY_NEXT
        165 | 412 => RemoteKey::Previous,    // KEY_PREVIOUSSONG, KEY_PREVIOUS
        139 => RemoteKey::Menu,              // KEY_MENU (KEY_EPG, 365, is the Guide key: Lean Back only)
        _ => return None,
    })
}

/// Does a device name look like a remote (and not a keyboard or mouse)?
pub fn looks_like_remote(name: &str) -> bool {
    let n = name.to_lowercase();
    // Many IR receivers (Philips/Microsoft MCE, eHome) register as a HID "Keyboard": the name says remote first.
    if ["ir receiver", "mce usb", "mceusb", "ehome", "infrared"].iter().any(|k| n.contains(k)) {
        return true;
    }
    if ["keyboard", "mouse", "touchpad", "trackpoint", "power button", "sleep button", "lid switch", "video bus", "webcam", "headset", "hdmi", "pc speaker"].iter().any(|bad| n.contains(bad)) && !n.contains("cec") {
        return false;
    }
    ["cec", "remote", "lirc", "mceusb", "flirc", "ir receiver", "infrared", "rc-", "consumer control"].iter().any(|k| n.contains(k)) || n.split(|c: char| !c.is_alphanumeric()).any(|w| w == "rc" || w == "ir")
}

/// `event` device paths of remote-looking devices, from the text of `/proc/bus/input/devices`.
pub fn remote_devices(proc_devices: &str) -> Vec<String> {
    proc_devices
        .split("\n\n")
        .filter_map(|block| {
            let name = block.lines().find_map(|l| l.strip_prefix("N: Name=\""))?.trim_end_matches('"');
            if !looks_like_remote(name) {
                return None;
            }
            let handlers = block.lines().find_map(|l| l.strip_prefix("H: Handlers="))?;
            let ev = handlers.split_whitespace().find(|h| h.starts_with("event"))?;
            Some(format!("/dev/input/{ev}"))
        })
        .collect()
}

/// A key press from one 24-byte `struct input_event` (64-bit): `Some` for key-down (value 1) or repeat (2)
/// of a mapped key.
pub fn decode_event(buf: &[u8; 24]) -> Option<RemoteKey> {
    let (ty, code, value) = (u16::from_le_bytes([buf[16], buf[17]]), u16::from_le_bytes([buf[18], buf[19]]), i32::from_le_bytes([buf[20], buf[21], buf[22], buf[23]]));
    if ty != 1 || !(value == 1 || value == 2) {
        return None;
    }
    map_key(code)
}

/// Open every remote-looking input device and forward its key presses. Returns how many were opened
/// (0 when none exist or this user may not read them).
pub fn start(tx: Sender<RemoteKey>) -> usize {
    let list = std::fs::read_to_string("/proc/bus/input/devices").map(|t| remote_devices(&t)).unwrap_or_default();
    let mut opened = 0;
    for path in list {
        let Ok(mut f) = std::fs::File::open(&path) else { continue };
        opened += 1;
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 24];
            while f.read_exact(&mut buf).is_ok() {
                if let Some(k) = decode_event(&buf) {
                    if tx.send(k).is_err() {
                        break;
                    }
                }
            }
        });
    }
    opened
}

/// Which of the `found` devices are not being read yet.
pub fn new_devices<T: Clone>(found: &[(String, T)], tracked: &std::collections::HashSet<String>) -> Vec<(String, T)> {
    found.iter().filter(|(p, _)| !tracked.contains(p)).cloned().collect()
}

fn scan() -> Vec<(String, leanback::input::Source)> {
    use leanback::input::Source;
    let text = std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default();
    let mut list: Vec<(String, Source)> = remote_devices(&text).into_iter().map(|p| (p, Source::Evdev)).collect();
    list.extend(crate::lb::input::gamepad_devices(&text).into_iter().map(|p| (p, Source::Gamepad)));
    list
}

/// Like [`start`], but forwards raw key events (down, repeat AND up) from remotes and gamepads for the
/// Lean Back input hub (W832). Returns how many devices were opened at once. A supervisor thread rescans every few
/// seconds, so a remote plugged in later, or unplugged and plugged back in, is picked up without restarting the app.
pub fn start_raw(tx: Sender<crate::lb::input::Raw>) -> usize {
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};
    let tracked: Arc<Mutex<HashSet<String>>> = Arc::default();

    let open_new = {
        let (tracked, tx) = (tracked.clone(), tx.clone());
        move || -> usize {
            let mut opened = 0;
            let todo = new_devices(&scan(), &tracked.lock().unwrap_or_else(|e| e.into_inner()));
            for (path, source) in todo {
                let Ok(mut f) = std::fs::File::open(&path) else { continue };
                opened += 1;
                tracked.lock().unwrap_or_else(|e| e.into_inner()).insert(path.clone());
                let (tx, tracked) = (tx.clone(), tracked.clone());
                std::thread::spawn(move || {
                    let mut buf = [0u8; 24];
                    while f.read_exact(&mut buf).is_ok() {
                        let ev = crate::lb::input::parse_raw(&buf);
                        // Only key and absolute-axis events matter; skip sync/misc noise here.
                        if (ev.ty == crate::lb::input::EV_KEY || ev.ty == crate::lb::input::EV_ABS) && tx.send(crate::lb::input::Raw { source, ev }).is_err() {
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
        if tx.send(crate::lb::input::Raw { source: leanback::input::Source::Evdev, ev: crate::lb::input::parse_raw(&[0u8; 24]) }).is_err() {
            return; // the UI is gone
        }
        let n = open_new();
        if n > 0 {
            tracing::info!("remote control / gamepad input: {n} device(s) connected");
        }
    });
    first
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_mce_ir_receiver_that_calls_itself_a_keyboard_is_still_a_remote() {
        assert!(super::looks_like_remote("PHILIPS MCE USB IR Receiver- Spinel plus Keyboard"));
        assert!(super::looks_like_remote("Microsoft eHome Infrared Transceiver"));
        assert!(!super::looks_like_remote("AT Translated Set 2 keyboard"));
        assert!(!super::looks_like_remote("Logitech USB Keyboard"));
        assert!(!super::looks_like_remote("Integrated Camera: Integrated C"));
    }

    use super::*;

    #[test]
    fn remote_keys_map_and_unknowns_do_not_and_only_remote_like_devices_qualify_never_keyboards_or_mice() {
        // Merged from `remote_keys_map_and_unknowns_do_not` and `only_remote_like_devices_qualify_never_keyboards_or_mice`; each runs in its own closure.
        (|| {
        assert_eq!(map_key(103), Some(RemoteKey::Up));
        assert_eq!(map_key(352), Some(RemoteKey::Select));
        assert_eq!(map_key(158), Some(RemoteKey::Back));
        assert_eq!(map_key(164), Some(RemoteKey::PlayPause));
        assert_eq!(map_key(30), None, "the letter A is not a remote key");
    })();
        (|| {
        for ok in ["Pulse-Eight CEC Adapter", "Intel CIR Remote", "mceusb remote control", "gpio_ir_recv", "Flirc", "rc-core IR receiver", "Logitech Harmony Remote", "Amlogic IR"] {
            assert!(looks_like_remote(ok), "{ok}");
        }
        for bad in ["AT Translated Set 2 keyboard", "Logitech USB Mouse", "TPPS/2 Elan TrackPoint", "Power Button", "Lid Switch", "Video Bus", "Integrated Camera: Integrated C", "HDA Intel PCH HDMI/DP,pcm=3", "Logitech MX Keys Keyboard"] {
            assert!(!looks_like_remote(bad), "{bad}");
        }
    })();
    }

    #[test]
    fn only_devices_not_already_read_are_opened_and_devices_are_picked_from_the_proc_listing() {
        // Merged from `only_devices_not_already_read_are_opened` and `devices_are_picked_from_the_proc_listing`; each runs in its own closure.
        (|| {
        let found = vec![("/dev/input/event7".to_string(), 1u8), ("/dev/input/event13".to_string(), 2u8)];
        let mut tracked = std::collections::HashSet::new();
        assert_eq!(new_devices(&found, &tracked).len(), 2);
        tracked.insert("/dev/input/event13".to_string());
        assert_eq!(new_devices(&found, &tracked), vec![("/dev/input/event7".to_string(), 1u8)]);
        tracked.insert("/dev/input/event7".to_string());
        assert!(new_devices(&found, &tracked).is_empty(), "nothing new: nothing to open");
        tracked.remove("/dev/input/event13"); // unplugged and plugged back in
        assert_eq!(new_devices(&found, &tracked).len(), 1);
    })();
        (|| {
        let text = "I: Bus=0003 Vendor=046d Product=c52b Version=0111\nN: Name=\"Logitech USB Receiver Keyboard\"\nH: Handlers=sysrq kbd event3 leds\n\nI: Bus=0003 Vendor=2548 Product=1001\nN: Name=\"Pulse-Eight CEC Adapter\"\nH: Handlers=kbd event7\n\nI: Bus=0019\nN: Name=\"Power Button\"\nH: Handlers=kbd event0\n";
        assert_eq!(remote_devices(text), vec!["/dev/input/event7".to_string()]);
        assert!(remote_devices("").is_empty());
    })();
    }

    #[test]
    fn input_events_decode_presses_but_not_releases_or_other_types() {
        let ev = |ty: u16, code: u16, value: i32| {
            let mut b = [0u8; 24];
            b[16..18].copy_from_slice(&ty.to_le_bytes());
            b[18..20].copy_from_slice(&code.to_le_bytes());
            b[20..24].copy_from_slice(&value.to_le_bytes());
            b
        };
        assert_eq!(decode_event(&ev(1, 207, 1)), Some(RemoteKey::Play));
        assert_eq!(decode_event(&ev(1, 105, 2)), Some(RemoteKey::Left), "key repeat counts (holding an arrow)");
        assert_eq!(decode_event(&ev(1, 207, 0)), None, "release");
        assert_eq!(decode_event(&ev(0, 207, 1)), None, "not a key event");
        assert_eq!(decode_event(&ev(1, 30, 1)), None, "unmapped key");
    }
}
