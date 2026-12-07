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

/// Ask for a check now (the worker also checks every 30 s while Settings has been opened to this page recently).
pub fn check_soon() {
    if let Ok(mut w) = wake().lock() {
        *w = Some(Instant::now());
    }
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
    let (host, notices) = match client.host_status() {
        Some(Ok(h)) => (h.lines(), h.notices()),
        Some(Err(e)) => (vec![("Server".to_string(), format!("Not reachable \u{b7} {e:#}"))], Vec::new()),
        None => (Vec::new(), Vec::new()),
    };
    let services: Vec<(String, String)> = client.all_health().into_iter().map(|h| (h.name.clone(), h.line())).collect();
    let paused = client.nzb_status().is_some_and(|s| s.paused);
    let checked = format!("Checked {}", chrono::Local::now().format("%H:%M"));
    if let Ok(mut s) = snap().lock() {
        *s = Snapshot { configured: true, host, notices, services, paused, checked };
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
                if asked || last.elapsed() >= Duration::from_secs(30) {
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
