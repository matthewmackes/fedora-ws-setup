//! The safe-mode flag the session writes after repeated crashes (`~/.local/state/mde/tv-safe-mode`, see mde-session's
//! crash.rs) and the "Reset settings" action. Paths are given so tests use a temp directory.

use std::path::{Path, PathBuf};

pub const FLAG_FILE: &str = "tv-safe-mode";

pub fn flag_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state/mde").join(FLAG_FILE))
}

pub fn is_set_at(p: &Path) -> bool {
    p.is_file()
}

/// Remove the flag ("Try starting normally" and after a reset). A missing flag is fine.
pub fn clear_at(p: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The per-user preference files "Reset settings" removes: the shared prefs, the remote's key map and the first-boot marker
/// (so Home offers setup again). The admin PIN, the media and everything else stay.
pub const RESET_FILES: [&str; 3] = ["prefs.json", "keymap.json", "setup-done"];

/// Delete [`RESET_FILES`] from `<cfg>/mde-leanback`. Returns how many existed and were removed.
pub fn reset_settings_in(cfg: &Path) -> usize {
    let dir = cfg.join(leanback::keymap_file::DIR);
    RESET_FILES.iter().filter(|f| std::fs::remove_file(dir.join(f)).is_ok()).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_removes_only_the_named_files_and_the_pin_and_other_files_stay() {
        let d = std::env::temp_dir().join(format!("mde-tv-safe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let dir = d.join("mde-leanback");
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["prefs.json", "keymap.json", "setup-done", "pin.json", "other.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        assert_eq!(reset_settings_in(&d), 3);
        assert!(dir.join("pin.json").exists() && dir.join("other.txt").exists(), "the PIN and unrelated files stay");
        assert!(!dir.join("prefs.json").exists());
        assert_eq!(reset_settings_in(&d), 0, "nothing left to remove");
        assert_eq!(reset_settings_in(&d.join("nonexistent")), 0);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_flag_is_seen_while_present_and_clearing_twice_is_fine() {
        let d = std::env::temp_dir().join(format!("mde-tv-flag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join(FLAG_FILE);
        assert!(!is_set_at(&f));
        std::fs::write(&f, "1\n").unwrap();
        assert!(is_set_at(&f));
        clear_at(&f).unwrap();
        assert!(!is_set_at(&f));
        clear_at(&f).unwrap();
        let _ = std::fs::remove_dir_all(d);
    }
}
