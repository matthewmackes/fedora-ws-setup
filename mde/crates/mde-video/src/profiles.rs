//! Profiles (W715) and parental restrictions (W716).
//!
//! * Users are the Jellyfin server's users; "switching" signs in as another one.
//! * An optional per-user APP PIN guards the switch (and Settings for restricted users). It is stored as
//!   a salted SHA-256 hash, compared in constant time, and brute force is throttled with a growing lockout.
//! * Restrictions come from the server's own policy for the signed-in user. The server filters what it
//!   serves; the client additionally hides sources the server cannot filter (YouTube, Pluto TV).

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ------------------------------------------------------------ public users ---

#[derive(Debug, Clone, PartialEq)]
pub struct PublicUser {
    pub id: String,
    pub name: String,
    pub has_password: bool,
}

/// `GET /Users/Public` (no sign-in needed): the users a server offers on its login screen.
pub fn parse_public_users(json: &str) -> Vec<PublicUser> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|u| Some(PublicUser { id: u["Id"].as_str()?.to_string(), name: u["Name"].as_str()?.to_string(), has_password: u["HasPassword"].as_bool().unwrap_or(true) }))
                .collect()
        })
        .unwrap_or_default()
}

pub fn fetch_public_users(base_url: &str) -> Result<Vec<PublicUser>> {
    let url = format!("{}/Users/Public", mde_media_core::jellyfin::normalize_http_url(base_url));
    let body = ureq::get(&url).timeout(std::time::Duration::from_secs(8)).call().map_err(|e| anyhow::anyhow!("could not list users ({})", match e { ureq::Error::Status(c, _) => format!("HTTP {c}"), e => e.kind().to_string() }))?.into_string()?;
    Ok(parse_public_users(&body))
}

// ------------------------------------------------------------ restrictions ---

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Restrictions {
    /// The user's maximum parental rating value, if the server limits it.
    pub max_rating: Option<i64>,
    pub blocked_tags: Vec<String>,
    pub is_admin: bool,
}

impl Restrictions {
    pub fn from_policy(policy: &Value) -> Restrictions {
        Restrictions {
            max_rating: policy["MaxParentalRating"].as_i64(),
            blocked_tags: policy["BlockedTags"].as_array().map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            is_admin: policy["IsAdministrator"].as_bool().unwrap_or(false),
        }
    }

    /// Any limit at all means the account is treated as restricted (a child's profile).
    pub fn is_restricted(&self) -> bool {
        self.max_rating.is_some() || !self.blocked_tags.is_empty()
    }

    /// YouTube and Pluto TV carry no rating information the server can filter, so a restricted
    /// profile does not get them.
    pub fn allows_external_sources(&self) -> bool {
        !self.is_restricted()
    }

    /// Changing server settings stays with administrators who are not restricted.
    pub fn allows_server_tuning(&self) -> bool {
        self.is_admin && !self.is_restricted()
    }
}

// -------------------------------------------------------------------- PIN ---

/// Failures before the lockout begins.
pub const FREE_ATTEMPTS: u32 = 5;
const BASE_LOCKOUT_SECS: i64 = 30;
const MAX_LOCKOUT_SECS: i64 = 15 * 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinEntry {
    salt: String,
    hash: String,
    failures: u32,
    /// Unix seconds until which verification is refused.
    locked_until: i64,
}

#[derive(Debug, PartialEq)]
pub enum PinCheck {
    Ok,
    Wrong { attempts_left: u32 },
    /// Too many wrong tries: wait this many seconds.
    Locked { secs: i64 },
    NoPin,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct PinStore {
    /// Keyed by "<server>|<user>".
    pins: BTreeMap<String, PinEntry>,
}

pub fn pin_path() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("pins.json")
}

fn key(server: &str, user: &str) -> String {
    format!("{}|{}", server.trim_end_matches('/').to_lowercase(), user)
}

