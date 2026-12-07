//! Pluto TV: free live channels (W770-style "Live" source).
//!
//! Uses Pluto's public web endpoints (unofficial, no account). Notes:
//! * Streams are requested with server-side ads ENABLED. Pluto is ad-supported and this client
//!   plays the ads in the stream; it does not strip them.
//! * Nothing about the user is sent: the client id is a random UUID made per session.
//! * The session carries location parameters that Pluto derives from the connection. They are only
//!   ever sent back to Pluto inside the stream URL, and never logged or printed (see `Debug`).

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;

pub const BACKEND_ID: &str = "pluto";
const BOOT: &str = "https://boot.pluto.tv/v4/start";

/// Item ids for Pluto channels carry a prefix so they never collide with server ids.
pub fn item_id(channel_id: &str) -> String {
    format!("pluto:{channel_id}")
}

pub fn channel_id(item_id: &str) -> Option<&str> {
    item_id.strip_prefix("pluto:").filter(|c| !c.is_empty())
}

#[derive(Clone)]
pub struct Session {
    token: String,
    /// Query string Pluto wants echoed back to its stitcher (includes derived location: keep private).
    params: String,
    stitcher: String,
    channels_base: String,
    pub started_at: i64,
    pub refresh_in_secs: i64,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Deliberately minimal: no token, no params.
        f.debug_struct("Session").field("started_at", &self.started_at).field("refresh_in_secs", &self.refresh_in_secs).finish()
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub number: u32,
    pub slug: String,
    pub summary: String,
    pub category_ids: Vec<String>,
    pub logo_url: Option<String>,
    pub featured: bool,
    /// Streams as HLS-able (stitched). Channels without it cannot be played here.
    pub stitched: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Category {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub title: String,
    pub description: String,
    pub rating: Option<String>,
    pub genre: Option<String>,
    /// Unix seconds.
    pub start: i64,
    pub stop: i64,
    pub thumbnail: Option<String>,
}

impl Program {
    /// Fraction elapsed at `now`, 0.0–1.0.
    pub fn progress(&self, now: i64) -> f32 {
        let len = (self.stop - self.start).max(1) as f32;
        ((now - self.start) as f32 / len).clamp(0.0, 1.0)
    }

    pub fn remaining_secs(&self, now: i64) -> i64 {
        (self.stop - now).max(0)
    }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

/// Make sure ads stay on: force `serverSideAds=true` in the stitcher params.
pub fn ensure_ads_enabled(params: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut seen = false;
    for kv in params.split('&').filter(|p| !p.is_empty()) {
        if kv.starts_with("serverSideAds=") {
            seen = true;
            out.push("serverSideAds=true".into());
        } else {
            out.push(kv.to_string());
        }
    }
    if !seen {
        out.push("serverSideAds=true".into());
    }
    out.join("&")
}

/// Parse the `/v4/start` reply into a session.
pub fn parse_boot(json: &str, now: i64) -> Result<Session> {
    let v: Value = serde_json::from_str(json).context("Pluto boot reply is not JSON")?;
    let token = s(&v, "sessionToken");
    if token.is_empty() {
        bail!("Pluto did not return a session");
    }
    let servers = &v["servers"];
    let stitcher = s(servers, "stitcher");
    let channels_base = s(servers, "channels");
    if stitcher.is_empty() || channels_base.is_empty() {
        bail!("Pluto boot reply is missing its server list");
    }
    Ok(Session {
        token,
        params: ensure_ads_enabled(&s(&v, "stitcherParams")),
        stitcher,
        channels_base,
        started_at: now,
        refresh_in_secs: v["refreshInSec"].as_i64().filter(|r| *r > 0).unwrap_or(3600),
    })
}

impl Session {
    /// Refresh a little early so a stream never starts with a token about to expire.
    pub fn is_fresh(&self, now: i64) -> bool {
        now < self.started_at + self.refresh_in_secs - 300
    }

    /// The HLS master playlist for an on-demand title, from the path its catalogue entry gives (`/stitch/hls/episode/<id>/master.m3u8`).
    /// It must go through the `/v2` stitcher like live channels: the bare path is the old stitcher, which now answers every title with
    /// Pluto's takedown slate ("this device is not supported") instead of the episode (W1300, seen 2026-12-06).
    pub fn vod_stream_url(&self, path: &str) -> String {
        let path = if path.starts_with("/v2/") { path.to_string() } else { format!("/v2{path}") };
        format!("{}{path}?{}&jwt={}&masterJWTPassthrough=true", self.stitcher, self.params, self.token)
    }

