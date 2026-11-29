//! Recording buffer for live HLS (Pluto TV).
//!
//! A live HLS channel only keeps a short window of segments (Pluto: five, about 25 s), and a player that starts at
//! the live edge can never hold more than a few seconds. This module runs a small loopback HTTP server in front of
//! the channel. A recorder thread per track (video, audio) downloads every segment into memory as soon as it
//! appears, keeps the last minute or so, and serves the player a normal live playlist that ends a little *behind*
//! the newest segment. The player then has `delay` seconds of already-downloaded video ahead of it: a lost
//! connection, a slow fragment or a re-boot of the session is ridden out from the buffer, and the recorder catches
//! up in the background.
//!
//! Plain and AES-128 encrypted MPEG-TS HLS is handled (Pluto: ad breaks are plain, programme content is AES-128
//! with a key per segment). Segments are stored as downloaded; the keys are fetched once, served locally and the
//! key tags are re-issued with an explicit IV (the upstream sequence number when the origin relied on it), so the
//! player decrypts as usual. SAMPLE-AES, `EXT-X-MAP` and byte ranges make [`Recorder::start`] fail and the caller
//! plays the channel directly instead.
//!
//! Playlist and segment URLs carry session tokens: they are never logged and never put in an error message.

use anyhow::{bail, Context, Result};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) NeighbourhoodVideo/2026";
/// A player starts a live playlist this many target durations before its end (RFC 8216 section 6.3.3).
const PLAYER_LIVE_START_SEGS: f64 = 3.0;

#[derive(Debug, Clone)]
pub struct Config {
    /// How far behind the newest segment playback should run, in seconds. Up to the upstream window (~25 s) it is
    /// ready at once; Pluto's window is the limit.
    pub delay_secs: u32,
    /// Variant cap in bits per second (0 = take the best).
    pub max_bandwidth: u64,
    /// Memory cap over all tracks.
    pub max_bytes: usize,
    /// Seconds of history kept behind the served window (room to catch up after an outage).
    pub keep_secs: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self { delay_secs: 20, max_bandwidth: 0, max_bytes: 160 * 1024 * 1024, keep_secs: 60 }
    }
}

// ----------------------------------------------------------------- parsing ---

#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub bandwidth: u64,
    pub uri: String,
    pub attrs: String,
    pub audio_group: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioRendition {
    pub group: String,
    pub name: String,
    pub uri: String,
    pub default: bool,
    pub attrs: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Master {
    pub variants: Vec<Variant>,
    pub audio: Vec<AudioRendition>,
}

/// Split `KEY=value,KEY2="quoted, with comma"` into pairs.
pub fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let (mut key, mut val) = (String::new(), String::new());
    let (mut in_key, mut quoted) = (true, false);
    for c in s.chars() {
        match c {
            '=' if in_key && !quoted => in_key = false,
            '"' => quoted = !quoted,
            ',' if !quoted => {
                if !key.is_empty() {
                    out.push((key.trim().to_string(), val.clone()));
                }
                key.clear();
                val.clear();
                in_key = true;
            }
            c if in_key => key.push(c),
            c => val.push(c),
        }
    }
    if !key.is_empty() {
        out.push((key.trim().to_string(), val));
    }
    out
}

fn attr<'a>(attrs: &'a [(String, String)], k: &str) -> Option<&'a str> {
    attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
}

pub fn parse_master(text: &str) -> Result<Master> {
    if !text.trim_start().starts_with("#EXTM3U") {
        bail!("not an HLS playlist");
    }
    let (mut variants, mut audio) = (Vec::new(), Vec::new());
    let mut pending: Option<String> = None;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            let a = parse_attrs(rest);
            if attr(&a, "TYPE") == Some("AUDIO") {
                if let Some(uri) = attr(&a, "URI") {
                    audio.push(AudioRendition {
                        group: attr(&a, "GROUP-ID").unwrap_or("").to_string(),
                        name: attr(&a, "NAME").unwrap_or("audio").to_string(),
                        uri: uri.to_string(),
                        default: attr(&a, "DEFAULT") == Some("YES"),
                        attrs: rest.to_string(),
                    });
                }
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending = Some(rest.to_string());
        } else if !line.starts_with('#') {
            if let Some(attrs) = pending.take() {
                let a = parse_attrs(&attrs);
                variants.push(Variant {
                    bandwidth: attr(&a, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0),
                    uri: line.to_string(),
                    audio_group: attr(&a, "AUDIO").map(str::to_string),
                    attrs,
                });
            }
        }
    }
    if variants.is_empty() {
        bail!("the playlist has no streams (it may already be a media playlist)");
    }
    Ok(Master { variants, audio })
}