fn hash_pin(salt: &str, pin: &str) -> String {
    hex::encode(Sha256::digest(format!("nv-pin-v1:{salt}:{pin}").as_bytes()))
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A PIN is 4–8 digits.
pub fn valid_pin(pin: &str) -> bool {
    (4..=8).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit())
}

fn lockout_secs(failures: u32) -> i64 {
    if failures < FREE_ATTEMPTS {
        return 0;
    }
    (BASE_LOCKOUT_SECS << (failures - FREE_ATTEMPTS).min(10)).min(MAX_LOCKOUT_SECS)
}

impl PinStore {
    pub fn load(path: &Path) -> PinStore {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    /// 0600, atomic.
    pub fn save(&self, path: &Path) -> Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("json.tmp");
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(serde_json::to_string(self)?.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn has_pin(&self, server: &str, user: &str) -> bool {
        self.pins.contains_key(&key(server, user))
    }

    pub fn set_pin(&mut self, server: &str, user: &str, pin: &str) -> Result<()> {
        if !valid_pin(pin) {
            anyhow::bail!("a PIN is 4 to 8 digits");
        }
        let salt = uuid::Uuid::new_v4().simple().to_string();
        self.pins.insert(key(server, user), PinEntry { hash: hash_pin(&salt, pin), salt, failures: 0, locked_until: 0 });
        Ok(())
    }

    pub fn remove_pin(&mut self, server: &str, user: &str) {
        self.pins.remove(&key(server, user));
    }

    /// Check a PIN. Wrong guesses count; after `FREE_ATTEMPTS` the lockout grows with each failure.
    pub fn verify(&mut self, server: &str, user: &str, pin: &str, now: i64) -> PinCheck {
        let Some(e) = self.pins.get_mut(&key(server, user)) else { return PinCheck::NoPin };
        if now < e.locked_until {
            return PinCheck::Locked { secs: e.locked_until - now };
        }
        if constant_time_eq(&hash_pin(&e.salt, pin), &e.hash) {
            e.failures = 0;
            e.locked_until = 0;
            return PinCheck::Ok;
        }
        e.failures += 1;
        let wait = lockout_secs(e.failures);
        if wait > 0 {
            e.locked_until = now + wait;
            return PinCheck::Locked { secs: wait };
        }
        PinCheck::Wrong { attempts_left: FREE_ATTEMPTS - e.failures }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_users_parse_and_restrictions_come_from_the_servers_policy() {
        // Merged from `public_users_parse` and `restrictions_come_from_the_servers_policy`; each runs in its own closure.
        (|| {
        let j = r#"[{"Name":"root","Id":"a1","HasPassword":true},{"Name":"kid","Id":"b2","HasPassword":false},{"Name":"x"},{"Id":"nonames"}]"#;
        let u = parse_public_users(j);
        assert_eq!(u.iter().map(|x| (x.name.as_str(), x.has_password)).collect::<Vec<_>>(), vec![("root", true), ("kid", false)]);
        assert!(parse_public_users("junk").is_empty() && parse_public_users("{}").is_empty());
    })();
        (|| {
        let admin = Restrictions::from_policy(&serde_json::json!({"IsAdministrator": true, "MaxParentalRating": null, "BlockedTags": []}));
        assert!(!admin.is_restricted() && admin.allows_external_sources() && admin.allows_server_tuning());
        let kid = Restrictions::from_policy(&serde_json::json!({"IsAdministrator": false, "MaxParentalRating": 7}));
        assert!(kid.is_restricted() && !kid.allows_external_sources() && !kid.allows_server_tuning());
        assert_eq!(kid.max_rating, Some(7));
        let tagged = Restrictions::from_policy(&serde_json::json!({"BlockedTags": ["horror"]}));
        assert!(tagged.is_restricted(), "blocked tags alone make a profile restricted");
        let restricted_admin = Restrictions::from_policy(&serde_json::json!({"IsAdministrator": true, "MaxParentalRating": 10}));
        assert!(!restricted_admin.allows_server_tuning(), "a restricted account never tunes the server, even an admin one");
        assert_eq!(Restrictions::from_policy(&serde_json::json!(null)), Restrictions::default());
    })();
    }

    #[test]
    fn pins_are_valid_only_as_four_to_eight_digits_and_a_pin_verifies_and_wrong_guesses_are_counted_then_locked_out() {
        // Merged from `pins_are_valid_only_as_four_to_eight_digits` and `a_pin_verifies_and_wrong_guesses_are_counted_then_locked_out`; each runs in its own closure.
        (|| {
        for ok in ["1234", "00000000", "9876543"] {
            assert!(valid_pin(ok), "{ok}");
        }
        for bad in ["", "123", "123456789", "12a4", "12 34", "١٢٣٤"] {
            assert!(!valid_pin(bad), "{bad:?}");
        }
    })();
        (|| {
        let mut s = PinStore::default();
        assert_eq!(s.verify("http://h", "kid", "1234", 0), PinCheck::NoPin);
        s.set_pin("http://h", "kid", "4321").unwrap();
        assert!(s.has_pin("http://h/", "kid"), "trailing slash and case do not matter");
        assert_eq!(s.verify("http://h", "kid", "4321", 0), PinCheck::Ok);
        for left in (0..FREE_ATTEMPTS).rev().skip(0).take((FREE_ATTEMPTS - 1) as usize) {
            assert_eq!(s.verify("http://h", "kid", "0000", 100), PinCheck::Wrong { attempts_left: left });
        }
        // The fifth wrong guess starts the lockout.
        assert_eq!(s.verify("http://h", "kid", "0000", 100), PinCheck::Locked { secs: 30 });
        assert_eq!(s.verify("http://h", "kid", "4321", 110), PinCheck::Locked { secs: 20 }, "even the RIGHT pin is refused while locked");
        assert_eq!(s.verify("http://h", "kid", "4321", 131), PinCheck::Ok, "after the wait the right pin works and resets the count");
        assert_eq!(s.verify("http://h", "kid", "0000", 200), PinCheck::Wrong { attempts_left: FREE_ATTEMPTS - 1 });
    })();
    }

    #[test]
    fn the_lockout_grows_and_is_capped_and_the_pin_is_stored_hashed_salted_and_private() {
        // Merged from `the_lockout_grows_and_is_capped` and `the_pin_is_stored_hashed_salted_and_private`; each runs in its own closure.
        (|| {
        assert_eq!((lockout_secs(4), lockout_secs(5), lockout_secs(6), lockout_secs(7)), (0, 30, 60, 120));
        assert_eq!(lockout_secs(50), MAX_LOCKOUT_SECS, "capped at 15 minutes");
    })();
        (|| {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("pins.json");
        let mut s = PinStore::default();
        s.set_pin("http://h", "kid", "13572468").unwrap();
        s.set_pin("http://h", "sib", "13572468").unwrap();
        s.save(&p).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(!text.contains("13572468"), "the PIN itself is never written");
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        let back = PinStore::load(&p);
        assert!(back.has_pin("http://h", "kid"));
        // Same PIN, different salt: hashes differ, so one leaked hash does not reveal a shared PIN.
        let (a, b) = (back.pins.get(&key("http://h", "kid")).unwrap(), back.pins.get(&key("http://h", "sib")).unwrap());
        assert_ne!(a.hash, b.hash);
        std::fs::write(&p, "junk").unwrap();
        assert!(!PinStore::load(&p).has_pin("http://h", "kid"), "a corrupt file is empty, not a crash");
    })();
    }

    #[test]
    fn invalid_pins_are_rejected_and_removal_works() {
        let mut s = PinStore::default();
        assert!(s.set_pin("h", "u", "12").is_err() && s.set_pin("h", "u", "abcd").is_err());
        assert!(!s.has_pin("h", "u"));
        s.set_pin("h", "u", "1234").unwrap();
        s.remove_pin("h", "u");
        assert!(!s.has_pin("h", "u"));
    }
}