    /// The on-demand catalogue as JSON (every category with its titles): `service-vod` wants the session token as a Bearer header.
    pub fn vod_catalog_json(&self) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        let sid = uuid::Uuid::new_v4().to_string();
        let url = format!(
            "https://service-vod.clusters.pluto.tv/v4/vod/categories?includeItems=true&offset=1000&page=1&sort=number%3Aasc&appName=web&appVersion=9.0.0&deviceId={id}&deviceMake=chrome&deviceModel=web&deviceType=web&deviceVersion=100.0.0&sid={sid}&clientModelNumber=1.0.0"
        );
        // The catalogue is tens of megabytes (the default reader stops at 10): read it with room to spare.
        use std::io::Read;
        let resp = ureq::get(&url)
            .set("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) NeighbourhoodVideo/2026")
            .set("Authorization", &format!("Bearer {}", self.token))
            .timeout(Duration::from_secs(120))
            .call()
            .map_err(|e| match e {
                ureq::Error::Status(code, _) => anyhow::anyhow!("Pluto answered HTTP {code}"),
                other => anyhow::anyhow!("could not reach Pluto TV ({})", other.kind()),
            })?;
        let mut body = String::new();
        resp.into_reader().take(120_000_000).read_to_string(&mut body).context("reading Pluto's on-demand list")?;
        Ok(body)
    }

    /// A series with its seasons and episodes, as JSON.
    pub fn vod_series_json(&self, series_id: &str) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        let sid = uuid::Uuid::new_v4().to_string();
        let url = format!(
            "https://service-vod.clusters.pluto.tv/v4/vod/series/{series_id}/seasons?appName=web&appVersion=9.0.0&deviceId={id}&deviceMake=chrome&deviceModel=web&deviceType=web&deviceVersion=100.0.0&sid={sid}&clientModelNumber=1.0.0"
        );
        http_get(&url, Some(&self.token))
    }

    /// The HLS master playlist for a channel (ads in-stream).
    pub fn stream_url(&self, channel_id: &str) -> String {
        format!("{}/v2/stitch/hls/channel/{channel_id}/master.m3u8?{}&jwt={}&masterJWTPassthrough=true", self.stitcher, self.params, self.token)
    }
}

fn https(url: &str) -> String {
    url.replacen("http://", "https://", 1)
}

