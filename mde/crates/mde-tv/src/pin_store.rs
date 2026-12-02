//! Where the admin PIN is kept: `~/.config/mde-leanback/pin.json`, mode 0600, holding only the random salt and the salted
//! SHA-256 (never the digits). Pure file handling with the path given, so tests use a temp directory.

use leanback::settings::Stored;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub fn default_path() -> Option<PathBuf> {
    leanback::keymap_file::config_dir().map(|c| c.join(leanback::keymap_file::DIR).join("pin.json"))
}

/// The saved PIN, or `None` when there is none or the file is damaged (a damaged file must never lock the viewer in, nor
/// leave Settings open by pretending a PIN exists: no valid record means no PIN).
pub fn load_from(path: &Path) -> Option<Stored> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let (salt, hash) = (v["salt"].as_str()?, v["hash"].as_str()?);
    let hex = |s: &str| !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_hexdigit());
    (hex(salt) && hex(hash)).then(|| Stored { salt: salt.into(), hash: hash.into() })
}

/// Write it atomically with mode 0600.
pub fn save_to(path: &Path, s: &Stored) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(json!({ "salt": s.salt, "hash": s.hash }).to_string().as_bytes())?;
    f.sync_all()?;
    std::fs::rename(tmp, path)
}

/// Forget the PIN (factory reset or "Remove the admin PIN").
pub fn remove_at(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// 16 random bytes as hex, for a new salt.
pub fn new_salt() -> String {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut b = [0u8; 16];
    SystemRandom::new().fill(&mut b).expect("the system random source works");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn load() -> Option<Stored> {
    default_path().and_then(|p| load_from(&p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mde-tv-pin-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_saved_pin_round_trips_with_private_permissions_and_the_digits_are_never_in_the_file() {
        let p = dir("rt").join("sub/pin.json");
        let mut gate = leanback::settings::PinGate::new(None);
        let salt = new_salt();
        assert_eq!(salt.len(), 32);
        assert_ne!(salt, new_salt(), "salts differ");
        assert!(gate.set_pin("482913", &salt));
        let stored = gate.stored().unwrap().clone();
        save_to(&p, &stored).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(!text.contains("482913"));
        assert_eq!(load_from(&p), Some(stored.clone()));
        // The loaded record verifies the same PIN and refuses another.
        let mut g2 = leanback::settings::PinGate::new(load_from(&p));
        assert!(matches!(g2.verify("000000", 0), leanback::settings::pin::Verify::Wrong { .. }));
        assert_eq!(g2.verify("482913", 1), leanback::settings::pin::Verify::Ok);
        remove_at(&p).unwrap();
        assert_eq!(load_from(&p), None);
        remove_at(&p).unwrap();
        let _ = std::fs::remove_dir_all(p.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_missing_or_damaged_file_means_no_pin() {
        let d = dir("bad");
        std::fs::create_dir_all(&d).unwrap();
        for (i, content) in ["", "not json", "{}", r#"{"salt":"zz","hash":"ab"}"#, r#"{"salt":"ab","hash":""}"#, r#"{"salt":1,"hash":2}"#].iter().enumerate() {
            let f = d.join(format!("p{i}.json"));
            std::fs::write(&f, content).unwrap();
            assert_eq!(load_from(&f), None, "{content:?}");
        }
        assert_eq!(load_from(&d.join("absent.json")), None);
        let _ = std::fs::remove_dir_all(d);
    }
}
