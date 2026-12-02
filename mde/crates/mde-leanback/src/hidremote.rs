//! Buttons a USB remote receiver reports only as raw HID data (found on the owner's Philips MCE receiver, 0471:20cc).
//! That receiver's four colour buttons never become kernel key events: they arrive as report 3 of its hidraw node, one bit
//! each (byte 2 bit 0x40 and 0x80, byte 3 bit 0x01 and 0x02). This module reads that node and turns those bits into the
//! key events the rest of the TV already understands (`KEY_RED` .. `KEY_BLUE`), and reports any other bit of report 3 as a
//! pseudo code so the remote tester can name it instead of staying silent.
//!
//! The pure parts (report decoding, finding the hidraw node) are tested; opening the node needs permission (the installer's
//! udev rule gives the `input` group access to remote receivers' hidraw nodes).

use crate::evdev::RawEvent;
use std::path::{Path, PathBuf};

pub const KEY_RED: u16 = 398;
pub const KEY_GREEN: u16 = 399;
pub const KEY_YELLOW: u16 = 400;
pub const KEY_BLUE: u16 = 401;
/// Report 3 bits with no known meaning become `PSEUDO_BASE | byte << 8 | bit mask` (byte below 16, report below 4).
pub const PSEUDO_BASE: u16 = 0xC000;

/// The key codes held down according to one HID report. Only report 3 (the receiver's extra-buttons report) is read: reports
/// 1 and 2 are the keyboard and consumer keys the kernel already turns into events.
pub fn report_keys(report: &[u8]) -> Vec<u16> {
    if report.first() != Some(&3) {
        return Vec::new();
    }
    let mut keys = Vec::new();
    for (i, &byte) in report.iter().enumerate().skip(1).take(14) {
        for bit in 0..8u8 {
            let mask = 1u8 << bit;
            if byte & mask == 0 {
                continue;
            }
            keys.push(match (i, mask) {
                (2, 0x40) => KEY_RED,
                (2, 0x80) => KEY_GREEN,
                (3, 0x01) => KEY_YELLOW,
                (3, 0x02) => KEY_BLUE,
                _ => PSEUDO_BASE | ((3u16 & 0x3) << 12) | ((i as u16 & 0xF) << 8) | mask as u16,
            });
        }
    }
    keys
}

/// Text for a pseudo code, for the tester: `report 3, byte 2, bit 0x10`.
pub fn pseudo_text(code: u16) -> Option<String> {
    (code >= PSEUDO_BASE).then(|| format!("receiver report {}, byte {}, bit 0x{:02x}", (code >> 12) & 0x3, (code >> 8) & 0xF, code & 0xFF))
}

/// The key events for a change from the keys `before` to the keys `now`: a press for each new one, a release for each gone.
pub fn diff(before: &[u16], now: &[u16]) -> Vec<RawEvent> {
    let mut out = Vec::new();
    for &c in before {
        if !now.contains(&c) {
            out.push(RawEvent { ty: 1, code: c, value: 0 });
        }
    }
    for &c in now {
        if !before.contains(&c) {
            out.push(RawEvent { ty: 1, code: c, value: 1 });
        }
    }
    out
}

/// The `/dev/hidrawN` of an input device, from its `S: Sysfs=` path (`/devices/.../<hid device>/input/inputN`): the hidraw
/// node is a child of the same HID device. `sys_root` is `/sys` (a temp directory in tests).
pub fn hidraw_for_sysfs(sysfs: &str, sys_root: &Path) -> Option<PathBuf> {
    let hid_dir = sysfs.rsplit_once("/input/")?.0;
    let dir = sys_root.join(hid_dir.trim_start_matches('/')).join("hidraw");
    let mut names: Vec<String> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("hidraw") && n[6..].bytes().all(|b| b.is_ascii_digit()) && n.len() > 6).collect();
    names.sort();
    names.first().map(|n| Path::new("/dev").join(n))
}

