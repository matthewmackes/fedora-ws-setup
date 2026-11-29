//! W858a: which browser's cookies yt-dlp should read for YouTube subscriptions (Q24/Q25).
//!
//! Pure detection over a directory layout: [`detect`] looks under a `home` directory for Firefox
//! first, then Chrome, then Chromium, and returns the browser plus the profile directory. The
//! caller (the Video sync code) turns that into yt-dlp's `--cookies-from-browser` argument with
//! [`Detected::ytdlp_arg`]. This module never opens a cookie file and never reads a cookie value;
//! it only checks that a cookie database exists (W808 rule: cookies are read by yt-dlp at link/sync
//! time only, nothing is stored here).
//!
//! The override setting is a string: `""`/`"auto"` (default order), `"firefox"`, `"chrome"` or
//! `"chromium"` (only that browser, no fallback), or `"<browser>:<profile dir>"` for an explicit
//! profile. Anything else yields `None` rather than guessing.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Browser {
    Firefox,
    Chrome,
    Chromium,
}

impl Browser {
    /// The name yt-dlp expects before the colon.
    pub fn ytdlp_name(self) -> &'static str {
        match self {
            Browser::Firefox => "firefox",
            Browser::Chrome => "chrome",
            Browser::Chromium => "chromium",
        }
    }

    fn parse(s: &str) -> Option<Browser> {
        match s.trim().to_ascii_lowercase().as_str() {
            "firefox" => Some(Browser::Firefox),
            "chrome" | "google-chrome" => Some(Browser::Chrome),
            "chromium" => Some(Browser::Chromium),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    pub browser: Browser,
    /// The profile directory that holds the cookie database.
    pub profile: PathBuf,
}

impl Detected {
    /// The value for `yt-dlp --cookies-from-browser`, e.g. `firefox:/home/u/.mozilla/firefox/abc.default`.
    pub fn ytdlp_arg(&self) -> String {
        format!("{}:{}", self.browser.ytdlp_name(), self.profile.display())
    }
}

/// Browser roots (relative to home) in the order they are tried: native, Flatpak, Snap.
fn firefox_roots(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".mozilla/firefox"),
        home.join(".var/app/org.mozilla.firefox/.mozilla/firefox"),
        home.join("snap/firefox/common/.mozilla/firefox"),
    ]
}

fn chrome_roots(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".config/google-chrome"),
        home.join(".var/app/com.google.Chrome/config/google-chrome"),
    ]
}

fn chromium_roots(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".config/chromium"),
        home.join(".var/app/org.chromium.Chromium/config/chromium"),
        home.join("snap/chromium/common/chromium"),
    ]
}

