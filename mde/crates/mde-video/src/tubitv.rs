//! Tubi live channels for the Live TV guide. Tubi publishes its live channels as a free, DRM-free HLS service on its own
//! live-manifest host; a community scraper (BuddyChewChew/tubi-scraper) turns the lineup into a public playlist and an XMLTV
//! guide that are regenerated every day:
//!
//! * `tubi_playlist.m3u`: one `#EXTINF` per channel (`tvg-id`, `tvg-logo`, `group-title`, the name after the comma) and, on the
//!   next line, the channel's own `https://live-manifest.production-public.tubi.io/live/<uuid>/playlist.m3u8` address.
//! * `tubi_epg.xml`: XMLTV `<programme start stop channel>` rows keyed by the same `tvg-id`.
//!
//! This reads those two files (no Tubi account, no private API) and maps the channels onto the guide's own types with ids
//! prefixed `tubi:`. The stream address is kept in `Channel::slug`. Both files are cached on disk and refreshed in the
//! background.

use crate::fastchannels::Snapshot;
use crate::pluto::{Channel, Program};
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;

pub const PLAYLIST_URL: &str = "https://raw.githubusercontent.com/BuddyChewChew/tubi-scraper/refs/heads/main/tubi_playlist.m3u";
pub const EPG_URL: &str = "https://raw.githubusercontent.com/BuddyChewChew/tubi-scraper/refs/heads/main/tubi_epg.xml";
pub const ID_PREFIX: &str = "tubi:";
/// The tag shown beside a channel.
pub const TAG: &str = "Tubi";
/// Tubi channels have no numbers of their own: they are numbered from here in alphabetical order.
pub const FIRST_NUMBER: u32 = 6000;
pub const FRESH_SECS: i64 = 3600;

pub fn is_tubi(channel_id: &str) -> bool {
    channel_id.starts_with(ID_PREFIX)
}

/// The value of `name="..."` inside an `#EXTINF` line.
fn attr<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let at = line.find(&key)? + key.len();
    let rest = &line[at..];
    Some(&rest[..rest.find('"')?])
}

/// One channel of the playlist: `(tvg-id, name, logo, stream address)`.
pub fn parse_m3u(text: &str) -> Vec<(String, String, Option<String>, String)> {
    let mut out = Vec::new();
    let mut pending: Option<(String, String, Option<String>)> = None;
    for line in text.lines().map(str::trim) {
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            let id = attr(info, "tvg-id").unwrap_or("").to_string();
            let logo = attr(info, "tvg-logo").filter(|l| l.starts_with("http")).map(str::to_string);
            // The name is what follows the last comma that is outside the attribute quotes.
            let name = info.rsplit_once("\",").map(|(_, n)| n).or_else(|| info.rsplit_once(',').map(|(_, n)| n)).unwrap_or("").trim().to_string();
            pending = (!id.is_empty() && !name.is_empty()).then_some((id, name, logo));
        } else if line.starts_with("http") {
            if let Some((id, name, logo)) = pending.take() {
                out.push((id, name, logo, line.to_string()));
            }
        }
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&amp;", "&")
}

/// XMLTV time ("20261205120000 +0000") as unix seconds.
fn xmltv_time(s: &str) -> Option<i64> {
    let s = s.trim();
    let with_zone = if s.contains(' ') { s.to_string() } else { format!("{s} +0000") };
    chrono::DateTime::parse_from_str(&with_zone, "%Y%m%d%H%M%S %z").ok().map(|d| d.timestamp())
}

/// The programmes of an XMLTV file by channel id. Reads `<programme start= stop= channel=>` with its `<title>` and `<desc>`.
pub fn parse_epg(xml: &str) -> HashMap<String, Vec<Program>> {
    let mut out: HashMap<String, Vec<Program>> = HashMap::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<programme ") {
        rest = &rest[i..];
        let Some(head_end) = rest.find('>') else { break };
        let head = &rest[..head_end];
        let body_end = rest.find("</programme>").unwrap_or(rest.len());
        let body = &rest[head_end..body_end];
        let tag = |t: &str| -> Option<String> {
            let open = body.find(&format!("<{t}"))?;
            let from = open + body[open..].find('>')? + 1;
            let to = from + body[from..].find(&format!("</{t}>"))?;
            Some(unescape(body[from..to].trim()))
        };
        if let (Some(chan), Some(start), Some(stop), Some(title)) = (attr(head, "channel"), attr(head, "start").and_then(xmltv_time), attr(head, "stop").and_then(xmltv_time), tag("title")) {
            if stop > start {
                out.entry(chan.to_string()).or_default().push(Program { title, description: tag("desc").unwrap_or_default(), start, stop, ..Default::default() });
            }
        }
        rest = &rest[body_end.min(rest.len())..];
        if rest.len() <= "</programme>".len() {
            break;
        }
        rest = &rest["</programme>".len()..];
    }
    for list in out.values_mut() {
        list.sort_by_key(|p| p.start);
    }
    out
}

/// Channels and programmes into guide data. Channels come out in alphabetical order, numbered from [`FIRST_NUMBER`].
pub fn build(playlist: &str, epg: &str) -> Snapshot {
    let mut rows = parse_m3u(playlist);
    rows.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then_with(|| a.0.cmp(&b.0)));
    let programmes = parse_epg(epg);
    let mut snap = Snapshot::default();
    for (i, (raw_id, name, logo, url)) in rows.into_iter().enumerate() {
        let id = format!("{ID_PREFIX}{raw_id}");
        snap.channels.push(Channel { id: id.clone(), name, number: FIRST_NUMBER + i as u32, slug: url, summary: String::new(), category_ids: vec![], logo_url: logo, featured: false, stitched: true });
        snap.guide.insert(id, programmes.get(&raw_id).cloned().unwrap_or_default());
    }
    snap
}

