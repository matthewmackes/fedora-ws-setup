//! Media management in the app (EPIC-SERIES W1327): keeps a snapshot of the media server's Sonarr, Radarr, Prowlarr and NZBGet,
//! and runs the Settings > Media management actions. All network work happens on a worker thread; the UI timer only reads the
//! snapshot. This box and every other Leanback box use the services' own APIs (Q24), so nothing here is box-specific state.

use mde_media_core::arr::{self, Client, Config, Kind};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Default, PartialEq)]
pub struct Snapshot {
    pub configured: bool,
    pub host: Vec<(String, String)>,
    /// Home notices from the server report: (key, kind, text); a key missing from a later check is resolved.
    pub notices: Vec<(&'static str, &'static str, String)>,
    pub services: Vec<(String, String)>,
    /// (service, host:port) from the TV's own config, for the standard block on every service card.
    pub addresses: Vec<(String, String)>,
    pub paused: bool,
    pub checked: String,
}

static PROWLARR: OnceLock<Mutex<Option<arr::ProwlarrSnapshot>>> = OnceLock::new();

/// Prowlarr's indexers and latest activity (None when it is not set up or not reachable), for the popup.
pub fn prowlarr() -> Option<arr::ProwlarrSnapshot> {
    PROWLARR.get_or_init(|| Mutex::new(None)).lock().ok().and_then(|g| g.clone())
}

fn poll_prowlarr() {
    let config = Config::load(&arr::config_path());
    let snap = Client::new(config).prowlarr_snapshot().and_then(|r| r.ok());
    if let Ok(mut g) = PROWLARR.get_or_init(|| Mutex::new(None)).lock() {
        *g = snap;
    }
}

static NZBGET: OnceLock<Mutex<Option<arr::NzbSnapshot>>> = OnceLock::new();

/// NZBGet's queue, speed and news-server connection (None when it is not set up or not reachable), for the popup.
pub fn nzbget() -> Option<arr::NzbSnapshot> {
    NZBGET.get_or_init(|| Mutex::new(None)).lock().ok().and_then(|g| g.clone())
}

fn poll_nzbget() {
    let snap = Client::new(Config::load(&arr::config_path())).nzb_snapshot().and_then(|r| r.ok());
    if let Ok(mut g) = NZBGET.get_or_init(|| Mutex::new(None)).lock() {
        *g = snap;
    }
}

/// What the poller remembers about the server's maintenance run between checks (W1474/W1475).
#[derive(Default)]
struct Track {
    running: bool,
    boot_id: String,
    offline_since: Option<Instant>,
    last: Option<arr::Maint>,
}

static TRACK: OnceLock<Mutex<Track>> = OnceLock::new();

fn track() -> &'static Mutex<Track> {
    TRACK.get_or_init(|| Mutex::new(Track::default()))
}

/// True while a run is going or the server is down in the middle of one: the poller then asks every 2 s instead of every 30 s.
fn fast() -> bool {
    track().lock().map(|t| t.running || t.offline_since.is_some()).unwrap_or(false)
}

/// How long to wait for the server to come back from a maintenance reboot before saying what to check.
const REBOOT_PATIENCE: Duration = Duration::from_secs(20 * 60);

fn m_ss(d: Duration) -> String {
    format!("{}:{:02}", d.as_secs() / 60, d.as_secs() % 60)
}

static SNAP: OnceLock<Mutex<Snapshot>> = OnceLock::new();
static WAKE: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

fn snap() -> &'static Mutex<Snapshot> {
    SNAP.get_or_init(|| Mutex::new(Snapshot::default()))
}

fn wake() -> &'static Mutex<Option<Instant>> {
    WAKE.get_or_init(|| Mutex::new(None))
}

pub fn snapshot() -> Snapshot {
    snap().lock().map(|g| g.clone()).unwrap_or_default()
}