fn mtime(p: &Path) -> SystemTime {
    fs::metadata(p).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Firefox: prefer the profile named by `profiles.ini` (install default, then `Default=1`), else the
/// profile whose `cookies.sqlite` changed most recently.
fn firefox_profile(root: &Path) -> Option<PathBuf> {
    let has_cookies = |p: &Path| p.join("cookies.sqlite").is_file();
    if let Ok(ini) = fs::read_to_string(root.join("profiles.ini")) {
        let resolve = |path: &str, relative: bool| if relative { root.join(path) } else { PathBuf::from(path) };
        // [Install...] Default=<path> is what the browser actually launches.
        let mut section = String::new();
        let mut install_default: Option<String> = None;
        let mut cur_path: Option<(String, bool)> = None;
        let mut cur_is_default = false;
        let mut default_profile: Option<(String, bool)> = None;
        let flush = |cur_path: &mut Option<(String, bool)>, is_default: &mut bool, out: &mut Option<(String, bool)>| {
            if *is_default && out.is_none() {
                *out = cur_path.clone();
            }
            *cur_path = None;
            *is_default = false;
        };
        let mut rel = true;
        for line in ini.lines().map(str::trim) {
            if line.starts_with('[') {
                if section.starts_with("Profile") {
                    flush(&mut cur_path, &mut cur_is_default, &mut default_profile);
                }
                section = line.trim_matches(|c| c == '[' || c == ']').to_string();
                rel = true;
                cur_path = None;
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            match (section.starts_with("Install"), k) {
                (true, "Default") if install_default.is_none() => install_default = Some(v.to_string()),
                (false, "IsRelative") if section.starts_with("Profile") => {
                    rel = v.trim() != "0";
                    if let Some(p) = cur_path.as_mut() {
                        p.1 = rel;
                    }
                }
                (false, "Path") if section.starts_with("Profile") => cur_path = Some((v.to_string(), rel)),
                (false, "Default") if section.starts_with("Profile") => cur_is_default = v.trim() == "1",
                _ => {}
            }
        }
        if section.starts_with("Profile") {
            flush(&mut cur_path, &mut cur_is_default, &mut default_profile);
        }
        // Install paths are relative to the root.
        if let Some(p) = install_default.map(|p| resolve(&p, true)).filter(|p| has_cookies(p)) {
            return Some(p);
        }
        if let Some(p) = default_profile.map(|(p, r)| resolve(&p, r)).filter(|p| has_cookies(p)) {
            return Some(p);
        }
    }
    newest_dir_with(root, |d| has_cookies(d), |d| mtime(&d.join("cookies.sqlite")))
}

/// Chrome/Chromium keep `Cookies` in `<profile>/Network/Cookies` (new) or `<profile>/Cookies` (old).
fn chromium_cookie_db(profile: &Path) -> Option<PathBuf> {
    [profile.join("Network/Cookies"), profile.join("Cookies")].into_iter().find(|p| p.is_file())
}

fn chromium_profile(root: &Path) -> Option<PathBuf> {
    let default = root.join("Default");
    if chromium_cookie_db(&default).is_some() {
        return Some(default);
    }
    newest_dir_with(root, |d| chromium_cookie_db(d).is_some(), |d| mtime(&chromium_cookie_db(d).unwrap_or_default()))
}

fn newest_dir_with(root: &Path, ok: impl Fn(&Path) -> bool, stamp: impl Fn(&Path) -> SystemTime) -> Option<PathBuf> {
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for e in fs::read_dir(root).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() && ok(&p) {
            let t = stamp(&p);
            // Ties broken by name so the result is deterministic.
            if best.as_ref().map(|(bt, bp)| t > *bt || (t == *bt && p < *bp)).unwrap_or(true) {
                best = Some((t, p));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn find(browser: Browser, home: &Path) -> Option<Detected> {
    let (roots, pick): (Vec<PathBuf>, fn(&Path) -> Option<PathBuf>) = match browser {
        Browser::Firefox => (firefox_roots(home), firefox_profile),
        Browser::Chrome => (chrome_roots(home), chromium_profile),
        Browser::Chromium => (chromium_roots(home), chromium_profile),
    };
    roots.iter().find_map(|r| pick(r)).map(|profile| Detected { browser, profile })
}

/// Detect the browser to read YouTube cookies from. See the module docs for the override syntax.
/// `home` is the user's home directory (a parameter so tests can use a temp dir).
pub fn detect(home: &Path, override_setting: Option<&str>) -> Option<Detected> {
    let o = override_setting.map(str::trim).unwrap_or("");
    if o.is_empty() || o.eq_ignore_ascii_case("auto") {
        return [Browser::Firefox, Browser::Chrome, Browser::Chromium].into_iter().find_map(|b| find(b, home));
    }
    if let Some((name, dir)) = o.split_once(':') {
        let browser = Browser::parse(name)?;
        let profile = PathBuf::from(dir);
        let has_db = match browser {
            Browser::Firefox => profile.join("cookies.sqlite").is_file(),
            _ => chromium_cookie_db(&profile).is_some(),
        };
        return has_db.then_some(Detected { browser, profile });
    }
    find(Browser::parse(o)?, home)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static N: AtomicU32 = AtomicU32::new(0);

    struct Home(PathBuf);
    impl Home {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("lb-cookies-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
            fs::create_dir_all(&p).unwrap();
            Home(p)
        }
        fn touch(&self, rel: &str) -> PathBuf {
            let p = self.0.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, b"x").unwrap();
            p
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn nothing_installed_is_none_and_firefox_wins_over_ch_and_chrome_then_chromium_when_no_firefox_and_a_firefox() {
        // Merged from `nothing_installed_is_none_and_firefox_wins_over_chrome` and `chrome_then_chromium_when_no_firefox_and_a_firefox_dir_without_cookies_is_skipped`; each runs in its own closure.
        (|| {
        // Merged from `nothing_installed_is_none` and `firefox_wins_over_chrome`; each runs in its own closure.
        (|| {
        let h = Home::new();
        assert_eq!(detect(&h.0, None), None);
        assert_eq!(detect(&h.0, Some("chrome")), None);
    })();
        (|| {
        let h = Home::new();
        h.touch(".mozilla/firefox/abc.default-release/cookies.sqlite");
        h.touch(".config/google-chrome/Default/Cookies");
        let d = detect(&h.0, None).unwrap();
        assert_eq!(d.browser, Browser::Firefox);
        assert!(d.ytdlp_arg().starts_with("firefox:") && d.ytdlp_arg().ends_with("abc.default-release"));
    })();
    })();
        (|| {
        // Merged from `chrome_then_chromium_when_no_firefox` and `a_firefox_dir_without_cookies_is_skipped`; each runs in its own closure.
        (|| {
        let h = Home::new();
        h.touch(".config/chromium/Default/Cookies");
        assert_eq!(detect(&h.0, Some("auto")).unwrap().browser, Browser::Chromium);
        h.touch(".config/google-chrome/Default/Network/Cookies");
        let d = detect(&h.0, Some("")).unwrap();
        assert_eq!(d.browser, Browser::Chrome, "Chrome is tried before Chromium");
        assert!(d.profile.ends_with("Default"));
    })();
        (|| {
        let h = Home::new();
        fs::create_dir_all(h.0.join(".mozilla/firefox/empty.profile")).unwrap();
        h.touch(".config/chromium/Default/Cookies");
        assert_eq!(detect(&h.0, None).unwrap().browser, Browser::Chromium);
    })();
    })();
    }

    #[test]
    fn profiles_ini_default_beats_other_profiles_and_inst_and_without_profiles_ini_the_newest_cookie_db_wins_and() {
        // Merged from `profiles_ini_default_beats_other_profiles_and_install_section_default_wins` and `without_profiles_ini_the_newest_cookie_db_wins_and_override_forces_one_browser_with_no_fallback`; each runs in its own closure.
        (|| {
        // Merged from `profiles_ini_default_beats_other_profiles` and `install_section_default_wins`; each runs in its own closure.
        (|| {
        let h = Home::new();
        h.touch(".mozilla/firefox/old.profile/cookies.sqlite");
        h.touch(".mozilla/firefox/main.default/cookies.sqlite");
        h.touch(".mozilla/firefox/profiles.ini");
        fs::write(
            h.0.join(".mozilla/firefox/profiles.ini"),
            "[Profile0]\nName=old\nIsRelative=1\nPath=old.profile\n\n[Profile1]\nName=main\nIsRelative=1\nPath=main.default\nDefault=1\n",
        )
        .unwrap();
        assert!(detect(&h.0, Some("firefox")).unwrap().profile.ends_with("main.default"));
    })();
        (|| {
        let h = Home::new();
        h.touch(".mozilla/firefox/a.default/cookies.sqlite");
        h.touch(".mozilla/firefox/b.release/cookies.sqlite");
        fs::write(
            h.0.join(".mozilla/firefox/profiles.ini"),
            "[Profile0]\nPath=a.default\nIsRelative=1\nDefault=1\n\n[Install4F96D1932A9F858E]\nDefault=b.release\nLocked=1\n",
        )
        .unwrap();
        assert!(detect(&h.0, None).unwrap().profile.ends_with("b.release"));
    })();
    })();
        (|| {
        // Merged from `without_profiles_ini_the_newest_cookie_db_wins` and `override_forces_one_browser_with_no_fallback`; each runs in its own closure.
        (|| {
        let h = Home::new();
        let old = h.touch(".mozilla/firefox/a.old/cookies.sqlite");
        std::thread::sleep(std::time::Duration::from_millis(30));
        h.touch(".mozilla/firefox/b.new/cookies.sqlite");
        assert!(detect(&h.0, None).unwrap().profile.ends_with("b.new"));
        let _ = old;
    })();
        (|| {
        let h = Home::new();
        h.touch(".mozilla/firefox/abc.default/cookies.sqlite");
        h.touch(".config/chromium/Default/Cookies");
        assert_eq!(detect(&h.0, Some("chromium")).unwrap().browser, Browser::Chromium);
        assert_eq!(detect(&h.0, Some("chrome")), None, "forced Chrome is not replaced by another browser");
        assert_eq!(detect(&h.0, Some("netscape")), None);
    })();
    })();
    }

    #[test]
    fn explicit_profile_override_must_hold_a_cookie_db_and_flatpak_and_snap_layouts_are_found() {
        // Merged from `explicit_profile_override_must_hold_a_cookie_db` and `flatpak_and_snap_layouts_are_found`; each runs in its own closure.
        (|| {
        let h = Home::new();
        h.touch("custom/ff/cookies.sqlite");
        let spec = format!("firefox:{}", h.0.join("custom/ff").display());
        assert_eq!(detect(&h.0, Some(&spec)).unwrap().profile, h.0.join("custom/ff"));
        let bad = format!("chrome:{}", h.0.join("nowhere").display());
        assert_eq!(detect(&h.0, Some(&bad)), None);
    })();
        (|| {
        let h = Home::new();
        h.touch(".var/app/org.mozilla.firefox/.mozilla/firefox/x.default/cookies.sqlite");
        assert_eq!(detect(&h.0, None).unwrap().browser, Browser::Firefox);
        let h2 = Home::new();
        h2.touch("snap/chromium/common/chromium/Default/Cookies");
        assert_eq!(detect(&h2.0, None).unwrap().browser, Browser::Chromium);
    })();
    }
}
