//! Samsung TV Plus channels for the Live TV guide, found the way SlyGuy's Kodi add-on finds them (slyguy.samsung.tv.plus):
//!
//! * A community-maintained feed lists every channel per country: `https://i.mjh.nz/SamsungTVPlus/.channels.json.gz` (gzip JSON:
//!   `slug`, `headers`, and `regions -> {code -> {name, channels -> {id -> {chno, name, group, logo, description, programs,
//!   license_url?}}}}`; `programs` is `[[start_unix, title], ...]`, each one ending where the next starts).
//! * A channel plays as live HLS from `https://jmp2.uk/{slug}` with the slug template filled in (`stvp-{id}`); that address
//!   redirects to the stream. Channels that need DRM (`license_url`) are skipped: the license server refuses them.
//!
//! The channels are mapped onto the same [`pluto::Channel`] and [`pluto::Program`] types the guide already shows, with ids
//! prefixed `samsung:` so the two lineups can share one guide and still be told apart (and tagged "Pluto" / "Samsung").
//! The feed is cached on disk and refreshed in the background.

use crate::pluto::{Category, Channel, Program};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Mutex;

pub const DATA_URL: &str = "https://i.mjh.nz/SamsungTVPlus/.channels.json.gz";
pub const PLAYBACK_URL: &str = "https://jmp2.uk/{slug}";
/// Channel ids in the shared guide start with this.
pub const ID_PREFIX: &str = "samsung:";
/// The tag shown beside a channel.
pub const TAG: &str = "Samsung";
/// The country shown. (The feed has United States, Canada, United Kingdom and more.)
pub const DEFAULT_REGION: &str = "us";
/// How long a downloaded feed is trusted before refreshing (the programme list moves on every hour).
pub const FRESH_SECS: i64 = 3600;

static SLUG: Mutex<String> = Mutex::new(String::new());

pub fn is_samsung(channel_id: &str) -> bool {
    channel_id.starts_with(ID_PREFIX)
}

#[derive(Debug, Deserialize)]
struct Feed {
    #[serde(default)]
    slug: String,
    regions: HashMap<String, Region>,
}

#[derive(Debug, Deserialize)]
struct Region {
    #[serde(default)]
    channels: HashMap<String, Ch>,
}

#[derive(Debug, Deserialize)]
struct Ch {
    #[serde(default)]
    chno: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    group: String,
    #[serde(default)]
    logo: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    programs: Vec<(i64, String)>,
    #[serde(default)]
    license_url: Option<String>,
}

pub use crate::fastchannels::{merge_into, Snapshot};

fn category_id(group: &str) -> String {
    format!("{ID_PREFIX}cat:{group}")
}

/// Turn the feed's JSON for one `region` into guide data. DRM channels are dropped; channels come out in channel-number order.
pub fn parse(json: &[u8], region: &str) -> Result<Snapshot> {
    let feed: Feed = serde_json::from_slice(json).context("read the Samsung TV Plus feed")?;
    if !feed.slug.is_empty() {
        if let Ok(mut s) = SLUG.lock() {
            *s = feed.slug.clone();
        }
    }
    let region = feed.regions.get(region).with_context(|| format!("no Samsung TV Plus region {region}"))?;
    let mut rows: Vec<(&String, &Ch)> = region.channels.iter().filter(|(_, c)| c.license_url.as_deref().map_or(true, str::is_empty)).collect();
    rows.sort_by_key(|(id, c)| (c.chno, (*id).clone()));
    let mut snap = Snapshot::default();
    let mut seen = std::collections::HashSet::new();
    for (raw_id, c) in rows {
        let id = format!("{ID_PREFIX}{raw_id}");
        if seen.insert(c.group.clone()) {
            snap.categories.push(Category { id: category_id(&c.group), name: c.group.clone() });
        }
        snap.channels.push(Channel {
            id: id.clone(),
            name: c.name.clone(),
            number: c.chno,
            slug: String::new(),
            summary: c.description.clone().unwrap_or_default(),
            category_ids: vec![category_id(&c.group)],
            logo_url: c.logo.clone().filter(|l| l.starts_with("http")),
            featured: false,
            stitched: true,
        });
        // Each programme ends where the next one starts; the last is given an hour.
        let mut list = Vec::with_capacity(c.programs.len());
        for (i, (start, title)) in c.programs.iter().enumerate() {
            let stop = c.programs.get(i + 1).map(|n| n.0).unwrap_or(start + 3600);
            if stop > *start {
                list.push(Program { title: title.clone(), start: *start, stop, ..Default::default() });
            }
        }
        snap.guide.insert(id, list);
    }
    Ok(snap)
}

/// The address a channel plays from.
pub fn stream_url(channel_id: &str) -> String {
    let raw = channel_id.strip_prefix(ID_PREFIX).unwrap_or(channel_id);
    let template = SLUG.lock().ok().map(|s| s.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "stvp-{id}".to_string());
    PLAYBACK_URL.replace("{slug}", &template.replace("{id}", raw))
}

fn cache_path() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("samsung-tvplus.json")
}

