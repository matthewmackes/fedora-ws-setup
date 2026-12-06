//! Channel ring buffers in the app (EPIC-CACHE C1): the channel you are on and the ones before and after it are buffered in the
//! background, and tuning a buffered channel plays from the local buffer, so the picture comes up at once.
//!
//! The buffers live in the runtime directory (memory-backed), not on the disk: a few channels buffered all evening would otherwise
//! write many gigabytes a day. They stop by themselves after a few minutes without a tune.

use mde_media_core::hlsring::{self, Ring, Rings};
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

    #[test]
    fn channel_ids_become_safe_names() {
        assert_eq!(name("tubi:687450"), "tubi_687450");
        assert_eq!(name("5f4c-aa"), "5f4c-aa");
        assert_eq!(name("a b/../c"), "a_b____c");
    }
}
