//! MDE TV self-update from GitHub Releases (W1153). The pure parts: versions and channels, picking the release
//! to offer, picking its files, and verifying what was downloaded. Fetching and applying are separate steps that
//! only run after the viewer says yes (Q18).
//!
//! Trust chain (Q19): every release publishes an archive, a `.sha256` file and a `.sig`. The signature is an
//! Ed25519 signature over the `.sha256` file's bytes, made with a key whose public half is pinned in this program;
//! the archive must hash to what that signed file says. A bad signature, a bad hash or a malformed checksum file
//! each stop the update with a different error. Nothing here touches the network or the disk.

use ring::signature::{UnparsedPublicKey, ED25519};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;

/// The release signing key's PUBLIC half (Ed25519, 32 bytes as hex), generated 2026-12-01 with
/// `cargo run -p mde-tv --example keygen`. The private half lives only on the owner's machine (see RELEASE-KEY.md).
/// A release signed with any other key is refused by [`verify_download`] when called with [`pinned_public_key`].
pub const RELEASE_PUBLIC_KEY_HEX: &str = "24f6bf98ec1c76a917d2f0c9ce9485271da7b3e85dc06280b7ffc6566db37eaf";

/// The pinned key as bytes (always 32; checked by a test).
pub fn pinned_public_key() -> Vec<u8> {
    (0..RELEASE_PUBLIC_KEY_HEX.len()).step_by(2).filter_map(|i| u8::from_str_radix(&RELEASE_PUBLIC_KEY_HEX[i..i + 2], 16).ok()).collect()
}

/// Check at most once a day (Q18).
pub const CHECK_INTERVAL_MS: u64 = 24 * 60 * 60 * 1000;

pub fn check_due(last_check_ms: Option<u64>, now_ms: u64) -> bool {
    last_check_ms.is_none_or(|t| now_ms.saturating_sub(t) >= CHECK_INTERVAL_MS)
}

// --------------------------------------------------------------------- versions ---

/// `2026.1.3`, `v2026.1.3`, `1.0.0-beta.2`. A release outranks its own pre-releases.
#[derive(Debug, Clone)]
pub struct Version {
    nums: Vec<u64>,
    pre: Option<String>,
}

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim().trim_start_matches(['v', 'V']);
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) if !p.is_empty() => (c, Some(p.to_string())),
            Some(_) => return None,
            None => (s, None),
        };
        let nums: Option<Vec<u64>> = core.split('.').map(|p| p.parse().ok()).collect();
        let nums = nums.filter(|n| !n.is_empty())?;
        Some(Version { nums, pre })
    }

    pub fn is_prerelease(&self) -> bool {
        self.pre.is_some()
    }
}

fn cmp_pre(a: &str, b: &str) -> Ordering {
    let (mut ai, mut bi) = (a.split('.'), b.split('.'));
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let o = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(x), Ok(y)) => x.cmp(&y),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
        }
    }
}

// Equality must agree with the ordering (2026.1 == 2026.1.0), or "is this already the running version?" would be wrong.
impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Version {}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let n = self.nums.len().max(other.nums.len());
        for i in 0..n {
            let (a, b) = (self.nums.get(i).copied().unwrap_or(0), other.nums.get(i).copied().unwrap_or(0));
            if a != b {
                return a.cmp(&b);
            }
        }
        match (&self.pre, &other.pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => cmp_pre(a, b),
        }
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

