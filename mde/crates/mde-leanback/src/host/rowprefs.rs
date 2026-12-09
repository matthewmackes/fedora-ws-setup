//! Settings rows that are plain saved preferences (shared with Music and Video through `crate::prefs`): changing
//! the row saves the pref, and opening Settings shows what is saved.

use crate::prefs::{path, Prefs};
use crate::settings::pages::State;

fn file() -> Option<std::path::PathBuf> {
    crate::keymap_file::config_dir().map(|c| path(&c))
}

pub fn load() -> Prefs {
    file().map(|f| Prefs::load_from(&f)).unwrap_or_default()
}

/// Fill the preference-backed fields of the Settings state.
pub fn fill_state(state: &mut State, p: &Prefs) {
    state.wallpaper = wallpaper_enabled(p);
    state.screensaver_mins = p.screensaver_secs.map(|s| s / 60);
    state.volume_cap_pct = p.volume_cap.map(|c| (c * 100.0).round() as i32).unwrap_or(100);
    state.yt_per_channel = p.extra.get("yt_per_channel").and_then(|v| v.as_u64()).unwrap_or(15) as i32;
    state.yt_max_age_days = p.extra.get("yt_max_age_days").and_then(|v| v.as_u64()).unwrap_or(90) as i32;
    state.yt_writes = p.extra.get("yt_writes").and_then(|v| v.as_bool()).unwrap_or(false);
    state.nature_breaks = nature_breaks_on(p);
    state.night_mode = p.extra.get("night_mode").and_then(|v| v.as_bool()).unwrap_or(false);
    state.web_remote = web_remote_on(p);
    let c = cec_prefs(p);
    (state.cec_tv_power, state.cec_active_source, state.cec_system_volume) = (c.tv_power, c.active_source, c.system_volume);
}

/// The HDMI-CEC choices (all on unless the owner switched them off).
pub fn cec_prefs(p: &Prefs) -> crate::cec::Prefs {
    let get = |k: &str| p.extra.get(k).and_then(|v| v.as_bool()).unwrap_or(true);
    crate::cec::Prefs { tv_power: get("cec_tv_power"), active_source: get("cec_active_source"), system_volume: get("cec_system_volume") }
}

/// Nature clips between media: on unless the owner switched them off.
pub fn nature_breaks_on(p: &Prefs) -> bool {
    p.extra.get("nature_breaks").and_then(|v| v.as_bool()).unwrap_or(true)
}

pub fn web_remote_on(p: &Prefs) -> bool {
    p.extra.get("web_remote").and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Token for the phone typing page (created when the owner turns the row on).
pub fn web_remote_token(p: &Prefs) -> Option<String> {
    p.extra.get("web_remote_token").and_then(|v| v.as_str()).filter(|s| s.len() >= 8).map(str::to_string)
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
        ("apps.yt_depth", Some(n)) => {
            let n = (n as u64).clamp(3, 15);
            let changed = p.extra.get("yt_per_channel").and_then(|v| v.as_u64()) != Some(n);
            p.extra.insert("yt_per_channel".into(), serde_json::Value::from(n));
            changed
        }
        ("apps.yt_age", Some(n)) => {
            let n = (n as u64).clamp(7, 365);
            let changed = p.extra.get("yt_max_age_days").and_then(|v| v.as_u64()) != Some(n);
            p.extra.insert("yt_max_age_days".into(), serde_json::Value::from(n));
            changed
        }
        ("apps.yt_writes", Some(v)) => {
            let on = v != 0;
            let changed = p.extra.get("yt_writes").and_then(|b| b.as_bool()) != Some(on);
            p.extra.insert("yt_writes".into(), serde_json::Value::Bool(on));
            changed
        }
        ("cec.tv_power" | "cec.active_source" | "cec.system_volume", Some(v)) => {
            let key = format!("cec_{}", &row_id[4..]);
            let on = v != 0;
            let changed = p.extra.get(&key).and_then(|b| b.as_bool()).unwrap_or(true) != on;
            p.extra.insert(key, serde_json::Value::Bool(on));
            changed
        }
        ("display.nature", Some(v)) => {
            let on = v != 0;
            let changed = nature_breaks_on(p) != on;
            p.extra.insert("nature_breaks".into(), serde_json::Value::Bool(on));
            changed
        }
        ("sound.night", Some(v)) => {
            let on = v != 0;
            let changed = p.extra.get("night_mode").and_then(|b| b.as_bool()) != Some(on);
            p.extra.insert("night_mode".into(), serde_json::Value::Bool(on));
            if changed {
                patch_video_night_mode(on);
            }
            changed
        }
        ("privacy.webremote", Some(v)) => {
            let on = v != 0;
            let changed = web_remote_on(p) != on;
            p.extra.insert("web_remote".into(), serde_json::Value::Bool(on));
            if on && web_remote_token(p).is_none() {
                p.extra.insert("web_remote_token".into(), serde_json::Value::String(new_web_remote_token()));
            }
            changed
        }
        _ => false,
    }
}

fn new_web_remote_token() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("mde{t:x}")
}

/// Keep Video's own settings in sync so night mode applies the next time playback starts.
fn patch_video_night_mode(on: bool) {
    let Some(cfg) = dirs_config() else { return };
    let path = cfg.join("neighbourhood-video").join("settings.json");
    let mut v: serde_json::Value = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| serde_json::json!({}));
    if let Some(obj) = v.as_object_mut() {
        obj.insert("night_mode".into(), serde_json::Value::Bool(on));
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new(".")));
        let _ = std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap_or_default());
    }
}

fn dirs_config() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
}

/// What `crate::idle::set_screensaver_minutes` takes for the saved delay: `u64::MAX` = off, otherwise whole minutes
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
    fn the_cec_rows_save_and_default_to_on() {
        let mut p = Prefs::default();
        assert_eq!(cec_prefs(&p), crate::cec::Prefs { tv_power: true, active_source: true, system_volume: true });
        assert!(apply_row("cec.tv_power", Some(0), &mut p));
        assert!(!apply_row("cec.tv_power", Some(0), &mut p), "no change the second time");
        assert!(apply_row("cec.system_volume", Some(0), &mut p));
        let c = cec_prefs(&p);
        assert_eq!((c.tv_power, c.active_source, c.system_volume), (false, true, false));
        let mut st = State::default();
        fill_state(&mut st, &p);
        assert_eq!((st.cec_tv_power, st.cec_active_source, st.cec_system_volume), (false, true, false));
    }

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
        assert!(apply_row("sound.night", Some(1), &mut p));
        assert_eq!(p.extra.get("night_mode").and_then(|v| v.as_bool()), Some(true));
        assert!(apply_row("privacy.webremote", Some(1), &mut p));
        assert!(web_remote_on(&p));
        assert!(web_remote_token(&p).is_some());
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
