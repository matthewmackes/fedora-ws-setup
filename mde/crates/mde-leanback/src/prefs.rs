//! One preferences file for every Lean Back app (W1129): `~/.config/mde-leanback/prefs.json`.
//!
//! Video kept `lean_preview` and `leanback_quality` in its settings, Music kept the output rate, volume cap
//! and screensaver delay in its own; Settings (W1148) needs one place to read and write them. Fields have
//! defaults, unknown keys written by a newer version are kept, saves are atomic, and [`Prefs::migrate_from`]
//! carries old values over once without overwriting anything the user already set here.
//! Pure: paths are arguments, so tests never touch the real home directory.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

/// Bumped when a migration step is added; `migrated` records the last one applied.
pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Last migration applied (0 = none yet).
    pub migrated: u32,
    /// The guide plays the focused channel muted after focus rests on it (Video W853).
    pub preview: bool,
    /// Manual quality choice in Lean Back (index into the quality presets); None = automatic.
    pub quality: Option<usize>,
    /// Output sample rate in Hz; 0 = automatic (Music).
    pub sample_rate: u32,
    /// System volume cap as a fraction (0.5..=0.9); None = off (Music).
    pub volume_cap: Option<f32>,
    /// Screensaver after this many seconds of no keys; None = off.
    pub screensaver_secs: Option<u32>,
    /// Large text and high contrast (the accessibility looks).
    pub large_text: bool,
    pub high_contrast: bool,
    /// Keys written by other versions, kept so a downgrade does not lose them.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            migrated: 0,
            preview: true,
            quality: None,
            sample_rate: 0,
            volume_cap: None,
            screensaver_secs: Some(600),
            large_text: false,
            high_contrast: false,
            extra: BTreeMap::new(),
        }
    }
}

/// Old values read from the apps' own settings. `None` = that app had nothing to say.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Legacy {
    pub preview: Option<bool>,
    pub quality: Option<usize>,
    pub sample_rate: Option<u32>,
    pub volume_cap: Option<f32>,
    pub screensaver_secs: Option<u32>,
}

pub fn path(cfg: &Path) -> PathBuf {
    cfg.join(crate::keymap_file::DIR).join("prefs.json")
}

impl Prefs {
    /// The saved prefs, or the defaults when the file is missing or damaged (a typo never stops the app).
    pub fn load_from(file: &Path) -> Self {
        std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save_to(&self, file: &Path) -> io::Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, json + "\n")?;
        std::fs::rename(&tmp, file)
    }

    /// Carry old values over, once. A field is only filled when it still has its default, so anything set here
    /// (by the user, in Settings) wins. Returns true when this call changed anything.
    pub fn migrate_from(&mut self, old: &Legacy) -> bool {
        if self.migrated >= VERSION {
            return false;
        }
        let d = Prefs::default();
        if let Some(p) = old.preview {
            if self.preview == d.preview {
                self.preview = p;
            }
        }
        if self.quality == d.quality {
            self.quality = old.quality.or(self.quality);
        }
        if self.sample_rate == d.sample_rate {
            self.sample_rate = old.sample_rate.unwrap_or(self.sample_rate);
        }
        if self.volume_cap == d.volume_cap {
            self.volume_cap = old.volume_cap.filter(|c| (0.5..=0.9).contains(c)).or(self.volume_cap);
        }
        if self.screensaver_secs == d.screensaver_secs {
            if let Some(s) = old.screensaver_secs {
                self.screensaver_secs = if s == 0 { None } else { Some(s) };
            }
        }
        self.migrated = VERSION;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("leanback-prefs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn defaults_are_sensible() {
        let p = Prefs::default();
        assert!(p.preview && p.quality.is_none() && p.volume_cap.is_none());
        assert_eq!((p.sample_rate, p.screensaver_secs, p.migrated), (0, Some(600), 0));
        assert!(!p.large_text && !p.high_contrast);
    }

    #[test]
    fn a_missing_or_broken_file_gives_the_defaults() {
        let d = dir("broken");
        let f = path(&d);
        assert_eq!(Prefs::load_from(&f), Prefs::default());
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "{ not json").unwrap();
        assert_eq!(Prefs::load_from(&f), Prefs::default());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn save_then_load_round_trips_and_leaves_no_temp_file() {
        let d = dir("roundtrip");
        let f = path(&d);
        let p = Prefs { quality: Some(2), volume_cap: Some(0.7), high_contrast: true, ..Prefs::default() };
        p.save_to(&f).unwrap();
        assert_eq!(Prefs::load_from(&f), p);
        assert!(!f.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn unknown_keys_from_a_newer_version_survive_a_save() {
        let d = dir("extra");
        let f = path(&d);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, r#"{"preview":false,"future_setting":{"a":1}}"#).unwrap();
        let p = Prefs::load_from(&f);
        assert!(!p.preview);
        p.save_to(&f).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("future_setting"), "{text}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn migration_fills_defaults_once_and_never_overwrites() {
        let old = Legacy { preview: Some(false), quality: Some(3), sample_rate: Some(96000), volume_cap: Some(0.8), screensaver_secs: Some(1800) };
        let mut p = Prefs::default();
        assert!(p.migrate_from(&old));
        assert_eq!((p.preview, p.quality, p.sample_rate, p.volume_cap, p.screensaver_secs), (false, Some(3), 96000, Some(0.8), Some(1800)));
        assert_eq!(p.migrated, VERSION);
        // Already migrated: a second call changes nothing, even with different legacy values.
        p.quality = Some(1);
        assert!(!p.migrate_from(&Legacy { quality: Some(9), ..old.clone() }));
        assert_eq!(p.quality, Some(1));
        // Values already set here (not defaults) beat the old ones.
        let mut q = Prefs { sample_rate: 48000, volume_cap: Some(0.6), ..Prefs::default() };
        q.migrate_from(&old);
        assert_eq!((q.sample_rate, q.volume_cap), (48000, Some(0.6)));
    }

    #[test]
    fn migration_rejects_bad_values_and_maps_zero_screensaver_to_off() {
        let mut p = Prefs::default();
        p.migrate_from(&Legacy { volume_cap: Some(3.0), screensaver_secs: Some(0), ..Legacy::default() });
        assert_eq!(p.volume_cap, None, "a cap outside 50-90 % is ignored");
        assert_eq!(p.screensaver_secs, None, "0 means off");
        let mut empty = Prefs::default();
        empty.migrate_from(&Legacy::default());
        assert_eq!(empty, Prefs { migrated: VERSION, ..Prefs::default() }, "nothing old: defaults stay");
    }
}
