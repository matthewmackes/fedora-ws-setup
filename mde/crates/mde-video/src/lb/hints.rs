//! W836: key-hint toasts. The first few times a video starts in Lean Back, a toast says which keys do what, in the
//! words of the remote ("Ch +/-", "OK"), then it stops so it never nags.

/// How many playbacks get a hint.
pub const HINT_PLAYBACKS: u32 = 3;

/// The hint for a playback, or None once `seen` playbacks have had one.
pub fn playback_hint(live: bool, seen: u32) -> Option<&'static str> {
    if seen >= HINT_PLAYBACKS {
        return None;
    }
    Some(if live { "Ch + / Ch -: change channel   ·   OK: pause   ·   Info: options" } else { "Left / Right: skip   ·   OK: pause   ·   Info: options" })
}

/// Where guide reminders are kept so they survive a restart (W855).
pub fn reminders_path() -> std::path::PathBuf {
    dirs::data_dir().unwrap_or_else(|| std::path::PathBuf::from(".")).join("neighbourhood-video").join("reminders.json")
}

/// Load reminders; a missing or corrupt file is an empty list, never an error.
pub fn load_reminders(path: &std::path::Path) -> leanback::guide_model::ReminderList {
    std::fs::read_to_string(path).ok().and_then(|t| leanback::guide_model::ReminderList::from_json(&t).ok()).unwrap_or_default()
}

/// Save atomically (write beside, then rename).
pub fn save_reminders(path: &std::path::Path, list: &leanback::guide_model::ReminderList) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, list.to_json())?;
    std::fs::rename(tmp, path)
}

/// What to say instead of opening an empty screen: a list with nothing in it is a dead end on a remote.
pub fn empty_message(route: &str) -> &'static str {
    match route {
        "live" => "No live channels yet. Open Live TV in the desktop view once to load them",
        "youtube" => "No YouTube videos yet. Add subscriptions in the desktop view (YouTube tab)",
        "bookmarks" => "No bookmarks yet. Press Yellow on a YouTube video to save it",
        "movies" => "No movies found on this server",
        "shows" => "No shows found on this server",
        _ => "Nothing here yet",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reminders_survive_a_restart_and_a_bad_file_is_just_and_every_empty_screen_has_a_plain_message_with_the_ne() {
        // Merged from `reminders_survive_a_restart_and_a_bad_file_is_just_empty` and `every_empty_screen_has_a_plain_message_with_the_next_step`; each runs in its own closure.
        (|| {
        let d = std::env::temp_dir().join(format!("nv-rem-{}", std::process::id()));
        let p = d.join("reminders.json");
        assert_eq!(load_reminders(&p), Default::default(), "no file yet");
        let list = leanback::guide_model::ReminderList::default();
        save_reminders(&p, &list).unwrap();
        assert_eq!(load_reminders(&p), list);
        std::fs::write(&p, "{ not json").unwrap();
        assert_eq!(load_reminders(&p), Default::default());
        let _ = std::fs::remove_dir_all(d);
    })();
        (|| {
        for r in ["live", "youtube", "bookmarks", "movies", "shows", "other"] {
            let m = super::empty_message(r);
            assert!(!m.is_empty() && m.len() < 100, "{r}: {m}");
        }
        assert!(super::empty_message("bookmarks").contains("Yellow"));
        assert_eq!(super::empty_message("zzz"), "Nothing here yet");
    })();
    }

    use super::*;

    #[test]
    fn hints_stop_after_three_playbacks_and_live_and_on_demand_get_different_keys() {
        // Merged from `hints_stop_after_three_playbacks` and `live_and_on_demand_get_different_keys`; each runs in its own closure.
        (|| {
        assert!(playback_hint(true, 0).unwrap().contains("change channel"));
        assert!(playback_hint(false, 2).unwrap().contains("skip"));
        assert_eq!(playback_hint(true, 3), None);
        assert_eq!(playback_hint(false, 99), None);
    })();
        (|| {
        assert_ne!(playback_hint(true, 0), playback_hint(false, 0));
    })();
    }
}
