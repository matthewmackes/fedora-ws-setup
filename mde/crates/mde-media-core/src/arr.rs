//! Media management (EPIC-SERIES W1325): a small client for the household's Sonarr, Radarr, Prowlarr and NZBGet, which run
//! together in one Podman pod on the media server (`mde/server/arr-stack`). Every Leanback box talks to their APIs directly
//! (Q24), so any box can see health, the download queue, and ask for an episode or a film.
//!
//! Split for testing: request builders and reply parsers are pure; [`Client`] only moves bytes. Nothing here runs on the UI
//! thread. API keys live in `~/.config/mde/arr.json` (mode 0600), never in the repo.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

// ------------------------------------------------------------------------------------------------------------ config ---

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    /// Base address, e.g. `http://172.20.0.2:8989` (no trailing slash needed).
    pub url: String,
    #[serde(default)]
    pub api_key: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NzbGet {
    pub url: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub sonarr: Option<Service>,
    #[serde(default)]
    pub radarr: Option<Service>,
    #[serde(default)]
    pub prowlarr: Option<Service>,
    #[serde(default)]
    pub nzbget: Option<NzbGet>,
    /// The other two members of the Back End Stack: only their address is needed to watch them (read-only, no login).
    #[serde(default)]
    pub jellyfin: Option<Service>,
    #[serde(default)]
    pub airsonic: Option<Service>,
    /// The read-only health/update report the server publishes (`mde/server/arr-stack/status`, port 8099).
    #[serde(default)]
    pub status: Option<Service>,
    /// The server's token-protected maintenance control port (8098); `api_key` is the shared token. Absent = this TV can watch a run but not start one.
    #[serde(default)]
    pub maint: Option<Service>,
    /// Where new shows/films go and in which quality, as the server's install script set them up.
    #[serde(default)]
    pub tv_root: Option<String>,
    #[serde(default)]
    pub movie_root: Option<String>,
    #[serde(default)]
    pub quality_profile_id: Option<u32>,
    /// TMDB v3 API key for the Movies page's Discover banner (see `tmdb.rs`).
    #[serde(default)]
    pub tmdb_api_key: Option<String>,
}

pub fn config_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("mde/arr.json")
}

impl Config {
    /// A missing or unreadable file is "not set up", never an error.
    pub fn load(path: &Path) -> Config {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    /// Written 0600: the file holds API keys.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Any member of the Back End Stack is known to this box.
    pub fn is_set_up(&self) -> bool {
        self.sonarr.is_some() || self.radarr.is_some() || self.prowlarr.is_some() || self.nzbget.is_some() || self.jellyfin.is_some() || self.airsonic.is_some() || self.status.is_some()
    }
}

// ----------------------------------------------------------------------------------------------------------- requests ---

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Sonarr,
    Radarr,
    Prowlarr,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Sonarr => "Sonarr",
            Kind::Radarr => "Radarr",
            Kind::Prowlarr => "Prowlarr",
        }
    }
    fn api(self) -> &'static str {
        match self {
            Kind::Prowlarr => "/api/v1",
            _ => "/api/v3",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub body: Option<Value>,
}

fn base(url: &str) -> &str {
    url.trim_end_matches('/')
}

pub fn get(kind: Kind, svc: &Service, path: &str) -> Request {
    Request { method: "GET", url: format!("{}{}{path}", base(&svc.url), kind.api()), body: None }
}

pub fn post(kind: Kind, svc: &Service, path: &str, body: Value) -> Request {
    Request { method: "POST", url: format!("{}{}{path}", base(&svc.url), kind.api()), body: Some(body) }
}

pub fn delete(kind: Kind, svc: &Service, path: &str) -> Request {
    Request { method: "DELETE", url: format!("{}{}{path}", base(&svc.url), kind.api()), body: None }
}

/// A Sonarr/Radarr command (`EpisodeSearch`, `SeriesSearch`, `RefreshSeries`, `MissingEpisodeSearch`, `MoviesSearch`, ...).
pub fn command(kind: Kind, svc: &Service, name: &str, extra: Value) -> Request {
    let mut body = json!({ "name": name });
    if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
        b.extend(e.clone());
    }
    post(kind, svc, "/command", body)
}

// ------------------------------------------------------------------------------------------------------------ replies ---

/// One service's line on the Settings page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Health {
    pub name: String,
    pub up: bool,
    pub version: String,
    /// Warnings and errors the service reports about itself (indexer down, disk full, ...).
    pub issues: Vec<String>,
    pub detail: String,
}

impl Health {
    pub fn line(&self) -> String {
        if !self.up {
            return if self.detail.is_empty() { "Not reachable".into() } else { format!("Not reachable \u{b7} {}", self.detail) };
        }
        let mut parts = vec![if self.issues.is_empty() { "OK".to_string() } else { format!("{} issue{}", self.issues.len(), if self.issues.len() == 1 { "" } else { "s" }) }];
        if !self.version.is_empty() {
            parts.push(format!("v{}", self.version));
        }
        if !self.detail.is_empty() {
            parts.push(self.detail.clone());
        }
        parts.join(" \u{b7} ")
    }
}

pub fn parse_version(status_json: &str) -> String {
    serde_json::from_str::<Value>(status_json).ok().and_then(|v| v["version"].as_str().map(str::to_string)).unwrap_or_default()
}

/// `/health`: warnings and errors only (notices are noise on a TV).
pub fn parse_health(json: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array()
        .into_iter()
        .flatten()
        .filter(|h| matches!(h["type"].as_str(), Some("warning") | Some("error")))
        .filter_map(|h| h["message"].as_str().map(str::to_string))
        .collect()
}

/// One download in the Sonarr/Radarr queue.
#[derive(Debug, Clone, PartialEq)]
pub struct QueueItem {
    pub title: String,
    pub episode_id: Option<u64>,
    pub movie_id: Option<u64>,
    pub percent: u8,
    pub status: String,
}

pub fn parse_queue(json: &str) -> Vec<QueueItem> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let records = v["records"].as_array().or_else(|| v.as_array()).cloned().unwrap_or_default();
    records
        .iter()
        .map(|r| {
            let size = r["size"].as_f64().unwrap_or(0.0);
            let left = r["sizeleft"].as_f64().unwrap_or(0.0);
            let percent = if size > 0.0 { (((size - left) / size) * 100.0).clamp(0.0, 100.0) as u8 } else { 0 };
            QueueItem {
                title: r["title"].as_str().unwrap_or("").to_string(),
                episode_id: r["episodeId"].as_u64(),
                movie_id: r["movieId"].as_u64(),
                percent,
                status: r["trackedDownloadState"].as_str().or(r["status"].as_str()).unwrap_or("").to_string(),
            }
        })
        .collect()
}

/// What a greyed (not on the server) episode row says in its chip (Q13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EpisodeState {
    /// Sonarr does not know the show, or does not want this episode.
    NotInLibrary,
    /// Monitored, aired, no file yet.
    Wanted,
    /// In the download queue.
    Downloading(u8),
    /// Airs later (`YYYY-MM-DD`).
    Upcoming(String),
    /// Sonarr has the file (Jellyfin has not picked it up yet).
    Ready,
}

impl EpisodeState {
    pub fn chip(&self) -> String {
        match self {
            EpisodeState::NotInLibrary => "Not in library".into(),
            EpisodeState::Wanted => "Wanted".into(),
            EpisodeState::Downloading(p) => format!("Downloading {p}%"),
            EpisodeState::Upcoming(d) => format!("Airs {d}"),
            EpisodeState::Ready => "Arriving".into(),
        }
    }
}

/// A Sonarr episode, keyed by season and number.
#[derive(Debug, Clone, PartialEq)]
pub struct SonarrEpisode {
    pub id: u64,
    pub season: u32,
    pub number: u32,
    pub monitored: bool,
    pub has_file: bool,
    /// `YYYY-MM-DD`, empty when unknown.
    pub air_date: String,
}

