//! Pluto TV robustness: a disk cache for the channel list, categories and guide (stale-while-revalidate,
//! served when Pluto is slow or down), a playback health model (buffer depth, stalls, reconnects) and the
//! text shown on screen. Pure Rust, no GTK and no network, so all of it is tested headless.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

// ------------------------------------------------------------------ disk cache ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Channels,
    Categories,
    Guide,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Channels, Kind::Categories, Kind::Guide];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Channels => "Channels",
            Kind::Categories => "Categories",
            Kind::Guide => "Guide",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Kind::Channels => "channels.json",
            Kind::Categories => "categories.json",
            Kind::Guide => "guide.json",
        }
    }

    /// Younger than this: use as is, no refresh needed.
    pub fn fresh_secs(self) -> i64 {
        match self {
            Kind::Channels | Kind::Categories => 6 * 3600,
            Kind::Guide => 15 * 60,
        }
    }

    /// Older than this: too old to show even when Pluto is unreachable.
    pub fn max_stale_secs(self) -> i64 {
        match self {
            Kind::Channels | Kind::Categories => 14 * 24 * 3600,
            Kind::Guide => 12 * 3600,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cached {
    pub body: String,
    pub age_secs: i64,
    pub fresh: bool,
}

#[derive(Debug, Clone)]
pub struct DiskCache {
    root: PathBuf,
}

impl Default for DiskCache {
    fn default() -> Self {
        Self::default_location()
    }
}

impl DiskCache {
    pub fn default_location() -> Self {
        Self::at(dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("pluto"))
    }

    pub fn at(root: PathBuf) -> Self {
        Self { root }
    }

    /// Write `body` atomically (a crash mid-write never leaves a half file that would be served).
    pub fn store(&self, kind: Kind, body: &str, now: i64) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let env = serde_json::json!({ "saved_at": now, "body": body });
        let tmp = self.root.join(format!("{}.tmp", kind.file()));
        std::fs::write(&tmp, serde_json::to_vec(&env)?)?;
        std::fs::rename(tmp, self.root.join(kind.file()))
    }

    /// The saved body if it exists, parses and is not past `max_stale_secs`. A corrupt file counts as missing.
    pub fn load(&self, kind: Kind, now: i64) -> Option<Cached> {
        let raw = std::fs::read(self.root.join(kind.file())).ok()?;
        let v: serde_json::Value = serde_json::from_slice(&raw).ok()?;
        let saved = v.get("saved_at")?.as_i64()?;
        let body = v.get("body")?.as_str()?.to_string();
        let age = (now - saved).max(0);
        if age > kind.max_stale_secs() || body.is_empty() {
            return None;
        }
        Some(Cached { body, age_secs: age, fresh: age <= kind.fresh_secs() })
    }

    pub fn clear(&self) {
        for k in Kind::ALL {
            let _ = std::fs::remove_file(self.root.join(k.file()));
        }
    }

    /// A sentence for Settings: what is saved and how big it is.
    pub fn summary(&self, now: i64) -> String {
        let parts: Vec<String> = Kind::ALL.iter().filter_map(|&k| self.load(k, now).map(|c| format!("{} {} old", k.label().to_lowercase(), fmt_age(c.age_secs)))).collect();
        if parts.is_empty() {
            "Nothing saved yet".to_string()
        } else {
            format!("Saved: {} ({:.0} KB)", parts.join(", "), self.bytes() as f64 / 1024.0)
        }
    }

    /// Bytes on disk (for the report).
    pub fn bytes(&self) -> u64 {
        Kind::ALL.iter().filter_map(|k| std::fs::metadata(self.root.join(k.file())).ok()).map(|m| m.len()).sum()
    }
}

/// One line per event in `<cache>/pluto/health.log` (stalls, reconnects, a summary every 30 s of live playback),
/// so a bad session can be read afterwards without a terminal. Trimmed to the last ~200 KB.
pub fn append_health_log(root: &std::path::Path, line: &str) {
    use std::io::Write;
    let path = root.join("health.log");
    let _ = std::fs::create_dir_all(root);
    if std::fs::metadata(&path).map(|m| m.len() > 200_000).unwrap_or(false) {
        if let Ok(old) = std::fs::read_to_string(&path) {
            let keep: String = old.lines().rev().take(800).collect::<Vec<_>>().into_iter().rev().map(|l| format!("{l}\n")).collect();
            let _ = std::fs::write(&path, keep);
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{} {}", chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ"), line);
    }
}

