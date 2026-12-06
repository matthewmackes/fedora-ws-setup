//! Cover art: server first, then CAA / Fanart / iTunes (hero) / YouTube fallbacks.

pub use mde_media_core::imaging::{
    accent_from_file, accent_from_samples, relative_luminance, scrim_contrast, ImageCache,
};

use anyhow::{bail, Result};
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

static MEM: Mutex<Option<HashMap<String, (Instant, Option<String>)>>> = Mutex::new(None);
const TTL: Duration = Duration::from_secs(86_400);

fn image_cache() -> ImageCache {
    ImageCache::shared("neighbourhood-music", "NeighbourhoodMusic/2026")
}

fn cache_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("neighbourhood-music")
        .join("web-art")
}

fn cache_key(artist: &str, album: &str) -> String {
    format!(
        "{}|{}",
        artist.trim().to_ascii_lowercase(),
        album.trim().to_ascii_lowercase()
    )
}

fn disk_path(key: &str) -> PathBuf {
    let safe: String = key
        .chars()
        .map(|c| if c.is_ascii() && c.is_alphanumeric() { c } else { '_' })
        .collect();
    cache_dir().join(format!("{safe}.url"))
}

fn mem_get(key: &str) -> Option<Option<String>> {
    let mut guard = MEM.lock();
    if guard.is_none() {
        *guard = Some(HashMap::new());
    }
    let map = guard.as_mut().unwrap();
    if let Some((at, val)) = map.get(key) {
        if at.elapsed() < TTL {
            return Some(val.clone());
        }
    }
    None
}

fn mem_set(key: &str, val: Option<String>) {
    let mut guard = MEM.lock();
    if guard.is_none() {
        *guard = Some(HashMap::new());
    }
    guard.as_mut().unwrap().insert(key.to_string(), (Instant::now(), val));
}

/// Resolve a web cover for shelves/lists — Cover Art Archive first (no iTunes burn).
pub fn resolve_cover(artist: &str, album: &str) -> Option<String> {
    let artist = artist.trim();
    let album = album.trim();
    if artist.is_empty() && album.is_empty() {
        return None;
    }
    let key = cache_key(artist, album);
    if let Some(hit) = mem_get(&key) {
        return hit;
    }
    let path = disk_path(&key);
    if let Ok(text) = fs::read_to_string(&path) {
        let url = text.trim().to_string();
        if url.is_empty() {
            mem_set(&key, None);
            return None;
        }
        mem_set(&key, Some(url.clone()));
        return Some(url);
    }

    let url = cover_art_archive(artist, album, 500);
    let _ = fs::create_dir_all(cache_dir());
    let _ = fs::write(&path, url.as_deref().unwrap_or(""));
    mem_set(&key, url.clone());
    url
}

/// Hero / Stage HD — iTunes 1200 when possible, then CAA 1200, then server.
pub fn hero_cover(artist: &str, album: &str, server_cover: Option<String>) -> Option<String> {
    let key = format!("hero|{}", cache_key(artist, album));
    if let Some(hit) = mem_get(&key) {
        return hit.or(server_cover);
    }
    let url = itunes_cover_hd(artist, album)
        .or_else(|| cover_art_archive(artist, album, 1200))
        .or_else(|| resolve_cover(artist, album));
    mem_set(&key, url.clone());
    url.or(server_cover)
}

fn fanart_api_key() -> Option<String> {
    std::env::var("FANART_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            crate::history::History::open()
                .ok()
                .and_then(|h| h.get_setting("fanart_api_key"))
                .filter(|s| !s.trim().is_empty())
        })
}

/// Fanart.tv artist thumb + background (optional API key).
pub fn fanart_for_mbid(mbid: &str) -> Option<(Option<String>, Option<String>)> {
    let key = fanart_api_key()?;
    let url = format!("https://webservice.fanart.tv/v3/music/{mbid}?api_key={key}");
    let resp = ureq::get(&url)
        .set("User-Agent", "NeighbourhoodMusic/2026")
        .timeout(Duration::from_secs(6))
        .call()
        .ok()?;
    let v: Value = resp.into_json().ok()?;
    let thumb = v
        .pointer("/artistthumb/0/url")
        .and_then(|u| u.as_str())
        .map(str::to_string)
        .or_else(|| {
            v.pointer("/artistthumb/0/url")
                .and_then(|u| u.as_str())
                .map(str::to_string)
        });
    let bg = v
        .pointer("/artistbackground/0/url")
        .and_then(|u| u.as_str())
        .map(str::to_string)
        .or_else(|| {
            v.pointer("/musicbanner/0/url")
                .and_then(|u| u.as_str())
                .map(str::to_string)
        });
    if thumb.is_none() && bg.is_none() {
        return None;
    }
    Some((thumb, bg))
}