/// Parse `/v2/guide/channels`.
pub fn parse_channels(json: &str) -> Vec<Channel> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let arr = v["data"].as_array().or_else(|| v.as_array());
    let mut out: Vec<Channel> = arr
        .map(|a| {
            a.iter()
                .filter_map(|c| {
                    let id = c["id"].as_str().filter(|i| !i.is_empty())?;
                    let name = c["name"].as_str().unwrap_or("").to_string();
                    if name.is_empty() {
                        return None;
                    }
                    let img = |ty: &str| c["images"].as_array().and_then(|a| a.iter().find(|i| i["type"] == ty)).and_then(|i| i["url"].as_str()).map(https);
                    Some(Channel {
                        id: id.to_string(),
                        name,
                        number: c["number"].as_u64().unwrap_or(0) as u32,
                        slug: s(c, "slug"),
                        summary: s(c, "summary"),
                        category_ids: c["categoryIDs"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
                        logo_url: img("colorLogoPNG").or_else(|| img("solidLogoPNG")).or_else(|| img("logo")),
                        featured: c["featured"].as_bool().unwrap_or(false),
                        stitched: c["isStitched"].as_bool().unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|c| (c.number == 0, c.number, c.name.to_lowercase()));
    out
}

pub fn parse_categories(json: &str) -> Vec<Category> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v["data"]
        .as_array()
        .or_else(|| v.as_array())
        .map(|a| a.iter().filter_map(|c| Some(Category { id: c["id"].as_str()?.to_string(), name: c["name"].as_str()?.to_string() })).collect())
        .unwrap_or_default()
}

fn parse_time(t: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(t).ok().map(|d| d.with_timezone(&Utc).timestamp())
}

/// Parse `/v2/guide/timelines` into channel id → programs (in order).
pub fn parse_timelines(json: &str) -> HashMap<String, Vec<Program>> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let mut out = HashMap::new();
    for e in v["data"].as_array().into_iter().flatten() {
        let Some(id) = e["channelId"].as_str() else { continue };
        let mut progs: Vec<Program> = e["timelines"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                let (start, stop) = (parse_time(t["start"].as_str()?)?, parse_time(t["stop"].as_str()?)?);
                let ep = &t["episode"];
                Some(Program {
                    title: t["title"].as_str().filter(|x| !x.is_empty()).or_else(|| ep["name"].as_str()).unwrap_or("").to_string(),
                    description: s(ep, "description"),
                    rating: ep["rating"].as_str().filter(|r| !r.is_empty()).map(str::to_string),
                    genre: ep["genre"].as_str().filter(|r| !r.is_empty()).map(str::to_string),
                    start,
                    stop,
                    thumbnail: ep["thumbnail"]["path"].as_str().map(https),
                })
            })
            .collect();
        progs.sort_by_key(|p| p.start);
        out.insert(id.to_string(), progs);
    }
    out
}

/// The program on at `now` and the one after it.
pub fn now_next(programs: &[Program], now: i64) -> (Option<&Program>, Option<&Program>) {
    let cur = programs.iter().position(|p| p.start <= now && now < p.stop);
    match cur {
        Some(i) => (programs.get(i), programs.get(i + 1)),
        None => (None, programs.iter().find(|p| p.start > now)),
    }
}

/// Channels matching a text query and/or a category. Empty query / `None` category match all.
pub fn filter<'a>(channels: &'a [Channel], query: &str, category: Option<&str>) -> Vec<&'a Channel> {
    let q = query.trim().to_lowercase();
    channels
        .iter()
        .filter(|c| c.stitched)
        .filter(|c| category.map_or(true, |cat| c.category_ids.iter().any(|x| x == cat)))
        .filter(|c| q.is_empty() || c.name.to_lowercase().contains(&q) || c.summary.to_lowercase().contains(&q) || c.number.to_string() == q)
        .collect()
}

// ------------------------------------------------------------------ network ---

fn http_get(url: &str, token: Option<&str>) -> Result<String> {
    let mut r = ureq::get(url).set("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) NeighbourhoodVideo/2026").timeout(Duration::from_secs(20));
    if let Some(t) = token {
        r = r.set("Authorization", &format!("Bearer {t}"));
    }
    // Errors from ureq can carry the URL (and so the token): report the status only.
    match r.call() {
        Ok(resp) => resp.into_string().context("reading Pluto reply"),
        Err(ureq::Error::Status(code, _)) => bail!("Pluto answered HTTP {code}"),
        Err(e) => bail!("could not reach Pluto TV ({})", e.kind()),
    }
}

/// Start an anonymous session. A random client id is generated each time and not stored.
pub fn start_session(now: i64) -> Result<Session> {
    let q = [
        ("appName", "web"), ("appVersion", "9.18.0-0"), ("deviceVersion", "120.0.0"), ("deviceModel", "web"),
        ("deviceMake", "chrome"), ("deviceType", "web"), ("clientModelNumber", "1.0.0"),
        // Ads stay on.
        ("serverSideAds", "true"), ("drmCapabilities", "widevine:L3"),
    ];
    let mut url = format!("{BOOT}?clientID={}", uuid::Uuid::new_v4());
    for (k, v) in q {
        url.push_str(&format!("&{k}={v}"));
    }
    parse_boot(&http_get(&url, None)?, now)
}

impl Session {
    pub fn channels(&self) -> Result<Vec<Channel>> {
        let body = http_get(&format!("{}/v2/guide/channels?limit=1000&sort=number%3Aasc", self.channels_base), Some(&self.token))?;
        let list = parse_channels(&body);
        if list.is_empty() {
            bail!("Pluto returned no channels (it may not be available in your region)");
        }
        Ok(list)
    }

    pub fn categories(&self) -> Result<Vec<Category>> {
        Ok(parse_categories(&http_get(&format!("{}/v2/guide/categories", self.channels_base), Some(&self.token))?))
    }