impl DiskCache {
    pub fn root(&self) -> &std::path::Path {
        &self.root
    }
}

// ----------------------------------------------------------------------- stats ---

/// Where the data on screen came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    None,
    /// Straight from Pluto just now.
    Network,
    /// From disk, young enough to need no refresh.
    DiskFresh,
    /// From disk, old: refresh pending or failed.
    DiskStale,
}

#[derive(Debug, Clone, Default)]
struct KindState {
    source: Option<Source>,
    age_secs: Option<i64>,
    refresh_ok: u32,
    refresh_fail: u32,
    last_error: Option<String>,
}

#[derive(Debug, Default)]
struct Inner {
    kinds: HashMap<Kind, KindState>,
    hits: u32,
    stale_hits: u32,
    misses: u32,
}

/// Shared, cheap to clone; the UI reads `report()` and the loaders call the `note_*` methods.
#[derive(Debug, Clone, Default)]
pub struct Stats(Arc<Mutex<Inner>>);

#[derive(Debug, Clone, PartialEq)]
pub struct KindReport {
    pub kind: Kind,
    pub source: Source,
    pub age_secs: Option<i64>,
    pub refresh_ok: u32,
    pub refresh_fail: u32,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub kinds: Vec<KindReport>,
    pub hits: u32,
    pub stale_hits: u32,
    pub misses: u32,
}

impl Stats {
    pub fn note_served(&self, kind: Kind, c: &Cached) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if c.fresh {
            g.hits += 1;
        } else {
            g.stale_hits += 1;
        }
        let k = g.kinds.entry(kind).or_default();
        k.source = Some(if c.fresh { Source::DiskFresh } else { Source::DiskStale });
        k.age_secs = Some(c.age_secs);
    }

    pub fn note_miss(&self, _kind: Kind) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).misses += 1;
    }

    pub fn note_refreshed(&self, kind: Kind) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let k = g.kinds.entry(kind).or_default();
        k.source = Some(Source::Network);
        k.age_secs = Some(0);
        k.refresh_ok += 1;
        k.last_error = None;
    }

    pub fn note_refresh_failed(&self, kind: Kind, err: &str) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let k = g.kinds.entry(kind).or_default();
        k.refresh_fail += 1;
        k.last_error = Some(err.chars().take(120).collect());
    }

    /// Age of what is on screen, moved forward to `elapsed` seconds after it was loaded.
    pub fn report(&self, since_load_secs: i64) -> Report {
        let g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let kinds = Kind::ALL
            .iter()
            .map(|&kind| {
                let s = g.kinds.get(&kind).cloned().unwrap_or_default();
                KindReport {
                    kind,
                    source: s.source.unwrap_or(Source::None),
                    age_secs: s.age_secs.map(|a| a + since_load_secs.max(0)),
                    refresh_ok: s.refresh_ok,
                    refresh_fail: s.refresh_fail,
                    last_error: s.last_error,
                }
            })
            .collect();
        Report { kinds, hits: g.hits, stale_hits: g.stale_hits, misses: g.misses }
    }
}

pub fn fmt_age(secs: i64) -> String {
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86400 => format!("{}h {}m", s / 3600, (s % 3600) / 60),
        s => format!("{}d", s / 86400),
    }
}

