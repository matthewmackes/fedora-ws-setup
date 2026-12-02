//! The saved accessibility look (large text / high contrast), shared with Music through `leanback::prefs`.

use leanback::access::Look;
use leanback::prefs::{path, Prefs};

fn file() -> Option<std::path::PathBuf> {
    leanback::keymap_file::config_dir().map(|c| path(&c))
}

pub fn load() -> Prefs {
    file().map(|f| Prefs::load_from(&f)).unwrap_or_default()
}

/// Save `look` in the prefs file, keeping every other pref as it was. Returns the look now in force.
pub fn save(look: Look) -> Look {
    let mut p = load();
    look.store_in(&mut p);
    if let Some(f) = file() {
        let _ = p.save_to(&f);
    }
    look
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_a_look_keeps_the_other_prefs_and_loading_gives_it_back() {
        let dir = std::env::temp_dir().join(format!("mde-tv-look-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        let mut p = Prefs::default();
        p.quality = Some(2);
        p.save_to(&path(&dir)).unwrap();
        assert_eq!(Look::from_prefs(&load()), Look::Normal);
        save(Look::Both);
        let after = load();
        assert_eq!(Look::from_prefs(&after), Look::Both);
        assert_eq!(after.quality, Some(2), "other prefs survive");
        save(Look::Normal);
        assert_eq!(Look::from_prefs(&load()), Look::Normal);
        std::env::remove_var("XDG_CONFIG_HOME");
        let _ = std::fs::remove_dir_all(dir);
    }
}