// --------------------------------------------------------------------- releases ---

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Channel {
    Stable,
    /// Stable plus pre-releases.
    Beta,
    /// Exactly this tag, newer or older (the viewer pinned a version).
    Pin(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub version: Version,
    pub prerelease: bool,
    pub body: String,
    pub assets: Vec<Asset>,
}

/// The GitHub `GET /repos/{owner}/{repo}/releases` JSON. Drafts are dropped; a release whose tag is not a version is
/// skipped (it cannot be compared), not an error.
pub fn parse_releases(json: &str) -> Result<Vec<Release>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("releases: {e}"))?;
    let arr = v.as_array().ok_or("releases: not a list")?;
    let mut out = Vec::new();
    for r in arr {
        if r["draft"].as_bool().unwrap_or(false) {
            continue;
        }
        let Some(tag) = r["tag_name"].as_str() else { continue };
        let Some(version) = Version::parse(tag) else { continue };
        let assets = r["assets"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| {
                        Some(Asset { name: x["name"].as_str()?.to_string(), url: x["browser_download_url"].as_str()?.to_string(), size: x["size"].as_u64().unwrap_or(0) })
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(Release {
            tag: tag.to_string(),
            prerelease: r["prerelease"].as_bool().unwrap_or(false) || version.is_prerelease(),
            body: r["body"].as_str().unwrap_or("").to_string(),
            version,
            assets,
        });
    }
    Ok(out)
}

/// The release to offer: for Stable and Beta the newest one that is newer than `current`; for Pin the pinned tag
/// unless it is already the running version.
pub fn offer<'a>(releases: &'a [Release], channel: &Channel, current: &Version) -> Option<&'a Release> {
    match channel {
        Channel::Pin(tag) => releases.iter().find(|r| r.tag == *tag && r.version != *current),
        Channel::Stable => releases.iter().filter(|r| !r.prerelease && r.version > *current).max_by(|a, b| a.version.cmp(&b.version)),
        Channel::Beta => releases.iter().filter(|r| r.version > *current).max_by(|a, b| a.version.cmp(&b.version)),
    }
}

/// The three files an update needs for this CPU architecture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package<'a> {
    pub archive: &'a Asset,
    pub sha256: &'a Asset,
    pub sig: &'a Asset,
}

pub fn package_for<'a>(release: &'a Release, arch: &str) -> Option<Package<'a>> {
    let archive_suffix = format!("-{arch}.tar.xz");
    let archive = release.assets.iter().find(|a| a.name.ends_with(&archive_suffix))?;
    let find = |ext: &str| release.assets.iter().find(|a| a.name == format!("{}{ext}", archive.name));
    Some(Package { archive, sha256: find(".sha256")?, sig: find(".sig")? })
}

// ------------------------------------------------------------------- verification ---

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    /// The signature over the checksum file does not match the pinned key.
    BadSignature,
    /// The checksum file does not hold a SHA-256.
    MalformedChecksum,
    /// The archive does not hash to what the (signed) checksum file says.
    ChecksumMismatch,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The hash from a `.sha256` file: `<64 hex>  <file name>` (or just the hash).
pub fn parse_sha256_file(text: &str) -> Option<String> {
    let h = text.split_whitespace().next()?.to_ascii_lowercase();
    (h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).then_some(h)
}

