//! Settings rows that are plain saved preferences (shared with Music and Video through `leanback::prefs`): changing
//! the row saves the pref, and opening Settings shows what is saved.

use leanback::prefs::{path, Prefs};
use leanback::settings::pages::State;

fn file() -> Option<std::path::PathBuf> {
    leanback::keymap_file::config_dir().map(|c| path(&c))
}

pub fn load() -> Prefs {
    file().map(|f| Prefs::load_from(&f)).unwrap_or_default()
}

/// Fill the preference-backed fields of the Settings state.
pub fn fill_state(state: &mut State, p: &Prefs) {
    state.wallpaper = wallpaper_enabled(p);
    state.screensaver_mins = p.screensaver_secs.map(|s| s / 60);
    state.volume_cap_pct = p.volume_cap.map(|c| (c * 100.0).round() as i32).unwrap_or(100);
}

/// Is the Bing wallpaper on? Yes unless the owner switched it off (kept in the prefs file's extra keys).
pub fn wallpaper_enabled(p: &Prefs) -> bool {
    p.extra.get("wallpaper").and_then(|v| v.as_bool()).unwrap_or(true)
}

/// Apply a changed row to the prefs. `slider` is the row's value after the change. True when this row is a pref and the
/// prefs changed (the caller saves them).
pub fn apply_row(row_id: &str, slider: Option<i32>, p: &mut Prefs) -> bool {
    match (row_id, slider) {
        // 0 minutes = never.
        ("display.screensaver", Some(mins)) => {
            let new = if mins <= 0 { None } else { Some(mins as u32 * 60) };
            let changed = p.screensaver_secs != new;
            p.screensaver_secs = new;
            changed
        }
        // 100 % = no limit. Music's cap lives between 0.5 and 0.9, so anything above 90 is "off".
        ("sound.cap", Some(pct)) => {
            let new = if pct >= 100 { None } else { Some((pct.clamp(50, 90) as f32) / 100.0) };
            let changed = p.volume_cap != new;
            p.volume_cap = new;
            changed
        }
        // A switch: 1 = on, 0 = off.
        ("display.wallpaper", Some(v)) => {
            let on = v != 0;
            let changed = wallpaper_enabled(p) != on;
            p.extra.insert("wallpaper".into(), serde_json::Value::Bool(on));
            changed
        }
        _ => false,
    }
}

/// What `leanback::idle::set_screensaver_minutes` takes for the saved delay: `u64::MAX` = off, otherwise whole minutes
/// (at least one; `0` would mean "use the default" to that setter).
pub fn saver_minutes(secs: Option<u32>) -> u64 {
    match secs {
        None => u64::MAX,
        Some(s) => (s as u64 / 60).max(1),
    }
}

/// Apply and save. Returns true when something was saved.
pub fn change(row_id: &str, slider: Option<i32>) -> bool {
    let mut p = load();
    if !apply_row(row_id, slider, &mut p) {
        return false;
    }
    file().map(|f| p.save_to(&f).is_ok()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screensaver_row_saves_seconds_and_zero_means_never() {
        let mut p = Prefs::default();
        assert_eq!(p.screensaver_secs, Some(600));
        assert!(!apply_row("display.screensaver", Some(10), &mut p), "10 minutes is already the default");
        assert!(apply_row("display.screensaver", Some(25), &mut p));
        assert_eq!(p.screensaver_secs, Some(1500));
        assert!(apply_row("display.screensaver", Some(0), &mut p));
        assert_eq!(p.screensaver_secs, None);
    }

    #[test]
    fn the_volume_limit_row_saves_a_fraction_and_one_hundred_percent_means_no_limit() {
        let mut p = Prefs::default();
        assert!(apply_row("sound.cap", Some(70), &mut p));
        assert_eq!(p.volume_cap, Some(0.7));
        assert!(apply_row("sound.cap", Some(100), &mut p));
        assert_eq!(p.volume_cap, None);
        assert!(apply_row("sound.cap", Some(50), &mut p));
        assert_eq!(p.volume_cap, Some(0.5));
        assert!(!apply_row("sound.cap", None, &mut p), "no value read: nothing changes");
        assert!(!apply_row("sound.night", Some(1), &mut p), "other rows are not prefs");
    }

    #[test]
    fn the_saved_delay_becomes_the_idle_setters_minutes_with_never_as_max() {
        assert_eq!(saver_minutes(None), u64::MAX);
        assert_eq!(saver_minutes(Some(600)), 10);
        assert_eq!(saver_minutes(Some(1500)), 25);
        assert_eq!(saver_minutes(Some(10)), 1, "never 0, which would mean the default");
    }

    #[test]
    fn the_wallpaper_switch_defaults_on_is_saved_in_the_prefs_and_shows_in_settings() {
        let mut p = Prefs::default();
        assert!(wallpaper_enabled(&p), "on unless switched off");
        assert!(apply_row("display.wallpaper", Some(0), &mut p));
        assert!(!wallpaper_enabled(&p));
        assert!(!apply_row("display.wallpaper", Some(0), &mut p), "no change");
        assert!(apply_row("display.wallpaper", Some(1), &mut p));
        assert!(wallpaper_enabled(&p));
        let mut s = State::default();
        apply_row("display.wallpaper", Some(0), &mut p);
        fill_state(&mut s, &p);
        assert!(!s.wallpaper);
        // The pref survives a save and load.
        let f = std::env::temp_dir().join(format!("mde-tv-wp-{}.json", std::process::id()));
        p.save_to(&f).unwrap();
        assert!(!wallpaper_enabled(&Prefs::load_from(&f)));
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn the_settings_state_shows_what_is_saved() {
        let mut s = State::default();
        fill_state(&mut s, &Prefs { screensaver_secs: Some(900), volume_cap: Some(0.8), ..Default::default() });
        assert_eq!((s.screensaver_mins, s.volume_cap_pct), (Some(15), 80));
        fill_state(&mut s, &Prefs { screensaver_secs: None, volume_cap: None, ..Default::default() });
        assert_eq!((s.screensaver_mins, s.volume_cap_pct), (None, 100));
    }
}
