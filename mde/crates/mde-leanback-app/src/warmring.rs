//! Channel ring buffers in the app (EPIC-CACHE C1): the channel you are on and the ones before and after it are buffered in the
//! background, and tuning a buffered channel plays from the local buffer, so the picture comes up at once.
//!
//! The buffers live in the runtime directory (memory-backed), not on the disk: a few channels buffered all evening would otherwise
//! write many gigabytes a day. They stop by themselves after a few minutes without a tune.

use mde_media_core::hlsring::{self, Ring, RingStats, Rings};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// About a minute of each channel.
const KEEP: usize = 10;
/// The buffered picture is the best stream up to this height: a few channels at once must stay light.
const MAX_HEIGHT: u32 = 720;
/// The current channel and this many neighbours (the most that are ever buffered).
pub const MAX_RINGS: usize = 5;
/// Buffers stop after this long without a tune.
const IDLE: Duration = Duration::from_secs(300);

static RINGS: OnceLock<Rings> = OnceLock::new();
static PORT: OnceLock<Option<u16>> = OnceLock::new();
static LAST_TUNE: Mutex<Option<Instant>> = Mutex::new(None);
/// Channel names and numbers for the popup, by buffer name; and which buffer is the channel on air.
static LABELS: Mutex<Option<HashMap<String, (u32, String)>>> = Mutex::new(None);
static ON_AIR: Mutex<Option<String>> = Mutex::new(None);
static TALLY: Mutex<Tally> = Mutex::new(Tally::new());

/// Tunes counted today and how fast the last ones started.
#[derive(Debug, Clone, PartialEq)]
pub struct Tally {
    /// Days since 1970 the counts belong to.
    day: u64,
    pub hits: u32,
    pub misses: u32,
    /// A tune is waiting to be timed: true when it started from a buffer.
    awaiting: Option<bool>,
    /// Start times in milliseconds of the latest tunes: (from a buffer, ms).
    recent: Vec<(bool, u64)>,
}

impl Tally {
    const fn new() -> Tally {
        Tally { day: 0, hits: 0, misses: 0, awaiting: None, recent: Vec::new() }
    }

    fn roll(&mut self, day: u64) {
        if self.day != day {
            *self = Tally { day, ..Tally::new() };
        }
    }

    pub fn tune(&mut self, day: u64, hit: bool) {
        self.roll(day);
        if hit {
            self.hits += 1;
        } else {
            self.misses += 1;
        }
        self.awaiting = Some(hit);
    }

    pub fn started(&mut self, ms: u64) {
        if let Some(hit) = self.awaiting.take() {
            self.recent.push((hit, ms));
            if self.recent.len() > 8 {
                self.recent.remove(0);
            }
        }
    }

    /// Share of today's tunes that started from a buffer, 0-100; None before the first tune.
    pub fn hit_percent(&self) -> Option<u32> {
        let total = self.hits + self.misses;
        (total > 0).then(|| (self.hits * 100 + total / 2) / total)
    }

    /// Average start time in ms of the recent tunes from a buffer, and of those from the service.
    pub fn average_ms(&self) -> (Option<u64>, Option<u64>) {
        let avg = |hit: bool| {
            let v: Vec<u64> = self.recent.iter().filter(|(h, _)| *h == hit).map(|(_, ms)| *ms).collect();
            (!v.is_empty()).then(|| v.iter().sum::<u64>() / v.len() as u64)
        };
        (avg(true), avg(false))
    }

    pub fn last_ms(&self) -> Option<(bool, u64)> {
        self.recent.last().copied()
    }
}

fn today() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86_400).unwrap_or(0)
}

/// A tune just happened: `hit` is true when it started from a buffer.
pub fn note_tune(hit: bool) {
    if let Ok(mut t) = TALLY.lock() {
        t.tune(today(), hit);
    }
}

/// The picture came up `ms` after the tune (only counted for a tune that is waiting to be timed).
pub fn note_started(ms: u64) {
    if let Ok(mut t) = TALLY.lock() {
        t.started(ms);
    }
}

/// Names and numbers of the channels around the one on air, for the popup.
pub fn set_labels(labels: &[(String, u32, String)]) {
    if let Ok(mut l) = LABELS.lock() {
        *l = Some(labels.iter().map(|(id, n, name)| (self::name(id), (*n, name.clone()))).collect());
    }
}

fn rings() -> &'static Rings {
    RINGS.get_or_init(|| Arc::new(Mutex::new(HashMap::new())))
}

fn port() -> Option<u16> {
    *PORT.get_or_init(|| {
        // Whatever an earlier run left behind is stale: start clean.
        let _ = std::fs::remove_dir_all(base_dir());
        hlsring::serve(rings().clone()).ok()
    })
}

fn base_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("mde-leanback-rings")
}

