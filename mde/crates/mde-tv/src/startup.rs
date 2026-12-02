//! The startup screen: the MDE TV wordmark on the dark background, shown while Home loads (and the
//! frame that continues the boot splash, W1124b). Pure model plus asset lookup.

use leanback::action::Action;
use leanback::identity::{self, Tier};
use leanback::screen::{Effect, Route, Screen};
use std::path::PathBuf;

pub const ROUTE_KEY: &str = "tv.startup";

#[derive(Default)]
pub struct StartupScreen;

impl Screen for StartupScreen {
    fn route(&self) -> Route {
        Route::Other(ROUTE_KEY.into())
    }

    // The splash takes no input; Home replaces it once the rail is ready (W1141).
    fn handle(&mut self, _action: Action, _now_ms: u64) -> Vec<Effect> {
        Vec::new()
    }
}

/// Directories that may hold the rendered brand PNGs, most specific first: an override, the installed
/// location, then the source tree (development).
pub fn brand_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = std::env::var_os("MDE_TV_BRAND_DIR") {
        v.push(PathBuf::from(d));
    }
    v.push(PathBuf::from("/usr/share/mde-tv/branding/png"));
    v
}

/// The wordmark PNG for a screen height, or None when the art is not installed.
pub fn wordmark_path(screen_h: u32, dirs: &[PathBuf]) -> Option<PathBuf> {
    let file = identity::wordmark_file("", identity::tier_for_height(screen_h));
    dirs.iter().map(|d| d.join(&file)).find(|p| p.is_file())
}

/// Every tier's wordmark, for the selftest.
pub fn missing_tiers(dirs: &[PathBuf]) -> Vec<u32> {
    Tier::ALL.into_iter().map(Tier::height).filter(|h| wordmark_path(*h, dirs).is_none()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mde-tv-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_startup_screen_is_inert() {
        let mut s = StartupScreen;
        assert_eq!(s.route(), Route::Other("tv.startup".into()));
        for a in [Action::Ok, Action::Up, Action::Back, Action::Red] {
            assert!(s.handle(a, 0).is_empty());
        }
    }

    #[test]
    fn the_wordmark_is_found_for_the_screen_height_and_never_upscaled() {
        let d = temp_dir("found");
        for t in Tier::ALL {
            std::fs::write(d.join(identity::wordmark_file("", t)), b"png").unwrap();
        }
        let dirs = [d.clone()];
        assert_eq!(wordmark_path(1080, &dirs), Some(d.join("wordmark-1080.png")));
        assert_eq!(wordmark_path(768, &dirs), Some(d.join("wordmark-1080.png")));
        assert_eq!(wordmark_path(4320, &dirs), Some(d.join("wordmark-2160.png")));
        assert!(missing_tiers(&dirs).is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_missing_wordmark_is_reported_not_a_crash() {
        let d = temp_dir("missing");
        let dirs = [d.clone()];
        assert_eq!(wordmark_path(1080, &dirs), None);
        assert_eq!(missing_tiers(&dirs), [720, 1080, 1440, 2160]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_override_directory_comes_first() {
        std::env::set_var("MDE_TV_BRAND_DIR", "/tmp/override-brand");
        let dirs = brand_dirs();
        std::env::remove_var("MDE_TV_BRAND_DIR");
        assert_eq!(dirs[0], PathBuf::from("/tmp/override-brand"));
        assert!(dirs.contains(&PathBuf::from("/usr/share/mde-tv/branding/png")));
    }
}