fn gunzip(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(bytes).read_to_end(&mut out).context("unzip the Samsung TV Plus feed")?;
    Ok(out)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The cached lineup, however old, or `None` when there is none yet. Never touches the network.
pub fn load_cached(region: &str) -> Option<Snapshot> {
    let json = std::fs::read(cache_path()).ok()?;
    parse(&json, region).ok()
}

/// True when the cache exists and is younger than [`FRESH_SECS`].
pub fn is_fresh() -> bool {
    std::fs::metadata(cache_path()).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| (e.as_secs() as i64) < FRESH_SECS)
}

/// Download the feed (blocking), keep it on disk, and return the lineup. On a network error the old cache is left alone.
pub fn refresh(region: &str) -> Result<Snapshot> {
    let resp = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent("MDELeanback/2026 (Live TV guide)")
        .build()
        .get(DATA_URL)
        .call()
        .context("download the Samsung TV Plus feed")?;
    let mut gz = Vec::new();
    resp.into_reader().take(20_000_000).read_to_end(&mut gz)?;
    let json = gunzip(&gz)?;
    let snap = parse(&json, region)?;
    let path = cache_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, &json).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
    let _ = now();
    Ok(snap)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = r#"{
      "slug": "stvp-{id}", "headers": {"user-agent": "okhttp/4.12.0"},
      "regions": {
        "us": {"name": "United States", "channels": {
          "USB": {"chno": 1110, "name": "B News", "group": "News & Opinion", "logo": "https://x/b.png", "description": "News all day",
                  "programs": [[1000, "Morning"], [4600, "Noon"], [9000, "Evening"]]},
          "USA": {"chno": 1003, "name": "A Movies", "group": "Movies", "logo": "https://x/a.png", "programs": [[1000, "Film"]]},
          "USD": {"chno": 1200, "name": "Locked", "group": "Movies", "logo": "https://x/d.png", "license_url": "https://drm/x", "programs": []}
        }},
        "ca": {"name": "Canada", "channels": {"CAA": {"chno": 5, "name": "Maple", "group": "Kids", "logo": "https://x/m.png", "programs": []}}}
      }}"#;

    #[test]
    fn the_feed_becomes_guide_channels_in_number_order_without_drm_channels() {
        let s = parse(FEED.as_bytes(), "us").unwrap();
        let names: Vec<&str> = s.channels.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["A Movies", "B News"], "sorted by number, the DRM channel is dropped");
        assert_eq!(s.channels[0].id, "samsung:USA");
        assert!(is_samsung(&s.channels[0].id) && !is_samsung("5f4c"));
        assert_eq!((s.channels[1].number, s.channels[1].summary.as_str(), s.channels[1].stitched), (1110, "News all day", true));
        assert_eq!(s.categories.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Movies", "News & Opinion"]);
        assert!(parse(FEED.as_bytes(), "xx").is_err(), "an unknown region says so");
    }

    #[test]
    fn each_programme_ends_where_the_next_starts_and_the_last_gets_an_hour() {
        let s = parse(FEED.as_bytes(), "us").unwrap();
        let p = &s.guide["samsung:USB"];
        assert_eq!(p.iter().map(|p| (p.start, p.stop, p.title.as_str())).collect::<Vec<_>>(), [(1000, 4600, "Morning"), (4600, 9000, "Noon"), (9000, 12600, "Evening")]);
    }

    #[test]
    fn a_channel_plays_from_the_redirect_with_the_feeds_slug() {
        parse(FEED.as_bytes(), "us").unwrap();
        assert_eq!(stream_url("samsung:USBA370000104"), "https://jmp2.uk/stvp-USBA370000104");
        assert_eq!(stream_url("USBA370000104"), "https://jmp2.uk/stvp-USBA370000104");
    }

    #[test]
    fn merging_shares_same_named_categories_and_never_reuses_a_channel_number() {
        let sam = parse(FEED.as_bytes(), "us").unwrap();
        let mut channels = vec![Channel { id: "p1".into(), name: "Pluto Movies".into(), number: 1003, category_ids: vec!["pm".into()], stitched: true, ..Default::default() }];
        let mut cats = vec![Category { id: "pm".into(), name: "Movies".into() }];
        let mut guide = HashMap::new();
        merge_into(&mut channels, &mut cats, &mut guide, sam);
        assert_eq!(channels.len(), 3);
        let a = channels.iter().find(|c| c.id == "samsung:USA").unwrap();
        assert_eq!(a.number, 1004, "1003 was taken by a Pluto channel");
        assert_eq!(a.category_ids, ["pm"], "Samsung's 'Movies' is Pluto's 'Movies'");
        assert_eq!(cats.iter().filter(|c| c.name == "Movies").count(), 1);
        assert!(cats.iter().any(|c| c.name == "News & Opinion"));
        assert!(guide.contains_key("samsung:USB"));
    }

    #[test]
    fn gunzip_reads_the_feeds_wrapper() {
        use std::io::Write;
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(FEED.as_bytes()).unwrap();
        let back = gunzip(&e.finish().unwrap()).unwrap();
        assert_eq!(back, FEED.as_bytes());
    }
}