/// A channel id as a name that is safe in a path and an address.
pub fn name(channel_id: &str) -> String {
    channel_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

/// Buffer exactly these channels (`(channel id, stream address)`; the first is the channel being watched). Others stop; ones
/// already running are left alone. At most [`MAX_RINGS`].
pub fn ensure(wanted: &[(String, String)]) {
    if port().is_none() {
        return;
    }
    if let Ok(mut last) = LAST_TUNE.lock() {
        *last = Some(Instant::now());
    }
    let Ok(mut map) = rings().lock() else { return };
    let keep: Vec<String> = wanted.iter().take(MAX_RINGS).map(|(id, _)| name(id)).collect();
    if let Ok(mut on) = ON_AIR.lock() {
        *on = keep.first().cloned();
    }
    map.retain(|n, r| {
        let stays = keep.contains(n) && !r.is_stopped();
        if !stays {
            r.stop();
        }
        stays
    });
    for (id, url) in wanted.iter().take(MAX_RINGS) {
        let n = name(id);
        if !map.contains_key(&n) {
            map.insert(n.clone(), Ring::start(url, &base_dir().join(&n), KEEP, MAX_HEIGHT));
        }
    }
}

/// The local address to play a channel from, when its buffer already has its first segments.
pub fn local_url(channel_id: &str) -> Option<String> {
    let n = name(channel_id);
    let ready = rings().lock().ok()?.get(&n).is_some_and(|r| r.ready());
    ready.then(|| format!("http://127.0.0.1:{}/{n}/index.m3u8", port().unwrap_or(0)))
}

/// One buffer as the popup shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct RingInfo {
    pub number: u32,
    pub label: String,
    pub on_air: bool,
    pub stats: RingStats,
}

/// Everything the popup shows about the Ring Cache.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub rings: Vec<RingInfo>,
    pub tally: Tally,
}

/// The seconds of video each buffer aims to hold.
pub const TARGET_SECS: f64 = 60.0;

pub fn snapshot() -> Snapshot {
    let labels = LABELS.lock().ok().and_then(|l| l.clone()).unwrap_or_default();
    let on_air = ON_AIR.lock().ok().and_then(|o| o.clone());
    let mut rings: Vec<RingInfo> = rings()
        .lock()
        .map(|m| {
            m.iter()
                .map(|(n, r)| {
                    let (number, label) = labels.get(n).cloned().unwrap_or((0, n.clone()));
                    RingInfo { number, label, on_air: on_air.as_deref() == Some(n.as_str()), stats: r.stats() }
                })
                .collect()
        })
        .unwrap_or_default();
    // On air first, then by channel number: the same order the dial draws them in.
    rings.sort_by_key(|r| (!r.on_air, r.number));
    let mut tally = TALLY.lock().map(|t| t.clone()).unwrap_or_else(|_| Tally::new());
    tally.roll(today());
    Snapshot { rings, tally }
}

/// How ready the Ring Cache is: a calm word and how full the buffers are (0.0-1.0 of the target).
pub fn health(rings: &[RingInfo]) -> (&'static str, f64) {
    let live: Vec<&RingInfo> = rings.iter().filter(|r| !r.stats.stopped).collect();
    if live.is_empty() {
        return ("Resting", 0.0);
    }
    let fill = live.iter().map(|r| (r.stats.secs / TARGET_SECS).clamp(0.0, 1.0)).sum::<f64>() / live.len() as f64;
    let ready = live.iter().filter(|r| r.stats.ready).count();
    let word = if ready == live.len() { "Ready" } else if ready == 0 { "Filling" } else { "Catching up" };
    (word, fill)
}

/// Stop everything when nothing has been tuned for a while. Call about once a second.
pub fn idle_check() {
    let idle = LAST_TUNE.lock().ok().and_then(|l| *l).is_some_and(|t| t.elapsed() > IDLE);
    if idle {
        if let Ok(mut map) = rings().lock() {
            for r in map.values() {
                r.stop();
            }
            map.clear();
        }
        if let Ok(mut l) = LAST_TUNE.lock() {
            *l = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(on_air: bool, secs: f64, ready: bool, stopped: bool) -> RingInfo {
        RingInfo { number: 5, label: "x".into(), on_air, stats: RingStats { segments: 3, secs, bytes: 0, height: 720, bandwidth: 2_000_000, ready, stopped } }
    }

    #[test]
    fn health_is_a_calm_word_and_a_fill_share() {
        assert_eq!(health(&[]), ("Resting", 0.0));
        assert_eq!(health(&[ring(true, 30.0, true, true)]), ("Resting", 0.0), "a stopped buffer is resting");
        let (word, fill) = health(&[ring(true, 60.0, true, false), ring(false, 30.0, true, false)]);
        assert_eq!((word, fill), ("Ready", 0.75));
        assert_eq!(health(&[ring(true, 12.0, true, false), ring(false, 0.0, false, false)]).0, "Catching up");
        assert_eq!(health(&[ring(true, 4.0, false, false)]).0, "Filling");
    }

    #[test]
    fn tunes_are_counted_per_day_with_start_times() {
        let mut t = Tally::new();
        assert_eq!(t.hit_percent(), None);
        t.tune(10, true);
        t.started(300);
        t.tune(10, true);
        t.started(500);
        t.tune(10, false);
        t.started(1800);
        t.started(9999); // not waiting: ignored
        assert_eq!((t.hits, t.misses), (2, 1));
        assert_eq!(t.hit_percent(), Some(67));
        assert_eq!(t.average_ms(), (Some(400), Some(1800)));
        assert_eq!(t.last_ms(), Some((false, 1800)));
        t.tune(11, true);
        assert_eq!((t.hits, t.misses), (1, 0), "a new day starts the count again");
    }

    #[test]
    fn channel_ids_become_safe_names() {
        assert_eq!(name("tubi:687450"), "tubi_687450");
        assert_eq!(name("5f4c-aa"), "5f4c-aa");
        assert_eq!(name("a b/../c"), "a_b____c");
    }
}