pub fn parse_episodes(json: &str) -> Vec<SonarrEpisode> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            Some(SonarrEpisode {
                id: e["id"].as_u64()?,
                season: e["seasonNumber"].as_u64()? as u32,
                number: e["episodeNumber"].as_u64()? as u32,
                monitored: e["monitored"].as_bool().unwrap_or(false),
                has_file: e["hasFile"].as_bool().unwrap_or(false),
                air_date: e["airDate"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect()
}

/// The chip for every Sonarr episode of a show. `today` is `YYYY-MM-DD` (string order is date order).
pub fn episode_states(episodes: &[SonarrEpisode], queue: &[QueueItem], today: &str) -> HashMap<(u32, u32), (u64, EpisodeState)> {
    let downloading: HashMap<u64, u8> = queue.iter().filter_map(|q| Some((q.episode_id?, q.percent))).collect();
    episodes
        .iter()
        .map(|e| {
            let state = if e.has_file {
                EpisodeState::Ready
            } else if let Some(p) = downloading.get(&e.id) {
                EpisodeState::Downloading(*p)
            } else if !e.air_date.is_empty() && e.air_date.as_str() > today {
                EpisodeState::Upcoming(e.air_date.clone())
            } else if e.monitored {
                EpisodeState::Wanted
            } else {
                EpisodeState::NotInLibrary
            };
            ((e.season, e.number), (e.id, state))
        })
        .collect()
}

/// The Sonarr series id for a TVDB id, from `/series?tvdbId=`.
pub fn parse_first_id(json: &str) -> Option<u64> {
    let v: Value = serde_json::from_str(json).ok()?;
    v.as_array().and_then(|a| a.first()).and_then(|s| s["id"].as_u64())
}

fn urlencode(t: &str) -> String {
    t.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The TVDB ids of every series Sonarr has (`/series`). Pure.
pub fn parse_tvdb_ids(json: &str) -> std::collections::HashSet<String> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array().map(|a| a.iter().filter_map(|s| s["tvdbId"].as_u64().filter(|n| *n > 0)).map(|n| n.to_string()).collect()).unwrap_or_default()
}

/// Something Sonarr or Radarr found by name that the library does not have yet (Q20: search-to-request).
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub movie: bool,
    pub title: String,
    pub year: Option<u32>,
    /// TVDB id for a show, TMDB id for a film.
    pub id: String,
    pub overview: String,
    pub poster: Option<String>,
}

/// Results of `/series/lookup` or `/movie/lookup`. Entries the service already has (they carry its own `id`) are left out.
pub fn parse_candidates(json: &str, movie: bool) -> Vec<Candidate> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array()
        .map(|a| {
            a.iter()
                .filter(|x| x["id"].as_u64().unwrap_or(0) == 0)
                .filter_map(|x| {
                    let id = if movie { x["tmdbId"].as_u64()? } else { x["tvdbId"].as_u64()? };
                    if id == 0 {
                        return None;
                    }
                    Some(Candidate {
                        movie,
                        title: x["title"].as_str()?.to_string(),
                        year: x["year"].as_u64().filter(|y| *y > 0).map(|y| y as u32),
                        id: id.to_string(),
                        overview: x["overview"].as_str().unwrap_or("").to_string(),
                        poster: x["images"].as_array().and_then(|im| im.iter().find(|i| i["coverType"] == "poster")).and_then(|i| i["remoteUrl"].as_str()).map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A film Radarr is after but the library does not have yet: waiting for a release, being searched for, or downloading.
#[derive(Debug, Clone, PartialEq)]
pub struct WantedFilm {
    pub title: String,
    pub year: Option<u32>,
    pub overview: String,
    pub poster: Option<String>,
    /// "Downloading 42%", "Wanted, searching" or "Not released yet".
    pub state: String,
    /// Downloading first, then wanted, then unreleased (for ordering).
    pub rank: u8,
}

/// Radarr's `/movie` list and `/queue`, reduced to the films that are monitored but have no file.
pub fn parse_wanted_films(movies_json: &str, queue_json: &str) -> Vec<WantedFilm> {
    let v: Value = serde_json::from_str(movies_json).unwrap_or(Value::Null);
    let queue = parse_queue(queue_json);
    let mut out: Vec<WantedFilm> = v
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|m| m["monitored"].as_bool().unwrap_or(true) && !m["hasFile"].as_bool().unwrap_or(false))
                .filter_map(|m| {
                    let title = m["title"].as_str()?.to_string();
                    let id = m["id"].as_u64();
                    let q = queue.iter().find(|q| id.is_some() && q.movie_id == id);
                    let (state, rank) = match q {
                        Some(q) => (format!("Downloading {}%", q.percent), 0),
                        None if m["isAvailable"].as_bool().unwrap_or(true) => ("Wanted, searching".to_string(), 1),
                        None => ("Not released yet".to_string(), 2),
                    };
                    Some(WantedFilm {
                        title,
                        year: m["year"].as_u64().filter(|y| *y > 0).map(|y| y as u32),
                        overview: m["overview"].as_str().unwrap_or("").to_string(),
                        poster: m["images"].as_array().and_then(|im| im.iter().find(|i| i["coverType"] == "poster")).and_then(|i| i["remoteUrl"].as_str()).map(str::to_string),
                        state,
                        rank,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.rank.cmp(&b.rank).then_with(|| a.title.cmp(&b.title)));
    out
}

/// Where Radarr stands on one film (Discover banner badges).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilmState {
    pub movie_id: u64,
    pub has_file: bool,
    /// Download progress while the film is in the queue.
    pub percent: Option<u8>,
}

/// Radarr's `/movie` and `/queue` as a map from TMDB id to where that film stands. Pure.
pub fn parse_film_states(movies_json: &str, queue_json: &str) -> HashMap<String, FilmState> {
    let v: Value = serde_json::from_str(movies_json).unwrap_or(Value::Null);
    let queue = parse_queue(queue_json);
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    let id = m["id"].as_u64()?;
                    let tmdb = m["tmdbId"].as_u64().filter(|t| *t > 0)?.to_string();
                    let percent = queue.iter().find(|q| q.movie_id == Some(id)).map(|q| q.percent);
                    Some((tmdb, FilmState { movie_id: id, has_file: m["hasFile"].as_bool().unwrap_or(false), percent }))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The queue entry ids that belong to a film (to remove them when a request is cancelled). Pure.
pub fn queue_ids_for(queue_json: &str, movie_id: u64) -> Vec<u64> {
    let v: Value = serde_json::from_str(queue_json).unwrap_or(Value::Null);
    v["records"].as_array().or_else(|| v.as_array()).map(|a| a.iter().filter(|r| r["movieId"].as_u64() == Some(movie_id)).filter_map(|r| r["id"].as_u64()).collect()).unwrap_or_default()
}

// ------------------------------------------------------------------------------------------------ Prowlarr updates (popup) ---

/// One indexer as the Prowlarr popup shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct IndexerInfo {
    pub name: String,
    pub enabled: bool,
    /// Prowlarr has paused it after failures, until this time (as it reports it).
    pub blocked_until: Option<String>,
    pub queries: u64,
    pub grabs: u64,
    pub failed: u64,
    pub avg_ms: u64,
}

/// What Prowlarr is doing: its indexers, how many events it has logged, and the latest one in words.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProwlarrSnapshot {
    pub indexers: Vec<IndexerInfo>,
    /// Total history records: grows with every search and grab, so a change means something happened.
    pub events: u64,
    /// "Sonarr searched \"ubuntu\" \u{b7} 5 results" and when it was, for the popup's footer.
    pub last: Option<String>,
}

impl ProwlarrSnapshot {
    pub fn failing(&self) -> usize {
        self.indexers.iter().filter(|i| i.enabled && (i.blocked_until.is_some() || (i.failed > 0 && i.failed * 2 >= i.queries.max(1)))).count()
    }

    /// A calm word for the popup's heading.
    pub fn word(&self) -> &'static str {
        match (self.indexers.iter().filter(|i| i.enabled).count(), self.failing()) {
            (0, _) => "No indexers",
            (_, 0) => "Healthy",
            _ => "Check indexers",
        }
    }

    /// A number that changes when something happens (an event, an indexer blocked or unblocked), not with timing figures.
    pub fn signature(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.events.hash(&mut h);
        for i in &self.indexers {
            (i.name.as_str(), i.enabled, i.blocked_until.is_some()).hash(&mut h);
        }
        h.finish()
    }
}

/// Build the snapshot from `/indexer`, `/indexerstatus`, `/indexerstats` and `/history?pageSize=1`. Anything unreadable gives less, not an error.
pub fn parse_prowlarr(indexers: &str, status: &str, stats: &str, history: &str) -> ProwlarrSnapshot {
    let j = |t: &str| serde_json::from_str::<Value>(t).unwrap_or(Value::Null);
    let (list, status, stats, history) = (j(indexers), j(status), j(stats), j(history));
    let blocked: HashMap<u64, String> = status.as_array().map(|a| a.iter().filter_map(|s| Some((s["indexerId"].as_u64()?, s["disabledTill"].as_str()?.to_string()))).collect()).unwrap_or_default();
    let figures: HashMap<u64, &Value> = stats["indexers"].as_array().map(|a| a.iter().filter_map(|s| Some((s["indexerId"].as_u64()?, s))).collect()).unwrap_or_default();
    let indexers = list
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|i| {
                    let id = i["id"].as_u64()?;
                    let f = figures.get(&id);
                    let n = |k: &str| f.and_then(|f| f[k].as_u64()).unwrap_or(0);
                    Some(IndexerInfo {
                        name: i["name"].as_str()?.to_string(),
                        enabled: i["enable"].as_bool().unwrap_or(true),
                        blocked_until: blocked.get(&id).cloned(),
                        queries: n("numberOfQueries"),
                        grabs: n("numberOfGrabs"),
                        failed: n("numberOfFailedQueries") + n("numberOfFailedGrabs"),
                        avg_ms: n("averageResponseTime"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let latest = history["records"].as_array().and_then(|r| r.first());
    // The query text is shown; the address (which carries the API key) never is.
    let last = latest.map(|r| {
        let d = &r["data"];
        let who = d["source"].as_str().filter(|s| !s.is_empty()).unwrap_or("Prowlarr");
        let what = r["eventType"].as_str().unwrap_or("");
        match what {
            "releaseGrabbed" => format!("{who} grabbed {}", d["title"].as_str().unwrap_or("a release")),
            _ => {
                let q = d["query"].as_str().filter(|q| !q.is_empty());
                let n = d["queryResults"].as_str().map(|n| format!(" \u{b7} {n} results")).unwrap_or_default();
                match q {
                    Some(q) => format!("{who} searched \"{q}\"{n}"),
                    None => format!("{who} checked the indexers"),
                }
            }
        }
    });
    ProwlarrSnapshot { indexers, events: history["totalRecords"].as_u64().unwrap_or(0), last }
}

// ------------------------------------------------------------------------------------------------- NZBGet updates (popup) ---

/// The news server the downloads go through.
#[derive(Debug, Clone, PartialEq)]
pub struct NewsServer {
    pub host: String,
    pub port: u16,
    pub ssl: bool,
    pub connections: u32,
}

impl NewsServer {
    /// "news.eweka.nl : 563" for the popup's connection line.
    pub fn address(&self) -> String {
        format!("{} : {}", self.host, self.port)
    }

    pub fn detail(&self) -> String {
        format!("{}  \u{b7}  {} connection{}", if self.ssl { "SSL" } else { "NOT encrypted" }, self.connections, if self.connections == 1 { "" } else { "s" })
    }
}

/// One download in the queue.
#[derive(Debug, Clone, PartialEq)]
pub struct NzbItem {
    pub name: String,
    pub percent: u8,
    pub status: String,
}

/// What NZBGet is doing, for the popup.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NzbSnapshot {
    pub paused: bool,
    pub rate_bps: u64,
    pub remaining_mb: u64,
    pub free_disk_mb: u64,
    pub queue: Vec<NzbItem>,
    /// Finished downloads on record.
    pub history: u64,
    pub server: Option<NewsServer>,
}

impl NzbSnapshot {
    /// Downloads that are moving or about to.
    pub fn active(&self) -> usize {
        if self.paused {
            0
        } else {
            self.queue.len()
        }
    }

    pub fn word(&self) -> &'static str {
        if self.paused {
            "Paused"
        } else if self.rate_bps > 0 {
            "Downloading"
        } else if !self.queue.is_empty() {
            "Starting"
        } else {
            "Idle"
        }
    }

    /// Changes when something is added, finished or paused, not with the speed.
    pub fn signature(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.paused, self.history).hash(&mut h);
        for i in &self.queue {
            (i.name.as_str(), i.status.as_str()).hash(&mut h);
        }
        self.server.as_ref().map(|s| (s.host.as_str(), s.port, s.ssl)).hash(&mut h);
        h.finish()
    }
}

/// Build the snapshot from NZBGet's `status`, `listgroups`, `history` and `config` replies (each the whole JSON-RPC answer).
pub fn parse_nzb_snapshot(status: &str, groups: &str, history: &str, config: &str) -> NzbSnapshot {
    let result = |t: &str| serde_json::from_str::<Value>(t).map(|v| v["result"].clone()).unwrap_or(Value::Null);
    let (st, groups, hist, cfg) = (result(status), result(groups), result(history), result(config));
    let queue = groups
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|g| {
                    let total = g["FileSizeMB"].as_u64().unwrap_or(0);
                    let left = g["RemainingSizeMB"].as_u64().unwrap_or(0);
                    Some(NzbItem {
                        name: g["NZBName"].as_str()?.to_string(),
                        percent: if total > 0 { (total.saturating_sub(left) * 100 / total).min(100) as u8 } else { 0 },
                        status: g["Status"].as_str().unwrap_or("").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    // The first server that is switched on.
    let value = |name: &str| cfg.as_array().and_then(|a| a.iter().find(|i| i["Name"] == name)).and_then(|i| i["Value"].as_str()).map(str::to_string);
    let server = (1..=9).find_map(|n| {
        let p = format!("Server{n}.");
        (value(&format!("{p}Active")).as_deref() == Some("yes")).then(|| NewsServer {
            host: value(&format!("{p}Host")).unwrap_or_default(),
            port: value(&format!("{p}Port")).and_then(|v| v.parse().ok()).unwrap_or(0),
            ssl: value(&format!("{p}Encryption")).as_deref() == Some("yes"),
            connections: value(&format!("{p}Connections")).and_then(|v| v.parse().ok()).unwrap_or(0),
        })
    });
    NzbSnapshot {
        paused: st["DownloadPaused"].as_bool().unwrap_or(false),
        rate_bps: st["DownloadRate"].as_u64().unwrap_or(0),
        remaining_mb: st["RemainingSizeMB"].as_u64().unwrap_or(0),
        free_disk_mb: st["FreeDiskSpaceMB"].as_u64().unwrap_or(0),
        queue,
        history: hist.as_array().map(|a| a.len() as u64).unwrap_or(0),
        server,
    }
}

/// The body that adds a looked-up show to Sonarr, monitored, searching for what is missing (hero "Queue an update", Q7).
pub fn add_series_body(lookup: &Value, root: &str, quality_profile_id: u32) -> Value {
    let mut b = lookup.clone();
    if let Some(o) = b.as_object_mut() {
        o.insert("rootFolderPath".into(), json!(root));
        o.insert("qualityProfileId".into(), json!(quality_profile_id));
        o.insert("languageProfileId".into(), json!(1));
        o.insert("monitored".into(), json!(true));
        o.insert("seasonFolder".into(), json!(true));
        o.insert("addOptions".into(), json!({ "monitor": "all", "searchForMissingEpisodes": true }));
    }
    b
}

/// The body that adds a looked-up film to Radarr and searches for it (Q20).
pub fn add_movie_body(lookup: &Value, root: &str, quality_profile_id: u32) -> Value {
    let mut b = lookup.clone();
    if let Some(o) = b.as_object_mut() {
        o.insert("rootFolderPath".into(), json!(root));
        o.insert("qualityProfileId".into(), json!(quality_profile_id));
        o.insert("monitored".into(), json!(true));
        o.insert("minimumAvailability".into(), json!("released"));
        o.insert("addOptions".into(), json!({ "searchForMovie": true }));
    }
    b
}

// ------------------------------------------------------------------------------------- Jellyfin and Airsonic (watch only) ---

/// Jellyfin's `/System/Info/Public` (no login): the version. `None` when the reply is not Jellyfin's.
pub fn parse_jellyfin_public(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    v["Version"].as_str().map(str::to_string)
}

/// Airsonic's `/rest/ping.view` without credentials still answers as a Subsonic server (a "wrong credentials" failure is a sign of
/// life, and nothing is read or written): the API version it speaks, or `None` when the reply is not Subsonic's.
pub fn parse_subsonic_ping(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let r = v.get("subsonic-response")?;
    Some(r["serverVersion"].as_str().or(r["version"].as_str()).unwrap_or("").to_string())
}

// ------------------------------------------------------------------------------------------- server health and updates ---

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Disk {
    pub mount: String,
    pub size: u64,
    pub avail: u64,
}

impl Disk {
    pub fn used_pct(&self) -> u32 {
        if self.size == 0 { 0 } else { (100 - (self.avail as f64 / self.size as f64 * 100.0).round() as i64).clamp(0, 100) as u32 }
    }
}

/// What the server's status report says (see `mde-backend-status`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostStatus {
    pub host: String,
    pub os: String,
    pub uptime_days: u64,
    pub load1: f64,
    pub cores: u32,
    pub mem_used_pct: u32,
    pub disks: Vec<Disk>,
    /// `None` when the server could not check.
    pub updates: Option<u32>,
    pub reboot_needed: bool,
    pub failed_units: Vec<String>,
    /// Containers with a newer image waiting.
    pub image_updates: Vec<String>,
    /// Containers that are not running or not healthy (the pod's own infra container is left out).
    pub unhealthy: Vec<String>,
    /// How many containers the report lists.
    pub containers: u32,
    /// Report age in seconds when it was read.
    pub age_s: u64,
    /// Changes on every server boot: how a TV tells a real reboot from a blip.
    pub boot_id: String,
    pub maint: Option<Maint>,
    /// Finished maintenance runs, oldest first (the server keeps the last ten).
    pub history: Vec<MaintRun>,
}

/// One finished maintenance run from the server's history.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MaintRun {
    pub plan: String,
    pub started: i64,
    pub result: String,
    pub error: String,
    pub downtime_s: u64,
}

pub fn plan_name(plan: &str) -> &str {
    match plan {
        "full" => "server update",
        "containers" => "service update",
        "restart" => "restart",
        "reboot" => "server restart",
        p => p,
    }
}

impl MaintRun {
    /// "Tue 8 Dec 19:32 · restart · done in 3:25" (or the failure).
    pub fn line(&self) -> String {
        use chrono::TimeZone;
        let when = chrono::Local.timestamp_opt(self.started, 0).single().map(|t| t.format("%a %-d %b %H:%M").to_string()).unwrap_or_default();
        let what = match self.result.as_str() {
            "done" => format!("done in {}:{:02}", self.downtime_s / 60, self.downtime_s % 60),
            "failed" if self.error.is_empty() => "failed".to_string(),
            "failed" => format!("failed \u{b7} {}", self.error.chars().take(60).collect::<String>()),
            r => r.to_string(),
        };
        format!("{when} \u{b7} {} \u{b7} {what}", plan_name(&self.plan))
    }
}

/// The server's maintenance run as the status report carries it (`maint` block, written by `mde-backend-maint`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Maint {
    pub plan: String,
    pub phase: String,
    pub step: String,
    /// "running" | "done" | "failed" | "cancelled"
    pub result: String,
    pub started: i64,
    pub ended: i64,
    pub containers: Vec<(String, String)>,
    pub error: String,
    pub last_log: String,
    pub downtime_s: u64,
}

impl Maint {
    pub fn running(&self) -> bool {
        self.result == "running"
    }

    /// Phase names in the order a run goes through them, for the stepper.
    pub const PHASES: [&'static str; 8] = ["preflight", "snapshot", "drain", "stop", "update", "reboot", "start", "verify"];

    /// "Preflight \u{b7} Snapshot \u{b7} [Stop] \u{b7} ..." with the current phase bracketed and finished ones ticked.
    pub fn stepper(&self) -> String {
        let at = Self::PHASES.iter().position(|p| *p == self.phase || (self.phase == "boot" && *p == "reboot")).unwrap_or(usize::MAX);
        Self::PHASES
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut n = p.to_string();
                n[..1].make_ascii_uppercase();
                if self.result == "done" || i < at { format!("\u{2713} {n}") } else if i == at { format!("[{n}]") } else { n }
            })
            .collect::<Vec<_>>()
            .join(" \u{b7} ")
    }

    /// Rows for Settings: (label, value).
    pub fn lines(&self, now: i64) -> Vec<(String, String)> {
        let plan = match self.plan.as_str() {
            "full" => "update the server and restart",
            "containers" => "update the services",
            "restart" => "restart the services",
            "reboot" => "restart the server",
            p => p,
        };
        let mins = |s: i64| format!("{}:{:02}", s.max(0) / 60, s.max(0) % 60);
        let head = match self.result.as_str() {
            "running" => format!("Running \u{b7} {plan} \u{b7} {}{} \u{b7} {}", self.phase, if self.step.is_empty() { String::new() } else { format!(" {}", self.step) }, mins(now - self.started)),
            "done" => format!("Finished \u{b7} {plan} \u{b7} took {}", mins(self.downtime_s as i64)),
            "cancelled" => format!("Cancelled \u{b7} {plan}"),
            _ => format!("Failed \u{b7} {plan}{}", if self.error.is_empty() { String::new() } else { format!(" \u{b7} {}", self.error) }),
        };
        let mut out = vec![("Maintenance".to_string(), head)];
        if self.running() {
            out.push(("Progress".into(), self.stepper()));
            for (n, st) in &self.containers {
                out.push((format!("  {n}"), st.clone()));
            }
            if !self.last_log.is_empty() {
                out.push(("Last step".into(), self.last_log.clone()));
            }
        }
        out
    }

    /// Home notices: (key, kind, text). `maint-running` and `maint-failed` clear when a later report no longer has them.
    pub fn notices(&self) -> Vec<(&'static str, &'static str, String)> {
        match self.result.as_str() {
            "running" if self.phase == "reboot" || self.phase == "boot" => vec![("maint-reboot", "info", "Server restarting for maintenance".into())],
            "running" => vec![("maint-running", "info", format!("Server maintenance: {}", self.phase))],
            // A failure stays on Home for six hours, then ages out (the Maintenance row keeps it until the next run).
            "failed" if self.ended > 0 && std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64 - self.ended > 6 * 3600).unwrap_or(false) => Vec::new(),
            "failed" => vec![("maint-failed", "info", format!("Server maintenance failed{}", if self.error.is_empty() { String::new() } else { format!(": {}", self.error) }))],
            // A finished run is news for an hour (with how long everything was down), then it is just the Maintenance row.
            "done" if self.ended > 0 && std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| (d.as_secs() as i64 - self.ended) < 3600).unwrap_or(false) => {
                vec![("maint-done", "update", format!("Server maintenance finished in {}:{:02}", self.downtime_s / 60, self.downtime_s % 60))]
            }
            _ => Vec::new(),
        }
    }
}

pub fn parse_maint(v: &Value) -> Option<Maint> {
    let m = v.as_object()?;
    let s = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let n = |k: &str| m.get(k).and_then(Value::as_i64).unwrap_or(0);
    let mut containers: Vec<(String, String)> = m.get("containers").and_then(Value::as_object).map(|o| o.iter().map(|(k, c)| (k.clone(), c["state"].as_str().unwrap_or("").to_string())).collect()).unwrap_or_default();
    containers.sort();
    Some(Maint {
        plan: s("plan"),
        phase: s("phase"),
        step: s("step"),
        result: s("result"),
        started: n("started"),
        ended: n("ended"),
        containers,
        error: s("error"),
        last_log: m.get("log").and_then(Value::as_array).and_then(|a| a.last()).and_then(Value::as_str).unwrap_or("").to_string(),
        downtime_s: n("downtime_s").max(0) as u64,
    })
}

pub fn parse_host_status(json: &str, now: i64) -> Option<HostStatus> {
    let v: Value = serde_json::from_str(json).ok()?;
    v["host"].as_str()?;
    let total = v["mem_total"].as_f64().unwrap_or(0.0);
    let avail = v["mem_avail"].as_f64().unwrap_or(0.0);
    Some(HostStatus {
        host: v["host"].as_str().unwrap_or("").to_string(),
        os: v["os"].as_str().unwrap_or("").to_string(),
        uptime_days: v["uptime_s"].as_u64().unwrap_or(0) / 86_400,
        load1: v["load1"].as_f64().unwrap_or(0.0),
        cores: v["cores"].as_u64().unwrap_or(1).max(1) as u32,
        mem_used_pct: if total > 0.0 { (100.0 - avail / total * 100.0).round().clamp(0.0, 100.0) as u32 } else { 0 },
        disks: v["disks"].as_array().into_iter().flatten().map(|d| Disk { mount: d["mount"].as_str().unwrap_or("").to_string(), size: d["size"].as_u64().unwrap_or(0), avail: d["avail"].as_u64().unwrap_or(0) }).filter(|d| d.size > 0 && d.mount != "/boot").collect(),
        updates: v["updates"]["checked"].as_bool().filter(|c| *c).and_then(|_| v["updates"]["count"].as_u64()).map(|n| n as u32),
        reboot_needed: v["reboot_needed"].as_bool().unwrap_or(false),
        failed_units: v["failed_units"].as_array().into_iter().flatten().filter_map(|u| u.as_str().map(str::to_string)).collect(),
        image_updates: v["containers"].as_array().into_iter().flatten().filter(|c| c["update"].as_bool() == Some(true)).filter_map(|c| c["name"].as_str().map(str::to_string)).collect(),
        unhealthy: v["containers"].as_array().into_iter().flatten().filter(|c| c["name"].as_str().is_some_and(|n| !n.ends_with("-infra"))).filter(|c| c["status"].as_str().is_some_and(|st| !st.starts_with("Up") || st.contains("unhealthy"))).filter_map(|c| c["name"].as_str().map(str::to_string)).collect(),
        containers: v["containers"].as_array().map(|a| a.iter().filter(|c| c["name"].as_str().is_some_and(|n| !n.ends_with("-infra"))).count() as u32).unwrap_or(0),
        age_s: (now - v["time"].as_i64().unwrap_or(now)).max(0) as u64,
        boot_id: v["boot_id"].as_str().unwrap_or("").to_string(),
        maint: parse_maint(&v["maint"]),
        history: v["history"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| MaintRun {
                plan: r["plan"].as_str().unwrap_or("").to_string(),
                started: r["started"].as_i64().unwrap_or(0),
                result: r["result"].as_str().unwrap_or("").to_string(),
                error: r["error"].as_str().unwrap_or("").to_string(),
                downtime_s: r["downtime_s"].as_u64().unwrap_or(0),
            })
            .collect(),
    })
}

fn gb(b: u64) -> String {
    let g = b as f64 / 1_073_741_824.0;
    if g >= 1024.0 { format!("{:.1} TB", g / 1024.0) } else { format!("{g:.0} GB") }
}

impl HostStatus {
    /// What each maintenance choice would do right now (W1463), from the report's own numbers, plus the last runs (W1479).
    pub fn plan_lines(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let est = self.history.iter().rev().find(|r| r.result == "done" && r.downtime_s > 0).map(|r| r.downtime_s).unwrap_or(300);
        let mins = |s: u64| format!("about {} min", (s + 59) / 60);
        if self.containers > 0 {
            let images = if self.image_updates.is_empty() { "no new images".to_string() } else { format!("{} new image{}", self.image_updates.len(), if self.image_updates.len() == 1 { "" } else { "s" }) };
            out.push(("Service update".into(), format!("{images} \u{b7} all {} restart \u{b7} {}", self.containers, mins(est))));
        }
        if let Some(n) = self.updates {
            let pkgs = if n == 0 { "no packages".to_string() } else { format!("{n} packages") };
            let reboot = if self.reboot_needed || n > 0 { "may restart" } else { "no restart" };
            out.push(("Server update".into(), format!("{pkgs} \u{b7} {reboot} \u{b7} {}", mins(est * 2))));
        }
        for r in self.history.iter().rev().take(3) {
            out.push((if out.iter().any(|(k, _)| k == "Last maintenance") { "  Before that" } else { "Last maintenance" }.to_string(), r.line()));
        }
        out
    }

    /// The tightest disk (highest percent used).
    pub fn fullest(&self) -> Option<&Disk> {
        self.disks.iter().max_by_key(|d| d.used_pct())
    }

    /// Rows for Settings: (label, value).
    pub fn lines(&self) -> Vec<(String, String)> {
        let mut out = vec![("Server".to_string(), format!("{} \u{b7} up {} days", self.host, self.uptime_days))];
        out.push(("System".into(), format!("{} \u{b7} load {:.1} on {} cores \u{b7} memory {}%", self.os, self.load1, self.cores, self.mem_used_pct)));
        for d in &self.disks {
            let warn = if d.used_pct() >= 90 { " \u{b7} nearly full" } else { "" };
            out.push((format!("Disk {}", d.mount), format!("{}% used \u{b7} {} free of {}{warn}", d.used_pct(), gb(d.avail), gb(d.size))));
        }
        out.push(("OS updates".into(), match self.updates {
            Some(0) => "Up to date".into(),
            Some(n) => format!("{n} packages waiting{}", if self.reboot_needed { " \u{b7} restart needed" } else { "" }),
            None => "Could not check".into(),
        }));
        if self.reboot_needed && self.updates == Some(0) {
            out.push(("Restart".into(), "The server needs a restart".into()));
        }
        out.push(("Container updates".into(), if self.image_updates.is_empty() { "None waiting".into() } else { format!("{} waiting: {}", self.image_updates.len(), self.image_updates.join(", ")) }));
        if self.containers > 0 {
            out.push(("Containers".into(), if self.unhealthy.is_empty() { format!("All {} running and healthy", self.containers) } else { format!("{} of {} need attention: {}", self.unhealthy.len(), self.containers, self.unhealthy.join(", ")) }));
        }
        if !self.failed_units.is_empty() {
            out.push(("Failed services".into(), self.failed_units.join(", ")));
        }
        out.extend(self.plan_lines());
        if self.age_s > 3600 {
            out.push(("Report".into(), format!("{} hours old", self.age_s / 3600)));
        }
        out
    }

    /// Things worth a notice on Home: (key, kind-name, text). Kind names are `disk`, `update`, `info`.
    pub fn notices(&self) -> Vec<(&'static str, &'static str, String)> {
        let mut n = Vec::new();
        if let Some(d) = self.fullest().filter(|d| d.used_pct() >= 90) {
            n.push(("backend-disk", "disk", format!("Server disk {} is {}% full", d.mount, d.used_pct())));
        }
        if let Some(c) = self.updates.filter(|c| *c > 0) {
            n.push(("backend-updates", "update", format!("Server: {c} updates waiting{}", if self.reboot_needed { ", restart needed" } else { "" })));
        }
        if !self.image_updates.is_empty() {
            n.push(("backend-images", "update", format!("Server: new versions of {}", self.image_updates.join(", "))));
        }
        if !self.unhealthy.is_empty() {
            n.push(("backend-pods", "info", format!("Server: {} not healthy", self.unhealthy.join(", "))));
        }
        if !self.failed_units.is_empty() {
            n.push(("backend-failed", "info", format!("Server: {} failed service{}", self.failed_units.len(), if self.failed_units.len() == 1 { "" } else { "s" })));
        }
        if let Some(m) = &self.maint {
            n.extend(m.notices());
        }
        n
    }
}

// ------------------------------------------------------------------------------------------------------------ NZBGet ---

pub fn nzbget_rpc(n: &NzbGet, method: &str, params: Value) -> Request {
    Request { method: "POST", url: format!("{}/jsonrpc", base(&n.url)), body: Some(json!({ "method": method, "params": params, "id": 1 })) }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NzbStatus {
    pub paused: bool,
    pub rate_kbs: u64,
    pub remaining_mb: u64,
    pub free_disk_mb: u64,
}

pub fn parse_nzb_status(json: &str) -> Option<NzbStatus> {
    let v: Value = serde_json::from_str(json).ok()?;
    let r = &v["result"];
    r.is_object().then(|| NzbStatus {
        paused: r["DownloadPaused"].as_bool().unwrap_or(false),
        rate_kbs: r["DownloadRate"].as_u64().unwrap_or(0) / 1024,
        remaining_mb: r["RemainingSizeMB"].as_u64().unwrap_or(0),
        free_disk_mb: r["FreeDiskSpaceMB"].as_u64().unwrap_or(0),
    })
}

impl NzbStatus {
    pub fn line(&self) -> String {
        let state = if self.paused {
            "Paused".to_string()
        } else if self.rate_kbs > 0 {
            format!("{:.1} MB/s", self.rate_kbs as f64 / 1024.0)
        } else {
            "Idle".into()
        };
        let mut parts = vec![state];
        if self.remaining_mb > 0 {
            parts.push(format!("{} left", mb(self.remaining_mb)));
        }
        if self.free_disk_mb > 0 {
            parts.push(format!("{} free", mb(self.free_disk_mb)));
        }
        parts.join(" \u{b7} ")
    }
}

fn mb(n: u64) -> String {
    if n >= 1024 {
        format!("{:.1} GB", n as f64 / 1024.0)
    } else {
        format!("{n} MB")
    }
}

// ------------------------------------------------------------------------------------------------------------ client ---

/// Moves bytes for the builders above. Blocking: call it off the UI thread.
pub struct Client {
    pub config: Config,
    agent: ureq::Agent,
}

impl Client {
    pub fn new(config: Config) -> Self {
        Self { config, agent: ureq::AgentBuilder::new().timeout(Duration::from_secs(8)).build() }
    }

    fn send(&self, r: &Request, api_key: Option<&str>, basic: Option<(&str, &str)>) -> Result<String> {
        let mut req = self.agent.request(r.method, &r.url).set("Accept", "application/json");
        if let Some(k) = api_key {
            req = req.set("X-Api-Key", k);
        }
        if let Some((u, p)) = basic {
            use base64::Engine;
            req = req.set("Authorization", &format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{u}:{p}"))));
        }
        // ureq errors can carry the URL; report status or kind only (keys never travel in URLs here, but stay tidy).
        let res = match &r.body {
            Some(b) => req.send_json(b.clone()),
            None => req.call(),
        };
        match res {
            Ok(resp) => resp.into_string().context("reading the reply"),
            Err(ureq::Error::Status(code, _)) => bail!("answered HTTP {code}"),
            Err(e) => bail!("not reachable ({})", e.kind()),
        }
    }

    fn svc(&self, kind: Kind) -> Option<&Service> {
        match kind {
            Kind::Sonarr => self.config.sonarr.as_ref(),
            Kind::Radarr => self.config.radarr.as_ref(),
            Kind::Prowlarr => self.config.prowlarr.as_ref(),
        }
    }

    pub fn call(&self, kind: Kind, r: &Request) -> Result<String> {
        let svc = self.svc(kind).with_context(|| format!("{} is not set up", kind.label()))?;
        self.send(r, Some(&svc.api_key), None)
    }

    pub fn nzb(&self, method: &str, params: Value) -> Result<String> {
        let n = self.config.nzbget.as_ref().context("NZBGet is not set up")?;
        self.send(&nzbget_rpc(n, method, params), None, Some((&n.user, &n.password)))
    }

    /// Health of one *arr service; `detail` carries the queue size for Sonarr/Radarr.
    pub fn health(&self, kind: Kind) -> Option<Health> {
        let svc = self.svc(kind)?;
        let mut h = Health { name: kind.label().into(), ..Default::default() };
        match self.call(kind, &get(kind, svc, "/system/status")) {
            Ok(s) => {
                h.up = true;
                h.version = parse_version(&s);
                h.issues = self.call(kind, &get(kind, svc, "/health")).map(|j| parse_health(&j)).unwrap_or_default();
                if kind != Kind::Prowlarr {
                    let n = self.call(kind, &get(kind, svc, "/queue?pageSize=200")).map(|j| parse_queue(&j).len()).unwrap_or(0);
                    if n > 0 {
                        h.detail = format!("{n} in queue");
                    }
                }
            }
            Err(e) => h.detail = format!("{e:#}"),
        }
        Some(h)
    }

    /// Jellyfin and Airsonic are watched, never changed from here (they hold the household's library, play counts and queue).
    pub fn jellyfin_health(&self) -> Option<Health> {
        let svc = self.config.jellyfin.as_ref()?;
        let mut h = Health { name: "Jellyfin".into(), ..Default::default() };
        let r = Request { method: "GET", url: format!("{}/System/Info/Public", base(&svc.url)), body: None };
        match self.send(&r, None, None) {
            Ok(j) => match parse_jellyfin_public(&j) {
                Some(v) => (h.up, h.version) = (true, v),
                None => h.detail = "unexpected reply".into(),
            },
            Err(e) => h.detail = format!("{e:#}"),
        }
        Some(h)
    }

    pub fn airsonic_health(&self) -> Option<Health> {
        let svc = self.config.airsonic.as_ref()?;
        let mut h = Health { name: "Airsonic".into(), ..Default::default() };
        let r = Request { method: "GET", url: format!("{}/rest/ping.view?v=1.15.0&c=mde-health&f=json", base(&svc.url)), body: None };
        match self.send(&r, None, None) {
            Ok(j) => match parse_subsonic_ping(&j) {
                Some(v) => (h.up, h.version) = (true, v),
                None => h.detail = "unexpected reply".into(),
            },
            Err(e) => h.detail = format!("{e:#}"),
        }
        Some(h)
    }

    /// The server's own health and update report; `None` when this box has no status address.
    pub fn host_status(&self) -> Option<Result<HostStatus>> {
        let svc = self.config.status.as_ref()?;
        let r = Request { method: "GET", url: format!("{}/", base(&svc.url)), body: None };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        Some(self.send(&r, None, None).and_then(|j| parse_host_status(&j, now).context("unexpected reply")))
    }

    pub fn nzb_health(&self) -> Option<Health> {
        self.config.nzbget.as_ref()?;
        let mut h = Health { name: "NZBGet".into(), ..Default::default() };
        match self.nzb("status", json!([])) {
            Ok(j) => match parse_nzb_status(&j) {
                Some(s) => {
                    h.up = true;
                    h.detail = s.line();
                    h.version = self.nzb("version", json!([])).ok().and_then(|v| serde_json::from_str::<Value>(&v).ok()).and_then(|v| v["result"].as_str().map(str::to_string)).unwrap_or_default();
                }
                None => h.detail = "unexpected reply".into(),
            },
            Err(e) => h.detail = format!("{e:#}"),
        }
        Some(h)
    }

    /// Every configured service, in the order the Settings page lists them.
    pub fn all_health(&self) -> Vec<Health> {
        [self.jellyfin_health(), self.airsonic_health(), self.health(Kind::Sonarr), self.health(Kind::Radarr), self.health(Kind::Prowlarr), self.nzb_health()].into_iter().flatten().collect()
    }

    pub fn nzb_status(&self) -> Option<NzbStatus> {
        self.nzb("status", json!([])).ok().and_then(|j| parse_nzb_status(&j))
    }

    /// NZBGet's queue, speed and news-server connection, for the popup. `None` when NZBGet is not set up.
    pub fn nzb_snapshot(&self) -> Option<Result<NzbSnapshot>> {
        self.config.nzbget.as_ref()?;
        Some((|| {
            let status = self.nzb("status", json!([]))?;
            let groups = self.nzb("listgroups", json!([0])).unwrap_or_default();
            let history = self.nzb("history", json!([false])).unwrap_or_default();
            let config = self.nzb("config", json!([])).unwrap_or_default();
            Ok(parse_nzb_snapshot(&status, &groups, &history, &config))
        })())
    }

    pub fn set_downloads_paused(&self, paused: bool) -> Result<()> {
        self.nzb(if paused { "pausedownload" } else { "resumedownload" }, json!([])).map(|_| ())
    }

    /// Search everything monitored and missing, on both Sonarr and Radarr (whichever are set up).
    pub fn search_all_missing(&self) -> Result<String> {
        let mut done = Vec::new();
        if let Some(s) = &self.config.sonarr {
            self.call(Kind::Sonarr, &command(Kind::Sonarr, s, "MissingEpisodeSearch", json!({})))?;
            done.push("shows");
        }
        if let Some(r) = &self.config.radarr {
            self.call(Kind::Radarr, &command(Kind::Radarr, r, "MissingMoviesSearch", json!({})))?;
            done.push("films");
        }
        if done.is_empty() {
            bail!("Media management is not set up");
        }
        Ok(format!("Searching for missing {}", done.join(" and ")))
    }

    /// Ask the server to start a maintenance run (`containers`, `full`, `restart` or `reboot`). Needs the `maint` token in arr.json.
    pub fn maint_start(&self, plan: &str) -> Result<String> {
        anyhow::ensure!(["containers", "full", "restart", "reboot"].contains(&plan), "unknown plan {plan}");
        self.maint_post(&format!("/maint/start/{plan}")).map(|_| format!("Maintenance started"))
    }

    pub fn maint_cancel(&self) -> Result<String> {
        self.maint_post("/maint/cancel").map(|_| "Asked the server to stop".to_string())
    }

    fn maint_post(&self, path: &str) -> Result<String> {
        let svc = self.config.maint.as_ref().context("This TV has no maintenance token (add \"maint\" to arr.json)")?;
        let r = Request { method: "POST", url: format!("{}{path}", base(&svc.url)), body: Some(json!({})) };
        self.send(&r, Some(&svc.api_key), None).map_err(|e| if e.to_string().contains("409") { anyhow::anyhow!("A maintenance run is already in progress") } else { e })
    }

    pub fn restart(&self, kind: Kind) -> Result<()> {
        let svc = self.svc(kind).with_context(|| format!("{} is not set up", kind.label()))?;
        self.call(kind, &post(kind, svc, "/system/restart", json!({}))).map(|_| ())
    }

    /// Sonarr's id for a show, from its TVDB id; `None` when Sonarr does not have it.
    pub fn sonarr_series(&self, tvdb: &str) -> Result<Option<u64>> {
        let s = self.config.sonarr.as_ref().context("Sonarr is not set up")?;
        Ok(parse_first_id(&self.call(Kind::Sonarr, &get(Kind::Sonarr, s, &format!("/series?tvdbId={tvdb}")))?))
    }

    /// The chip for every episode of a show Sonarr has; empty when Sonarr does not have the show.
    pub fn show_states(&self, tvdb: &str, today: &str) -> Result<HashMap<(u32, u32), (u64, EpisodeState)>> {
        let s = self.config.sonarr.as_ref().context("Sonarr is not set up")?;
        let Some(id) = self.sonarr_series(tvdb)? else { return Ok(HashMap::new()) };
        let eps = parse_episodes(&self.call(Kind::Sonarr, &get(Kind::Sonarr, s, &format!("/episode?seriesId={id}")))?);
        let queue = parse_queue(&self.call(Kind::Sonarr, &get(Kind::Sonarr, s, &format!("/queue?pageSize=200&seriesId={id}")))?);
        Ok(episode_states(&eps, &queue, today))
    }

    /// Hero "Queue an update" (Q7): refresh and search a show Sonarr has, or add it (monitored, search missing) when it does not.
    pub fn queue_show(&self, tvdb: &str) -> Result<String> {
        let s = self.config.sonarr.as_ref().context("Sonarr is not set up")?;
        if let Some(id) = self.sonarr_series(tvdb)? {
            self.call(Kind::Sonarr, &command(Kind::Sonarr, s, "RefreshSeries", json!({ "seriesId": id })))?;
            self.call(Kind::Sonarr, &command(Kind::Sonarr, s, "SeriesSearch", json!({ "seriesId": id })))?;
            return Ok("Sonarr is refreshing the show and searching for missing episodes".into());
        }
        let found: Value = serde_json::from_str(&self.call(Kind::Sonarr, &get(Kind::Sonarr, s, &format!("/series/lookup?term=tvdb%3A{tvdb}")))?)?;
        let show = found.as_array().and_then(|a| a.first()).cloned().context("Sonarr could not find that show")?;
        let root = self.config.tv_root.clone().context("No TV folder set for Sonarr")?;
        self.call(Kind::Sonarr, &post(Kind::Sonarr, s, "/series", add_series_body(&show, &root, self.config.quality_profile_id.unwrap_or(1))))?;
        Ok("Added to Sonarr; searching for every episode".into())
    }

    /// The TVDB id of every show Sonarr has, so a list of new shows can leave out the ones already added.
    pub fn sonarr_tvdb_ids(&self) -> Result<std::collections::HashSet<String>> {
        let s = self.config.sonarr.as_ref().context("Sonarr is not set up")?;
        Ok(parse_tvdb_ids(&self.call(Kind::Sonarr, &get(Kind::Sonarr, s, "/series"))?))
    }

    /// Pull a season: one search for every given missing episode of it.
    pub fn search_episodes(&self, episode_ids: &[u64]) -> Result<()> {
        let s = self.config.sonarr.as_ref().context("Sonarr is not set up")?;
        self.call(Kind::Sonarr, &command(Kind::Sonarr, s, "EpisodeSearch", json!({ "episodeIds": episode_ids }))).map(|_| ())
    }

    /// Row action on a missing episode (Q15): search for that one episode.
    pub fn search_episode(&self, episode_id: u64) -> Result<()> {
        let s = self.config.sonarr.as_ref().context("Sonarr is not set up")?;
        self.call(Kind::Sonarr, &command(Kind::Sonarr, s, "EpisodeSearch", json!({ "episodeIds": [episode_id] }))).map(|_| ())
    }

    /// Search-to-request (Q20): shows Sonarr and films Radarr can find by this name that are not in the library yet (at most `n` of each).
    pub fn lookup(&self, term: &str, n: usize) -> Vec<Candidate> {
        let q = urlencode(term);
        let mut out = Vec::new();
        if let Some(s) = self.config.sonarr.as_ref() {
            if let Ok(t) = self.call(Kind::Sonarr, &get(Kind::Sonarr, s, &format!("/series/lookup?term={q}"))) {
                out.extend(parse_candidates(&t, false).into_iter().take(n));
            }
        }
        if let Some(r) = self.config.radarr.as_ref() {
            if let Ok(t) = self.call(Kind::Radarr, &get(Kind::Radarr, r, &format!("/movie/lookup?term={q}"))) {
                out.extend(parse_candidates(&t, true).into_iter().take(n));
            }
        }
        out
    }

    /// The films Radarr wants or is downloading. Empty when Radarr is not set up or cannot be reached.
    pub fn wanted_films(&self) -> Vec<WantedFilm> {
        let Some(r) = self.config.radarr.as_ref() else { return Vec::new() };
        let Ok(movies) = self.call(Kind::Radarr, &get(Kind::Radarr, r, "/movie")) else { return Vec::new() };
        let queue = self.call(Kind::Radarr, &get(Kind::Radarr, r, "/queue?pageSize=200")).unwrap_or_default();
        parse_wanted_films(&movies, &queue)
    }

    /// Prowlarr's indexers and recent activity, for the popup. `None` when Prowlarr is not set up.
    pub fn prowlarr_snapshot(&self) -> Option<Result<ProwlarrSnapshot>> {
        let p = self.config.prowlarr.as_ref()?;
        let get = |path: &str| self.call(Kind::Prowlarr, &get(Kind::Prowlarr, p, path));
        Some((|| {
            let indexers = get("/indexer")?;
            let status = get("/indexerstatus").unwrap_or_default();
            let stats = get("/indexerstats").unwrap_or_default();
            let history = get("/history?pageSize=1&sortKey=date&sortDirection=descending").unwrap_or_default();
            Ok(parse_prowlarr(&indexers, &status, &stats, &history))
        })())
    }

    /// Every film Radarr knows, by TMDB id, with its file and download state. Err when Radarr cannot be reached.
    pub fn film_states(&self) -> Result<HashMap<String, FilmState>> {
        let r = self.config.radarr.as_ref().context("Radarr is not set up")?;
        let movies = self.call(Kind::Radarr, &get(Kind::Radarr, r, "/movie"))?;
        let queue = self.call(Kind::Radarr, &get(Kind::Radarr, r, "/queue?pageSize=200")).unwrap_or_default();
        Ok(parse_film_states(&movies, &queue))
    }

    /// Cancel a request: take the film's downloads out of the queue and the client, then remove the film from Radarr (no files are deleted).
    pub fn cancel_movie(&self, tmdb: &str) -> Result<String> {
        let r = self.config.radarr.as_ref().context("Radarr is not set up")?;
        let Some(id) = parse_first_id(&self.call(Kind::Radarr, &get(Kind::Radarr, r, &format!("/movie?tmdbId={tmdb}")))?) else {
            return Ok("Radarr does not have it".into());
        };
        let queue = self.call(Kind::Radarr, &get(Kind::Radarr, r, "/queue?pageSize=200")).unwrap_or_default();
        for q in queue_ids_for(&queue, id) {
            self.call(Kind::Radarr, &delete(Kind::Radarr, r, &format!("/queue/{q}?removeFromClient=true&blocklist=false")))?;
        }
        self.call(Kind::Radarr, &delete(Kind::Radarr, r, &format!("/movie/{id}?deleteFiles=false&addImportExclusion=false")))?;
        Ok("Request cancelled".into())
    }

    /// Request a film (Q20): search it when Radarr has it, add it (and search) when it does not.
    pub fn request_movie(&self, tmdb: &str) -> Result<String> {
        let r = self.config.radarr.as_ref().context("Radarr is not set up")?;
        if let Some(id) = parse_first_id(&self.call(Kind::Radarr, &get(Kind::Radarr, r, &format!("/movie?tmdbId={tmdb}")))?) {
            self.call(Kind::Radarr, &command(Kind::Radarr, r, "MoviesSearch", json!({ "movieIds": [id] })))?;
            return Ok("Radarr is searching for it".into());
        }
        let film: Value = serde_json::from_str(&self.call(Kind::Radarr, &get(Kind::Radarr, r, &format!("/movie/lookup/tmdb?tmdbId={tmdb}")))?)?;
        if !film.is_object() {
            bail!("Radarr could not find that film");
        }
        let root = self.config.movie_root.clone().context("No film folder set for Radarr")?;
        self.call(Kind::Radarr, &post(Kind::Radarr, r, "/movie", add_movie_body(&film, &root, self.config.quality_profile_id.unwrap_or(1))))?;
        Ok("Requested in Radarr".into())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sonarrs_series_list_gives_the_tvdb_ids_it_has() {
        let ids = parse_tvdb_ids(r#"[{"id":1,"tvdbId":81189},{"id":2,"tvdbId":0},{"id":3},{"id":4,"tvdbId":7}]"#);
        assert_eq!(ids.len(), 2);
        assert!(ids.contains("81189") && ids.contains("7"));
        assert!(parse_tvdb_ids("nope").is_empty());
    }

    #[test]
    fn wanted_films_are_the_monitored_ones_without_a_file_downloading_first() {
        let movies = r#"[{"id":1,"title":"Have It","year":2000,"monitored":true,"hasFile":true},
            {"id":2,"title":"Later","year":2027,"monitored":true,"hasFile":false,"isAvailable":false},
            {"id":3,"title":"Coming","year":2020,"monitored":true,"hasFile":false,"isAvailable":true,"images":[{"coverType":"poster","remoteUrl":"http://p/3.jpg"}]},
            {"id":4,"title":"Ignored","monitored":false,"hasFile":false},
            {"id":5,"title":"Busy","year":2019,"monitored":true,"hasFile":false}]"#;
        let queue = r#"{"records":[{"movieId":5,"title":"Busy","size":100.0,"sizeleft":58.0,"trackedDownloadState":"downloading"}]}"#;
        let w = parse_wanted_films(movies, queue);
        let names: Vec<_> = w.iter().map(|f| (f.title.as_str(), f.state.as_str())).collect();
        assert_eq!(names, vec![("Busy", "Downloading 42%"), ("Coming", "Wanted, searching"), ("Later", "Not released yet")]);
        assert_eq!(w[1].poster.as_deref(), Some("http://p/3.jpg"));
    }

    use super::*;

    #[test]
    fn film_states_map_tmdb_ids_to_file_and_progress_and_queue_ids_find_the_downloads() {
        let movies = r#"[{"id":1,"tmdbId":10,"hasFile":true},{"id":2,"tmdbId":20,"hasFile":false},{"id":3,"tmdbId":0}]"#;
        let queue = r#"{"records":[{"id":99,"movieId":2,"size":100.0,"sizeleft":75.0}]}"#;
        let m = parse_film_states(movies, queue);
        assert_eq!(m.len(), 2);
        assert_eq!(m["10"], FilmState { movie_id: 1, has_file: true, percent: None });
        assert_eq!(m["20"].percent, Some(25));
        assert_eq!(queue_ids_for(queue, 2), vec![99]);
        assert!(queue_ids_for(queue, 1).is_empty());
        assert_eq!(delete(Kind::Radarr, &Service { url: "http://s:7878/".into(), api_key: "k".into() }, "/movie/2").method, "DELETE");
    }

    fn svc() -> Service {
        Service { url: "http://srv:8989/".into(), api_key: "k".into() }
    }

    #[test]
    fn requests_use_the_right_api_version_and_commands_carry_their_arguments() {
        assert_eq!(get(Kind::Sonarr, &svc(), "/health").url, "http://srv:8989/api/v3/health");
        assert_eq!(get(Kind::Prowlarr, &svc(), "/health").url, "http://srv:8989/api/v1/health");
        let c = command(Kind::Sonarr, &svc(), "EpisodeSearch", json!({ "episodeIds": [7] }));
        assert_eq!((c.method, c.url.as_str()), ("POST", "http://srv:8989/api/v3/command"));
        assert_eq!(c.body.unwrap(), json!({ "name": "EpisodeSearch", "episodeIds": [7] }));
        let n = nzbget_rpc(&NzbGet { url: "http://srv:6789".into(), ..Default::default() }, "status", json!([]));
        assert_eq!(n.url, "http://srv:6789/jsonrpc");
        assert_eq!(n.body.unwrap()["method"], "status");
    }

    #[test]
    fn health_keeps_warnings_and_errors_and_the_line_reads_well() {
        let issues = parse_health(r#"[{"type":"notice","message":"n"},{"type":"warning","message":"Indexer down"},{"type":"error","message":"Disk full"}]"#);
        assert_eq!(issues, ["Indexer down", "Disk full"]);
        assert_eq!(parse_version(r#"{"version":"4.0.11.2680"}"#), "4.0.11.2680");
        let h = Health { name: "Sonarr".into(), up: true, version: "4.0".into(), issues: vec![], detail: "2 in queue".into() };
        assert_eq!(h.line(), "OK \u{b7} v4.0 \u{b7} 2 in queue");
        let bad = Health { up: true, issues: vec!["a".into()], ..Default::default() };
        assert_eq!(bad.line(), "1 issue");
        assert_eq!(Health { detail: "not reachable (Dns)".into(), ..Default::default() }.line(), "Not reachable \u{b7} not reachable (Dns)");
    }

    #[test]
    fn episode_chips_follow_file_queue_air_date_and_monitoring_in_that_order() {
        let eps = parse_episodes(
            r#"[{"id":1,"seasonNumber":1,"episodeNumber":1,"monitored":true,"hasFile":true,"airDate":"2020-01-01"},
                {"id":2,"seasonNumber":1,"episodeNumber":2,"monitored":true,"hasFile":false,"airDate":"2020-01-08"},
                {"id":3,"seasonNumber":1,"episodeNumber":3,"monitored":true,"hasFile":false,"airDate":"2020-01-15"},
                {"id":4,"seasonNumber":2,"episodeNumber":1,"monitored":true,"hasFile":false,"airDate":"2027-03-01"},
                {"id":5,"seasonNumber":0,"episodeNumber":1,"monitored":false,"hasFile":false,"airDate":""}]"#,
        );
        let q = parse_queue(r#"{"records":[{"title":"Show.S01E02","episodeId":2,"size":1000,"sizeleft":580,"trackedDownloadState":"downloading"}]}"#);
        assert_eq!(q[0].percent, 42);
        let s = episode_states(&eps, &q, "2026-12-06");
        assert_eq!(s[&(1, 1)].1, EpisodeState::Ready);
        assert_eq!(s[&(1, 2)].1.chip(), "Downloading 42%");
        assert_eq!(s[&(1, 3)].1, EpisodeState::Wanted);
        assert_eq!(s[&(2, 1)].1.chip(), "Airs 2027-03-01");
        assert_eq!(s[&(0, 1)], (5, EpisodeState::NotInLibrary));
    }

    #[test]
    fn add_bodies_set_folder_quality_monitoring_and_search() {
        let b = add_series_body(&json!({ "title": "Show", "tvdbId": 9 }), "/data/media/tv", 4);
        assert_eq!((b["title"].as_str(), b["rootFolderPath"].as_str(), b["qualityProfileId"].as_u64()), (Some("Show"), Some("/data/media/tv"), Some(4)));
        assert_eq!(b["addOptions"]["searchForMissingEpisodes"], true);
        let m = add_movie_body(&json!({ "title": "Film" }), "/data/media/movies", 1);
        assert_eq!(m["addOptions"]["searchForMovie"], true);
        assert_eq!(parse_first_id(r#"[{"id":12}]"#), Some(12));
        assert_eq!(parse_first_id("[]"), None);
    }

    #[test]
    fn nzbget_status_reads_speed_remaining_and_pause() {
        let s = parse_nzb_status(r#"{"result":{"DownloadPaused":false,"DownloadRate":5242880,"RemainingSizeMB":3072,"FreeDiskSpaceMB":512000}}"#).unwrap();
        assert_eq!(s.line(), "5.0 MB/s \u{b7} 3.0 GB left \u{b7} 500.0 GB free");
        assert_eq!(parse_nzb_status(r#"{"result":{"DownloadPaused":true}}"#).unwrap().line(), "Paused");
        assert!(parse_nzb_status("{}").is_none());
    }

    #[test]
    fn jellyfin_and_airsonic_are_recognised_by_their_replies_and_count_as_set_up() {
        assert_eq!(parse_jellyfin_public(r#"{"ServerName":"x","Version":"10.10.3"}"#).as_deref(), Some("10.10.3"));
        assert_eq!(parse_jellyfin_public("<html>"), None);
        assert_eq!(parse_subsonic_ping(r#"{"subsonic-response":{"status":"failed","version":"1.15.0","error":{"code":40}}}"#).as_deref(), Some("1.15.0"));
        assert_eq!(parse_subsonic_ping(r#"{"other":1}"#), None);
        assert!(Config { jellyfin: Some(svc()), ..Default::default() }.is_set_up());
    }

    #[test]
    fn maintenance_run_reads_into_rows_stepper_and_notices() {
        let j = r#"{"host":"h","boot_id":"b1","maint":{"plan":"full","phase":"stop","step":"sonarr","result":"running","started":1000,"log":["a","18:00 == stop sonarr"],
          "containers":{"nzbget":{"state":"stopped"},"sonarr":{"state":"stopping"}}}}"#;
        let h = parse_host_status(j, 1000).unwrap();
        assert_eq!(h.boot_id, "b1");
        let m = h.maint.clone().unwrap();
        assert!(m.running());
        assert_eq!(m.stepper(), "\u{2713} Preflight \u{b7} \u{2713} Snapshot \u{b7} \u{2713} Drain \u{b7} [Stop] \u{b7} Update \u{b7} Reboot \u{b7} Start \u{b7} Verify");
        let l = m.lines(1075);
        assert_eq!(l[0].1, "Running \u{b7} update the server and restart \u{b7} stop sonarr \u{b7} 1:15");
        assert!(l.iter().any(|(k, v)| k == "  sonarr" && v == "stopping") && l.iter().any(|(k, v)| k == "Last step" && v.ends_with("stop sonarr")));
        assert_eq!(h.notices().iter().map(|n| n.0).collect::<Vec<_>>(), ["maint-running"]);
        let r = parse_host_status(r#"{"host":"h","maint":{"plan":"full","phase":"reboot","result":"running"}}"#, 0).unwrap();
        assert_eq!(r.notices()[0].0, "maint-reboot");
        let f = parse_host_status(r#"{"host":"h","maint":{"plan":"restart","phase":"verify","result":"failed","error":"not healthy: sonarr"}}"#, 0).unwrap();
        assert_eq!(f.notices()[0].2, "Server maintenance failed: not healthy: sonarr");
        assert!(parse_host_status(r#"{"host":"h","maint":null}"#, 0).unwrap().maint.is_none());
        let d = parse_maint(&serde_json::json!({"plan":"restart","result":"done","downtime_s":271})).unwrap();
        assert!(d.lines(0)[0].1.contains("took 4:31") && d.notices().is_empty(), "an old finished run is not news");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let fresh = parse_maint(&serde_json::json!({"plan":"restart","result":"done","downtime_s":205,"ended":now - 60})).unwrap();
        assert_eq!(fresh.notices()[0].2, "Server maintenance finished in 3:25");
    }

    #[test]
    fn the_report_says_what_an_update_would_do_and_lists_recent_runs() {
        let j = r#"{"host":"h","uptime_s":1,"containers":[{"name":"a","update":true,"status":"Up"},{"name":"b","update":false,"status":"Up"},{"name":"x-infra","status":"Up"}],
          "updates":{"checked":true,"count":12},"reboot_needed":false,"disks":[],
          "history":[{"plan":"restart","started":1000000,"result":"failed","error":"not healthy: sonarr","downtime_s":271},{"plan":"restart","started":1100000,"result":"done","error":null,"downtime_s":205}]}"#;
        let h = parse_host_status(j, 0).unwrap();
        assert_eq!(h.history.len(), 2);
        let l = h.lines();
        let get = |k: &str| l.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone()).unwrap_or_default();
        assert_eq!(get("Service update"), "1 new image \u{b7} all 2 restart \u{b7} about 4 min");
        assert_eq!(get("Server update"), "12 packages \u{b7} may restart \u{b7} about 7 min");
        assert!(get("Last maintenance").contains("restart \u{b7} done in 3:25"));
        assert!(get("  Before that").contains("failed \u{b7} not healthy: sonarr"));
        let none = parse_host_status(r#"{"host":"h","disks":[]}"#, 0).unwrap();
        assert!(none.plan_lines().is_empty(), "nothing to say without containers, updates or history");
    }

    #[test]
    fn server_status_reads_into_rows_and_notices() {
        let j = r#"{"time":1000,"host":"fileserver","os":"Rocky Linux 8.10","uptime_s":259200,"cores":4,"load1":0.86,"mem_total":8000,"mem_avail":2000,
          "disks":[{"mount":"/","size":100,"used":94,"avail":6},{"mount":"/boot","size":10,"used":4,"avail":6},{"mount":"/STORAGE1B","size":1000,"used":780,"avail":220}],
          "updates":{"checked":true,"count":295},"reboot_needed":true,"failed_units":["x.service"],"containers":[{"name":"jellyfin","update":true,"status":"Up 2 days (healthy)"},{"name":"a","update":false,"status":"Exited (1) 3 hours ago"},{"name":"x-infra","status":"Exited (0)"}]}"#;
        let h = parse_host_status(j, 8200).unwrap();
        assert_eq!((h.uptime_days, h.mem_used_pct, h.disks.len(), h.age_s), (3, 75, 2, 7200), "/boot is left out");
        assert_eq!(h.fullest().unwrap().used_pct(), 94);
        let l = h.lines();
        assert!(l.iter().any(|(k, v)| k == "OS updates" && v == "295 packages waiting \u{b7} restart needed"));
        assert!(l.iter().any(|(k, v)| k == "Disk /" && v.contains("94% used") && v.contains("nearly full")));
        assert!(l.iter().any(|(k, v)| k == "Container updates" && v == "1 waiting: jellyfin"));
        let keys: Vec<_> = h.notices().iter().map(|n| n.0).collect();
        assert_eq!(keys, ["backend-disk", "backend-updates", "backend-images", "backend-pods", "backend-failed"]);
        assert!(l.iter().any(|(k, v)| k == "Containers" && v == "1 of 2 need attention: a"), "the infra container is not counted");
        assert!(parse_host_status("{}", 0).is_none());
        let ok = parse_host_status(r#"{"host":"h","updates":{"checked":true,"count":0},"disks":[]}"#, 0).unwrap();
        assert!(ok.lines().iter().any(|(_, v)| v == "Up to date") && ok.notices().is_empty());
    }

    #[test]
    fn config_is_saved_private_and_a_missing_file_is_not_set_up() {
        let d = std::env::temp_dir().join(format!("arr-test-{}", std::process::id()));
        let p = d.join("arr.json");
        assert!(!Config::load(&p).is_set_up());
        let c = Config { sonarr: Some(svc()), ..Default::default() };
        c.save(&p).unwrap();
        assert_eq!(Config::load(&p), c);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn lookup_results_skip_what_the_library_already_has() {
        let json = r#"[{"title":"Have","tvdbId":1,"id":7,"year":2000},{"title":"New","tvdbId":2,"year":2011,"overview":"x","images":[{"coverType":"poster","remoteUrl":"http://p"}]},{"title":"NoId","tvdbId":0}]"#;
        let c = parse_candidates(json, false);
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].title.as_str(), c[0].id.as_str(), c[0].year, c[0].poster.as_deref()), ("New", "2", Some(2011), Some("http://p")));
        assert_eq!(urlencode("a b&c"), "a%20b%26c");
    }

    #[test]
    fn the_prowlarr_snapshot_reads_indexers_activity_and_never_the_api_key() {
        let indexers = r#"[{"id":1,"name":"NZBFinder","enable":true},{"id":2,"name":"Other","enable":true}]"#;
        let status = r#"[{"indexerId":2,"disabledTill":"2026-12-07T07:00:00Z"}]"#;
        let stats = r#"{"indexers":[{"indexerId":1,"numberOfQueries":4,"numberOfGrabs":1,"numberOfFailedQueries":0,"averageResponseTime":230},{"indexerId":2,"numberOfQueries":2,"numberOfFailedQueries":2}]}"#;
        let history = r#"{"totalRecords":9,"records":[{"eventType":"indexerQuery","data":{"source":"Sonarr","query":"severance","queryResults":"5","url":"https://x/api?apikey=SECRET"}}]}"#;
        let s = parse_prowlarr(indexers, status, stats, history);
        assert_eq!(s.indexers.len(), 2);
        assert_eq!((s.indexers[0].queries, s.indexers[0].grabs, s.indexers[0].avg_ms), (4, 1, 230));
        assert!(s.indexers[1].blocked_until.is_some());
        assert_eq!((s.failing(), s.word(), s.events), (1, "Check indexers", 9));
        assert_eq!(s.last.as_deref(), Some("Sonarr searched \"severance\" \u{b7} 5 results"));
        assert!(!format!("{s:?}").contains("SECRET"));
        assert_ne!(s.signature(), ParseSame::new().signature());
        assert_eq!(parse_prowlarr("", "", "", "").word(), "No indexers");
    }

    struct ParseSame;
    impl ParseSame {
        fn new() -> ProwlarrSnapshot {
            parse_prowlarr(r#"[{"id":1,"name":"NZBFinder","enable":true}]"#, "[]", "{}", r#"{"totalRecords":8,"records":[]}"#)
        }
    }

    #[test]
    fn the_nzbget_snapshot_names_the_connection_port_and_reads_the_queue() {
        let status = r#"{"result":{"DownloadPaused":false,"DownloadRate":3145728,"RemainingSizeMB":600,"FreeDiskSpaceMB":900}}"#;
        let groups = r#"{"result":[{"NZBName":"Some.Show.S01E01","FileSizeMB":1000,"RemainingSizeMB":600,"Status":"DOWNLOADING"}]}"#;
        let history = r#"{"result":[{"Name":"old"},{"Name":"older"}]}"#;
        let config = r#"{"result":[{"Name":"Server1.Active","Value":"no"},{"Name":"Server1.Host","Value":"old.example"},
            {"Name":"Server2.Active","Value":"yes"},{"Name":"Server2.Host","Value":"news.eweka.nl"},{"Name":"Server2.Port","Value":"563"},{"Name":"Server2.Encryption","Value":"yes"},{"Name":"Server2.Connections","Value":"50"}]}"#;
        let s = parse_nzb_snapshot(status, groups, history, config);
        let server = s.server.clone().unwrap();
        assert_eq!((server.address().as_str(), server.detail().as_str()), ("news.eweka.nl : 563", "SSL  \u{b7}  50 connections"));
        assert_eq!((s.queue[0].percent, s.word(), s.active(), s.history), (40, "Downloading", 1, 2));
        let plain = parse_nzb_snapshot(status, groups, history, r#"{"result":[{"Name":"Server1.Active","Value":"yes"},{"Name":"Server1.Host","Value":"h"},{"Name":"Server1.Port","Value":"119"}]}"#);
        assert!(plain.server.unwrap().detail().starts_with("NOT encrypted"));
        assert_eq!(parse_nzb_snapshot("", "", "", "").word(), "Idle");
        let mut paused = s.clone();
        paused.paused = true;
        assert_eq!((paused.word(), paused.active()), ("Paused", 0));
        assert_ne!(s.signature(), paused.signature());
    }
}