impl Report {
    /// Lines for the stats overlay.
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!("Pluto cache   {} hit / {} stale / {} miss", self.hits, self.stale_hits, self.misses)];
        for k in &self.kinds {
            let src = match k.source {
                Source::None => "not loaded".to_string(),
                Source::Network => "live from Pluto".to_string(),
                Source::DiskFresh => format!("disk, {} old", k.age_secs.map(fmt_age).unwrap_or_default()),
                Source::DiskStale => format!("disk, STALE {}", k.age_secs.map(fmt_age).unwrap_or_default()),
            };
            let fail = if k.refresh_fail > 0 { format!(" · {} refresh failed", k.refresh_fail) } else { String::new() };
            out.push(format!("  {:<11} {src}{fail}", k.kind.label()));
        }
        out
    }

    /// One short line for the Live page when something is not fully live.
    pub fn banner(&self) -> Option<String> {
        let worst = self.kinds.iter().filter(|k| matches!(k.source, Source::DiskStale | Source::DiskFresh)).max_by_key(|k| k.age_secs.unwrap_or(0))?;
        let failing = self.kinds.iter().any(|k| k.refresh_fail > 0 && k.source != Source::Network);
        if failing {
            Some(format!("Pluto is not answering: showing saved {} ({} old)", worst.kind.label().to_lowercase(), fmt_age(worst.age_secs.unwrap_or(0))))
        } else if worst.source == Source::DiskStale {
            Some(format!("Showing saved {} ({} old), refreshing…", worst.kind.label().to_lowercase(), fmt_age(worst.age_secs.unwrap_or(0))))
        } else {
            None
        }
    }
}

// ---------------------------------------------------------------- stream health ---

/// Buffer goal for the demuxer on a live channel, in seconds. A live playlist only holds a few segments, so
/// what can actually be held is bounded by the stream's live window; the goal is the cap, not a promise.
pub const BASE_TARGET_SECS: u32 = 30;
pub const MAX_TARGET_SECS: u32 = 90;

