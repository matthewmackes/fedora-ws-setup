//! W773/W774: YouTube through yt-dlp. No account, no API key. Search results and playback
//! plans look like any other item, so they share the player.

use crate::backend::PlayOpts;
use crate::model::*;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const BACKEND_ID: &str = "youtube";

/// Item ids for YouTube carry a prefix so they never collide with server ids.
pub fn item_id(video_id: &str) -> String {
    format!("yt:{video_id}")
}

pub fn video_id(item_id: &str) -> Option<&str> {
    item_id.strip_prefix("yt:").filter(|v| !v.is_empty())
}

pub fn thumbnail_url(video_id: &str) -> String {
    format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg")
}

/// Parse `yt-dlp ytsearchN:q --flat-playlist -J`.
pub fn parse_search(json: &str) -> Vec<Item> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v["entries"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    let id = e["id"].as_str().filter(|i| !i.is_empty())?;
                    let channel = e["channel"].as_str().or_else(|| e["uploader"].as_str()).unwrap_or("");
                    Some(Item {
                        id: item_id(id),
                        backend_id: BACKEND_ID.into(),
                        kind: ItemKind::YouTube,
                        title: e["title"].as_str().unwrap_or("Untitled").to_string(),
                        overview: channel.to_string(),
                        series_name: (!channel.is_empty()).then(|| channel.to_string()),
                        runtime_secs: e["duration"].as_f64().filter(|d| *d > 0.0).map(|d| d as u64),
                        has_primary: true,
                        ..Default::default()
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The `expire=<unix>` query value googlevideo URLs carry.
pub fn expiry_of(url: &str) -> Option<u64> {
    url.split(['?', '&']).find_map(|kv| kv.strip_prefix("expire=")).and_then(|v| v.parse().ok())
}

/// yt-dlp format selector. YouTube no longer offers muxed files, so this asks for a video-only
/// stream plus an audio-only stream (two URLs), preferring H.264 + AAC, capped by height.
pub fn format_selector(max_height: u32) -> String {
    let h = if max_height == 0 { 720 } else { max_height.min(1080) };
    format!("bv*[height<={h}][vcodec^=avc1]+ba[ext=m4a]/bv*[height<={h}]+ba/b[height<={h}]/b")
}

/// Stream URLs for one video. `audio` is `None` when YouTube served a single muxed file.
#[derive(Debug, Clone, PartialEq)]
pub struct Streams {
    pub video: String,
    pub audio: Option<String>,
}

/// `yt-dlp -g` prints one URL per selected format: video first, then audio.
pub fn parse_stream_urls(out: &str) -> Option<Streams> {
    let mut urls = out.lines().map(str::trim).filter(|l| l.starts_with("http"));
    let video = urls.next()?.to_string();
    Some(Streams { video, audio: urls.next().map(str::to_string) })
}

/// Resolved URLs are cached until shortly before they expire.
#[derive(Default)]
pub struct ResolveCache {
    map: parking_lot::Mutex<HashMap<(String, u32), (Streams, u64)>>,
}

/// Margin before expiry at which a cached URL is no longer reused.
const EXPIRY_MARGIN_SECS: u64 = 300;

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl ResolveCache {
    pub fn get(&self, video_id: &str, height: u32, now: u64) -> Option<Streams> {
        let map = self.map.lock();
        let (s, exp) = map.get(&(video_id.to_string(), height))?;
        (*exp > now + EXPIRY_MARGIN_SECS).then(|| s.clone())
    }

    pub fn put(&self, video_id: &str, height: u32, s: &Streams) {
        // The earlier of the two expiries wins. None in the URL: assume a short life, not forever.
        let exp = [expiry_of(&s.video), s.audio.as_deref().and_then(expiry_of)].into_iter().flatten().min().unwrap_or_else(|| now_secs() + 600);
        self.map.lock().insert((video_id.to_string(), height), (s.clone(), exp));
    }

    pub fn forget(&self, video_id: &str) {
        self.map.lock().retain(|(v, _), _| v != video_id);
    }
}

/// Why yt-dlp failed, in words a person can act on.
#[derive(Debug, PartialEq)]
pub enum Failure {
    NotInstalled,
    /// Extractor broke: update yt-dlp.
    NeedsUpdate,
    Unavailable,
    Other(String),
}

pub fn classify_failure(stderr: &str) -> Failure {
    let s = stderr.to_lowercase();
    if s.contains("video unavailable") || s.contains("private video") || s.contains("members-only") || s.contains("age-restricted") || s.contains("sign in to confirm") {
        Failure::Unavailable
    } else if s.contains("unable to extract") || s.contains("http error 403") || s.contains("nsig") || s.contains("please report this issue") || s.contains("signature extraction failed") {
        Failure::NeedsUpdate
    } else {
        Failure::Other(stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string())
    }
}

impl Failure {
    pub fn message(&self) -> String {
        match self {
            Failure::NotInstalled => "yt-dlp is not installed. Install it (sudo dnf install yt-dlp) to watch YouTube.".into(),
            Failure::NeedsUpdate => "YouTube changed and yt-dlp needs updating (yt-dlp -U, or reinstall it).".into(),
            Failure::Unavailable => "This video is unavailable (private, removed, or restricted).".into(),
            Failure::Other(m) => format!("YouTube failed: {m}"),
        }
    }
}

fn run(args: &[&str]) -> std::result::Result<String, Failure> {
    let out = mde_media_core::ytdlp::command().args(args).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound { Failure::NotInstalled } else { Failure::Other(e.to_string()) }
    })?;
    if !out.status.success() {
        return Err(classify_failure(&String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn search(query: &str, limit: usize) -> std::result::Result<Vec<Item>, Failure> {
    let q = format!("ytsearch{}:{}", limit.clamp(1, 30), query);
    // `--` stops a query like "--exec ..." from being read as an option.
    let out = run(&["--flat-playlist", "-J", "--no-warnings", "--", &q])?;
    Ok(parse_search(&out))
}

/// Resolve stream URLs for `video_id` no taller than `max_height`.
pub fn resolve(cache: &ResolveCache, video_id: &str, max_height: u32) -> std::result::Result<Streams, Failure> {
    if let Some(u) = cache.get(video_id, max_height, now_secs()) {
        return Ok(u);
    }
    let url = format!("https://www.youtube.com/watch?v={video_id}");
    let out = run(&["-f", &format_selector(max_height), "-g", "--no-warnings", "--no-playlist", "--", &url])?;
    let streams = parse_stream_urls(&out).ok_or_else(|| Failure::Other("yt-dlp returned no URL".into()))?;
    cache.put(video_id, max_height, &streams);
    Ok(streams)
}

/// A playback plan for the shared player.
pub fn plan(cache: &ResolveCache, item: &Item, opts: &PlayOpts, max_height: u32) -> Result<PlaybackPlan> {
    let id = video_id(&item.id).context("not a YouTube item")?;
    let _ = opts;
    let streams = resolve(cache, id, max_height).map_err(|f| anyhow::anyhow!(f.message()))?;
    Ok(PlaybackPlan {
        item_id: item.id.clone(),
        media_source_id: id.to_string(),
        method: PlayMethod::DirectPlay,
        url: streams.video,
        audio_url: streams.audio,
        container: None,
        play_session_id: String::new(),
        audio: vec![],
        subtitles: vec![],
        runtime_secs: item.runtime_secs,
        transcode_reasons: vec![],
    })
}

/// Installed version, e.g. "2026.10.21". Used by Settings → About and the update nudge.
pub fn version() -> Option<String> {
    run(&["--version"]).ok().map(|v| v.trim().to_string())
}

/// Release dates are the version (YYYY.MM.DD): older than ~90 days means "probably stale".
pub fn is_stale(version: &str, today_ymd: (i32, u32, u32), days: i64) -> bool {
    let p: Vec<i32> = version.split('.').filter_map(|x| x.parse().ok()).collect();
    let (Some(&y), Some(&m), Some(&d)) = (p.first(), p.get(1), p.get(2)) else { return false };
    let (Some(a), Some(b)) = (chrono::NaiveDate::from_ymd_opt(y, m as u32, d as u32), chrono::NaiveDate::from_ymd_opt(today_ymd.0, today_ymd.1, today_ymd.2)) else { return false };
    (b - a).num_days() > days
}

#[allow(dead_code)]
fn _unused(_: Duration, _: bool) -> Result<()> {
    bail!("unused")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &str = r#"{"entries":[
      {"id":"HOfdboHvshg","title":"\"Sintel\" Trailer","channel":"Blender","duration":53,"view_count":527954},
      {"id":"Xzah2XKD7AA","title":"Introducing Sintel","uploader":"arthurpizza","duration":82.5},
      {"id":"","title":"no id"},
      {"title":"also no id"},
      {"id":"live1","title":"Live now","channel":"X","duration":null}
    ]}"#;

    #[test]
    fn search_results_become_items() {
        let v = parse_search(SEARCH);
        assert_eq!(v.len(), 3, "entries without an id are dropped");
        assert_eq!((v[0].id.as_str(), v[0].kind, v[0].title.as_str()), ("yt:HOfdboHvshg", ItemKind::YouTube, "\"Sintel\" Trailer"));
        assert_eq!(v[0].runtime_secs, Some(53));
        assert_eq!(v[0].overview, "Blender");
        assert_eq!(v[1].series_name.as_deref(), Some("arthurpizza"), "falls back to uploader");
        assert_eq!(v[1].runtime_secs, Some(82));
        assert_eq!(v[2].runtime_secs, None, "live streams have no duration");
        assert!(parse_search("garbage").is_empty() && parse_search("{}").is_empty());
    }

    #[test]
    fn ids_round_trip_and_never_collide_with_server_ids() {
        assert_eq!(video_id(&item_id("abc")), Some("abc"));
        assert_eq!(video_id("fb16385248ad140d89c0853fcd73385b"), None);
        assert_eq!(video_id("yt:"), None);
        assert!(thumbnail_url("abc").ends_with("/abc/hqdefault.jpg"));
    }

    #[test]
    fn expiry_is_read_from_the_url() {
        assert_eq!(expiry_of("https://x.googlevideo.com/videoplayback?a=1&expire=1800000000&b=2"), Some(1_800_000_000));
        assert_eq!(expiry_of("https://x/y?noexpire=1"), None);
        assert_eq!(expiry_of("https://x/y?expire=abc"), None);
    }

    #[test]
    fn cache_reuses_until_five_minutes_before_expiry() {
        let c = ResolveCache::default();
        let st = |u: &str, a: Option<&str>| Streams { video: u.into(), audio: a.map(str::to_string) };
        c.put("v", 720, &st("https://h/p?expire=10000", Some("https://h/a?expire=20000")));
        assert!(c.get("v", 720, 9000).is_some(), "plenty of time left");
        assert!(c.get("v", 720, 9701).is_none(), "inside the 5-minute margin: resolve again");
        assert!(c.get("v", 480, 9000).is_none(), "a different quality is a different entry");
        assert!(c.get("other", 720, 9000).is_none());
        c.put("v", 720, &st("https://h/p?expire=10000", None));
        c.forget("v");
        assert!(c.get("v", 720, 0).is_none(), "forget drops every quality");
    }

    #[test]
    fn urls_without_an_expiry_get_a_short_life() {
        let c = ResolveCache::default();
        c.put("v", 720, &Streams { video: "https://h/p".into(), audio: None });
        assert!(c.get("v", 720, now_secs()).is_some());
        assert!(c.get("v", 720, now_secs() + 3600).is_none(), "not cached forever");
    }

    #[test]
    fn selector_asks_for_separate_video_and_audio_capped_by_height() {
        let s = format_selector(480);
        assert!(s.starts_with("bv*[height<=480][vcodec^=avc1]+ba[ext=m4a]"), "{s}");
        assert!(s.ends_with("/b"), "falls back to any single file");
        assert!(format_selector(0).contains("<=720"), "default cap");
        assert!(format_selector(4000).contains("<=1080"), "never above 1080 for a muxed stream");
    }

    #[test]
    fn stream_urls_are_parsed_video_first() {
        let two = "https://v.example/video?expire=1\nhttps://a.example/audio?expire=2\n";
        assert_eq!(parse_stream_urls(two), Some(Streams { video: "https://v.example/video?expire=1".into(), audio: Some("https://a.example/audio?expire=2".into()) }));
        assert_eq!(parse_stream_urls("https://one/muxed\n").unwrap().audio, None);
        assert_eq!(parse_stream_urls("WARNING: something\n"), None);
        assert_eq!(parse_stream_urls(""), None);
    }

    #[test]
    fn the_earlier_expiry_of_the_two_streams_governs_the_cache() {
        let c = ResolveCache::default();
        c.put("v", 720, &Streams { video: "https://v?expire=20000".into(), audio: Some("https://a?expire=10000".into()) });
        assert!(c.get("v", 720, 9000).is_some());
        assert!(c.get("v", 720, 9701).is_none(), "audio expires first, so the pair is stale");
    }

    #[test]
    fn failures_are_explained() {
        assert_eq!(classify_failure("ERROR: Video unavailable. This video is private"), Failure::Unavailable);
        assert_eq!(classify_failure("ERROR: [youtube] x: Sign in to confirm your age"), Failure::Unavailable);
        assert_eq!(classify_failure("ERROR: Unable to extract nsig function"), Failure::NeedsUpdate);
        assert_eq!(classify_failure("HTTP Error 403: Forbidden"), Failure::NeedsUpdate);
        assert!(matches!(classify_failure("weird\n\nlast line\n"), Failure::Other(m) if m == "last line"));
        assert!(Failure::NotInstalled.message().contains("dnf install yt-dlp"));
    }

    #[test]
    fn staleness_is_judged_from_the_version_date() {
        assert!(!is_stale("2026.10.21", (2026, 11, 28), 90));
        assert!(is_stale("2026.01.05", (2026, 11, 28), 90));
        assert!(!is_stale("not.a.version", (2026, 11, 28), 90), "unknown format is not flagged");
    }

    #[test]
    fn a_non_youtube_item_cannot_make_a_plan() {
        let it = Item { id: "serverid".into(), ..Default::default() };
        assert!(plan(&ResolveCache::default(), &it, &PlayOpts::default(), 720).is_err());
    }
}
