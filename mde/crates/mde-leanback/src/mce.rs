//! The Windows Vista Media Center remote control (2005 standard) as the default layout for every key (W-MCE).
//!
//! One table, [`BUTTONS`], lists each button the way the standard defines it, with every way it reaches the box:
//!
//! * **consumer** codes: what the receiver sends in its native mode (evdev `KEY_*`);
//! * the **chord**: Ctrl (+Shift) + a letter, which the same remote sends in HID keyboard mode and which is also the
//!   Media Center keyboard shortcut, so a real keyboard drives the box the same way;
//! * **plain** evdev codes and GTK **keys**: F8/F9/F10, the Windows key, Backspace, ...
//!
//! The lookups used by the input hub and the GTK key map are derived from this table, the cheat sheet in
//! `docs/MEDIA-CENTER-REMOTE.md` is generated from it, and tests drive every button through every path, so the layout
//! cannot drift apart between the remote, the keyboard and the documentation.
//!
//! Behaviour that goes with the layout (not just the mapping): Replay jumps back 7 s and Skip forward 30 s in a film
//! or episode (Video, `PlaybackScreen`), and step to the previous/next track in Music; Channel +/- and Page keys step
//! to the neighbour; Clear deletes a typed digit; More opens details and then the options; the green Start button
//! always returns Home.

use crate::action::Action;

#[derive(Debug, Clone, Copy)]
pub struct Button {
    /// The label printed on the remote.
    pub name: &'static str,
    pub action: Action,
    /// Native-mode receiver codes (evdev).
    pub consumer: &'static [u16],
    /// Keyboard-mode / keyboard shortcut: `(shift, letter)` with Ctrl held.
    pub chord: Option<(bool, char)>,
    /// Plain evdev key codes that mean the same (the remote in keyboard mode, or a keyboard).
    pub plain: &'static [u16],
    /// GTK key names that mean the same.
    pub keys: &'static [&'static str],
}

