//! Channel avatars for the YouTube screen (W1218): one JPEG per channel under the Video cache dir.
//! Fetched from the public channel page (no cookies); refreshed only when the file is missing.

use anyhow::{bail, Context, Result};
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_BYTES: usize = 512 * 1024;

pub fn dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("avatars")
}

pub fn path_for(channel_id: &str) -> PathBuf {
    dir().join(format!("{channel_id}.jpg"))
}

/// Cached file when present and non-empty.
pub fn cached(channel_id: &str) -> Option<PathBuf> {
    let p = path_for(channel_id);
    (p.is_file() && std::fs::metadata(&p).ok().is_some_and(|m| m.len() > 0)).then_some(p)
}

/// First yt3 avatar URL from a channel page HTML dump (largest `=sNNN` size wins).
pub fn parse_avatar_url(html: &str) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    let mut rest = html;
    while let Some(i) = rest.find("https://yt3.") {
        let chunk = &rest[i..];
        let end = chunk.find('"').or_else(|| chunk.find('\\')).unwrap_or(chunk.len().min(300));
        let raw = &chunk[..end];
        if !(raw.contains("googleusercontent.com") || raw.contains("ggpht.com")) {
            rest = &chunk[1.min(chunk.len())..];
            continue;
        }
        let url = raw.replace("\\u0026", "&");
        let score = url
            .rsplit('=')
            .next()
            .and_then(|s| s.strip_prefix('s'))
            .and_then(|n| n.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok())
            .unwrap_or(0usize);
        if best.as_ref().map(|(s, _)| score >= *s).unwrap_or(true) {
            best = Some((score, url));
        }
        rest = &chunk[end.max(1)..];
    }
    best.map(|(_, u)| u)
}

fn fetch_html(channel_id: &str) -> Result<String> {
    let url = format!("https://www.youtube.com/channel/{channel_id}");
    let body = ureq::get(&url)
        .set("User-Agent", "Mozilla/5.0 (compatible; neighbourhood-video/1.0)")
        .set("Accept-Language", "en-US,en;q=0.8")
        .call()
        .with_context(|| format!("GET {url}"))?
        .into_string()
        .context("reading channel HTML")?;
    Ok(body)
}

fn download(url: &str, dest: &Path) -> Result<()> {
    let resp = ureq::get(url).set("User-Agent", "Mozilla/5.0 (compatible; neighbourhood-video/1.0)").call().with_context(|| format!("GET {url}"))?;
    let mut bytes = Vec::new();
    resp.into_reader().take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes).context("reading avatar bytes")?;
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        bail!("avatar response empty or too large");
    }
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = dest.with_extension("jpg.tmp");
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(tmp, dest)?;
    Ok(())
}

/// Ensure `channel_id` has a cached JPEG; no-op when already present. Returns the path when available.
pub fn ensure(channel_id: &str) -> Option<PathBuf> {
    if let Some(p) = cached(channel_id) {
        return Some(p);
    }
    if channel_id.is_empty() || !channel_id.starts_with("UC") {
        return None;
    }
    let html = fetch_html(channel_id).ok()?;
    let url = parse_avatar_url(&html)?;
    let dest = path_for(channel_id);
    download(&url, &dest).ok()?;
    cached(channel_id)
}

/// Fill missing avatars for a batch of channel ids (newest first callers should pass favourites first). Caps work per call.
pub fn ensure_many(ids: &[String], limit: usize) -> usize {
    let mut n = 0;
    for id in ids.iter().take(limit) {
        if cached(id).is_some() {
            continue;
        }
        if ensure(id).is_some() {
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_url_prefers_the_largest_yt3_thumb() {
        let html = r#"{"avatar":{"thumbnails":[
            {"url":"https://yt3.googleusercontent.com/a=s48","width":48},
            {"url":"https://yt3.googleusercontent.com/b=s176","width":176},
            {"url":"https://yt3.ggpht.com/c=s88","width":88}
        ]}}"#;
        assert_eq!(parse_avatar_url(html).as_deref(), Some("https://yt3.googleusercontent.com/b=s176"));
        assert!(parse_avatar_url("no images here").is_none());
    }
}
