//! Keeping yt-dlp working. YouTube changes often and yt-dlp breaks until it is updated.
//! The update is user-level (no root), downloaded from the project's GitHub releases, and checked
//! against the release's published SHA-256 sums before it is ever made executable.

use anyhow::{bail, Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";

/// Where the app-managed yt-dlp lives (preferred over the system one; see `ytdlp::set_local_dir`).
pub fn local_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("ytdlp")
}

/// The release asset for this CPU.
pub fn asset_name() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "yt-dlp_linux_aarch64",
        _ => "yt-dlp_linux",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub tag: String,
    pub binary_url: String,
    pub sums_url: String,
}

pub fn parse_release(json: &str, asset: &str) -> Option<Release> {
    let v: Value = serde_json::from_str(json).ok()?;
    let assets = v["assets"].as_array()?;
    let url = |name: &str| assets.iter().find(|a| a["name"] == name).and_then(|a| a["browser_download_url"].as_str()).map(str::to_string);
    Some(Release { tag: v["tag_name"].as_str()?.to_string(), binary_url: url(asset)?, sums_url: url("SHA2-256SUMS")? })
}

/// The expected hash for `file` from a `SHA2-256SUMS` file (`<hex>  <name>` lines).
pub fn expected_sum(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (hash, name) = l.split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == file && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
    })
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Is `installed` older than `latest_tag`? Both are `YYYY.MM.DD` (the tag may carry extra parts).
pub fn is_older(installed: &str, latest_tag: &str) -> bool {
    let parse = |s: &str| -> Option<(u32, u32, u32)> {
        let mut p = s.trim().split('.').map(|x| x.parse::<u32>().ok());
        Some((p.next()??, p.next()??, p.next()??))
    };
    matches!((parse(installed), parse(latest_tag)), (Some(a), Some(b)) if a < b)
}

fn get(url: &str, max: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let r = ureq::get(url).set("User-Agent", "NeighbourhoodVideo/2026").timeout(Duration::from_secs(120)).call().map_err(|e| match e {
        ureq::Error::Status(c, _) => anyhow::anyhow!("HTTP {c}"),
        e => anyhow::anyhow!("network error ({})", e.kind()),
    })?;
    let mut buf = Vec::new();
    r.into_reader().take(max).read_to_end(&mut buf)?;
    Ok(buf)
}

pub fn latest() -> Result<Release> {
    let json = String::from_utf8(get(LATEST, 2_000_000)?).context("release metadata is not text")?;
    parse_release(&json, asset_name()).context("the latest release has no build for this computer")
}

/// Download the release binary into `dir`, verify it against the published checksum, and only then
/// make it executable (atomically). Nothing is replaced if any step fails.
pub fn install(release: &Release, dir: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let sums = String::from_utf8(get(&release.sums_url, 1_000_000)?).context("checksum file is not text")?;
    let want = expected_sum(&sums, asset_name()).context("the release publishes no checksum for this build")?;
    let bin = get(&release.binary_url, 200_000_000)?;
    let got = sha256_hex(&bin);
    if got != want {
        bail!("the download did not match its published checksum, so it was discarded");
    }
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("yt-dlp.download");
    std::fs::write(&tmp, &bin)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    let target = dir.join("yt-dlp");
    std::fs::rename(&tmp, &target)?;
    Ok(target)
}

/// Run `<bin> --version`.
pub fn version_of(bin: &Path) -> Option<String> {
    let out = std::process::Command::new(bin).arg("--version").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REL: &str = r#"{"tag_name":"2026.11.20","assets":[
      {"name":"yt-dlp","browser_download_url":"https://g/yt-dlp"},
      {"name":"yt-dlp_linux","browser_download_url":"https://g/yt-dlp_linux"},
      {"name":"yt-dlp_linux_aarch64","browser_download_url":"https://g/yt-dlp_linux_aarch64"},
      {"name":"SHA2-256SUMS","browser_download_url":"https://g/SHA2-256SUMS"}]}"#;

    #[test]
    fn release_assets_are_picked_for_this_cpu_and_checksums_are_read_exactly() {
        // Merged from `release_assets_are_picked_for_this_cpu` and `checksums_are_read_exactly`; each runs in its own closure.
        (|| {
        let r = parse_release(REL, "yt-dlp_linux").unwrap();
        assert_eq!((r.tag.as_str(), r.binary_url.as_str(), r.sums_url.as_str()), ("2026.11.20", "https://g/yt-dlp_linux", "https://g/SHA2-256SUMS"));
        assert_eq!(parse_release(REL, "yt-dlp_linux_aarch64").unwrap().binary_url, "https://g/yt-dlp_linux_aarch64");
        assert!(parse_release(REL, "yt-dlp_riscv").is_none(), "no build for this machine");
        assert!(parse_release(r#"{"tag_name":"x","assets":[{"name":"yt-dlp_linux","browser_download_url":"u"}]}"#, "yt-dlp_linux").is_none(), "no checksum file: refuse");
        assert!(parse_release("junk", "x").is_none());
    })();
        (|| {
        let h = "a".repeat(64);
        let sums = format!("{h}  yt-dlp_linux\n{}  yt-dlp\n{} *yt-dlp_macos\nshort  yt-dlp_bad\n", "b".repeat(64), "c".repeat(64));
        assert_eq!(expected_sum(&sums, "yt-dlp_linux"), Some(h));
        assert_eq!(expected_sum(&sums, "yt-dlp").unwrap(), "b".repeat(64), "an exact name, not a prefix match");
        assert_eq!(expected_sum(&sums, "yt-dlp_macos").unwrap(), "c".repeat(64), "binary-mode marker is tolerated");
        assert_eq!(expected_sum(&sums, "yt-dlp_bad"), None, "a malformed hash is ignored");
        assert_eq!(expected_sum(&sums, "missing"), None);
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    })();
    }

    #[test]
    fn staleness_compares_release_dates() {
        assert!(is_older("2026.10.21", "2026.11.20"));
        assert!(!is_older("2026.11.20", "2026.11.20"));
        assert!(!is_older("2026.12.01", "2026.11.20"));
        assert!(is_older("2025.12.31", "2026.01.01"));
        assert!(!is_older("garbage", "2026.11.20") && !is_older("2026.10.21", "garbage"), "unknown formats never trigger an update");
        assert!(is_older("2026.10.21", "2026.11.20.123456"), "nightly-style tags with extra parts");
    }
}