const fn b(name: &'static str, action: Action, consumer: &'static [u16], chord: Option<(bool, char)>, plain: &'static [u16], keys: &'static [&'static str]) -> Button {
    Button { name, action, consumer, chord, plain, keys }
}

use Action::*;

/// Every button of the 2005 Media Center remote (the numbers 0-9 are handled by [`digit_for_code`]).
pub const BUTTONS: &[Button] = &[
    // `XF86HomePage` is deliberately not listed: the desktop apps' shared GTK map gives it "toggle Lean Back" (W837); the
    // set-top host treats that as Home (see mde-tv `Tv::handle`).
    b("Start (green button)", Home, &[226, 172, 393], None, &[125, 126], &["Super_L", "Super_R"]),
    b("Back", Back, &[158, 174], None, &[14, 1], &["BackSpace", "Escape", "XF86Back"]),
    b("More", Info, &[358, 130], Some((false, 'd')), &[], &["i", "I", "XF86Info"]),
    b("Up", Up, &[103], None, &[], &["Up", "KP_Up"]),
    b("Down", Down, &[108], None, &[], &["Down", "KP_Down"]),
    b("Left", Left, &[105], None, &[], &["Left", "KP_Left"]),
    b("Right", Right, &[106], None, &[], &["Right", "KP_Right"]),
    b("OK / Enter", Ok, &[352, 353, 28], None, &[], &["Return", "KP_Enter", "ISO_Enter"]),
    b("Clear", Back, &[111], None, &[], &["Delete"]),
    b("Volume +", VolumeUp, &[115], None, &[68], &["F10", "XF86AudioRaiseVolume"]),
    b("Volume -", VolumeDown, &[114], None, &[67], &["F9", "XF86AudioLowerVolume"]),
    b("Mute", Mute, &[113], None, &[66], &["F8", "XF86AudioMute"]),
    b("Channel +", ChannelUp, &[402], None, &[], &["XF86ChannelUp"]),
    b("Channel -", ChannelDown, &[403], None, &[], &["XF86ChannelDown"]),
    b("Record", Red, &[167], Some((false, 'r')), &[], &[]),
    b("Play", Play, &[207], Some((true, 'p')), &[], &[]),
    b("Pause", Pause, &[119, 201], Some((false, 'p')), &[], &[]),
    b("Stop", Stop, &[166, 128], Some((true, 's')), &[], &["XF86AudioStop"]),
    b("Rewind", SeekBack, &[168], Some((true, 'b')), &[], &["XF86AudioRewind"]),
    b("Fast forward", SeekForward, &[208], Some((true, 'f')), &[], &["XF86AudioForward"]),
    b("Replay", Previous, &[165, 412], Some((false, 'b')), &[], &["XF86AudioPrev"]),
    b("Skip", Next, &[163, 407], Some((false, 'f')), &[], &["XF86AudioNext"]),
    b("Guide", Guide, &[365, 362], Some((false, 'g')), &[], &["g", "G", "XF86Guide"]),
    b("Live TV", Guide, &[377], Some((true, 't')), &[], &[]),
    b("Recorded TV", Menu, &[], Some((false, 'o')), &[], &[]),
    b("DVD menu", Menu, &[369, 389], Some((true, 'm')), &[], &["Menu", "XF86MenuKB"]),
    b("Subtitles / captions", Subtitles, &[370], Some((false, 'u')), &[], &[]),
    b("Audio / language", Audio, &[392], Some((true, 'a')), &[], &[]),
    b("Red", Red, &[398], None, &[], &["F1", "XF86Red"]),
    b("Green", Green, &[399], None, &[], &["F2", "XF86Green"]),
    b("Yellow", Yellow, &[400], None, &[], &["F3", "XF86Yellow"]),
    b("Blue", Blue, &[401], None, &[], &["F4", "XF86Blue"]),
    b("Standby", Sleep, &[142], None, &[], &[]),
];

/// The Media Center chord for `Ctrl [+ Shift] + letter` (letter lowercase).
pub fn chord_action(shift: bool, letter: char) -> Option<Action> {
    BUTTONS.iter().find(|b| b.chord == Some((shift, letter))).map(|b| b.action)
}

/// evdev code of a letter key (QWERTY).
pub fn letter_code(letter: char) -> Option<u16> {
    const ROWS: [(&str, u16); 3] = [("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44)];
    ROWS.iter().find_map(|(row, base)| row.find(letter).map(|i| base + i as u16))
}

/// The letter an evdev key code stands for.
pub fn code_letter(code: u16) -> Option<char> {
    ('a'..='z').find(|c| letter_code(*c) == Some(code))
}

/// A chord as the receiver sends it in HID keyboard mode: shift state and the letter's evdev code.
pub fn hid_action(shift: bool, code: u16) -> Option<Action> {
    code_letter(code).and_then(|l| chord_action(shift, l))
}

/// What a plain key (no Ctrl) the remote sends in keyboard mode means. Digits are separate ([`digit_for_code`]).
pub fn plain_action(code: u16) -> Option<Action> {
    BUTTONS.iter().find(|b| b.plain.contains(&code)).map(|b| b.action)
}

/// A native-mode receiver code.
pub fn consumer_action(code: u16) -> Option<Action> {
    BUTTONS.iter().find(|b| b.consumer.contains(&code)).map(|b| b.action)
}

/// A GTK key name. GDK accepts `XF86MenuKB` as input but REPORTS the key as `MenuKB` (checked), so the `XF86` prefix is
/// ignored on both sides: a table written either way matches what `Key::name()` returns at runtime.
pub fn key_action(name: &str) -> Option<Action> {
    let bare = |n: &str| n.strip_prefix("XF86").unwrap_or(n).to_string();
    let want = bare(name);
    BUTTONS.iter().find(|b| b.keys.iter().any(|k| bare(k) == want)).map(|b| b.action)
}

/// KEY_1..KEY_9, KEY_0 and KEY_NUMERIC_0..9.
pub fn digit_for_code(code: u16) -> Option<u8> {
    match code {
        2..=10 => Some((code - 1) as u8),
        11 => Some(0),
        512..=521 => Some((code - 512) as u8),
        _ => None,
    }
}

fn chord_text(c: Option<(bool, char)>) -> String {
    match c {
        Some((shift, l)) => format!("Ctrl{}+{}", if shift { "+Shift" } else { "" }, l.to_ascii_uppercase()),
        None => String::new(),
    }
}

/// The cheat sheet, generated from [`BUTTONS`] (checked against `docs/MEDIA-CENTER-REMOTE.md` by a test).
pub fn cheat_sheet() -> String {
    let mut s = String::from(
        "# Media Center remote layout\n\n\
         Generated from `mde-leanback/src/mce.rs` (the 2005 Windows Vista Media Center remote standard). The same table drives the remote in\n\
         its native mode, the remote in keyboard mode, and a real keyboard.\n\n\
         | Button | Does | Native code | Keyboard / keyboard-mode shortcut | Other keys |\n|---|---|---|---|---|\n",
    );
    for b in BUTTONS {
        let codes = b.consumer.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(", ");
        let others = b.keys.iter().map(|k| k.to_string()).collect::<Vec<_>>().join(", ");
        s.push_str(&format!("| {} | {} | {} | {} | {} |\n", b.name, b.action.name(), codes, chord_text(b.chord), others));
    }
    s.push_str("| Number keys 0-9 | Digit | 2-11, 512-521 |  | 0-9 |\n\n");
    s.push_str(
        "Behaviour that goes with the layout: Replay jumps back 7 seconds and Skip forward 30 seconds in a film or episode (previous/next track in\n\
         Music); Channel +/- and Page Up/Down step to the neighbour; Clear deletes a typed digit; More shows details and then the options; the green\n\
         Start button always returns Home; Back goes back one screen and at Home opens Sleep / Restart / Power off.\n",
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A button must not share any receiver code or chord with a button that does something else.
    #[test]
    fn no_code_or_chord_means_two_different_things() {
        let mut seen: Vec<(String, Action)> = Vec::new();
        for b in BUTTONS {
            let mut keys: Vec<String> = b.consumer.iter().map(|c| format!("c{c}")).collect();
            keys.extend(b.plain.iter().map(|c| format!("p{c}")));
            keys.extend(b.keys.iter().map(|k| format!("k{k}")));
            if let Some((s, l)) = b.chord {
                keys.push(format!("x{s}{l}"));
            }
            for k in keys {
                if let Some((_, a)) = seen.iter().find(|(kk, _)| *kk == k) {
                    assert_eq!(*a, b.action, "{} shares `{k}` with a button that does something else", b.name);
                }
                seen.push((k, b.action));
            }
        }
    }

    #[test]
    fn every_button_works_through_every_path_it_lists() {
        for b in BUTTONS {
            for code in b.consumer {
                assert_eq!(consumer_action(*code), Some(b.action), "{} consumer {code}", b.name);
                assert_eq!(crate::action::default_evdev(*code), Some(b.action), "{}: the default evdev map must agree (code {code})", b.name);
            }
            if let Some((shift, l)) = b.chord {
                let code = letter_code(l).expect("a letter");
                assert_eq!(hid_action(shift, code), Some(b.action), "{} chord", b.name);
                assert_eq!(chord_action(shift, l), Some(b.action));
            }
            for code in b.plain {
                assert_eq!(plain_action(*code), Some(b.action), "{} plain {code}", b.name);
            }
            for k in b.keys {
                assert_eq!(key_action(k), Some(b.action), "{} key {k}", b.name);
            }
        }
    }

    #[test]
    fn the_standard_buttons_are_all_present_and_mean_what_the_standard_says() {
        let by = |name: &str| BUTTONS.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("missing button {name}")).action;
        assert_eq!(by("Start (green button)"), Home);
        assert_eq!(by("Back"), Back);
        assert_eq!(by("More"), Info);
        assert_eq!(by("OK / Enter"), Ok);
        assert_eq!(by("Replay"), Previous, "Replay: previous / jump back");
        assert_eq!(by("Skip"), Next, "Skip: next / jump forward");
        assert_eq!(by("Record"), Red);
        assert_eq!((by("Play"), by("Pause"), by("Stop")), (Play, Pause, Stop));
        assert_eq!((by("Rewind"), by("Fast forward")), (SeekBack, SeekForward));
        assert_eq!((by("Volume +"), by("Volume -"), by("Mute")), (VolumeUp, VolumeDown, Mute));
        assert_eq!((by("Channel +"), by("Channel -")), (ChannelUp, ChannelDown));
        assert_eq!((by("Guide"), by("Live TV")), (Guide, Guide));
        assert_eq!((by("Recorded TV"), by("DVD menu")), (Menu, Menu));
        assert_eq!(by("Clear"), Back);
        // The Media Center keyboard shortcuts, by name.
        for (shift, l, want) in [(false, 'g', Guide), (true, 't', Guide), (false, 'o', Menu), (true, 'm', Menu), (false, 'd', Info), (false, 'r', Red), (true, 'p', Play), (false, 'p', Pause), (true, 's', Stop), (true, 'f', SeekForward), (true, 'b', SeekBack), (false, 'f', Next), (false, 'b', Previous), (false, 'u', Subtitles), (true, 'a', Audio)] {
            assert_eq!(chord_action(shift, l), Some(want), "Ctrl{}+{l}", if shift { "+Shift" } else { "" });
        }
    }

    #[test]
    fn the_xf86_prefix_does_not_matter_because_gdk_reports_keys_without_it() {
        assert_eq!(key_action("XF86MenuKB"), Some(Menu));
        assert_eq!(key_action("MenuKB"), Some(Menu), "what GDK reports for that key");
        assert_eq!(key_action("AudioStop"), Some(Stop));
        assert_eq!(key_action("XF86AudioStop"), Some(Stop));
        assert_eq!(key_action("Red"), Some(Red), "GDK reports XF86Red as Red");
        assert_eq!(key_action("Nope"), None);
        assert_eq!(key_action("F10"), Some(VolumeUp));
    }

    #[test]
    fn every_digit_key_is_a_digit_and_letters_are_not() {
        for n in 0..=9u8 {
            let code = if n == 0 { 11 } else { n as u16 + 1 };
            assert_eq!(digit_for_code(code), Some(n));
            assert_eq!(digit_for_code(512 + n as u16), Some(n));
            assert_eq!(crate::action::default_evdev(code), Some(Digit(n)));
        }
        assert_eq!(digit_for_code(30), None);
        assert_eq!(digit_for_code(522), None);
    }

    #[test]
    fn letters_map_to_the_right_evdev_codes_and_back() {
        for (l, code) in [('q', 16), ('p', 25), ('a', 30), ('g', 34), ('l', 38), ('z', 44), ('b', 48), ('m', 50)] {
            assert_eq!((letter_code(l), code_letter(code)), (Some(code), Some(l)));
        }
        assert_eq!(letter_code('1'), None);
        assert_eq!(code_letter(2), None);
    }

    #[test]
    fn the_checked_in_cheat_sheet_matches_the_table() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/MEDIA-CENTER-REMOTE.md");
        let want = cheat_sheet();
        // (`Ok` here would be the OK button: `use Action::*` shadows the Result variant.)
        if std::env::var("UPDATE_GOLDEN").map(|v| v == "1").unwrap_or(false) {
            std::fs::write(&path, &want).unwrap();
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(have, want, "docs/MEDIA-CENTER-REMOTE.md is out of date: run with UPDATE_GOLDEN=1");
    }
}