/// A stall makes the next buffer deeper: a connection that hiccups needs more cushion.
pub fn target_for(stalls: u32) -> u32 {
    (BASE_TARGET_SECS + 15 * stalls).min(MAX_TARGET_SECS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Unknown,
    Good,
    Low,
    Critical,
    Stalled,
}

#[derive(Debug, Clone, Default)]
pub struct Health {
    pub stalls: u32,
    pub stalled_ms: u64,
    /// Reconnects since the stream last played smoothly (drives the retry limit and back-off).
    pub reconnects: u32,
    /// Reconnects on this channel in total (for the report).
    pub reconnects_total: u32,
    /// Seconds downloaded and decoded ahead of the picture.
    pub buffered_secs: Option<f64>,
    /// How far behind the live edge the picture is.
    pub to_live_secs: Option<f64>,
    pub bandwidth_bps: u64,
    pub target_secs: u32,
    last_pos: f64,
    last_move_ms: u64,
    stalled_since: Option<u64>,
    started_ms: u64,
    smooth_since_ms: u64,
    last_summary_ms: u64,
    on_demand: bool,
}

/// A reconnect is forgiven after this long of smooth playback.
const FORGIVE_AFTER_MS: u64 = 20_000;
/// Give up (and say so) after this many reconnects in a row.
pub const MAX_RECONNECTS: u32 = 4;

/// Wait before reconnect number `n` (0-based): quick first, then patient.
pub fn reconnect_delay_ms(n: u32) -> u64 {
    [0, 1000, 3000, 6000].get(n as usize).copied().unwrap_or(10_000)
}

/// Position frozen this long while "playing" counts as a stall.
const STALL_AFTER_MS: u64 = 1500;

impl Health {
    pub fn new(now_ms: u64) -> Self {
        Self { target_secs: BASE_TARGET_SECS, last_move_ms: now_ms, started_ms: now_ms, smooth_since_ms: now_ms, last_pos: -1.0, ..Default::default() }
    }

    /// A fresh health record for another channel: the buffer goal learned from stalls carries over.
    pub fn next_channel(&self, now_ms: u64) -> Self {
        let mut h = Self::new(now_ms);
        h.target_secs = self.target_secs;
        h
    }

    /// How long the current stall has lasted (0 when not stalled).
    pub fn stalled_for_ms(&self, now_ms: u64) -> u64 {
        self.stalled_since.map(|s| now_ms.saturating_sub(s)).unwrap_or(0)
    }

    pub fn last_summary_ms(&self) -> u64 {
        self.last_summary_ms
    }

    pub fn mark_summary(&mut self, now_ms: u64) {
        self.last_summary_ms = now_ms;
    }

    pub fn can_reconnect(&self) -> bool {
        self.reconnects < MAX_RECONNECTS
    }

    /// Feed one reading (the UI calls this every tick).
    pub fn sample(&mut self, pos: f64, playing: bool, buffered: Option<f64>, to_live: Option<f64>, bandwidth_bps: u64, now_ms: u64) {
        self.buffered_secs = buffered;
        self.to_live_secs = to_live;
        if bandwidth_bps > 0 {
            self.bandwidth_bps = bandwidth_bps;
        }
        if !playing {
            // Paused by the user is not a stall.
            self.last_move_ms = now_ms;
            self.stalled_since = None;
            return;
        }
        if self.reconnects > 0 && self.stalled_since.is_none() && now_ms.saturating_sub(self.smooth_since_ms) >= FORGIVE_AFTER_MS {
            self.reconnects = 0;
        }
        if (pos - self.last_pos).abs() > 0.05 {
            self.last_pos = pos;
            self.last_move_ms = now_ms;
            if let Some(s) = self.stalled_since.take() {
                self.stalled_ms += now_ms.saturating_sub(s);
            }
        } else if self.stalled_since.is_none() && now_ms.saturating_sub(self.last_move_ms) >= STALL_AFTER_MS {
            self.stalled_since = Some(self.last_move_ms);
            self.smooth_since_ms = now_ms;
            self.stalls += 1;
            self.target_secs = target_for(self.stalls);
        }
    }

    pub fn note_reconnect(&mut self, now_ms: u64) {
        self.reconnects += 1;
        self.reconnects_total += 1;
        self.smooth_since_ms = now_ms;
    }

    /// A file or YouTube video (not a live channel): the decoder queues hold less, so the cut-offs are lower.
    pub fn set_on_demand(&mut self, on_demand: bool) {
        self.on_demand = on_demand;
    }

    pub fn level(&self) -> Level {
        if self.stalled_since.is_some() {
            return Level::Stalled;
        }
        match self.buffered_secs {
            None => Level::Unknown,
            // A live HLS channel holds only a few seconds; these cut-offs fit that, not a movie file.
            Some(b) if b < if self.on_demand { 0.15 } else { 0.4 } => Level::Critical,
            Some(b) if b < if self.on_demand { 0.5 } else { 1.2 } => Level::Low,
            Some(_) => Level::Good,
        }
    }

    /// "Cache 18s / 30s · 3.2 Mbps" for the always-on badge.
    pub fn badge(&self) -> String {
        let buf = self.buffered_secs.map(|b| format!("{b:.1}s")).unwrap_or_else(|| "…".into());
        let rate = if self.bandwidth_bps > 0 { format!(" · {:.0} Mbps", self.bandwidth_bps as f64 / 1e6) } else { String::new() };
        let tail = match self.level() {
            Level::Stalled => " · REBUFFERING".to_string(),
            _ if self.stalls > 0 => format!(" · {} stall{}", self.stalls, if self.stalls == 1 { "" } else { "s" }),
            _ => String::new(),
        };
        format!("Cache {buf} ahead{rate}{tail}")
    }

    pub fn css_class(&self) -> &'static str {
        match self.level() {
            Level::Good => "nv-cache-good",
            Level::Low | Level::Unknown => "nv-cache-low",
            Level::Critical | Level::Stalled => "nv-cache-bad",
        }
    }

    pub fn lines(&self, now_ms: u64) -> Vec<String> {
        let bar = match self.buffered_secs {
            // Full bar at 4 s: that is a comfortable cushion on a live HLS channel.
            Some(b) => {
                let n = ((b / 4.0) * 20.0).round().clamp(0.0, 20.0) as usize;
                format!("[{}{}] {:.1}s ahead", "#".repeat(n), "-".repeat(20 - n), b)
            }
            None => "(measuring)".into(),
        };
        vec![
            format!("Stream cache {bar}"),
            format!("Behind live  {}", self.to_live_secs.map(|s| format!("{s:.1}s")).unwrap_or_else(|| "n/a".into())),
            format!("Download     {}", if self.bandwidth_bps > 0 { format!("{:.1} Mbps", self.bandwidth_bps as f64 / 1e6) } else { "measuring".into() }),
            format!("Stalls       {} ({:.1}s total) · reconnects {}", self.stalls, self.stalled_ms as f64 / 1000.0, self.reconnects_total),
            format!("Buffer goal  {}s (grows after a stall) · on channel {}", self.target_secs, fmt_age((now_ms.saturating_sub(self.started_ms) / 1000) as i64)),
        ]
    }
}

