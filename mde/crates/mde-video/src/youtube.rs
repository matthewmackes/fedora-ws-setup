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

/// "1.1K watching" style label for a live viewer count.
pub fn watching_label(n: u64) -> String {
    match n {
        0 => "live now".into(),
        1..=999 => format!("{n} watching"),
        1000..=999_999 => format!("{:.1}K watching", n as f64 / 1000.0).replace(".0K", "K"),
        _ => format!("{:.1}M watching", n as f64 / 1_000_000.0).replace(".0M", "M"),
    }
}

/// Parse a flat listing, keeping only streams that are live right now.
pub fn parse_live(json: &str) -> Vec<Item> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v["entries"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|e| e["live_status"].as_str() == Some("is_live"))
                .filter_map(|e| {
                    let id = e["id"].as_str().filter(|i| !i.is_empty())?;
                    let channel = e["channel"].as_str().or_else(|| e["uploader"].as_str()).unwrap_or("");
                    let watching = watching_label(e["concurrent_view_count"].as_u64().unwrap_or(0));
                    Some(Item {
                        id: item_id(id),
                        backend_id: BACKEND_ID.into(),
                        kind: ItemKind::YouTube,
                        title: e["title"].as_str().unwrap_or("Untitled").to_string(),
                        overview: format!("{channel} · {watching}"),
                        series_name: (!channel.is_empty()).then(|| channel.to_string()),
                        runtime_secs: None,
                        has_primary: true,
                        live: true,
                        ..Default::default()
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Streams that are live right now for `query` (YouTube's "Live" filter).
pub fn live_now(query: &str, limit: usize) -> std::result::Result<Vec<Item>, Failure> {
    let url = format!("https://www.youtube.com/results?search_query={}&sp=EgJAAQ%253D%253D", urlencoding::encode(query));
    let end = limit.clamp(1, 30).to_string();
    let out = run(&["--flat-playlist", "-J", "--no-warnings", "--playlist-end", &end, "--", &url])?;
    Ok(parse_live(&out))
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

/// Stream URLs for one video. `audio` is `None` when YouTube served a single muxed file.
#[derive(Debug, Clone, PartialEq)]
pub struct Streams {
    pub video: String,
    pub audio: Option<String>,
}

/// Everything resolved for one video under one policy.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub info: VideoInfo,
    pub choice: Choice,
}

/// Resolved URLs are cached until shortly before they expire.
#[derive(Default)]
pub struct ResolveCache {
    map: parking_lot::Mutex<HashMap<(String, u64), (Resolved, u64)>>,
}

/// Margin before expiry at which a cached URL is no longer reused.
const EXPIRY_MARGIN_SECS: u64 = 300;

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Two policies that would choose differently must not share a cache entry.
pub fn policy_key(p: &HwPolicy) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.allow.hash(&mut h);
    p.user_cap.hash(&mut h);
    h.finish()
}

impl ResolveCache {
    pub fn get(&self, video_id: &str, key: u64, now: u64) -> Option<Resolved> {
        let map = self.map.lock();
        let (r, exp) = map.get(&(video_id.to_string(), key))?;
        (*exp > now + EXPIRY_MARGIN_SECS).then(|| r.clone())
    }

    pub fn put(&self, video_id: &str, key: u64, r: &Resolved) {
        // The earliest expiry among the chosen URLs governs. None in any URL: a short life, not forever.
        let s = &r.choice.streams;
        let exp = [expiry_of(&s.video), s.audio.as_deref().and_then(expiry_of)].into_iter().flatten().min().unwrap_or_else(|| now_secs() + 600);
        self.map.lock().insert((video_id.to_string(), key), (r.clone(), exp));
    }

    pub fn forget(&self, video_id: &str) {
        self.map.lock().retain(|(v, _), _| v != video_id);
    }

    /// Drop everything (after a yt-dlp update, old results may be stale).
    pub fn forget_all(&self) {
        self.map.lock().clear();
    }
}

/// Why yt-dlp failed, in words a person can act on.
#[derive(Debug, Clone, PartialEq)]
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

/// Why a video could not be resolved.
#[derive(Debug, Clone, PartialEq)]
pub enum ResolveError {
    Failed(Failure),
    Skipped(Skip),
}

impl ResolveError {
    pub fn message(&self) -> String {
        match self {
            ResolveError::Failed(f) => f.message(),
            ResolveError::Skipped(s) => s.message().to_string(),
        }
    }
}

/// Resolve a video under `policy` (cached).
pub fn resolve(cache: &ResolveCache, video_id: &str, policy: &HwPolicy) -> std::result::Result<Resolved, ResolveError> {
    let key = policy_key(policy);
    if let Some(r) = cache.get(video_id, key, now_secs()) {
        return Ok(r);
    }
    let info = fetch_info(video_id).map_err(ResolveError::Failed)?;
    let choice = choose(&info.formats, policy, info.is_live).map_err(ResolveError::Skipped)?;
    let r = Resolved { info, choice };
    cache.put(video_id, key, &r);
    Ok(r)
}

/// Captions as selectable subtitle tracks. Uploaded ones come first and are flagged default, so they
/// win over a machine-generated caption in the same language.
pub fn captions_as_tracks(captions: &[Caption]) -> Vec<SubTrack> {
    let mut sorted: Vec<&Caption> = captions.iter().collect();
    sorted.sort_by_key(|c| c.auto);
    sorted
        .iter()
        .enumerate()
        .map(|(i, c)| SubTrack {
            index: i as i32,
            language: Some(c.lang.split('-').next().unwrap_or(&c.lang).to_string()),
            title: if c.auto { format!("{} (auto-generated)", c.name) } else { c.name.clone() },
            codec: "vtt".into(),
            default: !c.auto,
            forced: false,
            is_text: true,
            external_url: Some(c.url.clone()),
        })
        .collect()
}

/// A playback plan for the shared player.
pub fn plan(cache: &ResolveCache, item: &Item, opts: &PlayOpts, policy: &HwPolicy) -> Result<PlaybackPlan> {
    let id = video_id(&item.id).context("not a YouTube item")?;
    let _ = opts;
    let r = resolve(cache, id, policy).map_err(|e| anyhow::anyhow!(e.message()))?;
    Ok(PlaybackPlan {
        item_id: item.id.clone(),
        media_source_id: id.to_string(),
        method: PlayMethod::DirectPlay,
        url: r.choice.streams.video.clone(),
        audio_url: r.choice.streams.audio.clone(),
        container: if r.info.is_live { Some("hls".into()) } else { None },
        play_session_id: String::new(),
        audio: vec![],
        subtitles: captions_as_tracks(&r.info.captions),
        runtime_secs: r.info.duration_secs.or(item.runtime_secs),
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


// ------------------------------------------------------------ format choice ---

use crate::profile::Capabilities;

/// One entry of yt-dlp's `formats` array (the parts we choose on).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Fmt {
    pub id: String,
    pub url: String,
    /// `none` in yt-dlp's JSON becomes `None`.
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub height: u32,
    pub fps: f32,
    /// "SDR", "HDR10", "HLG", ... (absent on audio-only formats).
    pub dynamic_range: Option<String>,
    pub abr: f32,
    pub tbr: f32,
    pub protocol: String,
    /// HLS master playlist that lists every rendition (live streams).
    pub manifest_url: Option<String>,
    /// The audio language yt-dlp reports ("en", "en-US", "es"), when a video has several audio tracks.
    pub language: Option<String>,
}

impl Fmt {
    fn has_video(&self) -> bool {
        self.vcodec.is_some()
    }
    fn has_audio(&self) -> bool {
        self.acodec.is_some()
    }
    fn is_sdr(&self) -> bool {
        self.dynamic_range.as_deref().map_or(true, |d| d.eq_ignore_ascii_case("SDR"))
    }
    /// Normalised codec family: "h264", "vp9", "av1", "hevc".
    fn family(&self) -> Option<&'static str> {
        let c = self.vcodec.as_deref()?.to_ascii_lowercase();
        Some(if c.starts_with("avc1") || c.starts_with("h264") {
            "h264"
        } else if c.starts_with("vp09") || c.starts_with("vp9") || c.starts_with("vp8") && false {
            "vp9"
        } else if c.starts_with("av01") || c.starts_with("av1") {
            "av1"
        } else if c.starts_with("hvc1") || c.starts_with("hev1") || c.starts_with("hevc") {
            "hevc"
        } else {
            return None;
        })
    }
}

fn some_codec(v: &Value) -> Option<String> {
    v.as_str().filter(|c| !c.is_empty() && *c != "none").map(str::to_string)
}

pub fn parse_formats(info: &Value) -> Vec<Fmt> {
    info["formats"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    let url = f["url"].as_str().filter(|u| u.starts_with("http"))?.to_string();
                    Some(Fmt {
                        id: f["format_id"].as_str().unwrap_or("").to_string(),
                        url,
                        vcodec: some_codec(&f["vcodec"]),
                        acodec: some_codec(&f["acodec"]),
                        height: f["height"].as_u64().unwrap_or(0) as u32,
                        fps: f["fps"].as_f64().unwrap_or(0.0) as f32,
                        dynamic_range: f["dynamic_range"].as_str().map(str::to_string),
                        abr: f["abr"].as_f64().unwrap_or(0.0) as f32,
                        tbr: f["tbr"].as_f64().unwrap_or(0.0) as f32,
                        protocol: f["protocol"].as_str().unwrap_or("").to_string(),
                        manifest_url: f["manifest_url"].as_str().filter(|u| u.starts_with("http")).map(str::to_string),
                        language: f["language"].as_str().filter(|l| !l.is_empty()).map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What this machine can decode well, and how tall.
#[derive(Debug, Clone, PartialEq)]
pub struct HwPolicy {
    /// Codec families to consider, with the tallest resolution worth asking for.
    pub allow: Vec<(&'static str, u32)>,
    /// The user's own cap (0 = none).
    pub user_cap: u32,
}

impl HwPolicy {
    /// From the probed decoders. Hardware decoders get 4K; software H.264 stays at 1080p so a laptop
    /// does not stutter; software VP9/AV1/HEVC are not offered at all.
    pub fn from_caps(caps: &Capabilities, user_cap: u32) -> HwPolicy {
        let mut allow: Vec<(&'static str, u32)> = Vec::new();
        for (name, fam) in [("vp9", "vp9"), ("hevc", "hevc"), ("av1", "av1")] {
            if caps.video_hw.contains(name) {
                allow.push((fam, 2160));
            }
        }
        // YouTube's H.264 tops out at 1080p, hardware or not.
        if caps.video.contains("h264") {
            allow.push(("h264", 1080));
        }
        if allow.is_empty() {
            allow.push(("h264", 720));
        }
        HwPolicy { allow, user_cap }
    }

    fn ceiling(&self, family: &str) -> Option<u32> {
        let c = self.allow.iter().find(|(f, _)| *f == family)?.1;
        Some(if self.user_cap > 0 { c.min(self.user_cap) } else { c })
    }
}

/// Why a video cannot be played with the current policy.
#[derive(Debug, Clone, PartialEq)]
pub enum Skip {
    /// Only HDR versions exist and the player is SDR-only.
    HdrOnly,
    /// No stream this machine is willing to decode.
    NoPlayableVideo,
    NoFormats,
}

impl Skip {
    pub fn message(&self) -> &'static str {
        match self {
            Skip::HdrOnly => "This video is HDR only, and the player shows SDR, so it was skipped.",
            Skip::NoPlayableVideo => "This video has no stream this computer can decode well.",
            Skip::NoFormats => "YouTube returned no playable streams for this video.",
        }
    }
}

/// What was chosen, for the stats overlay and tests.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub streams: Streams,
    pub video_id: String,
    pub audio_id: Option<String>,
    pub height: u32,
    pub family: String,
}

fn better_audio(a: &Fmt, b: &Fmt) -> bool {
    // English first (a video with several audio tracks, or an auto-dub, must never pick another language by accident),
    // then AAC (mp4a): smaller, and every decoder has it; then by bitrate.
    let english = |f: &Fmt| f.language.as_deref().is_some_and(|l| l.eq_ignore_ascii_case("en") || l.to_ascii_lowercase().starts_with("en-"));
    let aac = |f: &Fmt| f.acodec.as_deref().is_some_and(|c| c.starts_with("mp4a"));
    (english(a), aac(a), a.abr as i64) > (english(b), aac(b), b.abr as i64)
}

/// Pure choice of streams. `live` picks a muxed HLS stream instead.
pub fn choose(formats: &[Fmt], policy: &HwPolicy, live: bool) -> std::result::Result<Choice, Skip> {
    if formats.is_empty() {
        return Err(Skip::NoFormats);
    }
    if live {
        // Live streams arrive as muxed HLS: the tallest one the policy allows.
        let ceil = policy.allow.iter().map(|(f, c)| policy.ceiling(f).unwrap_or(*c)).max().unwrap_or(1080).min(1080);
        let hls = |f: &&Fmt| f.protocol.starts_with("m3u8") && f.is_sdr() && f.height <= ceil;
        // A muxed rendition if there is one...
        if let Some(f) = formats.iter().filter(|f| f.has_video() && f.has_audio()).filter(hls).max_by_key(|f| (f.height, f.tbr as i64)) {
            return Ok(Choice { streams: Streams { video: f.url.clone(), audio: None }, video_id: f.id.clone(), audio_id: None, height: f.height, family: f.family().unwrap_or("h264").into() });
        }
        // ...otherwise YouTube serves video and audio renditions apart. Two live sources would drift, so hand
        // the player the master manifest: one URL, and the HLS demuxer pairs the renditions and adapts.
        let best = formats.iter().filter(|f| f.has_video()).filter(hls).filter(|f| f.family() == Some("h264")).max_by_key(|f| (f.height, f.tbr as i64));
        return match (best, formats.iter().find_map(|f| f.manifest_url.clone())) {
            (Some(b), Some(m)) => Ok(Choice { streams: Streams { video: m, audio: None }, video_id: b.id.clone(), audio_id: None, height: b.height, family: "h264".into() }),
            _ => Err(Skip::NoPlayableVideo),
        };
    }

    let videos: Vec<&Fmt> = formats.iter().filter(|f| f.has_video() && !f.has_audio() && f.protocol.starts_with("http")).collect();
    let muxed: Vec<&Fmt> = formats.iter().filter(|f| f.has_video() && f.has_audio() && f.protocol.starts_with("http")).collect();
    let any_video = !videos.is_empty() || !muxed.is_empty();
    // Candidates: an allowed codec, within its ceiling, SDR.
    let ok_fmt = |f: &Fmt| f.family().and_then(|fam| policy.ceiling(fam)).is_some_and(|c| f.height <= c) && f.is_sdr();
    let best_video = videos.iter().copied().filter(|f| ok_fmt(f)).max_by_key(|f| {
        // Tallest first. At equal height prefer H.264 (cheapest to decode), then frame rate, then bitrate.
        (f.height, (f.family() == Some("h264")) as u8, f.fps as i64, f.tbr as i64)
    });
    match best_video {
        Some(v) => {
            let audio = formats.iter().filter(|f| f.has_audio() && !f.has_video() && f.protocol.starts_with("http")).fold(None::<&Fmt>, |best, f| match best {
                Some(b) if !better_audio(f, b) => Some(b),
                _ => Some(f),
            });
            Ok(Choice {
                streams: Streams { video: v.url.clone(), audio: audio.map(|a| a.url.clone()) },
                video_id: v.id.clone(),
                audio_id: audio.map(|a| a.id.clone()),
                height: v.height,
                family: v.family().unwrap_or("").into(),
            })
        }
        None => {
            // A muxed file is a fine fallback when nothing separate fits.
            if let Some(m) = muxed.iter().copied().filter(|f| ok_fmt(f)).max_by_key(|f| f.height) {
                return Ok(Choice { streams: Streams { video: m.url.clone(), audio: None }, video_id: m.id.clone(), audio_id: None, height: m.height, family: m.family().unwrap_or("").into() });
            }
            // Nothing fits. Say why: HDR-only is a deliberate skip, anything else is a decoder limit.
            let any_sdr_allowed = videos.iter().chain(muxed.iter()).any(|f| f.family().and_then(|fam| policy.ceiling(fam)).is_some_and(|c| f.height <= c));
            let only_hdr_blocks = videos.iter().chain(muxed.iter()).filter(|f| f.family().and_then(|fam| policy.ceiling(fam)).is_some_and(|c| f.height <= c)).all(|f| !f.is_sdr());
            if any_video && any_sdr_allowed && only_hdr_blocks {
                Err(Skip::HdrOnly)
            } else {
                Err(Skip::NoPlayableVideo)
            }
        }
    }
}

/// A caption track.
#[derive(Debug, Clone, PartialEq)]
pub struct Caption {
    pub lang: String,
    pub name: String,
    /// WebVTT URL.
    pub url: String,
    /// Machine-generated.
    pub auto: bool,
}

/// What `yt-dlp -J` tells us about one video.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VideoInfo {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration_secs: Option<u64>,
    pub is_live: bool,
    pub formats: Vec<Fmt>,
    pub captions: Vec<Caption>,
}

pub fn parse_info(json: &str) -> Option<VideoInfo> {
    let v: Value = serde_json::from_str(json).ok()?;
    v["id"].as_str()?;
    let mut captions = Vec::new();
    for (key, auto) in [("subtitles", false), ("automatic_captions", true)] {
        if let Some(map) = v[key].as_object() {
            for (lang, tracks) in map {
                // Auto-captions come in ~150 machine translations; keep only the original-language one.
                if auto && !lang.ends_with("-orig") && v["language"].as_str() != Some(lang.as_str()) {
                    continue;
                }
                // Prefer the WebVTT rendition of each track.
                let t = tracks.as_array().and_then(|a| a.iter().find(|t| t["ext"] == "vtt").or_else(|| a.first()));
                if let Some(t) = t {
                    if let Some(url) = t["url"].as_str().filter(|u| u.starts_with("http")) {
                        captions.push(Caption { lang: lang.clone(), name: t["name"].as_str().unwrap_or(lang).to_string(), url: url.to_string(), auto });
                    }
                }
            }
        }
    }
    Some(VideoInfo {
        id: v["id"].as_str()?.to_string(),
        title: v["title"].as_str().unwrap_or("").to_string(),
        channel: v["channel"].as_str().or_else(|| v["uploader"].as_str()).unwrap_or("").to_string(),
        duration_secs: v["duration"].as_f64().filter(|d| *d > 0.0).map(|d| d as u64),
        is_live: v["is_live"].as_bool().unwrap_or(false) || v["live_status"].as_str() == Some("is_live"),
        formats: parse_formats(&v),
        captions,
    })
}

/// Pick the caption to show: the user's language (uploaded before auto), else none.
pub fn pick_caption<'a>(captions: &'a [Caption], lang: &str) -> Option<&'a Caption> {
    let want = |c: &&Caption| crate::subs::lang_matches(Some(c.lang.split('-').next().unwrap_or(&c.lang)), lang);
    captions.iter().filter(want).find(|c| !c.auto).or_else(|| captions.iter().filter(want).find(|c| c.auto))
}

/// Full extraction for one video: formats, captions, live status.
pub fn fetch_info(video_id: &str) -> std::result::Result<VideoInfo, Failure> {
    let url = format!("https://www.youtube.com/watch?v={video_id}");
    let out = run(&["-J", "--no-playlist", "--no-warnings", "--", &url])?;
    parse_info(&out).ok_or_else(|| Failure::Other("yt-dlp returned unreadable video information".into()))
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
    fn search_results_become_items_and_live_listing_keeps_only_streams_that_are_live_now() {
        // Merged from `search_results_become_items` and `live_listing_keeps_only_streams_that_are_live_now`; each runs in its own closure.
        (|| {
        let v = parse_search(SEARCH);
        assert_eq!(v.len(), 3, "entries without an id are dropped");
        assert_eq!((v[0].id.as_str(), v[0].kind, v[0].title.as_str()), ("yt:HOfdboHvshg", ItemKind::YouTube, "\"Sintel\" Trailer"));
        assert_eq!(v[0].runtime_secs, Some(53));
        assert_eq!(v[0].overview, "Blender");
        assert_eq!(v[1].series_name.as_deref(), Some("arthurpizza"), "falls back to uploader");
        assert_eq!(v[1].runtime_secs, Some(82));
        assert_eq!(v[2].runtime_secs, None, "live streams have no duration");
        assert!(parse_search("garbage").is_empty() && parse_search("{}").is_empty());
    })();
        (|| {
        let j = r#"{"entries":[
          {"id":"L1","title":"LIVE: News","live_status":"is_live","channel":"NBC News","concurrent_view_count":1098},
          {"id":"U1","title":"Upcoming premiere","live_status":"is_upcoming","channel":"X"},
          {"id":"V1","title":"An old recording","live_status":"not_live","channel":"X","duration":60},
          {"id":"L2","title":"Quiet stream","live_status":"is_live","uploader":"Someone"},
          {"title":"no id","live_status":"is_live"}]}"#;
        let v = parse_live(j);
        assert_eq!(v.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), vec!["yt:L1", "yt:L2"]);
        assert!(v.iter().all(|i| i.live && i.kind == ItemKind::YouTube && i.runtime_secs.is_none()));
        assert_eq!(v[0].overview, "NBC News · 1.1K watching");
        assert_eq!(v[1].overview, "Someone · live now", "no viewer count reported");
        assert!(parse_live("junk").is_empty() && parse_live("{}").is_empty());
    })();
    }

    #[test]
    fn viewer_counts_read_naturally_and_ids_round_trip_and_never_collide_with_server_ids() {
        // Merged from `viewer_counts_read_naturally` and `ids_round_trip_and_never_collide_with_server_ids`; each runs in its own closure.
        (|| {
        assert_eq!(watching_label(0), "live now");
        assert_eq!(watching_label(14), "14 watching");
        assert_eq!(watching_label(1098), "1.1K watching");
        assert_eq!(watching_label(2000), "2K watching");
        assert_eq!(watching_label(1_250_000), "1.2M watching");
    })();
        (|| {
        assert_eq!(video_id(&item_id("abc")), Some("abc"));
        assert_eq!(video_id("fb16385248ad140d89c0853fcd73385b"), None);
        assert_eq!(video_id("yt:"), None);
        assert!(thumbnail_url("abc").ends_with("/abc/hqdefault.jpg"));
    })();
    }

    #[test]
    fn expiry_is_read_from_the_url() {
        assert_eq!(expiry_of("https://x.googlevideo.com/videoplayback?a=1&expire=1800000000&b=2"), Some(1_800_000_000));
        assert_eq!(expiry_of("https://x/y?noexpire=1"), None);
        assert_eq!(expiry_of("https://x/y?expire=abc"), None);
    }

    fn fmt(id: &str, v: Option<&str>, a: Option<&str>, h: u32, dr: Option<&str>, abr: f32) -> Fmt {
        Fmt { id: id.into(), url: format!("https://gv.example/{id}?expire=9000000000"), vcodec: v.map(str::to_string), acodec: a.map(str::to_string), height: h, fps: 30.0, dynamic_range: dr.map(str::to_string), abr, tbr: h as f32, protocol: "https".into(), manifest_url: None, language: None }
    }

    #[test]
    fn a_video_with_several_audio_tracks_gets_the_english_one_even_when_another_is_bigger() {
        let mut es = fmt("es", None, Some("mp4a.40.2"), 0, None, 256.0);
        es.language = Some("es-US".into());
        let mut en = fmt("en", None, Some("opus"), 0, None, 128.0);
        en.language = Some("en-US".into());
        let mut orig = fmt("orig", None, Some("mp4a.40.2"), 0, None, 192.0);
        orig.language = None;
        assert!(better_audio(&en, &es) && !better_audio(&es, &en), "English beats a higher-bitrate Spanish track");
        assert!(better_audio(&en, &orig), "a tagged English track beats an untagged one");
        let mut en2 = fmt("en2", None, Some("mp4a.40.2"), 0, None, 96.0);
        en2.language = Some("en".into());
        assert!(better_audio(&en2, &en), "among English tracks AAC then bitrate still decide");
    }

    /// A table shaped like a real YouTube video: separate streams, H.264 to 1080p, VP9 to 4K, an HDR 4K, audio.
    fn table() -> Vec<Fmt> {
        vec![
            fmt("160", Some("avc1.4d400c"), None, 144, Some("SDR"), 0.0),
            fmt("137", Some("avc1.640028"), None, 1080, Some("SDR"), 0.0),
            fmt("248", Some("vp09.00.40.08"), None, 1080, Some("SDR"), 0.0),
            fmt("271", Some("vp09.00.50.08"), None, 1440, Some("SDR"), 0.0),
            fmt("313", Some("vp09.00.51.08"), None, 2160, Some("SDR"), 0.0),
            fmt("337", Some("vp09.02.51.10"), None, 2160, Some("HDR10"), 0.0),
            fmt("401", Some("av01.0.12M.08"), None, 2160, Some("SDR"), 0.0),
            fmt("139", None, Some("mp4a.40.5"), 0, None, 49.0),
            fmt("140", None, Some("mp4a.40.2"), 0, None, 130.0),
            fmt("251", None, Some("opus"), 0, None, 135.0),
        ]
    }

    fn caps(names: &[&str]) -> Capabilities {
        Capabilities::from_factories(names)
    }

    #[test]
    fn hardware_vp9_gets_4k_and_av1_in_software_is_never_chosen_and_software_only_machines_stay_on_1080p_h264() {
        // Merged from `hardware_vp9_gets_4k_and_av1_in_software_is_never_chosen` and `software_only_machines_stay_on_1080p_h264`; each runs in its own closure.
        (|| {
        // This seat: VA decode for H.264, HEVC, VP9; AV1 only in software.
        let c = caps(&["vah264dec", "vah265dec", "vavp9dec", "dav1d", "avdec_aac"]);
        let policy = HwPolicy::from_caps(&c, 0);
        let ch = choose(&table(), &policy, false).unwrap();
        assert_eq!((ch.video_id.as_str(), ch.height, ch.family.as_str()), ("313", 2160, "vp9"), "4K SDR VP9, not the HDR one and not AV1");
        assert_eq!(ch.audio_id.as_deref(), Some("140"), "AAC beats opus even at a similar bitrate");
    })();
        (|| {
        let policy = HwPolicy::from_caps(&caps(&["avdec_h264", "avdec_aac", "dav1d", "libde265dec"]), 0);
        let ch = choose(&table(), &policy, false).unwrap();
        assert_eq!((ch.video_id.as_str(), ch.height, ch.family.as_str()), ("137", 1080, "h264"));
    })();
    }

    #[test]
    fn the_users_cap_lowers_the_ceiling_and_equal_height_prefers_h264_the_cheapest_to_decode() {
        // Merged from `the_users_cap_lowers_the_ceiling` and `equal_height_prefers_h264_the_cheapest_to_decode`; each runs in its own closure.
        (|| {
        let c = caps(&["vah264dec", "vavp9dec"]);
        assert_eq!(choose(&table(), &HwPolicy::from_caps(&c, 1440), false).unwrap().height, 1440);
        assert_eq!(choose(&table(), &HwPolicy::from_caps(&c, 720), false).unwrap().height, 144, "no 720p in this table: the best that fits");
    })();
        (|| {
        let c = caps(&["vah264dec", "vavp9dec"]);
        let t: Vec<Fmt> = table().into_iter().filter(|f| matches!(f.id.as_str(), "137" | "248" | "140")).collect();
        assert_eq!(choose(&t, &HwPolicy::from_caps(&c, 0), false).unwrap().video_id, "137");
    })();
    }

    #[test]
    fn hdr_only_videos_are_skipped_with_a_clear_reason_and_audio_only_or_empty_tables_fail_cleanly() {
        // Merged from `hdr_only_videos_are_skipped_with_a_clear_reason` and `audio_only_or_empty_tables_fail_cleanly`; each runs in its own closure.
        (|| {
        let c = caps(&["vah264dec", "vavp9dec"]);
        let hdr_only: Vec<Fmt> = table().into_iter().filter(|f| matches!(f.id.as_str(), "337" | "140")).collect();
        assert_eq!(choose(&hdr_only, &HwPolicy::from_caps(&c, 0), false), Err(Skip::HdrOnly));
        assert!(Skip::HdrOnly.message().contains("HDR"));
        let hdr_plus_software_av1: Vec<Fmt> = table().into_iter().filter(|f| matches!(f.id.as_str(), "337" | "401" | "140")).collect();
        assert_eq!(choose(&hdr_plus_software_av1, &HwPolicy::from_caps(&c, 0), false), Err(Skip::HdrOnly), "AV1 is not allowed here, so HDR VP9 is the only candidate");
    })();
        (|| {
        let c = caps(&["vah264dec"]);
        let audio: Vec<Fmt> = table().into_iter().filter(|f| f.vcodec.is_none()).collect();
        assert_eq!(choose(&audio, &HwPolicy::from_caps(&c, 0), false), Err(Skip::NoPlayableVideo));
        assert_eq!(choose(&[], &HwPolicy::from_caps(&c, 0), false), Err(Skip::NoFormats));
    })();
    }

    #[test]
    fn a_muxed_file_is_used_when_nothing_separate_fits_and_live_streams_pick_muxed_hls_within_the_ceiling() {
        // Merged from `a_muxed_file_is_used_when_nothing_separate_fits` and `live_streams_pick_muxed_hls_within_the_ceiling`; each runs in its own closure.
        (|| {
        let c = caps(&["vah264dec"]);
        let muxed = vec![fmt("18", Some("avc1.42001e"), Some("mp4a.40.2"), 360, Some("SDR"), 96.0)];
        let ch = choose(&muxed, &HwPolicy::from_caps(&c, 0), false).unwrap();
        assert_eq!((ch.video_id.as_str(), ch.streams.audio), ("18", None));
    })();
        (|| {
        let c = caps(&["vah264dec"]);
        let hls = |id: &str, h: u32| Fmt { protocol: "m3u8_native".into(), ..fmt(id, Some("avc1.64001f"), Some("mp4a.40.2"), h, Some("SDR"), 128.0) };
        let t = vec![hls("91", 144), hls("95", 720), hls("96", 1080), hls("300", 2160)];
        let ch = choose(&t, &HwPolicy::from_caps(&c, 0), true).unwrap();
        assert_eq!((ch.video_id.as_str(), ch.height, ch.streams.audio), ("96", 1080, None), "live is capped at 1080p");
        assert_eq!(choose(&table(), &HwPolicy::from_caps(&c, 0), true), Err(Skip::NoPlayableVideo), "no HLS in a normal video's table");
    })();
    }

    #[test]
    fn live_with_separate_video_and_audio_renditions_uses_and_formats_parse_from_ytdlp_json_and_none_codecs_are_() {
        // Merged from `live_with_separate_video_and_audio_renditions_uses_the_master_manifest` and `formats_parse_from_ytdlp_json_and_none_codecs_are_absent`; each runs in its own closure.
        (|| {
        let c = caps(&["vah264dec"]);
        // The shape YouTube really serves for a live stream: video-only and audio-only HLS renditions.
        let m = |id: &str, v: Option<&str>, a: Option<&str>, h: u32| Fmt { protocol: "m3u8_native".into(), manifest_url: Some("https://m.example/master.m3u8".into()), ..fmt(id, v, a, h, if v.is_some() { Some("SDR") } else { None }, 0.0) };
        let t = vec![m("233", None, Some("mp4a.40.2"), 0), m("269", Some("avc1.42c00b"), None, 144), m("311", Some("avc1.4d401f"), None, 720), m("312", Some("avc1.640028"), None, 1080), m("401", Some("av01.0.12M.08"), None, 2160)];
        let ch = choose(&t, &HwPolicy::from_caps(&c, 0), true).unwrap();
        assert_eq!((ch.streams.video.as_str(), ch.streams.audio.as_deref(), ch.height, ch.family.as_str()), ("https://m.example/master.m3u8", None, 1080, "h264"), "one manifest URL; H.264 up to the live ceiling");
        // A manifest-less table cannot be played as live.
        let no_manifest: Vec<Fmt> = t.iter().cloned().map(|mut f| { f.manifest_url = None; f }).collect();
        assert_eq!(choose(&no_manifest, &HwPolicy::from_caps(&c, 0), true), Err(Skip::NoPlayableVideo));
    })();
        (|| {
        let v: Value = serde_json::json!({"formats": [
            {"format_id": "137", "url": "https://a/b", "vcodec": "avc1.640028", "acodec": "none", "height": 1080, "fps": 24, "dynamic_range": "SDR", "tbr": 3000.5, "protocol": "https"},
            {"format_id": "sb0", "url": "https://a/c", "vcodec": "none", "acodec": "none", "protocol": "mhtml"},
            {"format_id": "140", "url": "https://a/d", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 129.5, "protocol": "https"},
            {"format_id": "bad", "url": "ftp://nope", "vcodec": "avc1"},
        ]});
        let f = parse_formats(&v);
        assert_eq!(f.len(), 3, "non-http URLs are dropped");
        assert_eq!((f[0].vcodec.as_deref(), f[0].acodec.as_deref(), f[0].height), (Some("avc1.640028"), None, 1080));
        assert!(!f[1].has_video() && !f[1].has_audio(), "storyboards have neither");
        assert_eq!(f[2].abr, 129.5);
    })();
    }

    #[test]
    fn info_parses_live_flag_and_captions_with_uploaded_b_and_captions_become_tracks_with_uploaded_first_and_def() {
        // Merged from `info_parses_live_flag_and_captions_with_uploaded_before_auto` and `captions_become_tracks_with_uploaded_first_and_default`; each runs in its own closure.
        (|| {
        let j = serde_json::json!({
            "id": "abc", "title": "T", "channel": "C", "duration": 61.0, "live_status": "not_live", "formats": [],
            "subtitles": {"en": [{"ext": "json3", "url": "https://s/en.json3"}, {"ext": "vtt", "url": "https://s/en.vtt", "name": "English"}], "fr": [{"ext": "vtt", "url": "https://s/fr.vtt"}]},
            "language": "de",
            "automatic_captions": {"en-orig": [{"ext": "vtt", "url": "https://s/auto-en.vtt"}], "de": [{"ext": "vtt", "url": "https://s/auto-de.vtt"}], "fr": [{"ext": "vtt", "url": "https://s/auto-fr-translated.vtt"}], "ja": [{"ext": "vtt", "url": "https://s/auto-ja-translated.vtt"}]},
        }).to_string();
        let i = parse_info(&j).unwrap();
        assert_eq!((i.id.as_str(), i.channel.as_str(), i.duration_secs, i.is_live), ("abc", "C", Some(61), false));
        assert_eq!(i.captions.len(), 4, "uploaded en + fr, plus the original auto (en-orig) and the video's own language (de); machine translations dropped");
        assert!(!i.captions.iter().any(|c| c.url.contains("translated")), "no machine translations");
        assert_eq!(pick_caption(&i.captions, "eng").unwrap().url, "https://s/en.vtt", "uploaded English beats auto English, and the VTT rendition is chosen");
        assert!(pick_caption(&i.captions, "deu").unwrap().auto, "German only exists as auto");
        assert!(pick_caption(&i.captions, "jpn").is_none());
        assert!(parse_info("{}").is_none() && parse_info("junk").is_none());
        assert!(parse_info(r#"{"id":"x","live_status":"is_live"}"#).unwrap().is_live);
    })();
        (|| {
        let caps = vec![
            Caption { lang: "en-orig".into(), name: "English (auto)".into(), url: "https://s/a".into(), auto: true },
            Caption { lang: "en".into(), name: "English".into(), url: "https://s/u".into(), auto: false },
        ];
        let t = captions_as_tracks(&caps);
        assert_eq!((t[0].external_url.as_deref(), t[0].default, t[0].index), (Some("https://s/u"), true, 0), "uploaded first");
        assert_eq!((t[1].default, t[1].title.as_str(), t[1].language.as_deref()), (false, "English (auto) (auto-generated)", Some("en")));
        // the shared picker therefore prefers the uploaded one in the same language
        let pick = crate::subs::pick_subtitle(&t, crate::settings::SubtitleMode::Always, "eng", Some("jpn")).unwrap();
        assert_eq!(pick, 0);
    })();
    }

    #[test]
    fn cache_reuses_until_five_minutes_before_expiry_and_keys_on_policy_and_failures_are_explained() {
        // Merged from `cache_reuses_until_five_minutes_before_expiry_and_keys_on_policy` and `failures_are_explained`; each runs in its own closure.
        (|| {
        let c = ResolveCache::default();
        let mk = |v: &str, a: &str| Resolved {
            info: VideoInfo::default(),
            choice: Choice { streams: Streams { video: v.into(), audio: Some(a.into()) }, video_id: "v".into(), audio_id: None, height: 1080, family: "h264".into() },
        };
        let pol_a = HwPolicy { allow: vec![("h264", 1080)], user_cap: 0 };
        let pol_b = HwPolicy { allow: vec![("h264", 1080)], user_cap: 720 };
        let (ka, kb) = (policy_key(&pol_a), policy_key(&pol_b));
        assert_ne!(ka, kb, "different policies, different entries");
        c.put("v", ka, &mk("https://h/p?expire=10000", "https://h/a?expire=20000"));
        assert!(c.get("v", ka, 9000).is_some(), "plenty of time left");
        assert!(c.get("v", ka, 9701).is_none(), "inside the 5-minute margin: resolve again");
        assert!(c.get("v", kb, 9000).is_none(), "another policy misses");
        c.put("v", ka, &mk("https://h/p?expire=20000", "https://h/a?expire=10000"));
        assert!(c.get("v", ka, 9701).is_none(), "the earlier of the two expiries governs");
        c.forget("v");
        assert!(c.get("v", ka, 0).is_none());
        c.put("w", ka, &mk("https://h/p", "https://h/a"));
        assert!(c.get("w", ka, now_secs()).is_some() && c.get("w", ka, now_secs() + 3600).is_none(), "no expiry in the URL: a short life, not forever");
    })();
        (|| {
        assert_eq!(classify_failure("ERROR: Video unavailable. This video is private"), Failure::Unavailable);
        assert_eq!(classify_failure("ERROR: [youtube] x: Sign in to confirm your age"), Failure::Unavailable);
        assert_eq!(classify_failure("ERROR: Unable to extract nsig function"), Failure::NeedsUpdate);
        assert_eq!(classify_failure("HTTP Error 403: Forbidden"), Failure::NeedsUpdate);
        assert!(matches!(classify_failure("weird\n\nlast line\n"), Failure::Other(m) if m == "last line"));
        assert!(Failure::NotInstalled.message().contains("dnf install yt-dlp"));
    })();
    }

    #[test]
    fn staleness_is_judged_from_the_version_date_and_a_non_youtube_item_cannot_make_a_plan() {
        // Merged from `staleness_is_judged_from_the_version_date` and `a_non_youtube_item_cannot_make_a_plan`; each runs in its own closure.
        (|| {
        assert!(!is_stale("2026.10.21", (2026, 11, 28), 90));
        assert!(is_stale("2026.01.05", (2026, 11, 28), 90));
        assert!(!is_stale("not.a.version", (2026, 11, 28), 90), "unknown format is not flagged");
    })();
        (|| {
        let it = Item { id: "serverid".into(), ..Default::default() };
        assert!(plan(&ResolveCache::default(), &it, &PlayOpts::default(), &HwPolicy { allow: vec![("h264", 1080)], user_cap: 0 }).is_err());
    })();
    }
}