/// Seconds since the system booted (None when it cannot be read).
fn uptime_secs() -> Option<f64> {
    std::fs::read_to_string("/proc/uptime").ok()?.split_whitespace().next()?.parse().ok()
}

/// How long after boot the services get to start before a "not reachable" is an alert (Sonarr and the other pods take a while).
pub const BOOT_QUIET_SECS: f64 = 60.0;

/// The first minute after the platform boots: service and server alerts are held back, then judged as usual.
pub fn boot_quiet() -> bool {
    boot_quiet_at(uptime_secs())
}

pub fn boot_quiet_at(uptime: Option<f64>) -> bool {
    uptime.is_some_and(|u| u < BOOT_QUIET_SECS)
}

/// Ask for a check now (the worker also checks every 30 s while Settings has been opened to this page recently).
pub fn check_soon() {
    if let Ok(mut w) = wake().lock() {
        *w = Some(Instant::now());
    }
}

/// "host:port" of each service the config names.
pub fn addresses_of(c: &Config) -> Vec<(String, String)> {
    let hp = |u: &str| u.trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/').to_string();
    [("Sonarr", c.sonarr.as_ref().map(|s| s.url.clone())), ("Radarr", c.radarr.as_ref().map(|s| s.url.clone())), ("Prowlarr", c.prowlarr.as_ref().map(|s| s.url.clone())),
     ("NZBGet", c.nzbget.as_ref().map(|s| s.url.clone())), ("Jellyfin", c.jellyfin.as_ref().map(|s| s.url.clone())), ("Airsonic", c.airsonic.as_ref().map(|s| s.url.clone()))]
        .into_iter()
        .filter_map(|(n, u)| u.filter(|u| !u.is_empty()).map(|u| (n.to_string(), hp(&u))))
        .collect()
}

fn check() {
    let config = Config::load(&arr::config_path());
    if !config.is_set_up() {
        if let Ok(mut s) = snap().lock() {
            *s = Snapshot { checked: String::new(), ..Snapshot::default() };
        }
        return;
    }
    let client = Client::new(config);
    let now = chrono::Local::now().timestamp();
    let (host, notices) = match client.host_status() {
        Some(Ok(h)) => {
            let mut lines = h.maint.as_ref().map(|m| m.lines(now)).unwrap_or_default();
            if let Ok(mut t) = track().lock() {
                let came_back = t.offline_since.take().map(|since| since.elapsed());
                let rebooted = !t.boot_id.is_empty() && !h.boot_id.is_empty() && t.boot_id != h.boot_id;
                if came_back.is_some() || rebooted {
                    // W1475: the server is back (new boot id): everything reconnects on its own, and the fresh check below re-reads the services.
                    lines.insert(0, ("Reconnected".into(), match came_back { Some(d) => format!("Server answered again after {}", m_ss(d)), None => "Server restarted".into() }));
                }
                if !h.boot_id.is_empty() {
                    t.boot_id = h.boot_id.clone();
                }
                t.running = h.maint.as_ref().is_some_and(|m| m.running());
                t.last = h.maint.clone();
            }
            lines.extend(h.lines());
            (lines, h.notices())
        }
        Some(Err(e)) => {
            // Unreachable during a run's reboot is expected, not an error: say what we are waiting for and for how long.
            let waiting = track().lock().ok().and_then(|mut t| {
                let was_running = t.running || t.last.as_ref().is_some_and(|m| m.running());
                if was_running && t.offline_since.is_none() {
                    t.offline_since = Some(Instant::now());
                }
                t.offline_since.map(|s| s.elapsed())
            });
            match waiting {
                Some(d) if d < REBOOT_PATIENCE => (
                    vec![("Maintenance".to_string(), format!("Server is restarting \u{b7} waiting for it to come back \u{b7} {}", m_ss(d)))],
                    vec![("maint-reboot", "info", "Server restarting for maintenance".to_string())],
                ),
                Some(d) => (
                    vec![("Maintenance".to_string(), format!("Server has not come back after {} \u{b7} check its power and network cable", m_ss(d)))],
                    vec![("maint-failed", "info", "Server did not come back after maintenance".to_string())],
                ),
                None => (vec![("Server".to_string(), format!("Not reachable \u{b7} {e:#}"))], Vec::new()),
            }
        }
        None => (Vec::new(), Vec::new()),
    };
    let services: Vec<(String, String)> = client.all_health().into_iter().map(|h| (h.name.clone(), h.line())).collect();
    let paused = client.nzb_status().is_some_and(|s| s.paused);
    let addresses = addresses_of(&Config::load(&arr::config_path()));
    let checked = format!("Checked {}", chrono::Local::now().format("%H:%M"));
    if let Ok(mut s) = snap().lock() {
        *s = Snapshot { configured: true, host, notices, services, addresses, paused, checked };
    }
}