/// The text and colour class of the player's top bar: what is playing, the buffer, the stream rate and the
/// network connection. `recording` is the recording buffer's cushion in seconds when one is running.
pub fn bar_text(source: &str, h: &Health, recording: Option<f64>, net: &crate::netinfo::Snapshot) -> (String, &'static str) {
    use crate::netinfo::Quality;
    let mut parts = vec![source.to_string()];
    parts.push(match (recording, h.buffered_secs) {
        (Some(r), _) => format!("Recording buffer {r:.0} s"),
        (None, Some(b)) => format!("Buffer {b:.1} s"),
        (None, None) => "Buffer …".into(),
    });
    if h.level() == Level::Stalled {
        parts.push("REBUFFERING".into());
    } else if h.stalls > 0 {
        parts.push(format!("{} stall{}", h.stalls, if h.stalls == 1 { "" } else { "s" }));
    }
    if h.bandwidth_bps > 0 {
        parts.push(format!("Stream ↓ {:.0} Mbps", h.bandwidth_bps as f64 / 1e6));
    } else if net.rx_mbps_now >= 0.2 {
        parts.push(format!("Network ↓ {:.1} Mbps", net.rx_mbps_now));
    }
    if net.valid {
        parts.push(net.link_text());
        parts.push(net.rtt_text());
    }
    let net_q = if net.valid { net.quality() } else { Quality::Good };
    let class = match (h.level(), net_q) {
        (Level::Stalled | Level::Critical, _) | (_, Quality::Bad) => "nv-cache-bad",
        (Level::Low, _) | (_, Quality::Weak) => "nv-cache-low",
        (Level::Unknown, _) => "nv-cache-low",
        _ => "nv-cache-good",
    };
    (parts.join("   ·   "), class)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> DiskCache {
        let d = std::env::temp_dir().join(format!("nv-pluto-cache-{}-{}", std::process::id(), rand_id()));
        DiskCache::at(d)
    }

    fn rand_id() -> u128 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    }

    #[test]
    fn stored_data_comes_back_fresh_then_stale_then_expires_and_the_summary_says_what_is_saved() {
        // Merged from `stored_data_comes_back_fresh_then_stale_then_expires` and `the_summary_says_what_is_saved`; each runs in its own closure.
        (|| {
        let c = tmp();
        c.store(Kind::Guide, "{\"x\":1}", 1000).unwrap();
        let fresh = c.load(Kind::Guide, 1000 + 60).unwrap();
        assert!(fresh.fresh && fresh.age_secs == 60 && fresh.body == "{\"x\":1}");
        let stale = c.load(Kind::Guide, 1000 + 3600).unwrap();
        assert!(!stale.fresh, "an hour-old guide is stale but still usable");
        assert!(c.load(Kind::Guide, 1000 + 13 * 3600).is_none(), "a guide older than 12h is not shown");
        assert!(c.load(Kind::Channels, 1000).is_none(), "other kinds are separate");
        let _ = std::fs::remove_dir_all(&c.root);
    })();
        (|| {
        let c = tmp();
        assert_eq!(c.summary(0), "Nothing saved yet");
        c.store(Kind::Channels, "{\"data\":[]}", 1000).unwrap();
        c.store(Kind::Guide, "[]", 1000).unwrap();
        let s = c.summary(1000 + 7200);
        assert!(s.starts_with("Saved: channels 2h 0m old, guide") && s.ends_with("KB)"), "{s}");
        let _ = std::fs::remove_dir_all(&c.root);
    })();
    }

    #[test]
    fn a_corrupt_file_is_a_miss_not_a_crash_and_store_overwrites_and_leaves_no_temp_file() {
        // Merged from `a_corrupt_file_is_a_miss_not_a_crash` and `store_overwrites_and_leaves_no_temp_file`; each runs in its own closure.
        (|| {
        let c = tmp();
        std::fs::create_dir_all(&c.root).unwrap();
        std::fs::write(c.root.join("channels.json"), b"{not json").unwrap();
        assert!(c.load(Kind::Channels, 5).is_none());
        std::fs::write(c.root.join("channels.json"), br#"{"saved_at":1,"body":""}"#).unwrap();
        assert!(c.load(Kind::Channels, 5).is_none(), "an empty body is never served");
        let _ = std::fs::remove_dir_all(&c.root);
    })();
        (|| {
        let c = tmp();
        c.store(Kind::Channels, "one", 10).unwrap();
        c.store(Kind::Channels, "two", 20).unwrap();
        assert_eq!(c.load(Kind::Channels, 20).unwrap().body, "two");
        assert!(!c.root.join("channels.json.tmp").exists());
        assert!(c.bytes() > 0);
        c.clear();
        assert!(c.load(Kind::Channels, 20).is_none());
        let _ = std::fs::remove_dir_all(&c.root);
    })();
    }

    #[test]
    fn stats_report_where_each_kind_came_from_and_banner_explains_stale_and_failing_data() {
        // Merged from `stats_report_where_each_kind_came_from` and `banner_explains_stale_and_failing_data`; each runs in its own closure.
        (|| {
        let s = Stats::default();
        s.note_served(Kind::Channels, &Cached { body: "x".into(), age_secs: 7200, fresh: true });
        s.note_served(Kind::Guide, &Cached { body: "x".into(), age_secs: 1800, fresh: false });
        s.note_miss(Kind::Categories);
        let r = s.report(30);
        assert_eq!((r.hits, r.stale_hits, r.misses), (1, 1, 1));
        let ch = &r.kinds[0];
        assert_eq!((ch.source, ch.age_secs), (Source::DiskFresh, Some(7230)), "age keeps growing after load");
        assert_eq!(r.kinds[1].source, Source::None);
        assert_eq!(r.kinds[2].source, Source::DiskStale);
        s.note_refreshed(Kind::Guide);
        let r = s.report(0);
        assert_eq!((r.kinds[2].source, r.kinds[2].age_secs), (Source::Network, Some(0)));
    })();
        (|| {
        let s = Stats::default();
        assert!(s.report(0).banner().is_none(), "nothing loaded, nothing to say");
        s.note_served(Kind::Guide, &Cached { body: "x".into(), age_secs: 3000, fresh: false });
        assert!(s.report(0).banner().unwrap().contains("refreshing"));
        s.note_refresh_failed(Kind::Guide, "HTTP 503");
        let b = s.report(0).banner().unwrap();
        assert!(b.contains("not answering") && b.contains("guide") && b.contains("50m"), "{b}");
        s.note_refreshed(Kind::Guide);
        assert!(s.report(0).banner().is_none(), "recovered");
        let lines = s.report(0).lines().join("\n");
        assert!(lines.contains("Guide") && lines.contains("live from Pluto"), "{lines}");
    })();
    }

    #[test]
    fn buffer_target_grows_with_stalls_and_is_capped_and_a_frozen_position_is_one_stall_and_it_is_timed() {
        // Merged from `buffer_target_grows_with_stalls_and_is_capped` and `a_frozen_position_is_one_stall_and_it_is_timed`; each runs in its own closure.
        (|| {
        assert_eq!(target_for(0), 30);
        assert_eq!(target_for(1), 45);
        assert_eq!(target_for(2), 60);
        assert_eq!(target_for(50), MAX_TARGET_SECS);
    })();
        (|| {
        let mut h = Health::new(0);
        h.sample(10.0, true, Some(2.0), None, 3_000_000, 100);
        h.sample(10.5, true, Some(20.0), None, 3_000_000, 600);
        assert_eq!(h.level(), Level::Good);
        // frozen for 2 s
        h.sample(10.5, true, Some(1.0), None, 0, 1200);
        assert_eq!(h.stalls, 0, "not yet");
        h.sample(10.5, true, Some(0.5), None, 0, 2200);
        assert_eq!((h.stalls, h.level()), (1, Level::Stalled));
        h.sample(10.5, true, Some(0.5), None, 0, 3000);
        assert_eq!(h.stalls, 1, "still the same stall");
        assert_eq!(h.target_secs, 45, "the next buffer is deeper");
        assert!(h.badge().contains("REBUFFERING"));
        h.sample(11.0, true, Some(0.8), None, 0, 4600);
        assert_eq!(h.level(), Level::Low);
        assert!(h.stalled_ms >= 3000, "{}", h.stalled_ms);
        assert!(h.badge().contains("1 stall"));
    })();
    }

    #[test]
    fn reconnects_are_limited_backed_off_and_forgiven_and_health_log_appends_and_trims() {
        // Merged from `reconnects_are_limited_backed_off_and_forgiven` and `health_log_appends_and_trims`; each runs in its own closure.
        (|| {
        let mut h = Health::new(0);
        for n in 0..MAX_RECONNECTS {
            assert!(h.can_reconnect(), "attempt {n}");
            h.note_reconnect(1000);
        }
        assert!(!h.can_reconnect(), "stop after {MAX_RECONNECTS}");
        assert_eq!((reconnect_delay_ms(0), reconnect_delay_ms(1), reconnect_delay_ms(3), reconnect_delay_ms(9)), (0, 1000, 6000, 10_000));
        // smooth playback for 20 s earns the attempts back
        let mut t = 1000;
        let mut pos = 1.0;
        while t < 1000 + FORGIVE_AFTER_MS + 2000 {
            t += 500;
            pos += 0.5;
            h.sample(pos, true, Some(2.0), None, 0, t);
        }
        assert!(h.can_reconnect() && h.reconnects_total == MAX_RECONNECTS);
        let next = h.next_channel(t);
        assert_eq!((next.reconnects, next.target_secs), (0, h.target_secs));
    })();
        (|| {
        let d = std::env::temp_dir().join(format!("nv-health-{}", std::process::id()));
        append_health_log(&d, "first");
        append_health_log(&d, "second");
        let t = std::fs::read_to_string(d.join("health.log")).unwrap();
        assert!(t.lines().count() == 2 && t.contains("first") && t.contains("second"));
        let big = "x".repeat(300);
        for _ in 0..800 {
            append_health_log(&d, &big);
        }
        append_health_log(&d, "last");
        let t = std::fs::read_to_string(d.join("health.log")).unwrap();
        assert!(t.len() < 400_000 && t.trim_end().ends_with("last"), "{}", t.len());
        let _ = std::fs::remove_dir_all(d);
    })();
    }

    #[test]
    fn stalled_for_counts_from_the_freeze_and_the_bar_combines_buffer_stream_and_network() {
        // Merged from `stalled_for_counts_from_the_freeze` and `the_bar_combines_buffer_stream_and_network`; each runs in its own closure.
        (|| {
        let mut h = Health::new(0);
        h.sample(1.0, true, Some(2.0), None, 0, 100);
        h.sample(1.0, true, Some(0.0), None, 0, 2000);
        assert!(h.stalled_for_ms(5100) >= 5000 - 100);
        assert_eq!(Health::new(0).stalled_for_ms(9999), 0);
    })();
        (|| {
        use crate::netinfo::{LinkKind, Snapshot};
        let mut h = Health::new(0);
        h.sample(1.0, true, Some(2.0), None, 34_000_000, 10);
        let net = Snapshot { kind: LinkKind::Wifi, ssid: Some("Home".into()), freq_mhz: Some(5180), signal_dbm: Some(-52), rtt_ms: Some(9.0), valid: true, host: "h".into(), ..Default::default() };
        let (t, c) = bar_text("Pluto TV · Live", &h, Some(24.0), &net);
        assert!(t.contains("Pluto TV · Live") && t.contains("Recording buffer 24 s") && t.contains("Stream ↓ 34 Mbps") && t.contains("Wi-Fi Home") && t.contains("RTT 9 ms"), "{t}");
        assert_eq!(c, "nv-cache-good");
        let weak = Snapshot { signal_dbm: Some(-72), ..net.clone() };
        assert_eq!(bar_text("Jellyfin", &h, None, &weak).1, "nv-cache-low", "a weak signal turns the bar amber even while the buffer is fine");
        let (t, _) = bar_text("YouTube", &Health::new(0), None, &Snapshot::default());
        assert!(t.contains("Buffer …") && !t.contains("RTT"), "{t}");
        h.sample(1.0, true, Some(0.0), None, 0, 3000);
        let (t, c) = bar_text("Jellyfin", &h, None, &net);
        assert!(t.contains("REBUFFERING") && c == "nv-cache-bad", "{t}");
    })();
    }

    #[test]
    fn on_demand_video_is_not_flagged_for_a_normal_decoder_queue_and_pausing_is_not_a_stall() {
        // Merged from `on_demand_video_is_not_flagged_for_a_normal_decoder_queue` and `pausing_is_not_a_stall`; each runs in its own closure.
        (|| {
        let mut h = Health::new(0);
        h.sample(1.0, true, Some(0.9), None, 0, 10);
        assert_eq!(h.level(), Level::Low, "live: 0.9 s is thin");
        h.set_on_demand(true);
        assert_eq!(h.level(), Level::Good, "a file with 0.9 s queued is healthy");
        h.sample(2.0, true, Some(0.3), None, 0, 20);
        assert_eq!(h.level(), Level::Low);
        h.sample(3.0, true, Some(0.05), None, 0, 30);
        assert_eq!(h.level(), Level::Critical);
    })();
        (|| {
        let mut h = Health::new(0);
        h.sample(5.0, true, Some(20.0), None, 0, 100);
        for t in 1..20u64 {
            h.sample(5.0, false, Some(20.0), None, 0, 100 + t * 1000);
        }
        assert_eq!(h.stalls, 0);
    })();
    }

    #[test]
    fn levels_follow_buffer_depth() {
        let mut h = Health::new(0);
        assert_eq!(h.level(), Level::Unknown);
        h.sample(1.0, true, Some(0.2), None, 0, 10);
        assert_eq!(h.level(), Level::Critical);
        h.sample(2.0, true, Some(0.8), None, 0, 20);
        assert_eq!(h.level(), Level::Low);
        h.sample(3.0, true, Some(3.0), Some(2.5), 0, 30);
        assert_eq!((h.level(), h.css_class()), (Level::Good, "nv-cache-good"));
        assert!(h.lines(60_000).join("\n").contains("ahead"));
    }
}