    /// Now/next for `ids`, in requests of 50 channels.
    pub fn guide(&self, ids: &[String], start: DateTime<Utc>, minutes: u32) -> HashMap<String, Vec<Program>> {
        let mut all = HashMap::new();
        for chunk in ids.chunks(50) {
            let url = format!(
                "{}/v2/guide/timelines?start={}&channelIds={}&duration={minutes}",
                self.channels_base,
                start.format("%Y-%m-%dT%H:%M:00.000Z"),
                chunk.join(",")
            );
            match http_get(&url, Some(&self.token)) {
                Ok(b) => all.extend(parse_timelines(&b)),
                Err(e) => tracing::warn!("Pluto guide chunk failed: {e}"),
            }
        }
        all
    }
}

// ------------------------------------------------------------------ cached loading ---

use crate::plutocache::{Cached, DiskCache, Kind, Stats};

/// Everything the Live page shows.
#[derive(Clone)]
pub struct LiveSnapshot {
    pub channels: Vec<Channel>,
    pub categories: Vec<Category>,
    pub guide: HashMap<String, Vec<Program>>,
}

/// The guide is cached as a JSON array of the raw replies (one per 50 channels), so a partial failure still
/// keeps what arrived.
fn guide_from_bodies(bodies: &[String]) -> HashMap<String, Vec<Program>> {
    let mut all = HashMap::new();
    for b in bodies {
        all.extend(parse_timelines(b));
    }
    all
}

/// What is on disk, no network. `None` when there are no usable channels (then a normal load is needed).
pub fn load_from_disk(cache: &DiskCache, stats: &Stats, now: i64) -> Option<LiveSnapshot> {
    let take = |kind: Kind| -> Option<Cached> {
        let c = cache.load(kind, now);
        match &c {
            Some(c) => stats.note_served(kind, c),
            None => stats.note_miss(kind),
        }
        c
    };
    let channels = parse_channels(&take(Kind::Channels)?.body);
    if channels.is_empty() {
        return None;
    }
    let categories = take(Kind::Categories).map(|c| parse_categories(&c.body)).unwrap_or_default();
    let guide = take(Kind::Guide).and_then(|c| serde_json::from_str::<Vec<String>>(&c.body).ok()).map(|b| guide_from_bodies(&b)).unwrap_or_default();
    Some(LiveSnapshot { channels, categories, guide })
}

impl Session {
    /// Fetch the guide as raw replies. Returns the bodies that arrived and how many requests failed.
    pub fn guide_bodies(&self, ids: &[String], start: DateTime<Utc>, minutes: u32) -> (Vec<String>, u32) {
        let (mut bodies, mut failed) = (Vec::new(), 0);
        for chunk in ids.chunks(50) {
            let url = format!("{}/v2/guide/timelines?start={}&channelIds={}&duration={minutes}", self.channels_base, start.format("%Y-%m-%dT%H:%M:00.000Z"), chunk.join(","));
            match http_get(&url, Some(&self.token)) {
                Ok(b) => bodies.push(b),
                Err(e) => {
                    failed += 1;
                    tracing::warn!("Pluto guide chunk failed: {e}");
                }
            }
        }
        (bodies, failed)
    }
}

/// Fetch everything from Pluto and save it. Channels are required; categories and guide fall back to what is on
/// disk (their failure is counted, never fatal). Every outcome lands in `stats`.
pub fn refresh(cache: &DiskCache, stats: &Stats, now: i64) -> Result<(Session, LiveSnapshot)> {
    let session = start_session_retry(now)?;
    let body = match http_get(&format!("{}/v2/guide/channels?limit=1000&sort=number%3Aasc", session.channels_base), Some(&session.token)) {
        Ok(b) => b,
        Err(e) => {
            stats.note_refresh_failed(Kind::Channels, &format!("{e:#}"));
            return Err(e);
        }
    };
    let channels = parse_channels(&body);
    if channels.is_empty() {
        stats.note_refresh_failed(Kind::Channels, "no channels returned");
        bail!("Pluto returned no channels (it may not be available in your region)");
    }
    let _ = cache.store(Kind::Channels, &body, now);
    stats.note_refreshed(Kind::Channels);

    let categories = match http_get(&format!("{}/v2/guide/categories", session.channels_base), Some(&session.token)) {
        Ok(b) => {
            let cats = parse_categories(&b);
            if !cats.is_empty() {
                let _ = cache.store(Kind::Categories, &b, now);
            }
            stats.note_refreshed(Kind::Categories);
            cats
        }
        Err(e) => {
            stats.note_refresh_failed(Kind::Categories, &format!("{e:#}"));
            cache.load(Kind::Categories, now).map(|c| parse_categories(&c.body)).unwrap_or_default()
        }
    };

    let ids: Vec<String> = channels.iter().filter(|c| c.stitched).map(|c| c.id.clone()).collect();
    let (bodies, failed) = session.guide_bodies(&ids, Utc::now(), 240);
    let guide = if !bodies.is_empty() {
        if let Ok(json) = serde_json::to_string(&bodies) {
            let _ = cache.store(Kind::Guide, &json, now);
        }
        if failed > 0 {
            stats.note_refresh_failed(Kind::Guide, &format!("{failed} guide request(s) failed"));
        } else {
            stats.note_refreshed(Kind::Guide);
        }
        guide_from_bodies(&bodies)
    } else {
        stats.note_refresh_failed(Kind::Guide, "guide unreachable");
        cache.load(Kind::Guide, now).and_then(|c| serde_json::from_str::<Vec<String>>(&c.body).ok()).map(|b| guide_from_bodies(&b)).unwrap_or_default()
    };
    Ok((session, LiveSnapshot { channels, categories, guide }))
}