/// Verify a download: the signature over the checksum file first (authenticity), then the archive against the
/// checksum (integrity). `public_key` is the pinned 32-byte Ed25519 key.
pub fn verify_download(archive: &[u8], sha256_file: &[u8], signature: &[u8], public_key: &[u8]) -> Result<(), VerifyError> {
    UnparsedPublicKey::new(&ED25519, public_key).verify(sha256_file, signature).map_err(|_| VerifyError::BadSignature)?;
    let want = parse_sha256_file(&String::from_utf8_lossy(sha256_file)).ok_or(VerifyError::MalformedChecksum)?;
    if sha256_hex(archive) == want {
        Ok(())
    } else {
        Err(VerifyError::ChecksumMismatch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn versions_parse_and_order() {
        assert!(v("2026.0.0") < v("2026.0.1"));
        assert!(v("2026.1") > v("2026.0.9"));
        assert_eq!(v("v2026.1"), v("2026.1.0"), "a v prefix and trailing zeros do not matter");
        assert_eq!(v("v2026.1").cmp(&v("2026.1.0")), Ordering::Equal);
        assert!(v("1.0.0-beta.1") < v("1.0.0-beta.2"));
        assert!(v("1.0.0-beta.2") < v("1.0.0-beta.10"), "numeric parts compare as numbers");
        assert!(v("1.0.0-beta.2") < v("1.0.0"), "a release outranks its pre-releases");
        assert!(v("1.0.0-alpha") < v("1.0.0-beta"));
        for bad in ["", "abc", "1..2", "1.2-", "v"] {
            assert!(Version::parse(bad).is_none(), "{bad}");
        }
    }

    const JSON: &str = r#"[
      {"tag_name":"v2026.3.0-beta.1","prerelease":true,"draft":false,"body":"beta","assets":[]},
      {"tag_name":"v2026.2.0","prerelease":false,"draft":false,"body":"Stable two","assets":[
        {"name":"mde-tv-2026.2.0-x86_64.tar.xz","browser_download_url":"https://example.test/a.tar.xz","size":1000},
        {"name":"mde-tv-2026.2.0-x86_64.tar.xz.sha256","browser_download_url":"https://example.test/a.sha256","size":90},
        {"name":"mde-tv-2026.2.0-x86_64.tar.xz.sig","browser_download_url":"https://example.test/a.sig","size":64},
        {"name":"mde-tv-2026.2.0-aarch64.tar.xz","browser_download_url":"https://example.test/b.tar.xz","size":1000}]},
      {"tag_name":"v2026.1.0","prerelease":false,"draft":false,"body":"old","assets":[]},
      {"tag_name":"v9999.0.0","prerelease":false,"draft":true,"body":"draft","assets":[]},
      {"tag_name":"nightly","prerelease":false,"draft":false,"body":"not a version","assets":[]}
    ]"#;

    #[test]
    fn releases_parse_dropping_drafts_and_non_versions() {
        let r = parse_releases(JSON).unwrap();
        assert_eq!(r.iter().map(|x| x.tag.as_str()).collect::<Vec<_>>(), ["v2026.3.0-beta.1", "v2026.2.0", "v2026.1.0"]);
        assert!(r[0].prerelease && !r[1].prerelease);
        assert_eq!(r[1].assets.len(), 4);
        assert!(parse_releases("not json").is_err());
        assert!(parse_releases("{}").is_err());
    }

    #[test]
    fn each_channel_offers_the_right_release() {
        let r = parse_releases(JSON).unwrap();
        let cur = v("2026.1.0");
        assert_eq!(offer(&r, &Channel::Stable, &cur).map(|x| x.tag.as_str()), Some("v2026.2.0"), "the beta is not offered to stable");
        assert_eq!(offer(&r, &Channel::Beta, &cur).map(|x| x.tag.as_str()), Some("v2026.3.0-beta.1"));
        assert_eq!(offer(&r, &Channel::Stable, &v("2026.2.0")), None, "already current");
        assert_eq!(offer(&r, &Channel::Beta, &v("2026.3.0")), None, "the final 2026.3.0 outranks its beta");
        // Pin: exactly that tag, even an older one, unless it is already running.
        assert_eq!(offer(&r, &Channel::Pin("v2026.1.0".into()), &v("2026.2.0")).map(|x| x.tag.as_str()), Some("v2026.1.0"));
        assert_eq!(offer(&r, &Channel::Pin("v2026.1.0".into()), &v("2026.1.0")), None);
        assert_eq!(offer(&r, &Channel::Pin("v0.0.1".into()), &cur), None);
        // The running version written without the trailing zero is still "already running".
        assert_eq!(offer(&r, &Channel::Pin("v2026.1.0".into()), &v("2026.1")), None);
    }

    #[test]
    fn the_package_is_the_three_files_for_this_architecture() {
        let r = parse_releases(JSON).unwrap();
        let p = package_for(&r[1], "x86_64").unwrap();
        assert_eq!(p.archive.name, "mde-tv-2026.2.0-x86_64.tar.xz");
        assert!(p.sha256.name.ends_with(".sha256") && p.sig.name.ends_with(".sig"));
        assert!(package_for(&r[1], "aarch64").is_none(), "no checksum or signature for aarch64: not installable");
        assert!(package_for(&r[1], "riscv64").is_none());
    }

    #[test]
    fn the_pinned_key_is_a_well_formed_ed25519_public_key_and_refuses_a_foreign_signature() {
        let k = pinned_public_key();
        assert_eq!(k.len(), 32, "64 hex characters");
        assert!(RELEASE_PUBLIC_KEY_HEX.bytes().all(|b| b.is_ascii_hexdigit()) && RELEASE_PUBLIC_KEY_HEX == RELEASE_PUBLIC_KEY_HEX.to_ascii_lowercase());
        // A signature made with a different key must be refused when checked against the pinned one.
        let (kp, _) = keypair();
        let sha = format!("{}  f\n", sha256_hex(b"x")).into_bytes();
        let sig = kp.sign(&sha).as_ref().to_vec();
        assert_eq!(verify_download(b"x", &sha, &sig, &k), Err(VerifyError::BadSignature));
    }

    #[test]
    fn the_check_runs_at_most_daily() {
        assert!(check_due(None, 0));
        assert!(!check_due(Some(1000), 1000 + CHECK_INTERVAL_MS - 1));
        assert!(check_due(Some(1000), 1000 + CHECK_INTERVAL_MS));
    }

    fn keypair() -> (Ed25519KeyPair, Vec<u8>) {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let public = kp.public_key().as_ref().to_vec();
        (kp, public)
    }

    fn release_files(kp: &Ed25519KeyPair, archive: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let sha = format!("{}  mde-tv-2026.2.0-x86_64.tar.xz\n", sha256_hex(archive)).into_bytes();
        let sig = kp.sign(&sha).as_ref().to_vec();
        (sha, sig)
    }

    #[test]
    fn a_genuine_download_verifies() {
        let (kp, public) = keypair();
        let archive = b"the release archive bytes";
        let (sha, sig) = release_files(&kp, archive);
        assert_eq!(verify_download(archive, &sha, &sig, &public), Ok(()));
    }

    #[test]
    fn a_tampered_archive_fails_the_checksum() {
        let (kp, public) = keypair();
        let (sha, sig) = release_files(&kp, b"the release archive bytes");
        assert_eq!(verify_download(b"the release archive bytez", &sha, &sig, &public), Err(VerifyError::ChecksumMismatch));
    }

    #[test]
    fn a_swapped_checksum_file_fails_the_signature() {
        let (kp, public) = keypair();
        let (_, sig) = release_files(&kp, b"good");
        // An attacker supplies their own archive and a matching checksum file, but cannot sign it.
        let evil = format!("{}  x\n", sha256_hex(b"evil")).into_bytes();
        assert_eq!(verify_download(b"evil", &evil, &sig, &public), Err(VerifyError::BadSignature));
    }

    #[test]
    fn a_signature_from_another_key_is_refused() {
        let (kp, _) = keypair();
        let (_, other_public) = keypair();
        let (sha, sig) = release_files(&kp, b"data");
        assert_eq!(verify_download(b"data", &sha, &sig, &other_public), Err(VerifyError::BadSignature));
        assert_eq!(verify_download(b"data", &sha, &[0u8; 64], &other_public), Err(VerifyError::BadSignature));
        assert_eq!(verify_download(b"data", &sha, b"short", &other_public), Err(VerifyError::BadSignature));
    }

    #[test]
    fn a_signed_but_malformed_checksum_file_is_reported_as_such() {
        let (kp, public) = keypair();
        let junk = b"not a hash\n".to_vec();
        let sig = kp.sign(&junk).as_ref().to_vec();
        assert_eq!(verify_download(b"data", &junk, &sig, &public), Err(VerifyError::MalformedChecksum));
        assert_eq!(parse_sha256_file("ABCDEF"), None);
        assert_eq!(parse_sha256_file(&format!("{} f", "A".repeat(64))), Some("a".repeat(64)), "case-insensitive");
    }
}
