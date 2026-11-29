//! W837: which UI the window shows, and how the app decides at start.

use crate::settings::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Desktop,
    LeanBack,
}

impl Mode {
    pub fn toggled(self) -> Mode {
        match self {
            Mode::Desktop => Mode::LeanBack,
            Mode::LeanBack => Mode::Desktop,
        }
    }
}

/// `--leanback` anywhere in the arguments.
pub fn wants_leanback(args: &[String]) -> bool {
    args.iter().any(|a| a == "--leanback")
}

/// The mode at start: the flag wins, then the migrated `tv_mode`, then the last mode used.
pub fn initial(args: &[String], s: &Settings) -> Mode {
    if wants_leanback(args) || s.tv_mode || s.leanback_last {
        Mode::LeanBack
    } else {
        Mode::Desktop
    }
}

/// W744 is superseded: a `tv_mode = true` user starts in Lean Back from now on. The old flag is
/// cleared so the desktop UI is no longer restyled by `.nv-tv`. Returns true when anything changed.
pub fn migrate_tv_mode(s: &mut Settings) -> bool {
    if s.tv_mode {
        s.tv_mode = false;
        s.leanback_last = true;
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn toggle_round_trips_and_the_flag_starts_lean_back() {
        // Merged from `toggle_round_trips` and `the_flag_starts_lean_back`; each runs in its own closure.
        (|| {
        assert_eq!(Mode::Desktop.toggled().toggled(), Mode::Desktop);
        assert_eq!(Mode::Desktop.toggled(), Mode::LeanBack);
    })();
        (|| {
        let s = Settings::default();
        assert_eq!(initial(&args(&["x"]), &s), Mode::Desktop);
        assert_eq!(initial(&args(&["x", "--leanback"]), &s), Mode::LeanBack);
    })();
    }

    #[test]
    fn the_last_mode_is_remembered_and_old_tv_mode_users_start_in_lean_back_once_migrated() {
        // Merged from `the_last_mode_is_remembered` and `old_tv_mode_users_start_in_lean_back_once_migrated`; each runs in its own closure.
        (|| {
        let s = Settings { leanback_last: true, ..Default::default() };
        assert_eq!(initial(&[], &s), Mode::LeanBack);
    })();
        (|| {
        let mut s = Settings { tv_mode: true, ..Default::default() };
        assert_eq!(initial(&[], &s), Mode::LeanBack, "even before migration");
        assert!(migrate_tv_mode(&mut s));
        assert!(!s.tv_mode && s.leanback_last);
        assert_eq!(initial(&[], &s), Mode::LeanBack);
        assert!(!migrate_tv_mode(&mut s), "idempotent");
    })();
    }

    #[test]
    fn leaving_lean_back_is_remembered_across_restarts() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("s.json");
        let mut s = Settings { leanback_last: true, ..Default::default() };
        s.leanback_last = false;
        s.save_to(&p).unwrap();
        assert_eq!(initial(&[], &Settings::load_from(&p)), Mode::Desktop);
    }
}