/// Session boot with a short retry: Pluto's boot endpoint fails now and then and a second try usually works.
pub fn start_session_retry(now: i64) -> Result<Session> {
    let mut last = None;
    for attempt in 0..3u64 {
        match start_session(now) {
            Ok(s) => return Ok(s),
            Err(e) => {
                tracing::warn!("Pluto session start failed (attempt {}): {e}", attempt + 1);
                last = Some(e);
                if attempt < 2 {
                    std::thread::sleep(Duration::from_millis(700 * (attempt + 1)));
                }
            }
        }
    }
    Err(last.unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOT_JSON: &str = r#"{"sessionToken":"TOK.EN.SECRET","refreshInSec":28800,
      "servers":{"stitcher":"https://stitch.example","channels":"https://chan.example","api":"https://api.example"},
      "stitcherParams":"appName=web&clientID=abc&serverSideAds=false&sid=s1&deviceLat=1.0&deviceLon=2.0",
      "session":{"clientIP":"203.0.113.9","city":"Nowhere","postalCode":"00000"}}"#;

    const CHANNELS: &str = r#"{"data":[
      {"id":"c2","name":"Movies 24/7","number":12,"slug":"movies","summary":"All films","categoryIDs":["cat-m"],"isStitched":true,"featured":true,
       "images":[{"type":"colorLogoPNG","url":"http://images.pluto.tv/c2/logo.png"},{"type":"hero","url":"http://x/h.jpg"}]},
      {"id":"c1","name":"News Now","number":3,"slug":"news","summary":"Headlines","categoryIDs":["cat-n","cat-m"],"isStitched":true,
       "images":[{"type":"solidLogoPNG","url":"https://images.pluto.tv/c1/solid.png"}]},
      {"id":"c3","name":"VOD only","number":99,"categoryIDs":[],"isStitched":false},
      {"id":"c4","name":"","number":5,"isStitched":true},
      {"name":"no id","number":6},
      {"id":"c5","name":"Unnumbered","categoryIDs":["cat-m"],"isStitched":true}
    ]}"#;

    #[test]
    fn disk_snapshot_round_trips_channels_and_guide_and_an_unparseable_channel_cache_is_not_served() {
        // Merged from `disk_snapshot_round_trips_channels_and_guide` and `an_unparseable_channel_cache_is_not_served`; each runs in its own closure.
        (|| {
        let dir = std::env::temp_dir().join(format!("nv-pluto-snap-{}", std::process::id()));
        let cache = DiskCache::at(dir.clone());
        let stats = Stats::default();
        assert!(load_from_disk(&cache, &stats, 100).is_none(), "empty cache: a normal load is needed");
        cache.store(Kind::Channels, CHANNELS, 100).unwrap();
        let snap = load_from_disk(&cache, &stats, 160).unwrap();
        assert!(snap.channels.iter().any(|c| c.id == "c1") && snap.categories.is_empty() && snap.guide.is_empty());
        let r = stats.report(0);
        assert_eq!(r.hits, 1, "channels served from disk");
        assert!(r.misses >= 2, "categories and guide were absent");
        let _ = std::fs::remove_dir_all(dir);
    })();
        (|| {
        let dir = std::env::temp_dir().join(format!("nv-pluto-snap2-{}", std::process::id()));
        let cache = DiskCache::at(dir.clone());
        cache.store(Kind::Channels, "{\"data\":[]}", 1).unwrap();
        assert!(load_from_disk(&cache, &Stats::default(), 2).is_none());
        let _ = std::fs::remove_dir_all(dir);
    })();
    }

    #[test]
    fn boot_gives_a_session_with_ads_forced_on_and_secrets_hidden_and_ads_guard_handles_missing_and_false() {
        // Merged from `boot_gives_a_session_with_ads_forced_on_and_secrets_hidden` and `ads_guard_handles_missing_and_false`; each runs in its own closure.
        (|| {
        let s = parse_boot(BOOT_JSON, 1000).unwrap();
        assert!(s.params.contains("serverSideAds=true") && !s.params.contains("serverSideAds=false"), "ads must stay on: {}", s.params);
        assert_eq!(s.refresh_in_secs, 28800);
        let dbg = format!("{s:?}");
        for secret in ["TOK.EN.SECRET", "deviceLat", "203.0.113.9", "clientID", "abc"] {
            assert!(!dbg.contains(secret), "Debug must not leak {secret}: {dbg}");
        }
        assert!(parse_boot("{}", 0).is_err() && parse_boot("not json", 0).is_err());
        assert!(parse_boot(r#"{"sessionToken":"t"}"#, 0).is_err(), "no server list");
    })();
        (|| {
        assert_eq!(ensure_ads_enabled("a=1&serverSideAds=false&b=2"), "a=1&serverSideAds=true&b=2");
        assert_eq!(ensure_ads_enabled("a=1"), "a=1&serverSideAds=true");
        assert_eq!(ensure_ads_enabled("serverSideAds=true"), "serverSideAds=true");
        assert_eq!(ensure_ads_enabled(""), "serverSideAds=true");
    })();
    }

    #[test]
    fn stream_url_is_hls_with_the_session_and_jwt_and_session_freshness_leaves_a_margin() {
        // Merged from `stream_url_is_hls_with_the_session_and_jwt` and `session_freshness_leaves_a_margin`; each runs in its own closure.
        (|| {
        let s = parse_boot(BOOT_JSON, 0).unwrap();
        let u = s.stream_url("c1");
        assert!(u.starts_with("https://stitch.example/v2/stitch/hls/channel/c1/master.m3u8?appName=web"), "{u}");
        assert!(u.contains("serverSideAds=true") && u.ends_with("&jwt=TOK.EN.SECRET&masterJWTPassthrough=true"), "{u}");
    })();
        (|| {
        let s = parse_boot(BOOT_JSON, 0).unwrap();
        let u = s.vod_stream_url("/stitch/hls/episode/e1/master.m3u8");
        assert!(u.starts_with("https://stitch.example/v2/stitch/hls/episode/e1/master.m3u8?appName=web"), "on-demand goes through the v2 stitcher: {u}");
        assert!(u.ends_with("&jwt=TOK.EN.SECRET&masterJWTPassthrough=true"), "{u}");
        assert!(s.vod_stream_url("/v2/stitch/hls/episode/e1/master.m3u8").contains("/v2/stitch/") && !s.vod_stream_url("/v2/x").contains("/v2/v2/"), "never doubled");
    })();
        (|| {
        let s = parse_boot(BOOT_JSON, 1000).unwrap();
        assert!(s.is_fresh(1000 + 28800 - 301));
        assert!(!s.is_fresh(1000 + 28800 - 299), "refresh 5 minutes early");
        let short = parse_boot(r#"{"sessionToken":"t","servers":{"stitcher":"s","channels":"c"},"refreshInSec":0}"#, 0).unwrap();
        assert_eq!(short.refresh_in_secs, 3600, "bad refresh value falls back to an hour");
    })();
    }

    #[test]
    fn channels_are_parsed_sorted_and_logos_use_https_and_filter_by_text_number_and_category_and_hides_unplayable() {
        // Merged from `channels_are_parsed_sorted_and_logos_use_https` and `filter_by_text_number_and_category_and_hides_unplayable`; each runs in its own closure.
        (|| {
        let ch = parse_channels(CHANNELS);
        assert_eq!(ch.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["News Now", "Movies 24/7", "VOD only", "Unnumbered"], "numbered first, ascending; nameless/idless dropped");
        let movies = &ch[1];
        assert_eq!(movies.logo_url.as_deref(), Some("https://images.pluto.tv/c2/logo.png"), "http upgraded");
        assert!(movies.featured && movies.stitched);
        assert_eq!(ch[0].logo_url.as_deref(), Some("https://images.pluto.tv/c1/solid.png"), "falls back to the solid logo");
        assert!(parse_channels("junk").is_empty());
    })();
        (|| {
        let ch = parse_channels(CHANNELS);
        assert_eq!(filter(&ch, "", None).len(), 3, "the non-stitched channel is hidden");
        assert_eq!(filter(&ch, "news", None)[0].id, "c1");
        assert_eq!(filter(&ch, "all films", None)[0].id, "c2", "matches the summary");
        assert_eq!(filter(&ch, "12", None)[0].id, "c2", "matches the channel number");
        assert_eq!(filter(&ch, "", Some("cat-m")).len(), 3);
        assert_eq!(filter(&ch, "", Some("cat-n")).len(), 1);
        assert!(filter(&ch, "zzz", None).is_empty());
    })();
    }

    #[test]
    fn categories_parse() {
        let c = parse_categories(r#"{"data":[{"id":"a","name":"Movies"},{"id":"b"},{"name":"x"}]}"#);
        assert_eq!(c, vec![Category { id: "a".into(), name: "Movies".into() }]);
    }

    const TIMELINES: &str = r#"{"data":[{"channelId":"c1","channelSlug":"news","timelines":[
      {"start":"2026-11-28T12:30:00.000Z","stop":"2026-11-28T15:00:00.000Z","title":"Pretty Woman","episode":{"name":"Pretty Woman","description":"A film.","rating":"R","genre":"Romance","thumbnail":{"path":"http://t/1.jpg"}}},
      {"start":"2026-11-28T15:00:00.000Z","stop":"2026-11-28T17:00:00.000Z","title":"","episode":{"name":"From the episode name"}},
      {"start":"bad","stop":"2026-11-28T17:00:00.000Z","title":"dropped"}]},
      {"channelSlug":"no id","timelines":[]}]}"#;

    #[test]
    fn timelines_parse_and_drop_bad_entries_and_now_and_next_and_progress() {
        // Merged from `timelines_parse_and_drop_bad_entries` and `now_and_next_and_progress`; each runs in its own closure.
        (|| {
        let g = parse_timelines(TIMELINES);
        assert_eq!(g.len(), 1);
        let p = &g["c1"];
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].title.as_str(), p[0].rating.as_deref(), p[0].genre.as_deref()), ("Pretty Woman", Some("R"), Some("Romance")));
        assert_eq!(p[0].thumbnail.as_deref(), Some("https://t/1.jpg"));
        assert_eq!(p[1].title, "From the episode name", "empty title falls back to the episode name");
        assert_eq!(p[0].stop - p[0].start, 9000);
        assert!(parse_timelines("junk").is_empty());
    })();
        (|| {
        let p = &parse_timelines(TIMELINES)["c1"];
        let t0 = p[0].start;
        let (now, next) = now_next(p, t0 + 4500);
        assert_eq!(now.unwrap().title, "Pretty Woman");
        assert_eq!(next.unwrap().title, "From the episode name");
        assert!((now.unwrap().progress(t0 + 4500) - 0.5).abs() < 1e-6);
        assert_eq!(now.unwrap().remaining_secs(t0 + 4500), 4500);
        assert_eq!(now_next(p, t0 - 100), (None, Some(&p[0])), "before the first program: next only");
        assert_eq!(now_next(p, p[1].stop + 5), (None, None), "guide ran out");
        assert_eq!(now_next(&[], 0), (None, None));
        assert_eq!(now.unwrap().progress(t0 - 9999), 0.0);
    })();
    }

    #[test]
    fn ids_never_collide_with_server_or_youtube_ids() {
        assert_eq!(channel_id(&item_id("abc")), Some("abc"));
        assert_eq!(channel_id("yt:abc"), None);
        assert_eq!(channel_id("fb16385248ad140d89c0853fcd73385b"), None);
    }
}