fn itunes_cover_hd(artist: &str, album: &str) -> Option<String> {
    let term = if album.is_empty() {
        artist.to_string()
    } else if artist.is_empty() {
        album.to_string()
    } else {
        format!("{artist} {album}")
    };
    let url = format!(
        "https://itunes.apple.com/search?term={}&entity=album&limit=5",
        urlencoding::encode(&term)
    );
    let resp = ureq::get(&url)
        .set("User-Agent", "NeighbourhoodMusic/2026 (MDE)")
        .timeout(Duration::from_secs(4))
        .call()
        .ok()?;
    let v: Value = resp.into_json().ok()?;
    let results = v.get("results")?.as_array()?;
    let album_lc = album.to_ascii_lowercase();
    let artist_lc = artist.to_ascii_lowercase();
    let best = results
        .iter()
        .find(|r| {
            let an = r
                .get("collectionName")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let ar = r
                .get("artistName")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            (!album_lc.is_empty() && an.contains(&album_lc))
                || (!artist_lc.is_empty() && ar.contains(&artist_lc))
        })
        .or_else(|| results.first())?;
    let art = best.get("artworkUrl100")?.as_str()?;
    Some(
        art.replace("100x100bb", "1200x1200bb")
            .replace("100x100", "1200x1200"),
    )
}

fn cover_art_archive(artist: &str, album: &str, size: u32) -> Option<String> {
    let query = if artist.is_empty() {
        album.to_string()
    } else if album.is_empty() {
        format!("artist:{artist}")
    } else {
        format!("{album} AND artist:{artist}")
    };
    let url = format!(
        "https://musicbrainz.org/ws/2/release/?query={}&fmt=json&limit=1",
        urlencoding::encode(&query)
    );
    let resp = ureq::get(&url)
        .set("User-Agent", "NeighbourhoodMusic/2026 (MDE; https://localhost)")
        .timeout(Duration::from_secs(5))
        .call()
        .ok()?;
    let v: Value = resp.into_json().ok()?;
    let mbid = v.pointer("/releases/0/id").and_then(|x| x.as_str())?;
    let caa = format!("https://coverartarchive.org/release/{mbid}/front-{size}");
    match ureq::head(&caa)
        .set("User-Agent", "NeighbourhoodMusic/2026")
        .timeout(Duration::from_secs(4))
        .call()
    {
        Ok(r) if (200..400).contains(&r.status()) => Some(caa),
        _ => Some(format!("https://coverartarchive.org/release/{mbid}/front")),
    }
}

/// Stable identity for a cover. Subsonic puts a fresh salt and token on every
pub fn accent_css(r: u8, g: u8, b: u8) -> String {
    format!(
        "window.nm-window .nm-player {{ border-top: 2px solid rgb({r},{g},{b}); }}\n\
         window.nm-window .nm-stage {{ background-image: linear-gradient(180deg, rgba({r},{g},{b},0.28), rgba(8,10,14,0.15)); }}\n\
         window.nm-window .nm-album-bleed, window.nm-window .nm-performer-panel {{ box-shadow: inset 0 0 0 1px rgba({r},{g},{b},0.55); }}\n"
    )
}

/// Return a local path only if the image was already downloaded.
pub fn cached_image_path(url: &str) -> Option<PathBuf> {
    image_cache().cached(url)
}

/// Download remote artwork bytes (web CDN or server) into the web-art cache as a local file.
pub fn fetch_image_file(url: &str) -> Result<PathBuf> {
    image_cache().fetch(url)
}

/// Smaller Subsonic cover for list rows. The cache key ignores `size` and auth.
pub fn thumbnail_request_url(url: &str) -> String {
    if url.contains("getCoverArt") && !url.contains("size=") {
        format!("{url}&size=240")
    } else {
        url.to_string()
    }
}

/// Server art first; web (CAA) only when missing.
pub fn prefer_web_cover(artist: &str, album: &str, server_cover: Option<String>) -> Option<String> {
    if server_cover
        .as_ref()
        .is_some_and(|u| u.contains("://"))
    {
        return server_cover;
    }
    resolve_cover(artist, album).or(server_cover)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_css_targets_player_and_stage() {
        let css = accent_css(180, 30, 40);
        assert!(css.contains("nm-player"));
        assert!(css.contains("nm-stage"));
    }
}