/// The hidraw nodes of the remote receivers in `/proc/bus/input/devices` text.
pub fn remote_hidraws(proc_devices: &str, sys_root: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = proc_devices
        .split("\n\n")
        .filter_map(|block| {
            let name = block.lines().find_map(|l| l.strip_prefix("N: Name=\""))?.trim_end_matches('"');
            if !crate::evdev::looks_like_remote(name) {
                return None;
            }
            let sysfs = block.lines().find_map(|l| l.strip_prefix("S: Sysfs="))?;
            hidraw_for_sysfs(sysfs, sys_root)
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Read every remote receiver's hidraw node and forward the extra buttons as key events. A supervisor rescans every few
/// seconds (replug works) and ends when the receiver of events is gone. A node this user may not open is skipped silently.
pub fn start_raw(tx: std::sync::mpsc::Sender<crate::hub::Raw>) {
    use std::collections::HashSet;
    use std::io::Read;
    use std::sync::{Arc, Mutex};
    let tracked: Arc<Mutex<HashSet<PathBuf>>> = Arc::default();
    std::thread::spawn(move || loop {
        let text = std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default();
        for path in remote_hidraws(&text, Path::new("/sys")) {
            if tracked.lock().unwrap_or_else(|e| e.into_inner()).contains(&path) {
                continue;
            }
            let Ok(mut f) = std::fs::File::open(&path) else { continue };
            tracked.lock().unwrap_or_else(|e| e.into_inner()).insert(path.clone());
            let (tx, tracked) = (tx.clone(), tracked.clone());
            std::thread::spawn(move || {
                let mut buf = [0u8; 64];
                let mut held: Vec<u16> = Vec::new();
                while let Ok(n) = f.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    if buf[0] != 3 {
                        continue; // keyboard and consumer reports: the kernel handles those
                    }
                    let now = report_keys(&buf[..n]);
                    for ev in diff(&held, &now) {
                        if tx.send(crate::hub::Raw { source: crate::input::Source::Evdev, ev }).is_err() {
                            return;
                        }
                    }
                    held = now;
                }
                tracked.lock().unwrap_or_else(|e| e.into_inner()).remove(&path);
            });
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
        if tx.send(crate::hub::Raw { source: crate::input::Source::Evdev, ev: RawEvent { ty: 0, code: 0, value: 0 } }).is_err() {
            return;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reports the owner's remote produced for its four colour buttons (captured on the box, twice in a row).
    const RED: [u8; 9] = [3, 0, 0x40, 0, 0, 0, 0, 0, 0];
    const GREEN: [u8; 9] = [3, 0, 0x80, 0, 0, 0, 0, 0, 0];
    const YELLOW: [u8; 9] = [3, 0, 0, 0x01, 0, 0, 0, 0, 0];
    const BLUE: [u8; 9] = [3, 0, 0, 0x02, 0, 0, 0, 0, 0];

    #[test]
    fn the_four_captured_reports_are_the_four_colour_keys_and_release_is_empty() {
        assert_eq!(report_keys(&RED), [KEY_RED]);
        assert_eq!(report_keys(&GREEN), [KEY_GREEN]);
        assert_eq!(report_keys(&YELLOW), [KEY_YELLOW]);
        assert_eq!(report_keys(&BLUE), [KEY_BLUE]);
        assert!(report_keys(&[3, 0, 0, 0, 0, 0, 0, 0, 0]).is_empty(), "all released");
    }

    #[test]
    fn other_reports_are_left_to_the_kernel_and_unknown_bits_become_nameable_pseudo_codes() {
        assert!(report_keys(&[1, 0, 0, 0x28, 0, 0, 0, 0, 0]).is_empty(), "the keyboard report");
        assert!(report_keys(&[2, 0, 0x40, 0]).is_empty(), "the consumer report (Back)");
        assert!(report_keys(&[]).is_empty());
        let k = report_keys(&[3, 0, 0x10, 0, 0, 0, 0, 0, 0]);
        assert_eq!(k.len(), 1);
        assert!(k[0] >= PSEUDO_BASE);
        assert_eq!(pseudo_text(k[0]).as_deref(), Some("receiver report 3, byte 2, bit 0x10"));
        assert_eq!(pseudo_text(KEY_RED), None);
        // two buttons at once: both
        assert_eq!(report_keys(&[3, 0, 0xC0, 0, 0, 0, 0, 0, 0]), [KEY_RED, KEY_GREEN]);
    }

    #[test]
    fn diff_gives_a_press_for_new_keys_and_a_release_for_keys_that_went() {
        assert_eq!(diff(&[], &[KEY_RED]), [RawEvent { ty: 1, code: KEY_RED, value: 1 }]);
        assert_eq!(diff(&[KEY_RED], &[]), [RawEvent { ty: 1, code: KEY_RED, value: 0 }]);
        assert!(diff(&[KEY_RED], &[KEY_RED]).is_empty(), "held: nothing new");
        assert_eq!(diff(&[KEY_RED], &[KEY_GREEN]), [RawEvent { ty: 1, code: KEY_RED, value: 0 }, RawEvent { ty: 1, code: KEY_GREEN, value: 1 }]);
    }

    #[test]
    fn the_hidraw_node_is_found_from_the_input_devices_sysfs_path() {
        let root = std::env::temp_dir().join(format!("mde-hid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let hid = "devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2:1.0/0003:0471:20CC.0001";
        std::fs::create_dir_all(root.join(hid).join("hidraw/hidraw0")).unwrap();
        let sysfs = format!("/{hid}/input/input3");
        assert_eq!(hidraw_for_sysfs(&sysfs, &root), Some(PathBuf::from("/dev/hidraw0")));
        assert_eq!(hidraw_for_sysfs("/devices/nothing/input/input9", &root), None);
        assert_eq!(hidraw_for_sysfs("/no/input/dir", &root), None);
        let text = format!("N: Name=\"PHILIPS MCE USB IR Receiver- Spinel plus Keyboard\"\nS: Sysfs={sysfs}\nH: Handlers=sysrq kbd event3\n\nN: Name=\"AT Translated Set 2 keyboard\"\nS: Sysfs=/devices/platform/i8042/serio0/input/input0\nH: Handlers=kbd event2\n");
        assert_eq!(remote_hidraws(&text, &root), [PathBuf::from("/dev/hidraw0")], "the receiver only, not a plain keyboard");
        let _ = std::fs::remove_dir_all(root);
    }
}