fn dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video")
}

/// The cached lineup, however old, or `None` when it was never fetched. Never touches the network.
pub fn load_cached() -> Option<Snapshot> {
    let playlist = std::fs::read_to_string(dir().join("tubi.m3u")).ok()?;
    let epg = std::fs::read_to_string(dir().join("tubi-epg.xml")).unwrap_or_default();
    let snap = build(&playlist, &epg);
    (!snap.channels.is_empty()).then_some(snap)
}

pub fn is_fresh() -> bool {
    std::fs::metadata(dir().join("tubi.m3u")).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| (e.as_secs() as i64) < FRESH_SECS)
}

fn get(http: &ureq::Agent, url: &str, limit: u64) -> Result<String> {
    let mut text = String::new();
    http.get(url).call().with_context(|| format!("download {url}"))?.into_reader().take(limit).read_to_string(&mut text)?;
    Ok(text)
}

/// Download both files (blocking), keep them on disk, and return the lineup. A failure leaves the old cache alone.
pub fn refresh() -> Result<Snapshot> {
    let http = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(60)).user_agent("MDELeanback/2026 (Live TV guide)").build();
    let playlist = get(&http, PLAYLIST_URL, 5_000_000)?;
    let epg = get(&http, EPG_URL, 30_000_000).unwrap_or_default();
    let snap = build(&playlist, &epg);
    anyhow::ensure!(!snap.channels.is_empty(), "the Tubi playlist had no channels");
    let d = dir();
    let _ = std::fs::create_dir_all(&d);
    for (name, body) in [("tubi.m3u", &playlist), ("tubi-epg.xml", &epg)] {
        if body.is_empty() {
            continue;
        }
        let tmp = d.join(format!("{name}.tmp"));
        if std::fs::write(&tmp, body).is_ok() {
            let _ = std::fs::rename(&tmp, d.join(name));
        }
    }
    Ok(snap)
}

#[cfg(test)]
mod tests {
    use super::*;

    const M3U: &str = "#EXTM3U url-tvg=\"https://x/epg.xml\"\n# Generated 2026-12-05\n\
#EXTINF:-1 tvg-id=\"687450\" tvg-logo=\"https://canvas/a.png\" group-title=\"Fast Tubi\",25 News KXXV / KRHD\nhttps://live-manifest.production-public.tubi.io/live/aaa/playlist.m3u8\n\
#EXTINF:-1 tvg-id=\"400000096\" tvg-logo=\"https://canvas/b.png\" group-title=\"Fast Tubi\",A&E Crime 360\nhttps://live-manifest.production-public.tubi.io/live/bbb/playlist.m3u8\n\
#EXTINF:-1 tvg-id=\"1\" tvg-logo=\"\" group-title=\"Fast Tubi\",\nhttps://x/no-name.m3u8\n";

    const EPG: &str = "<?xml version='1.0'?><tv><channel id=\"687450\"><display-name>x</display-name></channel>\
<programme start=\"20261205120000 +0000\" stop=\"20261205130000 +0000\" channel=\"687450\"><title lang=\"en\">Midday &amp; News</title><desc>All the news.</desc></programme>\
<programme start=\"20261205130000 +0000\" stop=\"20261205140000 +0000\" channel=\"687450\"><title>Afternoon</title></programme>\
<programme start=\"20261205120000 +0000\" stop=\"20261205120000 +0000\" channel=\"400000096\"><title>Zero length</title></programme>\
<programme start=\"20261205150000 -0500\" stop=\"20261205160000 -0500\" channel=\"400000096\"><title>Crime</title></programme></tv>";

    #[test]
    fn the_playlist_gives_each_channel_its_name_logo_and_own_stream_address() {
        let rows = parse_m3u(M3U);
        assert_eq!(rows.len(), 2, "a channel with no name is dropped");
        assert_eq!(rows[0], ("687450".into(), "25 News KXXV / KRHD".into(), Some("https://canvas/a.png".into()), "https://live-manifest.production-public.tubi.io/live/aaa/playlist.m3u8".into()));
        assert_eq!(rows[1].1, "A&E Crime 360");
    }

    #[test]
    fn the_guide_file_gives_programmes_by_channel_with_times_zones_and_escapes_handled() {
        let g = parse_epg(EPG);
        let news = &g["687450"];
        assert_eq!((news[0].title.as_str(), news[0].description.as_str(), news[0].stop - news[0].start), ("Midday & News", "All the news.", 3600));
        assert_eq!(news.len(), 2);
        assert_eq!(g["400000096"].len(), 1, "a zero-length row is dropped");
        assert_eq!(g["400000096"][0].start, 1796500800, "15:00 at -05:00 is 20:00 UTC"); 
    }

    #[test]
    fn channels_are_numbered_alphabetically_from_6000_and_keep_the_stream_in_the_slug() {
        let s = build(M3U, EPG);
        assert_eq!(s.channels.iter().map(|c| (c.number, c.name.as_str())).collect::<Vec<_>>(), [(6000, "25 News KXXV / KRHD"), (6001, "A&E Crime 360")]);
        assert_eq!(s.channels[0].id, "tubi:687450");
        assert!(s.channels[0].slug.contains("live-manifest") && s.channels[0].stitched);
        assert_eq!(s.guide["tubi:687450"].len(), 2);
        assert!(is_tubi(&s.channels[0].id));
    }
}
