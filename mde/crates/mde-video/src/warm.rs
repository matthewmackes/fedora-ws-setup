//! Warming a live channel before it is tuned (EPIC-CACHE C1). A channel starts fast when its playlist is already known to the
//! service and the connection to its servers is open, so the channels next to the one on are fetched in the background:
//! the master playlist, then the first variant playlist. Nothing is stored and nothing is played; the work is small and bounded.

use std::collections::HashMap;
use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A channel warmed this recently is left alone.
const AGAIN_AFTER: Duration = Duration::from_secs(90);
const MAX_PLAYLIST: u64 = 256 * 1024;

static RECENT: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

/// True (and noted) when this address has not been warmed lately.
pub fn due(url: &str) -> bool {
    let Ok(mut g) = RECENT.lock() else { return false };
    let map = g.get_or_insert_with(HashMap::new);
    map.retain(|_, t| t.elapsed() < AGAIN_AFTER);
    if map.contains_key(url) {
        return false;
    }
    map.insert(url.to_string(), Instant::now());
    true
}

/// The first non-comment line of a playlist, made absolute against the playlist's own address.
pub fn first_entry(base: &str, playlist: &str) -> Option<String> {
    let line = playlist.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#'))?;
    Some(absolute(base, line))
}

fn absolute(base: &str, link: &str) -> String {
    if link.starts_with("http://") || link.starts_with("https://") {
        return link.to_string();
    }
    let origin_end = base.find("://").map(|i| i + 3).and_then(|s| base[s..].find('/').map(|e| s + e)).unwrap_or(base.len());
    if link.starts_with('/') {
        return format!("{}{link}", &base[..origin_end]);
    }
    let dir_end = base.split('?').next().unwrap_or(base).rfind('/').map(|i| i + 1).unwrap_or(base.len());
    format!("{}{link}", &base[..dir_end])
}

fn fetch(http: &ureq::Agent, url: &str) -> Option<String> {
    let mut text = String::new();
    http.get(url).call().ok()?.into_reader().take(MAX_PLAYLIST).read_to_string(&mut text).ok()?;
    Some(text)
}

/// Fetch the playlist and its first variant (blocking: call it from a worker thread).
pub fn prefetch(url: &str) {
    let http = ureq::AgentBuilder::new().timeout(Duration::from_secs(8)).user_agent("MDELeanback/2026 (channel warm-up)").build();
    let Some(master) = fetch(&http, url) else { return };
    if let Some(variant) = first_entry(url, &master).filter(|v| v.contains(".m3u8") || master.contains("#EXT-X-STREAM-INF")) {
        let _ = fetch(&http, &variant);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_entry_is_made_absolute_three_ways() {
        let pl = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\n\nhigh/index.m3u8?x=1\n";
        assert_eq!(first_entry("https://a.example/live/m.m3u8?sid=9", pl).as_deref(), Some("https://a.example/live/high/index.m3u8?x=1"));
        assert_eq!(first_entry("https://a.example/live/m.m3u8", "#x\n/v/a.m3u8").as_deref(), Some("https://a.example/v/a.m3u8"));
        assert_eq!(first_entry("https://a.example/m.m3u8", "https://cdn/b.m3u8").as_deref(), Some("https://cdn/b.m3u8"));
        assert_eq!(first_entry("https://a/m", "#only comments"), None);
    }

    #[test]
    fn a_channel_is_warmed_once_in_a_while() {
        assert!(due("https://warm.test/one"));
        assert!(!due("https://warm.test/one"));
        assert!(due("https://warm.test/two"));
    }
}