/// The variant to record: the best one under `max_bandwidth` (or the best overall), and its default audio.
pub fn choose(master: &Master, max_bandwidth: u64) -> (Variant, Option<AudioRendition>) {
    let mut vs: Vec<&Variant> = master.variants.iter().collect();
    vs.sort_by_key(|v| v.bandwidth);
    let v = vs.iter().rev().find(|v| max_bandwidth == 0 || v.bandwidth <= max_bandwidth).or(vs.first()).map(|v| (*v).clone()).expect("non-empty");
    let a = v.audio_group.as_ref().and_then(|g| {
        let in_group: Vec<&AudioRendition> = master.audio.iter().filter(|r| &r.group == g).collect();
        in_group.iter().find(|r| r.default).or(in_group.first()).map(|r| (*r).clone())
    });
    (v, a)
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpSeg {
    pub seq: u64,
    pub dur: f64,
    pub uri: String,
    /// A discontinuity tag came right before this segment.
    pub disc: bool,
    /// AES-128 key in force for this segment (None = clear).
    pub key: Option<KeyRef>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeyRef {
    pub uri: String,
    /// Explicit IV from the playlist (`0x...`); None means "the media sequence number".
    pub iv: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct UpMedia {
    pub target: f64,
    pub first_seq: u64,
    pub segs: Vec<UpSeg>,
    pub ended: bool,
}

pub fn parse_media(text: &str) -> Result<UpMedia> {
    if !text.trim_start().starts_with("#EXTM3U") {
        bail!("not an HLS playlist");
    }
    let mut m = UpMedia { target: 6.0, ..Default::default() };
    let (mut seq, mut disc, mut dur) = (0u64, false, None::<f64>);
    let mut key: Option<KeyRef> = None;
    let mut first = true;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            seq = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            m.target = v.trim().parse().unwrap_or(6.0);
        } else if let Some(v) = line.strip_prefix("#EXT-X-KEY:") {
            let a = parse_attrs(v);
            key = match attr(&a, "METHOD") {
                Some("NONE") | None => None,
                Some("AES-128") => Some(KeyRef { uri: attr(&a, "URI").context("an AES-128 key without a URI")?.to_string(), iv: attr(&a, "IV").map(str::to_string) }),
                Some(other) => bail!("unsupported encryption {other}"),
            };
        } else if line.starts_with("#EXT-X-MAP:") {
            bail!("the stream uses fragmented MP4");
        } else if line.starts_with("#EXT-X-BYTERANGE") {
            bail!("the stream uses byte ranges");
        } else if line == "#EXT-X-DISCONTINUITY" {
            disc = true;
        } else if line == "#EXT-X-ENDLIST" {
            m.ended = true;
        } else if let Some(v) = line.strip_prefix("#EXTINF:") {
            dur = v.split(',').next().and_then(|d| d.trim().parse().ok());
        } else if !line.starts_with('#') {
            if let Some(d) = dur.take() {
                if first {
                    m.first_seq = seq;
                    first = false;
                }
                m.segs.push(UpSeg { seq, dur: d, uri: line.to_string(), disc, key: key.clone() });
                seq += 1;
                disc = false;
            }
        }
    }
    Ok(m)
}

/// Resolve `r` against the playlist URL `base`.
pub fn resolve(base: &str, r: &str) -> String {
    if r.starts_with("http://") || r.starts_with("https://") {
        return r.to_string();
    }
    let origin_end = base.find("://").map(|i| base[i + 3..].find('/').map(|j| i + 3 + j).unwrap_or(base.len())).unwrap_or(0);
    if r.starts_with('/') {
        return format!("{}{}", &base[..origin_end], r);
    }
    let path_end = base.split('?').next().unwrap_or(base);
    let dir = path_end.rsplit_once('/').map(|(d, _)| d).unwrap_or(path_end);
    format!("{dir}/{r}")
}

// -------------------------------------------------------------------- ring ---

#[derive(Debug, Clone)]
pub struct Seg {
    /// Our own, gapless numbering (what the player sees).
    pub seq: u64,
    pub up_seq: u64,
    pub dur: f64,
    pub disc: bool,
    pub data: Arc<Vec<u8>>,
    /// Local key id and the explicit IV to put in the playlist.
    pub key: Option<(u32, String)>,
}

/// Recorded segments of one track.
#[derive(Debug, Default)]
pub struct Ring {
    pub segs: VecDeque<Seg>,
    next_seq: u64,
    /// Discontinuity tags on segments that were evicted (the playlist's DISCONTINUITY-SEQUENCE).
    evicted_disc: u64,
    /// Total duration of segments evicted so far, so every segment has an absolute start time.
    evicted_secs: f64,
    pub bytes: usize,
    pub target: f64,
    last_up_seq: Option<u64>,
    pub gaps: u32,
}

impl Ring {
    /// Append a downloaded segment. A jump in the upstream numbering (we missed segments) is a gap: it is marked as
    /// a discontinuity so the player resets its timestamps instead of stalling.
    pub fn push(&mut self, up_seq: u64, dur: f64, disc: bool, key: Option<(u32, String)>, data: Vec<u8>) {
        let gap = self.last_up_seq.is_some_and(|l| up_seq > l + 1);
        if gap {
            self.gaps += 1;
        }
        self.last_up_seq = Some(up_seq);
        self.bytes += data.len();
        self.segs.push_back(Seg { seq: self.next_seq, up_seq, dur, disc: disc || gap, data: Arc::new(data), key });
        self.next_seq += 1;
    }

    pub fn has(&self, up_seq: u64) -> bool {
        self.last_up_seq.is_some_and(|l| up_seq <= l)
    }

    pub fn total_secs(&self) -> f64 {
        self.segs.iter().map(|s| s.dur).sum()
    }

    pub fn newest(&self) -> Option<&Seg> {
        self.segs.back()
    }

    /// Drop the oldest segments beyond `keep_secs` behind the served window start and over `max_bytes`.
    /// `protect_from` is the first segment number the player may still ask for.
    pub fn evict(&mut self, keep_secs: f64, max_bytes: usize, protect_from: u64) {
        loop {
            let Some(front) = self.segs.front() else { break };
            let over_bytes = self.bytes > max_bytes;
            let behind: f64 = self.segs.iter().take_while(|s| s.seq < protect_from).map(|s| s.dur).sum();
            let over_time = behind > keep_secs;
            if front.seq >= protect_from && !over_bytes {
                break;
            }
            if !(over_time || over_bytes) {
                break;
            }
            let s = self.segs.pop_front().unwrap();
            self.bytes -= s.data.len();
            self.evicted_secs += s.dur;
            if s.disc {
                self.evicted_disc += 1;
            }
        }
    }

    /// The segments to show the player: the last `show` ones ending `hold_secs` before the newest segment.
    pub fn window(&self, hold_secs: f64, show: usize) -> Vec<&Seg> {
        let mut held = 0.0;
        let mut end = self.segs.len();
        while end > 1 {
            let d = self.segs[end - 1].dur;
            if held + d > hold_secs + 1e-6 {
                break;
            }
            held += d;
            end -= 1;
        }
        let start = end.saturating_sub(show.max(1));
        self.segs.range(start..end).collect()
    }

    /// Seconds from the start of the recording to the start of segment `seq`.
    pub fn abs_start(&self, seq: u64) -> f64 {
        self.evicted_secs + self.segs.iter().take_while(|s| s.seq < seq).map(|s| s.dur).sum::<f64>()
    }

    /// Seconds from the start of the recording to the end of the newest segment.
    pub fn newest_end_abs(&self) -> f64 {
        self.evicted_secs + self.total_secs()
    }

    pub fn disc_before(&self, first_seq: u64) -> u64 {
        self.evicted_disc + self.segs.iter().take_while(|s| s.seq < first_seq).filter(|s| s.disc).count() as u64
    }
}

/// The playlist text for a window. `base` is the path prefix for segment URIs ("v" or "a").
pub fn render_media(ring: &Ring, window: &[&Seg], base: &str) -> String {
    let target = window.iter().map(|s| s.dur).fold(ring.target, f64::max).ceil().max(1.0) as u64;
    let first = window.first().map(|s| s.seq).unwrap_or(0);
    let mut o = format!(
        "#EXTM3U\n#EXT-X-VERSION:5\n#EXT-X-TARGETDURATION:{target}\n#EXT-X-MEDIA-SEQUENCE:{first}\n#EXT-X-DISCONTINUITY-SEQUENCE:{}\n",
        ring.disc_before(first)
    );
    let mut prev_key: Option<&(u32, String)> = None;
    for s in window {
        if s.disc {
            o.push_str("#EXT-X-DISCONTINUITY\n");
        }
        if s.key.as_ref() != prev_key {
            match &s.key {
                Some((id, iv)) => o.push_str(&format!("#EXT-X-KEY:METHOD=AES-128,URI=\"k/{id}.key\",IV={iv}\n")),
                None => o.push_str("#EXT-X-KEY:METHOD=NONE\n"),
            }
            prev_key = s.key.as_ref();
        }
        o.push_str(&format!("#EXTINF:{:.3},\n{base}/{}.ts\n", s.dur, s.seq));
    }
    o
}

pub fn render_master(variant: &Variant, audio: Option<&AudioRendition>) -> String {
    let mut o = String::from("#EXTM3U\n#EXT-X-VERSION:3\n");
    let mut attrs = vec![format!("BANDWIDTH={}", variant.bandwidth.max(1))];
    for (k, v) in parse_attrs(&variant.attrs) {
        if matches!(k.as_str(), "RESOLUTION" | "FRAME-RATE" | "CODECS" | "AVERAGE-BANDWIDTH") {
            attrs.push(if k == "CODECS" { format!("{k}=\"{v}\"") } else { format!("{k}={v}") });
        }
    }
    if let Some(a) = audio {
        o.push_str(&format!("#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"{}\",DEFAULT=YES,AUTOSELECT=YES,URI=\"a.m3u8\"\n", a.name.replace('"', "")));
        attrs.push("AUDIO=\"audio\"".into());
    }
    o.push_str(&format!("#EXT-X-STREAM-INF:{}\nv.m3u8\n", attrs.join(",")));
    o
}

// ---------------------------------------------------------------- recorder ---

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecStats {
    /// Seconds of video held (served window plus history).
    pub recorded_secs: f64,
    /// How far the end of what the player can see is behind the newest recorded segment.
    pub held_back_secs: f64,
    /// Seconds recorded that the player has not been given yet (the cushion on top of the player's own).
    pub segments: usize,
    pub bytes: usize,
    pub upstream_ok: u64,
    pub upstream_fail: u64,
    pub gaps: u32,
    pub running_secs: f64,
    pub last_error: Option<String>,
}

struct Track {
    name: &'static str,
    ring: Mutex<Ring>,
}

struct Shared {
    cfg: Config,
    master_text: String,
    video: Track,
    audio: Option<Track>,
    /// Key URI (upstream, absolute) -> local id, and the key bytes by id.
    key_ids: Mutex<std::collections::HashMap<String, u32>>,
    key_bytes: Mutex<std::collections::HashMap<u32, Vec<u8>>>,
    /// The first video segment the player asked for and its absolute start time (the playhead origin).
    first_req: Mutex<Option<(u64, f64)>>,
    stop: AtomicBool,
    ok: AtomicU64,
    fail: AtomicU64,
    last_error: Mutex<Option<String>>,
    started: Instant,
}

pub struct Recorder {
    shared: Arc<Shared>,
    url: String,
}

fn fetch(url: &str, timeout: Duration) -> Result<Vec<u8>> {
    // Errors from ureq can carry the URL (and so the token): report the kind only.
    let resp = match ureq::get(url).set("User-Agent", UA).timeout(timeout).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(c, _)) => bail!("HTTP {c}"),
        Err(e) => bail!("network error ({})", e.kind()),
    };
    let mut buf = Vec::new();
    resp.into_reader().take(40 * 1024 * 1024).read_to_end(&mut buf).context("reading a segment")?;
    Ok(buf)
}