/// Start the poller (and, beside it, the quicker Prowlarr one that feeds the popup). Cheap when nothing is set up: it re-reads the small config file each round.
pub fn start() {
    std::thread::Builder::new()
        .name("prowlarr-popup".into())
        .spawn(|| loop {
            poll_prowlarr();
            poll_nzbget();
            std::thread::sleep(Duration::from_secs(5));
        })
        .ok();
    std::thread::Builder::new()
        .name("media-mgmt".into())
        .spawn(|| {
            let mut last = Instant::now() - Duration::from_secs(3600);
            loop {
                let asked = wake().lock().ok().and_then(|mut w| w.take()).is_some();
                let every = if fast() { Duration::from_secs(2) } else { Duration::from_secs(30) };
                if asked || last.elapsed() >= every {
                    check();
                    last = Instant::now();
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        })
        .ok();
}

/// What a row on Settings > Back End Stack does; returns the sentence to show. Blocks only on the worker's behalf: the caller
/// runs this on a thread and passes the sentence back.
pub fn settings_action(what: &str) -> String {
    let config = Config::load(&arr::config_path());
    if !config.is_set_up() {
        return "Media management is not set up on this TV".into();
    }
    let client = Client::new(config);
    let msg = match what {
        "search_missing" => client.search_all_missing().unwrap_or_else(|e| format!("Could not start the search: {e:#}")),
        "pause" => {
            let pause = !snapshot().paused;
            match client.set_downloads_paused(pause) {
                Ok(()) => if pause { "Downloads paused".into() } else { "Downloads resumed".into() },
                Err(e) => format!("Could not change downloads: {e:#}"),
            }
        }
        "refresh" => "Checking\u{2026}".into(),
        "maint.cancel" => client.maint_cancel().unwrap_or_else(|e| format!("Could not ask the server: {e:#}")),
        m if m.starts_with("maint.") => {
            let plan = &m["maint.".len()..];
            client.maint_start(plan).unwrap_or_else(|e| format!("Could not start maintenance: {e:#}"))
        }
        other => match other.strip_prefix("restart.") {
            Some(name) => {
                let kind = match name {
                    "sonarr" => Some(Kind::Sonarr),
                    "radarr" => Some(Kind::Radarr),
                    "prowlarr" => Some(Kind::Prowlarr),
                    _ => None,
                };
                match kind {
                    Some(k) => match client.restart(k) {
                        Ok(()) => format!("Restarting {}", k.label()),
                        Err(e) => format!("Could not restart {}: {e:#}", k.label()),
                    },
                    None => format!("Unknown service {name}"),
                }
            }
            None => format!("Unknown action {other}"),
        },
    };
    check_soon();
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alerts_are_held_back_for_the_first_minute_after_boot() {
        assert!(boot_quiet_at(Some(5.0)) && boot_quiet_at(Some(59.9)));
        assert!(!boot_quiet_at(Some(60.0)) && !boot_quiet_at(Some(4000.0)));
        assert!(!boot_quiet_at(None), "an unreadable uptime never silences alerts");
    }
}
