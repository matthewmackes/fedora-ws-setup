//! Keys and accounts for the Cameras area (W919): the 511NY developer key and an optional Broadcastify
//! account. Kept in one file in the user's config directory, readable by the owner only (0600),
//! never logged and never sent anywhere except to the service it belongs to.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CameraConfig {
    pub ny511_key: Option<String>,
    pub broadcastify_user: Option<String>,
    pub broadcastify_password: Option<String>,
    /// The user's own place for the Home pin: label, latitude, longitude. Private, never sent anywhere.
    #[serde(default)]
    pub home: Option<HomePlace>,
    /// The map's view radius in miles, remembered between runs (10, 25 or 50).
    #[serde(default)]
    pub zoom: Option<f64>,
    /// Whether the news chyron shows (on by default).
    #[serde(default)]
    pub chyron_off: bool,
    /// Whether the quiet alert chime is off (on by default).
    #[serde(default)]
    pub chime_off: bool,
    /// The user's own cameras: a name, the address of a picture that refreshes, and where it is. See `custom_cameras`.
    #[serde(default)]
    pub custom_cameras: Vec<CustomCamera>,
}

/// One camera the user added by hand in `cameras.json`: `{"name": "Canalside", "url": "https://.../cam.jpg", "lat": 42.878, "lon": -78.876, "every_secs": 30}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomCamera {
    pub name: String,
    pub url: String,
    pub lat: f64,
    pub lon: f64,
    /// Seconds between picture refreshes (default 15, never faster than every 5).
    #[serde(default)]
    pub every_secs: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomePlace {
    pub label: String,
    pub lat: f64,
    pub lon: f64,
}

pub fn default_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("neighbourhood-video").join("cameras.json"))
}

impl CameraConfig {
    /// Missing or unreadable file means no keys; a damaged file is ignored rather than crashing.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    /// Save with owner-only permissions, set when the file is created so there is no moment where
    /// it is readable by others.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        use std::io::Write;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(serde_json::to_string_pretty(self).unwrap_or_default().as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    }

    pub fn has_511(&self) -> bool {
        self.ny511_key.as_deref().is_some_and(|k| !k.trim().is_empty())
    }

    pub fn has_broadcastify(&self) -> bool {
        self.broadcastify_user.as_deref().is_some_and(|u| !u.is_empty()) && self.broadcastify_password.as_deref().is_some_and(|p| !p.is_empty())
    }

    /// The key with whitespace trimmed, for building a request. Never printed.
    pub fn key_511(&self) -> Option<&str> {
        self.ny511_key.as_deref().map(str::trim).filter(|k| !k.is_empty())
    }
}

/// Hide a secret for display: "a1b2…" never the whole thing.
pub fn mask(secret: &str) -> String {
    let n = secret.chars().count();
    if n <= 4 { "•".repeat(n) } else { format!("{}{}", secret.chars().take(2).collect::<String>(), "•".repeat((n - 2).min(10))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broadcastify_login_needs_both_parts() {
        assert!(!CameraConfig::default().has_broadcastify());
        assert!(!CameraConfig { broadcastify_user: Some("me".into()), ..Default::default() }.has_broadcastify());
        assert!(CameraConfig { broadcastify_user: Some("me".into()), broadcastify_password: Some("pw".into()), ..Default::default() }.has_broadcastify());
    }

    #[test]
    fn keys_round_trip_through_a_private_file_and_a_missing_or_damaged_file_means_no_keys() {
        // Merged from `keys_round_trip_through_a_private_file` and `a_missing_or_damaged_file_means_no_keys`; each runs in its own closure.
        (|| {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub").join("cameras.json");
        let c = CameraConfig { ny511_key: Some(" abc123 ".into()), broadcastify_user: Some("me".into()), broadcastify_password: Some("pw".into()), home: Some(HomePlace { label: "Home".into(), lat: 43.0, lon: -78.75 }), zoom: Some(25.0), chyron_off: false, chime_off: false, custom_cameras: vec![] };
        c.save(&p).unwrap();
        assert_eq!(CameraConfig::load(&p), c);
        assert_eq!(c.key_511(), Some("abc123"), "whitespace trimmed");
        assert!(c.has_511() && c.has_broadcastify());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600, "owner-only");
        }
    })();
        (|| {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("cameras.json");
        assert_eq!(CameraConfig::load(&p), CameraConfig::default());
        std::fs::write(&p, "not json {{").unwrap();
        assert_eq!(CameraConfig::load(&p), CameraConfig::default());
        assert!(!CameraConfig::default().has_511() && !CameraConfig::default().has_broadcastify());
    })();
    }

    #[test]
    fn a_blank_key_is_no_key_and_saving_over_an_existing_file_keeps_it_private_and_replaces_it() {
        // Merged from `a_blank_key_is_no_key` and `saving_over_an_existing_file_keeps_it_private_and_replaces_it`; each runs in its own closure.
        (|| {
        let c = CameraConfig { ny511_key: Some("   ".into()), ..Default::default() };
        assert!(!c.has_511());
        assert_eq!(c.key_511(), None);
    })();
        (|| {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("cameras.json");
        CameraConfig { ny511_key: Some("one".into()), ..Default::default() }.save(&p).unwrap();
        CameraConfig { ny511_key: Some("two".into()), ..Default::default() }.save(&p).unwrap();
        assert_eq!(CameraConfig::load(&p).ny511_key.as_deref(), Some("two"));
        assert!(!p.with_extension("json.tmp").exists(), "no temp file left behind");
    })();
    }

    #[test]
    fn masking_never_shows_the_whole_secret() {
        assert_eq!(mask("abcdef123456"), "ab••••••••••");
        assert_eq!(mask("abc"), "•••");
        assert_eq!(mask(""), "");
        assert!(!mask("supersecretkey").contains("secretkey"));
    }
}