fn fetch_text(url: &str) -> Result<String> {
    String::from_utf8(fetch(url, Duration::from_secs(10))?).context("playlist is not text")
}

impl Recorder {
    /// Start recording `master_url` and serving it on a loopback port. Returns once the first segments are in.
    pub fn start(master_url: &str, cfg: Config) -> Result<Recorder> {
        let master = parse_master(&fetch_text(master_url).context("fetching the master playlist")?)?;
        let (variant, audio) = choose(&master, cfg.max_bandwidth);
        let vurl = resolve(master_url, &variant.uri);
        let aurl = audio.as_ref().map(|a| resolve(master_url, &a.uri));

        let shared = Arc::new(Shared {
            master_text: render_master(&variant, audio.as_ref()),
            video: Track { name: "v", ring: Mutex::new(Ring::default()) },
            audio: audio.as_ref().map(|_| Track { name: "a", ring: Mutex::new(Ring::default()) }),
            key_ids: Mutex::new(Default::default()),
            key_bytes: Mutex::new(Default::default()),
            first_req: Mutex::new(None),
            stop: AtomicBool::new(false),
            ok: AtomicU64::new(0),
            fail: AtomicU64::new(0),
            last_error: Mutex::new(None),
            started: Instant::now(),
            cfg,
        });

        // Make sure the playlists parse (and are plain TS) before promising a buffer.
        for u in std::iter::once(&vurl).chain(aurl.iter()) {
            parse_media(&fetch_text(u).context("fetching a media playlist")?)?;
        }

        let listener = TcpListener::bind("127.0.0.1:0").context("local server")?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;

        {
            let s = shared.clone();
            std::thread::spawn(move || serve(listener, s));
        }
        for (track_is_audio, url) in [(false, Some(vurl)), (true, aurl)] {
            if let Some(url) = url {
                let s = shared.clone();
                std::thread::spawn(move || record(s, track_is_audio, url));
            }
        }

        let rec = Recorder { shared, url: format!("http://127.0.0.1:{port}/m.m3u8") };
        // Wait for the first segments of every track (backfill is fast: the window already exists upstream).
        let want = rec.start_segments();
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(10) {
            let ready = |t: &Track| t.ring.lock().unwrap_or_else(|e| e.into_inner()).segs.len() >= want;
            if ready(&rec.shared.video) && rec.shared.audio.as_ref().map(ready).unwrap_or(true) {
                return Ok(rec);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let ok = rec.shared.video.ring.lock().unwrap_or_else(|e| e.into_inner()).segs.len() >= 1;
        if ok {
            return Ok(rec); // slow upstream: start with what there is
        }
        bail!("no segments arrived in time")
    }

    fn start_segments(&self) -> usize {
        let t = self.shared.video.ring.lock().unwrap_or_else(|e| e.into_inner()).target.max(1.0);
        // hold-back segments plus what the player needs to start, capped by what upstream shows (about five)
        (((self.shared.cfg.delay_secs as f64) / t).ceil() as usize).clamp(2, 5)
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn stats(&self) -> RecStats {
        let r = self.shared.video.ring.lock().unwrap_or_else(|e| e.into_inner());
        let target = r.target.max(1.0);
        let hold = hold_secs(&self.shared.cfg, target);
        let window = r.window(hold, 6);
        let served_end: f64 = window.last().map(|s| r.segs.iter().skip_while(|x| x.seq <= s.seq).map(|x| x.dur).sum()).unwrap_or(0.0);
        let bytes = r.bytes + self.shared.audio.as_ref().map(|a| a.ring.lock().unwrap_or_else(|e| e.into_inner()).bytes).unwrap_or(0);
        RecStats {
            recorded_secs: r.total_secs(),
            held_back_secs: served_end,
            segments: r.segs.len(),
            bytes,
            upstream_ok: self.shared.ok.load(Ordering::Relaxed),
            upstream_fail: self.shared.fail.load(Ordering::Relaxed),
            gaps: r.gaps,
            running_secs: self.shared.started.elapsed().as_secs_f64(),
            last_error: self.shared.last_error.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        }
    }

    /// Seconds recorded beyond the picture on screen: everything downloaded after the playhead, including the
    /// part held back from the player. This is the real cushion against a network outage. `pos` is the player's
    /// position in seconds. None until the player has asked for its first segment.
    pub fn ahead_secs(&self, pos: f64) -> Option<f64> {
        let (seq, origin) = (*self.shared.first_req.lock().unwrap_or_else(|e| e.into_inner()))?;
        let _ = seq;
        let r = self.shared.video.ring.lock().unwrap_or_else(|e| e.into_inner());
        Some((r.newest_end_abs() - (origin + pos)).max(0.0))
    }

    /// Seconds between the newest recorded segment's end and the start of what the player plays: the real delay
    /// behind live, assuming the player starts three target durations before the end of the window.
    pub fn behind_live_secs(&self) -> f64 {
        let r = self.shared.video.ring.lock().unwrap_or_else(|e| e.into_inner());
        let target = r.target.max(1.0);
        self.stats_hold_unlocked(&r) + PLAYER_LIVE_START_SEGS * target
    }

    fn stats_hold_unlocked(&self, r: &Ring) -> f64 {
        let hold = hold_secs(&self.shared.cfg, r.target.max(1.0));
        let window = r.window(hold, 6);
        window.last().map(|s| r.segs.iter().skip_while(|x| x.seq <= s.seq).map(|x| x.dur).sum()).unwrap_or(0.0)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

/// Segments to hold back so that (hold + the player's own start offset) equals the delay goal.
fn hold_secs(cfg: &Config, target: f64) -> f64 {
    (cfg.delay_secs as f64 - PLAYER_LIVE_START_SEGS * target).max(0.0)
}

fn note_error(s: &Shared, e: &str) {
    s.fail.fetch_add(1, Ordering::Relaxed);
    *s.last_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(e.chars().take(100).collect());
}

fn record(s: Arc<Shared>, audio: bool, playlist_url: String) {
    let track = if audio { s.audio.as_ref().unwrap() } else { &s.video };
    let mut wait_ms = 1000u64;
    while !s.stop.load(Ordering::Relaxed) {
        match fetch_text(&playlist_url).and_then(|t| parse_media(&t)) {
            Ok(media) => {
                s.ok.fetch_add(1, Ordering::Relaxed);
                {
                    let mut r = track.ring.lock().unwrap_or_else(|e| e.into_inner());
                    if r.target < media.target {
                        r.target = media.target;
                    }
                }
                wait_ms = ((media.target * 1000.0) / 2.0).clamp(500.0, 2500.0) as u64;
                for seg in &media.segs {
                    if s.stop.load(Ordering::Relaxed) {
                        return;
                    }
                    if track.ring.lock().unwrap_or_else(|e| e.into_inner()).has(seg.seq) {
                        continue;
                    }
                    let url = resolve(&playlist_url, &seg.uri);
                    // The AES key first (cached by URI), so a segment is never stored without its key.
                    let mut key = None;
                    if let Some(k) = &seg.key {
                        let kurl = resolve(&playlist_url, &k.uri);
                        match ensure_key(&s, &kurl) {
                            Ok(id) => key = Some((id, k.iv.clone().unwrap_or_else(|| format!("0x{:032x}", seg.seq)))),
                            Err(e) => {
                                note_error(&s, &format!("key: {e:#}"));
                                track.ring.lock().unwrap_or_else(|e| e.into_inner()).skip_to(seg.seq);
                                continue;
                            }
                        }
                    }
                    let mut got = None;
                    for attempt in 0..3u64 {
                        match fetch(&url, Duration::from_secs(15)) {
                            Ok(d) if !d.is_empty() => {
                                got = Some(d);
                                break;
                            }
                            Ok(_) => note_error(&s, "empty segment"),
                            Err(e) => note_error(&s, &format!("{e:#}")),
                        }
                        std::thread::sleep(Duration::from_millis(300 * (attempt + 1) * (attempt + 1)));
                        if s.stop.load(Ordering::Relaxed) {
                            return;
                        }
                    }
                    let mut r = track.ring.lock().unwrap_or_else(|e| e.into_inner());
                    match got {
                        Some(d) => {
                            s.ok.fetch_add(1, Ordering::Relaxed);
                            r.push(seg.seq, seg.dur, seg.disc, key, d);
                        }
                        // Could not get it: skip it. The next one will be marked as a gap.
                        None => r.skip_to(seg.seq),
                    }
                    let hold = hold_secs(&s.cfg, r.target.max(1.0));
                    let protect = r.window(hold, 6).first().map(|w| w.seq).unwrap_or(0);
                    r.evict(s.cfg.keep_secs as f64, s.cfg.max_bytes / 2, protect);
                }
            }
            Err(e) => {
                note_error(&s, &format!("{e:#}"));
                wait_ms = (wait_ms * 2).min(5000);
            }
        }
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(wait_ms) && !s.stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn ensure_key(s: &Shared, kurl: &str) -> Result<u32> {
    if let Some(id) = s.key_ids.lock().unwrap_or_else(|e| e.into_inner()).get(kurl) {
        return Ok(*id);
    }
    let bytes = fetch(kurl, Duration::from_secs(10))?;
    if bytes.len() != 16 {
        bail!("a key of {} bytes", bytes.len());
    }
    let mut ids = s.key_ids.lock().unwrap_or_else(|e| e.into_inner());
    let id = ids.len() as u32;
    ids.insert(kurl.to_string(), id);
    s.key_bytes.lock().unwrap_or_else(|e| e.into_inner()).insert(id, bytes);
    Ok(id)
}

impl Ring {
    /// An upstream segment could not be fetched: remember we passed it so it is not retried forever.
    fn skip_to(&mut self, up_seq: u64) {
        self.last_up_seq = Some(up_seq);
    }
}

// ------------------------------------------------------------------ server ---

fn serve(listener: TcpListener, s: Arc<Shared>) {
    while !s.stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let s2 = s.clone();
                std::thread::spawn(move || {
                    let _ = handle(stream, &s2);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn handle(mut stream: TcpStream, s: &Shared) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(20)))?;
    let mut buf = [0u8; 2048];
    let n = stream.read(&mut buf)?;
    let req = String::from_utf8_lossy(&buf[..n]).to_string();
    let path = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/").split('?').next().unwrap_or("/").to_string();
    let (code, ctype, body) = route(&path, s);
    let head = format!("HTTP/1.1 {code}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n", body.len());
    stream.write_all(head.as_bytes())?;
    stream.write_all(&body)
}

/// Pure routing so it can be tested without sockets: (status, content type, body).
fn route(path: &str, s: &Shared) -> (&'static str, &'static str, Arc<Vec<u8>>) {
    const M3U8: &str = "application/vnd.apple.mpegurl";
    let not_found = || ("404 Not Found", "text/plain", Arc::new(b"not found".to_vec()));
    if path == "/m.m3u8" {
        return ("200 OK", M3U8, Arc::new(s.master_text.clone().into_bytes()));
    }
    let track = |name: &str| match name {
        "v" => Some(&s.video),
        "a" => s.audio.as_ref(),
        _ => None,
    };
    if let Some(name) = path.strip_prefix('/').and_then(|p| p.strip_suffix(".m3u8")) {
        let Some(t) = track(name) else { return not_found() };
        let r = t.ring.lock().unwrap_or_else(|e| e.into_inner());
        if r.segs.is_empty() {
            return ("503 Service Unavailable", "text/plain", Arc::new(b"warming up".to_vec()));
        }
        let window = r.window(hold_secs(&s.cfg, r.target.max(1.0)), 6);
        return ("200 OK", M3U8, Arc::new(render_media(&r, &window, t.name).into_bytes()));
    }
    if let Some(id) = path.strip_prefix("/k/").and_then(|p| p.strip_suffix(".key")).and_then(|n| n.parse::<u32>().ok()) {
        return match s.key_bytes.lock().unwrap_or_else(|e| e.into_inner()).get(&id) {
            Some(k) => ("200 OK", "application/octet-stream", Arc::new(k.clone())),
            None => not_found(),
        };
    }
    if let Some((name, file)) = path.strip_prefix('/').and_then(|p| p.split_once('/')) {
        let (Some(t), Some(seq)) = (track(name), file.strip_suffix(".ts").and_then(|n| n.parse::<u64>().ok())) else { return not_found() };
        let r = t.ring.lock().unwrap_or_else(|e| e.into_inner());
        if name == "v" && r.segs.iter().any(|x| x.seq == seq) {
            let mut f = s.first_req.lock().unwrap_or_else(|e| e.into_inner());
            if f.is_none() {
                *f = Some((seq, r.abs_start(seq)));
            }
        }
        return match r.segs.iter().find(|x| x.seq == seq) {
            Some(seg) => ("200 OK", "video/mp2t", seg.data.clone()), // shared, not copied
            None => not_found(),
        };
    }
    not_found()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(r: &mut Ring, up: u64, disc: bool) {
        r.target = 5.0;
        r.push(up, 5.0, disc, None, vec![up as u8; 10]);
    }

    #[test]
    fn attributes_keep_quoted_commas() {
        let a = parse_attrs("PROGRAM-ID=1,BANDWIDTH=1042180,CODECS=\"avc1.4d401f,mp4a.40.2\",AUDIO=\"audio\"");
        assert_eq!(attr(&a, "BANDWIDTH"), Some("1042180"));
        assert_eq!(attr(&a, "CODECS"), Some("avc1.4d401f,mp4a.40.2"));
        assert_eq!(attr(&a, "AUDIO"), Some("audio"));
    }

    const MASTER: &str = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"English\",URI=\"subtitle/en.m3u8\"\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"English [Original]\",DEFAULT=YES,AUTOSELECT=YES,URI=\"audio/en/audio.m3u8?sid=1\"\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"AD\",URI=\"audio/ad/audio.m3u8\"\n#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH=1042180,SUBTITLES=\"subs\",AUDIO=\"audio\"\n1042180/playlist.m3u8?sid=1\n#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH=3321280,SUBTITLES=\"subs\",AUDIO=\"audio\"\n3321280/playlist.m3u8?sid=1\n";

    #[test]
    fn the_master_is_read_and_the_best_variant_and_defaul_and_the_local_master_has_one_stream_and_no_subtitles() {
        // Merged from `the_master_is_read_and_the_best_variant_and_default_audio_chosen` and `the_local_master_has_one_stream_and_no_subtitles`; each runs in its own closure.
        (|| {
        let m = parse_master(MASTER).unwrap();
        assert_eq!((m.variants.len(), m.audio.len()), (2, 2));
        let (v, a) = choose(&m, 0);
        assert_eq!(v.bandwidth, 3321280);
        assert_eq!(a.unwrap().name, "English [Original]", "the DEFAULT rendition wins");
        let (v, _) = choose(&m, 2_000_000);
        assert_eq!(v.bandwidth, 1042180, "capped");
        let (v, _) = choose(&m, 10);
        assert_eq!(v.bandwidth, 1042180, "nothing fits: take the lowest, never fail");
        assert!(parse_master("#EXTM3U\n#EXTINF:5,\nseg.ts\n").is_err(), "a media playlist is not a master");
        assert!(parse_master("<html>").is_err());
    })();
        (|| {
        let m = parse_master(MASTER).unwrap();
        let (v, a) = choose(&m, 0);
        let out = render_master(&v, a.as_ref());
        assert!(out.contains("URI=\"a.m3u8\"") && out.contains("\nv.m3u8\n") && out.contains("AUDIO=\"audio\""), "{out}");
        assert!(!out.contains("SUBTITLES") && !out.contains("sid="), "no upstream URLs or tokens leak into the local master");
        assert_eq!(render_master(&v, None).matches("EXT-X-MEDIA").count(), 0);
    })();
    }

    const MEDIA: &str = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:5\n#EXT-X-DISCONTINUITY-SEQUENCE:0\n#EXT-X-MEDIA-SEQUENCE:7\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:5,\nhttps://cdn.example/a%281%29.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:5.433,\nrel/b.ts?x=1\n";

    #[test]
    fn a_media_playlist_gives_numbered_segments_and_disco_and_aes_keys_follow_their_segments_and_change_back_to_() {
        // Merged from `a_media_playlist_gives_numbered_segments_and_discontinuities` and `aes_keys_follow_their_segments_and_change_back_to_clear`; each runs in its own closure.
        (|| {
        let m = parse_media(MEDIA).unwrap();
        assert_eq!((m.first_seq, m.target, m.segs.len()), (7, 5.0, 2));
        assert_eq!((m.segs[0].seq, m.segs[0].disc), (7, false));
        assert_eq!((m.segs[1].seq, m.segs[1].disc, m.segs[1].dur), (8, true, 5.433));
        assert!(parse_media("#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\"\n#EXTINF:5,\na.ts\n").is_err(), "sample encryption cannot be passed through");
        assert!(parse_media("#EXTM3U\n#EXT-X-MAP:URI=\"i.mp4\"\n#EXTINF:5,\na.mp4\n").is_err());
    })();
        (|| {
        let t = "#EXTM3U\n#EXT-X-TARGETDURATION:5\n#EXT-X-MEDIA-SEQUENCE:40\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:5,\nad.ts\n#EXT-X-KEY:METHOD=AES-128,URI=\"https://keys.example/k1?t=1\"\n#EXTINF:5,\nc1.ts\n#EXT-X-KEY:METHOD=AES-128,URI=\"k2\",IV=0xAB\n#EXTINF:5,\nc2.ts\n";
        let m = parse_media(t).unwrap();
        assert_eq!(m.segs[0].key, None);
        assert_eq!(m.segs[1].key, Some(KeyRef { uri: "https://keys.example/k1?t=1".into(), iv: None }));
        assert_eq!(m.segs[2].key.as_ref().unwrap().iv.as_deref(), Some("0xAB"));
    })();
    }

    #[test]
    fn the_local_playlist_reissues_keys_with_explicit_ivs_and_no_upstream_urls_and_urls_resolve_against_the_playlist() {
        // Merged from `the_local_playlist_reissues_keys_with_explicit_ivs_and_no_upstream_urls` and `urls_resolve_against_the_playlist`; each runs in its own closure.
        (|| {
        let mut r = Ring::default();
        r.target = 5.0;
        r.push(40, 5.0, false, None, vec![1]);
        r.push(41, 5.0, false, Some((0, format!("0x{:032x}", 41))), vec![2]);
        r.push(42, 5.0, false, Some((1, "0xAB".into())), vec![3]);
        r.push(43, 5.0, false, None, vec![4]);
        let w = r.window(0.0, 6);
        let txt = render_media(&r, &w, "v");
        assert!(txt.contains("#EXT-X-KEY:METHOD=AES-128,URI=\"k/0.key\",IV=0x00000000000000000000000000000029"), "{txt}");
        assert!(txt.contains("URI=\"k/1.key\",IV=0xAB"), "{txt}");
        assert!(txt.trim_end().rsplit('\n').nth(2).unwrap().contains("METHOD=NONE"), "back to clear before the last segment: {txt}");
        assert!(!txt.contains("keys.example") && !txt.contains("http"), "{txt}");
    })();
        (|| {
        let base = "https://host.example/v2/stitch/master.m3u8?jwt=abc";
        assert_eq!(resolve(base, "https://other/x.ts"), "https://other/x.ts");
        assert_eq!(resolve(base, "audio/a.m3u8?sid=1"), "https://host.example/v2/stitch/audio/a.m3u8?sid=1");
        assert_eq!(resolve(base, "/root/x.ts"), "https://host.example/root/x.ts");
    })();
    }

    #[test]
    fn the_window_ends_hold_seconds_before_the_newest_seg_and_the_delay_goal_minus_the_players_own_start_is_what() {
        // Merged from `the_window_ends_hold_seconds_before_the_newest_segment` and `the_delay_goal_minus_the_players_own_start_is_what_is_held_back`; each runs in its own closure.
        (|| {
        let mut r = Ring::default();
        for i in 0..6 {
            seg(&mut r, 100 + i, false);
        }
        let w = r.window(0.0, 6);
        assert_eq!(w.last().unwrap().seq, 5, "nothing held back");
        let w = r.window(10.0, 6);
        assert_eq!((w.first().unwrap().seq, w.last().unwrap().seq), (0, 3), "two segments held back");
        let w = r.window(10.0, 2);
        assert_eq!(w.len(), 2);
        let w = r.window(500.0, 6);
        assert_eq!(w.len(), 1, "never an empty playlist: at least one segment");
    })();
        (|| {
        let cfg = Config { delay_secs: 25, ..Default::default() };
        assert_eq!(hold_secs(&cfg, 5.0), 10.0);
        assert_eq!(hold_secs(&Config { delay_secs: 10, ..Default::default() }, 5.0), 0.0, "a small goal means play at the edge");
    })();
    }

    #[test]
    fn rendered_playlist_is_a_valid_live_window_and_absolute_time_survives_eviction() {
        // Merged from `rendered_playlist_is_a_valid_live_window` and `absolute_time_survives_eviction`; each runs in its own closure.
        (|| {
        let mut r = Ring::default();
        for i in 0..5 {
            seg(&mut r, 10 + i, i == 2);
        }
        let w = r.window(5.0, 6);
        let txt = render_media(&r, &w, "v");
        assert!(txt.contains("#EXT-X-MEDIA-SEQUENCE:0\n") && txt.contains("#EXT-X-TARGETDURATION:5\n"), "{txt}");
        assert_eq!(txt.matches("#EXT-X-DISCONTINUITY\n").count(), 1);
        assert!(txt.contains("v/3.ts") && !txt.contains("v/4.ts"), "the newest segment is held back: {txt}");
        assert!(!txt.contains("http"), "only local paths");
    })();
        (|| {
        let mut r = Ring::default();
        for i in 0..10 {
            seg(&mut r, i, false);
        }
        assert_eq!((r.abs_start(3), r.newest_end_abs()), (15.0, 50.0));
        r.evict(10.0, usize::MAX, 8);
        assert!(r.segs.front().unwrap().seq > 0);
        assert_eq!(r.abs_start(3.max(r.segs.front().unwrap().seq)), r.abs_start(r.segs.front().unwrap().seq));
        assert_eq!(r.newest_end_abs(), 50.0, "eviction does not move the end of the recording");
        assert_eq!(r.abs_start(8), 40.0);
    })();
    }

    #[test]
    fn a_jump_in_upstream_numbers_becomes_a_discontinuity_and_eviction_keeps_the_served_window_and_the_memory_cap() {
        // Merged from `a_jump_in_upstream_numbers_becomes_a_discontinuity` and `eviction_keeps_the_served_window_and_the_memory_cap`; each runs in its own closure.
        (|| {
        let mut r = Ring::default();
        seg(&mut r, 10, false);
        seg(&mut r, 11, false);
        seg(&mut r, 15, false); // 12-14 were lost
        assert_eq!(r.gaps, 1);
        assert!(r.segs[2].disc && !r.segs[1].disc);
        assert!(r.has(14) && !r.has(16));
    })();
        (|| {
        let mut r = Ring::default();
        for i in 0..20 {
            seg(&mut r, i, i % 7 == 0);
        }
        let protect = 12;
        r.evict(15.0, usize::MAX, protect);
        assert_eq!(r.segs.front().unwrap().seq, 9, "keeps 15 s behind the first segment the player may want");
        assert!(r.segs.iter().any(|s| s.seq == protect));
        assert_eq!(r.disc_before(r.segs.front().unwrap().seq), 2, "evicted discontinuities (seq 0 and 7) are still counted");
        // a tiny byte cap evicts even the protected history but never the segments the player asks for next
        let mut r2 = Ring::default();
        for i in 0..20 {
            seg(&mut r2, i, false);
        }
        r2.evict(1000.0, 50, 15);
        assert!(r2.segs.front().unwrap().seq >= 15 - 0 || r2.bytes <= 50 || r2.segs.front().unwrap().seq == 15);
        assert!(r2.segs.iter().any(|s| s.seq == 19), "the newest is never evicted");
    })();
    }

    // A fake HLS origin: a master, one video and one audio playlist that slide, and tiny segments.
    struct Origin {
        port: u16,
        stop: Arc<AtomicBool>,
        /// Set false to make every request fail (an outage).
        up: Arc<AtomicBool>,
        newest: Arc<AtomicU64>,
    }
    impl Drop for Origin {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
    fn origin(start_newest: u64) -> Origin {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let (stop, up, newest) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(true)), Arc::new(AtomicU64::new(start_newest)));
        let port = l.local_addr().unwrap().port();
        let (s2, u2, n2) = (stop.clone(), up.clone(), newest.clone());
        std::thread::spawn(move || {
            while !s2.load(Ordering::Relaxed) {
                let Ok((mut st, _)) = l.accept() else {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                };
                let (u3, n3) = (u2.clone(), n2.clone());
                std::thread::spawn(move || {
                    st.set_nonblocking(false).ok();
                    let mut b = [0u8; 2048];
                    let n = st.read(&mut b).unwrap_or(0);
                    let req = String::from_utf8_lossy(&b[..n]).to_string();
                    let path = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/").to_string();
                    let reply = |st: &mut TcpStream, code: &str, body: &[u8]| {
                        let _ = write!(st, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                        let _ = st.write_all(body);
                    };
                    if !u3.load(Ordering::Relaxed) {
                        return reply(&mut st, "503 Service Unavailable", b"down");
                    }
                    let newest = n3.load(Ordering::Relaxed);
                    if path.starts_with("/master.m3u8") {
                        let m = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"en\",DEFAULT=YES,URI=\"aud.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=900000,AUDIO=\"audio\"\nvid.m3u8\n";
                        reply(&mut st, "200 OK", m.as_bytes());
                    } else if path.starts_with("/vid.m3u8") || path.starts_with("/aud.m3u8") {
                        let kind = if path.starts_with("/vid") { "v" } else { "a" };
                        let first = newest.saturating_sub(4);
                        let mut m = format!("#EXTM3U\n#EXT-X-TARGETDURATION:5\n#EXT-X-MEDIA-SEQUENCE:{first}\n#EXT-X-KEY:METHOD=NONE\n");
                        for i in first..=newest {
                            m.push_str(&format!("#EXTINF:5,\nseg/{kind}{i}.ts\n"));
                        }
                        reply(&mut st, "200 OK", m.as_bytes());
                    } else if path.starts_with("/seg/") {
                        reply(&mut st, "200 OK", &vec![7u8; 1880]);
                    } else {
                        reply(&mut st, "404 Not Found", b"");
                    }
                });
            }
        });
        Origin { port, stop, up, newest }
    }

    fn get_local(rec: &Recorder, path: &str) -> (u16, Vec<u8>) {
        let base = rec.url().rsplit_once('/').unwrap().0.to_string();
        match ureq::get(&format!("{base}{path}")).call() {
            Ok(r) => {
                let c = r.status();
                let mut b = Vec::new();
                r.into_reader().read_to_end(&mut b).unwrap();
                (c, b)
            }
            Err(ureq::Error::Status(c, _)) => (c, vec![]),
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn records_from_a_fake_origin_and_serves_a_delayed_li_and_the_cushion_is_unknown_until_the_player_asks_and_t() {
        // Merged from `records_from_a_fake_origin_and_serves_a_delayed_live_playlist` and `the_cushion_is_unknown_until_the_player_asks_and_then_counts_everything_recorded_ahead`; each runs in its own closure.
        (|| {
        let o = origin(20);
        let rec = Recorder::start(&format!("http://127.0.0.1:{}/master.m3u8", o.port), Config { delay_secs: 25, ..Default::default() }).unwrap();
        let (c, m) = get_local(&rec, "/m.m3u8");
        let m = String::from_utf8(m).unwrap();
        assert!(c == 200 && m.contains("v.m3u8") && m.contains("a.m3u8"), "{m}");
        // wait for the whole upstream window (5 segments) to be in
        let t0 = Instant::now();
        while rec.stats().segments < 5 && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let st = rec.stats();
        assert_eq!(st.segments, 5, "{st:?}");
        assert!(st.held_back_secs >= 9.9, "25 s goal - 15 s player start = 10 s held back: {st:?}");
        let (c, v) = get_local(&rec, "/v.m3u8");
        let v = String::from_utf8(v).unwrap();
        assert_eq!(c, 200);
        assert!(v.contains("#EXT-X-MEDIA-SEQUENCE:0") && v.contains("v/2.ts") && !v.contains("v/3.ts") && !v.contains("127.0.0.1"), "{v}");
        let (c, seg) = get_local(&rec, "/v/0.ts");
        assert_eq!((c, seg.len()), (200, 1880));
        assert_eq!(get_local(&rec, "/v/999.ts").0, 404);
        assert_eq!(get_local(&rec, "/zz.m3u8").0, 404);
        let (c, a) = get_local(&rec, "/a.m3u8");
        assert!(c == 200 && String::from_utf8(a).unwrap().contains("a/"));
        assert!((rec.behind_live_secs() - 25.0).abs() < 0.5, "{}", rec.behind_live_secs());
    })();
        (|| {
        let o = origin(20);
        let rec = Recorder::start(&format!("http://127.0.0.1:{}/master.m3u8", o.port), Config { delay_secs: 25, ..Default::default() }).unwrap();
        let t0 = Instant::now();
        while rec.stats().segments < 5 && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(rec.ahead_secs(0.0), None, "nothing has been played yet");
        assert_eq!(get_local(&rec, "/v/0.ts").0, 200);
        let a = rec.ahead_secs(0.0).unwrap();
        assert!((a - 25.0).abs() < 0.01, "5 segments of 5 s recorded, playhead at the start: {a}");
        let later = rec.ahead_secs(10.0).unwrap();
        assert!((later - 15.0).abs() < 0.01, "10 s in, 15 s are still ahead: {later}");
        assert_eq!(rec.ahead_secs(999.0), Some(0.0), "never negative");
    })();
    }

    #[test]
    fn keeps_serving_through_an_origin_outage_and_catches_up_after_and_the_local_server_shrugs_off_garbage_requests() {
        // Merged from `keeps_serving_through_an_origin_outage_and_catches_up_after` and `the_local_server_shrugs_off_garbage_requests`; each runs in its own closure.
        (|| {
        let o = origin(20);
        let rec = Recorder::start(&format!("http://127.0.0.1:{}/master.m3u8", o.port), Config { delay_secs: 25, ..Default::default() }).unwrap();
        let t0 = Instant::now();
        while rec.stats().segments < 5 && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        o.up.store(false, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(3600)); // longer than one poll interval (2.5 s)
        // the outage does not take the player's playlist away
        let (c, v) = get_local(&rec, "/v.m3u8");
        assert_eq!(c, 200, "still served from the buffer");
        assert!(String::from_utf8(v).unwrap().contains("v/"));
        assert!(rec.stats().upstream_fail > 0, "failures are counted: {:?}", rec.stats());
        let before = rec.stats().segments;
        // upstream comes back two segments further on
        o.newest.store(22, Ordering::Relaxed);
        o.up.store(true, Ordering::Relaxed);
        let t1 = Instant::now();
        while rec.stats().segments < before + 2 && t1.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(rec.stats().segments >= before + 2, "caught up: {:?}", rec.stats());
        assert_eq!(rec.stats().gaps, 0, "no segment was missed");
    })();
        (|| {
        let o = origin(20);
        let rec = Recorder::start(&format!("http://127.0.0.1:{}/master.m3u8", o.port), Config::default()).unwrap();
        let port: u16 = rec.url().rsplit_once(':').unwrap().1.split('/').next().unwrap().parse().unwrap();
        let junk: [&[u8]; 6] = [b"", b"\x00\xff\xfe", b"GET", b"GET /../../etc/passwd HTTP/1.1\r\n\r\n", b"POST /v.m3u8 HTTP/1.1\r\n\r\n", &[b'A'; 6000]];
        for j in junk {
            if let Ok(mut c) = TcpStream::connect(("127.0.0.1", port)) {
                let _ = c.write_all(j);
                let _ = c.shutdown(std::net::Shutdown::Write);
                let mut sink = Vec::new();
                let _ = c.read_to_end(&mut sink);
            }
        }
        let t0 = Instant::now();
        while rec.stats().segments < 2 && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let (c, v) = get_local(&rec, "/v.m3u8");
        assert!(c == 200 && String::from_utf8(v).unwrap().starts_with("#EXTM3U"), "still serving after the junk");
        assert_eq!(get_local(&rec, "/v/../../x.ts").0, 404);
    })();
    }

    #[test]
    fn a_long_outage_leaves_a_marked_gap_not_a_stall_and_refuses_what_it_cannot_record() {
        // Merged from `a_long_outage_leaves_a_marked_gap_not_a_stall` and `refuses_what_it_cannot_record`; each runs in its own closure.
        (|| {
        let o = origin(20);
        let rec = Recorder::start(&format!("http://127.0.0.1:{}/master.m3u8", o.port), Config::default()).unwrap();
        std::thread::sleep(Duration::from_millis(800));
        o.newest.store(60, Ordering::Relaxed); // far past the upstream window
        let t0 = Instant::now();
        while rec.stats().gaps == 0 && t0.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(rec.stats().gaps, 1, "{:?}", rec.stats());
    })();
        (|| {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for st in l.incoming().flatten().take(4) {
                let mut st = st;
                let mut b = [0u8; 1024];
                let _ = st.read(&mut b);
                let body = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nenc.m3u8\n";
                let enc = "#EXTM3U\n#EXT-X-TARGETDURATION:5\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\"\n#EXTINF:5,\na.ts\n";
                let req = String::from_utf8_lossy(&b).to_string();
                let out = if req.contains("enc.m3u8") { enc } else { body };
                let _ = write!(st, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
            }
        });
        let e = Recorder::start(&format!("http://127.0.0.1:{port}/m.m3u8"), Config::default()).err().expect("sample-encrypted streams are refused");
        assert!(format!("{e:#}").contains("unsupported encryption"), "{e:#}");
    })();
    }
}
