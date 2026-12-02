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
    brand_dirs_with(std::env::var_os("MDE_TV_BRAND_DIR").map(PathBuf::from))
}

/// [`brand_dirs`] for a given override (pure, so tests never touch the process environment).
pub fn brand_dirs_with(override_dir: Option<PathBuf>) -> Vec<PathBuf> {
    let installed = PathBuf::from("/usr/share/mde-tv/branding/png");
    let mut v = Vec::new();
    if let Some(d) = override_dir {
        v.push(d);
    }
    if !v.contains(&installed) {
        v.push(installed);
    }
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
    fn the_override_directory_comes_first_and_the_installed_one_is_never_listed_twice() {
        let dirs = brand_dirs_with(Some(PathBuf::from("/tmp/override-brand")));
        assert_eq!(dirs, [PathBuf::from("/tmp/override-brand"), PathBuf::from("/usr/share/mde-tv/branding/png")]);
        assert_eq!(brand_dirs_with(None), [PathBuf::from("/usr/share/mde-tv/branding/png")]);
        assert_eq!(brand_dirs_with(Some(PathBuf::from("/usr/share/mde-tv/branding/png"))).len(), 1, "same directory twice");
    }
}
