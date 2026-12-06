//! Remap buttons (Settings > Remotes > Remap buttons): choose what you want a button to do, press the button, done. Works for
//! any remote or game controller the input reader sees, because it records the raw key code and writes it to the one shared
//! keymap file (`keymap_file`), the same file every Lean Back app reads. Headless: the window hands the code in.

use crate::{Action, Effect, Route, Screen};
use std::str::FromStr;

pub const ROUTE: &str = "tv.remap";

/// What a button can be made to do, in the words shown, with the action name the keymap file uses.
pub const CHOICES: &[(&str, &str)] = &[
    ("OK (select)", "Ok"),
    ("Back", "Back"),
    ("Home", "Home"),
    ("Menu / Options", "Menu"),
    ("Info", "Info"),
    ("Guide", "Guide"),
    ("Search", "Search"),
    ("Play / Pause", "PlayPause"),
    ("Next", "Next"),
    ("Previous", "Previous"),
    ("Rewind", "SeekBack"),
    ("Fast forward", "SeekForward"),
    ("Channel up", "ChannelUp"),
    ("Channel down", "ChannelDown"),
    ("Volume up", "VolumeUp"),
    ("Volume down", "VolumeDown"),
    ("Mute", "Mute"),
    ("Red key", "Red"),
    ("Green key", "Green"),
    ("Yellow key", "Yellow"),
    ("Blue key", "Blue"),
];

/// Put `code -> action` into a keymap file's JSON text (an empty or missing file is `{}`), keeping every other entry.
pub fn merge_entry(json: &str, code: u16, action: &str) -> Result<String, String> {
    if Action::from_str(action).is_err() {
        return Err(format!("`{action}` is not an action"));
    }
    let mut map: std::collections::BTreeMap<String, String> = if json.trim().is_empty() { Default::default() } else { serde_json::from_str(json).map_err(|e| format!("keymap file: {e}"))? };
    map.insert(code.to_string(), action.to_string());
    serde_json::to_string_pretty(&map).map_err(|e| e.to_string())
}

/// Write one remap into the keymap file under `cfg` (the config directory), atomically.
pub fn save(cfg: &std::path::Path, code: u16, action: &str) -> Result<(), String> {
    let path = crate::keymap_file::canonical_path(cfg);
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    let text = merge_entry(&current, code, action)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

#[derive(Debug, Clone, PartialEq)]
enum Mode {
    Choose,
    /// Waiting for the button: the index into [`CHOICES`].
    Waiting(usize),
    /// A button was recorded: (code, index).
    Saved(u16, usize),
}

pub struct RemapScreen {
    mode: Mode,
    sel: usize,
}

impl Default for RemapScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl RemapScreen {
    pub fn new() -> Self {
        Self { mode: Mode::Choose, sel: 0 }
    }

    pub fn waiting(&self) -> bool {
        matches!(self.mode, Mode::Waiting(_))
    }

    /// The button that was pressed. Returns the action name to record, once; `None` when not waiting.
    pub fn capture(&mut self, code: u16) -> Option<(u16, &'static str)> {
        if let Mode::Waiting(i) = self.mode {
            self.mode = Mode::Saved(code, i);
            return Some((code, CHOICES[i].1));
        }
        None
    }

    /// What to draw: a heading, a sentence, the lines and the focused one.
    pub fn view(&self) -> (String, String, Vec<String>, usize) {
        match &self.mode {
            Mode::Choose => ("Remap buttons".into(), "Choose what you want a button to do, then press that button on your remote or controller.".into(), CHOICES.iter().map(|c| c.0.to_string()).collect(), self.sel),
            Mode::Waiting(i) => (format!("Press the button for \u{201c}{}\u{201d}", CHOICES[*i].0), "Press it now on your remote or controller. Back cancels.".into(), vec![], 0),
            Mode::Saved(code, i) => (
                "Saved".into(),
                format!("Button {code} now does \u{201c}{}\u{201d}. It takes effect the next time Lean Back starts. OK chooses another, Back leaves.", CHOICES[*i].0),
                vec![],
                0,
            ),
        }
    }
}

impl Screen for RemapScreen {
    fn route(&self) -> Route {
        Route::Other(ROUTE.into())
    }

    fn handle(&mut self, action: Action, _now: u64) -> Vec<Effect> {
        match (&self.mode, action) {
            (Mode::Choose, Action::Up) => self.sel = self.sel.saturating_sub(1),
            (Mode::Choose, Action::Down) => self.sel = (self.sel + 1).min(CHOICES.len() - 1),
            (Mode::Choose, Action::PageUp) => self.sel = self.sel.saturating_sub(5),
            (Mode::Choose, Action::PageDown) => self.sel = (self.sel + 5).min(CHOICES.len() - 1),
            (Mode::Choose, Action::Ok) => self.mode = Mode::Waiting(self.sel),
            (Mode::Waiting(_), Action::Back) | (Mode::Saved(..), Action::Ok) => self.mode = Mode::Choose,
            _ => {}
        }
        Vec::new()
    }

    fn captures_back(&self) -> bool {
        !matches!(self.mode, Mode::Choose | Mode::Saved(..))
    }

    fn focused(&self) -> Option<u32> {
        Some(self.sel as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_is_a_real_action() {
        for (label, name) in CHOICES {
            assert!(Action::from_str(name).is_ok(), "{label}: {name}");
        }
    }

    #[test]
    fn a_remap_keeps_the_other_entries_and_replaces_the_same_button() {
        let t = merge_entry("", 398, "Red").unwrap();
        let t = merge_entry(&t, 304, "Ok").unwrap();
        let t = merge_entry(&t, 398, "Blue").unwrap();
        let m: std::collections::BTreeMap<String, String> = serde_json::from_str(&t).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!((m["398"].as_str(), m["304"].as_str()), ("Blue", "Ok"));
        assert!(merge_entry("{", 1, "Ok").is_err() && merge_entry("{}", 1, "Explode").is_err());
        crate::action::KeyMap::from_json(&t).expect("the file reads back");
    }

    #[test]
    fn saving_writes_the_shared_file_atomically() {
        let dir = std::env::temp_dir().join(format!("mde-remap-{}", std::process::id()));
        save(&dir, 305, "Back").unwrap();
        save(&dir, 307, "Info").unwrap();
        let text = std::fs::read_to_string(crate::keymap_file::canonical_path(&dir)).unwrap();
        assert!(text.contains("\"305\"") && text.contains("\"307\""));
        assert!(!crate::keymap_file::canonical_path(&dir).with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn choose_then_press_a_button_then_saved() {
        let mut s = RemapScreen::new();
        assert!(!s.captures_back() && s.capture(5).is_none(), "a press means nothing until a choice is made");
        s.handle(Action::Down, 0);
        s.handle(Action::Ok, 0);
        assert!(s.waiting() && s.captures_back());
        assert!(s.view().0.contains("Back"));
        assert_eq!(s.capture(305), Some((305, "Back")));
        assert!(!s.waiting() && s.view().1.contains("305"));
        s.handle(Action::Ok, 0);
        assert_eq!(s.view().0, "Remap buttons");
    }

    #[test]
    fn back_while_waiting_cancels_without_saving() {
        let mut s = RemapScreen::new();
        s.handle(Action::Ok, 0);
        s.handle(Action::Back, 0);
        assert!(!s.waiting() && s.capture(9).is_none());
    }
}
