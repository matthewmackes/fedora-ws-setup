//! The subscriptions feed, built from a LOCAL list of channels through each channel's public RSS
//! feed. No account and no cookies are involved here: the list was imported once (see `ytaccount`).

use crate::model::{Item, ItemKind};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Newest videos each channel's feed offers is about 15; the merged feed keeps this many.
pub const FEED_LIMIT: usize = 60;
/// The TV keeps every channel's newest videos (a channel's feed offers about 15), not a short list of the newest overall.
pub const DEFAULT_PER_CHANNEL: usize = 15;
/// And nothing older than this (days); 0 means no age limit.
pub const DEFAULT_MAX_AGE_DAYS: u32 = 90;
/// A cached feed younger than this is shown as-is.
pub const MAX_AGE_SECS: i64 = 30 * 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub video_id: String,
    pub title: String,
    pub channel: String,
    pub channel_id: String,
    /// Unix seconds.
    pub published: i64,
    pub views: Option<u64>,
    /// A YouTube Short (its link says `/shorts/`): the TV hides these.
    #[serde(default)]
    pub short: bool,
    /// The channel is live right now (probed on refresh): the TV shows these in a LIVE row.
    #[serde(default)]
    pub live: bool,
}

pub fn rss_url(channel_id: &str) -> String {
    format!("https://www.youtube.com/feeds/videos.xml?channel_id={}", urlencoding::encode(channel_id))
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&amp;", "&")
}

/// Text of the first `<tag>…</tag>` in `s`.
fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let start = s.find(&open)? + open.len();
    let end = s[start..].find(&format!("</{name}>"))? + start;
    Some(&s[start..end])
}

/// A tag's attribute value, e.g. `<media:statistics views="12"/>` → "12".
fn attr<'a>(s: &'a str, element: &str, name: &str) -> Option<&'a str> {
    let start = s.find(&format!("<{element} "))?;
    let end = s[start..].find('>')? + start;
    let el = &s[start..end];
    let key = format!("{name}=\"");
    let v = el.find(&key)? + key.len();
    let close = el[v..].find('"')? + v;
    Some(&el[v..close])
}

fn parse_time(t: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(t.trim()).ok().map(|d| d.timestamp())
}

/// Parse one channel's Atom feed. Entries missing an id or a date are dropped.
pub fn parse_rss(xml: &str) -> Vec<Entry> {
    xml.split("<entry>")
        .skip(1)
        .filter_map(|e| {
            let e = e.split("</entry>").next()?;
            let video_id = tag(e, "yt:videoId")?.trim().to_string();
            if video_id.is_empty() {
                return None;
            }
            Some(Entry {
                video_id,
                title: unescape(tag(e, "title").unwrap_or("").trim()),
                channel: unescape(tag(e, "name").unwrap_or("").trim()),
                channel_id: tag(e, "yt:channelId").unwrap_or("").trim().to_string(),
                published: parse_time(tag(e, "published")?)?,
                views: attr(e, "media:statistics", "views").and_then(|v| v.parse().ok()),
                short: attr(e, "link", "href").is_some_and(|h| h.contains("/shorts/")),
                live: false,
            })
        })
        .collect()
}

/// What a live probe found for one channel (the watch id and the stream title).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveHit {
    pub video_id: String,
    pub title: String,
}

/// Parse a `/live` page body for a live hit (used by [`probe_channel_live`] and tests).
pub fn live_hit_from_html(html: &str) -> Option<LiveHit> {
    let live = html.contains("\"isLiveNow\":true") || html.contains("\"isLive\":true") || html.contains("liveStreamability");
    if !live {
        return None;
    }
    let video_id = html
        .find("\"videoDetails\":")
        .and_then(|i| {
            let slice = &html[i..i.saturating_add(800).min(html.len())];
            let key = "\"videoId\":\"";
            let v = slice.find(key)? + key.len();
            let end = slice[v..].find('"')? + v;
            Some(slice[v..end].to_string())
        })
        .or_else(|| {
            let key = "rel=\"canonical\" href=\"https://www.youtube.com/watch?v=";
            let v = html.find(key)? + key.len();
            let end = html[v..].find('"')? + v;
            Some(html[v..end].to_string())
        })
        .filter(|id| id.len() == 11)?;
    let title = html
        .find("\"videoDetails\":")
        .and_then(|i| {
            let slice = &html[i..i.saturating_add(1200).min(html.len())];
            let key = "\"title\":\"";
            let v = slice.find(key)? + key.len();
            let end = slice[v..].find('"')? + v;
            Some(unescape(&slice[v..end]))
        })
        .unwrap_or_else(|| "Live".into());
    Some(LiveHit { video_id, title })
}

/// Ask YouTube's public `/live` page whether `channel_id` is broadcasting. Pure HTML signals — no cookies.
pub fn probe_channel_live(channel_id: &str) -> Option<LiveHit> {
    if channel_id.is_empty() || !channel_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return None;
    }
    let url = format!("https://www.youtube.com/channel/{channel_id}/live?hl=en&gl=US");
    let html = ureq::get(&url)
        .set("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36")
        .set("Accept-Language", "en-US,en;q=0.9")
        .timeout(Duration::from_secs(6))
        .call()
        .ok()?
        .into_string()
        .ok()?;
    live_hit_from_html(&html)
}

/// Probe every channel (small worker pool) and mark or insert LIVE entries. Caps the work so a refresh stays usable.
pub fn apply_live_probes(mut entries: Vec<Entry>, channel_ids: &[String], channel_names: &std::collections::HashMap<String, String>) -> Vec<Entry> {
    use std::sync::{mpsc, Arc, Mutex};
    let mut ids: Vec<String> = channel_ids.iter().cloned().collect();
    ids.truncate(24);
    if ids.is_empty() {
        return entries;
    }
    let queue = Arc::new(Mutex::new(ids));
    let (tx, rx) = mpsc::channel();
    let workers: Vec<_> = (0..4.min(channel_ids.len().max(1)))
        .map(|_| {
            let (q, tx) = (queue.clone(), tx.clone());
            std::thread::spawn(move || loop {
                let next = q.lock().unwrap().pop();
                let Some(id) = next else { break };
                if let Some(hit) = probe_channel_live(&id) {
                    let _ = tx.send((id, hit));
                }
            })
        })
        .collect();
    drop(tx);
    let hits: Vec<(String, LiveHit)> = rx.iter().collect();
    for w in workers {
        let _ = w.join();
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    for (channel_id, hit) in hits {
        if let Some(e) = entries.iter_mut().find(|e| e.video_id == hit.video_id) {
            e.live = true;
            if e.title.is_empty() {
                e.title = hit.title;
            }
            continue;
        }
        let channel = channel_names.get(&channel_id).cloned().or_else(|| entries.iter().find(|e| e.channel_id == channel_id).map(|e| e.channel.clone())).unwrap_or_default();
        entries.insert(
            0,
            Entry {
                video_id: hit.video_id,
                title: hit.title,
                channel,
                channel_id,
                published: now,
                views: None,
                short: false,
                live: true,
            },
        );
    }
    entries
}

pub fn fetch_channel(channel_id: &str) -> Result<Vec<Entry>> {
    match ureq::get(&rss_url(channel_id)).set("Accept-Language", "en-US,en;q=0.9").timeout(Duration::from_secs(8)).call() {
        Ok(r) => Ok(parse_rss(&r.into_string()?)),
        Err(ureq::Error::Status(404, _)) => Ok(vec![]),
        Err(ureq::Error::Status(c, _)) => bail!("YouTube answered HTTP {c}"),
        Err(e) => bail!("could not reach YouTube ({})", e.kind()),
    }
}

/// Merge entries newest-first, one per video, capped.
pub fn merge(mut all: Vec<Entry>, limit: usize) -> Vec<Entry> {
    all.sort_by(|a, b| b.published.cmp(&a.published).then_with(|| a.video_id.cmp(&b.video_id)));
    let mut seen = HashSet::new();
    all.retain(|e| seen.insert(e.video_id.clone()));
    all.truncate(limit);
    all
}

/// Fetch every channel with a small worker pool. One failing channel never fails the feed.
pub fn build_feed(channel_ids: &[String], limit: usize) -> Vec<Entry> {
    use std::sync::{mpsc, Arc, Mutex};
    let queue = Arc::new(Mutex::new(channel_ids.to_vec()));
    let (tx, rx) = mpsc::channel();
    let workers: Vec<_> = (0..8.min(channel_ids.len().max(1)))
        .map(|_| {
            let (q, tx) = (queue.clone(), tx.clone());
            std::thread::spawn(move || loop {
                let next = q.lock().unwrap().pop();
                let Some(id) = next else { break };
                if let Ok(entries) = fetch_channel(&id) {
                    let _ = tx.send(entries);
                }
            })
        })
        .collect();
    drop(tx);
    let all: Vec<Entry> = rx.iter().flatten().collect();
    for w in workers {
        let _ = w.join();
    }
    merge(all, limit)
}

/// Keep at most `per_channel` newest videos of each channel, none older than `max_age_days` (0 = no limit) before `now`,
/// merged newest-first with one entry per video.
pub fn limit_per_channel(all: Vec<Entry>, per_channel: usize, max_age_days: u32, now: i64) -> Vec<Entry> {
    let mut all = merge(all, usize::MAX);
    if max_age_days > 0 {
        let oldest = now - i64::from(max_age_days) * 86_400;
        all.retain(|e| e.published >= oldest);
    }
    let mut count: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    all.retain(|e| {
        let n = count.entry(e.channel_id.clone()).or_insert(0);
        *n += 1;
        *n <= per_channel
    });
    all
}

/// Like [`build_feed`] but every channel keeps its own newest videos (see [`limit_per_channel`]).
pub fn build_feed_per_channel(channel_ids: &[String], per_channel: usize, max_age_days: u32, now: i64) -> Vec<Entry> {
    limit_per_channel(build_feed(channel_ids, usize::MAX), per_channel, max_age_days, now)
}

/// How deep a refresh keeps each channel / how old a video may be (Settings → Apps). Falls back to the defaults.
pub fn feed_depth_from_prefs() -> (usize, u32) {
    let (per, age) = leanback::keymap_file::config_dir()
        .map(|c| {
            let p = leanback::prefs::Prefs::load_from(&leanback::prefs::path(&c));
            let per = p.extra.get("yt_per_channel").and_then(|v| v.as_u64()).unwrap_or(DEFAULT_PER_CHANNEL as u64) as usize;
            let age = p.extra.get("yt_max_age_days").and_then(|v| v.as_u64()).unwrap_or(DEFAULT_MAX_AGE_DAYS as u64) as u32;
            (per.clamp(3, 15), age.clamp(7, 365))
        })
        .unwrap_or((DEFAULT_PER_CHANNEL, DEFAULT_MAX_AGE_DAYS));
    (per, age)
}

/// Fetch the feed for the imported channels and cache it, exactly as opening the YouTube tab does (public RSS only, no
/// cookies). Returns how many videos were cached. A result with no videos (offline, blocked) never replaces a good cache.
/// After the RSS merge, each channel's `/live` page is probed so a LIVE row can appear on the TV.
pub fn refresh_cache(account_path: &Path, cache: &Path, now: i64) -> Result<usize> {
    let account = crate::ytaccount::load(account_path);
    if account.channels.is_empty() {
        bail!("no channels are imported yet (run --import-takeout first)");
    }
    let (per, age) = feed_depth_from_prefs();
    let mut entries = build_feed_per_channel(&account.channel_ids(), per, age, now);
    if entries.is_empty() {
        bail!("YouTube returned no videos (offline?): the cached feed was left as it was");
    }
    let names: std::collections::HashMap<String, String> = account.channels.iter().map(|c| (c.id.clone(), c.name.clone())).collect();
    entries = apply_live_probes(entries, &account.channel_ids(), &names);
    // W1218: a few missing channel avatars each refresh (public channel page; no cookies).
    let _ = crate::ytavatar::ensure_many(&account.channel_ids(), 8);
    let n = entries.len();
    save_cache(cache, &Cached { fetched_at: now, entries })?;
    Ok(n)
}

pub fn to_items(entries: &[Entry], watched: &HashSet<String>) -> Vec<Item> {
    entries
        .iter()
        .map(|e| Item {
            id: crate::youtube::item_id(&e.video_id),
            backend_id: crate::youtube::BACKEND_ID.into(),
            kind: ItemKind::YouTube,
            title: e.title.clone(),
            overview: e.channel.clone(),
            series_name: Some(e.channel.clone()),
            has_primary: true,
            played: watched.contains(&e.video_id),
            added: e.published,
            ..Default::default()
        })
        .collect()
}

/// The video to play after `current` on the same channel: the newest unwatched one that is not `current` (Shorts never
/// count). `None` when the channel has nothing else unwatched, so playback ends instead of looping.
pub fn next_on_channel<'a>(entries: &'a [Entry], watched: &HashSet<String>, current_id: &str) -> Option<&'a Entry> {
    let channel = entries.iter().find(|e| e.video_id == current_id)?.channel_id.as_str();
    entries.iter().filter(|e| e.channel_id == channel && !e.short && e.video_id != current_id && !watched.contains(&e.video_id)).max_by_key(|e| e.published)
}

// ------------------------------------------------------------------- cache ---

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct Cached {
    pub fetched_at: i64,
    pub entries: Vec<Entry>,
}

pub fn cache_path() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("youtube-feed.json")
}

pub fn load_cache(path: &Path) -> Option<Cached> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

pub fn save_cache(path: &Path, c: &Cached) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string(c)?)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

pub fn is_fresh(c: &Cached, now: i64) -> bool {
    now - c.fetched_at < MAX_AGE_SECS && !c.entries.is_empty()
}

#[cfg(test)]
mod tests {
    #[test]
    fn refreshing_with_nothing_imported_is_refused_with_a_hint_and_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("nv-feed-refresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("feed.json");
        let err = refresh_cache(&dir.join("missing-account.json"), &cache, 1).unwrap_err().to_string();
        assert!(err.contains("--import-takeout"), "{err}");
        assert!(!cache.exists(), "no cache is written when there is nothing to fetch");
        let _ = std::fs::remove_dir_all(dir);
    }

    use super::*;

    const RSS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns:yt="http://www.youtube.com/xml/schemas/2015" xmlns:media="http://search.yahoo.com/mrss/" xmlns="http://www.w3.org/2005/Atom">
 <title>Blender</title>
 <entry>
  <id>yt:video:AAA</id>
  <yt:videoId>AAA</yt:videoId>
  <yt:channelId>UC123</yt:channelId>
  <title>Tom &amp; Jerry &quot;Remix&quot; &lt;4K&gt;</title>
  <link rel="alternate" href="https://www.youtube.com/watch?v=AAA"/>
  <author><name>Blender &amp; Co</name><uri>https://www.youtube.com/channel/UC123</uri></author>
  <published>2026-11-27T10:00:00+00:00</published>
  <updated>2026-11-27T11:00:00+00:00</updated>
  <media:group>
   <media:title>x</media:title>
   <media:thumbnail url="https://i.ytimg.com/vi/AAA/hqdefault.jpg" width="480" height="360"/>
   <media:community><media:starRating count="9" average="5.00" min="1" max="5"/><media:statistics views="12345"/></media:community>
  </media:group>
 </entry>
 <entry>
  <id>yt:video:BBB</id>
  <yt:videoId>BBB</yt:videoId>
  <yt:channelId>UC123</yt:channelId>
  <title>Older</title>
  <author><name>Blender &amp; Co</name></author>
  <published>2026-11-20T10:00:00+00:00</published>
 </entry>
 <entry><yt:videoId></yt:videoId><published>2026-11-20T10:00:00+00:00</published></entry>
 <entry><yt:videoId>CCC</yt:videoId><title>No date</title></entry>
</feed>"#;

    #[test]
    fn parses_entries_decodes_entities_and_drops_incomplete_ones_and_merge_sorts_newest_first_dedupes_and_caps() {
        // Merged from `parses_entries_decodes_entities_and_drops_incomplete_ones` and `merge_sorts_newest_first_dedupes_and_caps`; each runs in its own closure.
        (|| {
        let e = parse_rss(RSS);
        assert_eq!(e.len(), 2, "an empty id and a missing date are dropped");
        assert_eq!(e[0].video_id, "AAA");
        assert_eq!(e[0].title, "Tom & Jerry \"Remix\" <4K>");
        assert_eq!((e[0].channel.as_str(), e[0].channel_id.as_str()), ("Blender & Co", "UC123"));
        assert_eq!(e[0].views, Some(12345));
        assert_eq!(e[1].views, None, "views are optional");
        assert!(e[0].published > e[1].published);
        assert!(parse_rss("junk").is_empty() && parse_rss("").is_empty());
    })();
        (|| {
        let mk = |id: &str, t: i64| Entry { video_id: id.into(), title: id.into(), channel: "c".into(), channel_id: "u".into(), published: t, views: None, short: false, live: false };
        let m = merge(vec![mk("a", 10), mk("b", 30), mk("a", 10), mk("c", 20), mk("d", 5)], 3);
        assert_eq!(m.iter().map(|e| e.video_id.as_str()).collect::<Vec<_>>(), vec!["b", "c", "a"], "newest first, one per video, capped at 3");
        assert!(merge(vec![], 5).is_empty());
    })();
    }

    #[test]
    fn items_carry_channel_date_and_watched_state_and_urls_encode_the_channel_id() {
        // Merged from `items_carry_channel_date_and_watched_state` and `urls_encode_the_channel_id`; each runs in its own closure.
        (|| {
        let e = parse_rss(RSS);
        let watched: HashSet<String> = ["BBB".to_string()].into();
        let items = to_items(&e, &watched);
        assert_eq!((items[0].id.as_str(), items[0].kind, items[0].played, items[1].played), ("yt:AAA", ItemKind::YouTube, false, true));
        assert_eq!(items[0].overview, "Blender & Co");
        assert!(items[0].added > 1_700_000_000);
    })();
        (|| {
        assert_eq!(rss_url("UC123"), "https://www.youtube.com/feeds/videos.xml?channel_id=UC123");
        assert!(!rss_url("a&b").contains("a&b"), "a hostile id cannot add parameters");
    })();
    }

    #[test]
    fn cache_round_trips_and_goes_stale() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("f.json");
        assert!(load_cache(&p).is_none());
        let c = Cached { fetched_at: 1000, entries: parse_rss(RSS) };
        save_cache(&p, &c).unwrap();
        let back = load_cache(&p).unwrap();
        assert_eq!(back.entries, c.entries);
        assert!(is_fresh(&back, 1000 + MAX_AGE_SECS - 1));
        assert!(!is_fresh(&back, 1000 + MAX_AGE_SECS + 1));
        assert!(!is_fresh(&Cached { fetched_at: 1000, entries: vec![] }, 1001), "an empty feed is never 'fresh'");
        std::fs::write(&p, "garbage").unwrap();
        assert!(load_cache(&p).is_none(), "a corrupt cache is ignored");
    }

    #[test]
    fn every_channel_keeps_its_own_newest_videos_and_old_ones_drop_out() {
        let mk = |id: &str, ch: &str, t: i64| Entry { video_id: id.into(), title: id.into(), channel: ch.into(), channel_id: ch.into(), published: t, views: None, short: false, live: false };
        let day = 86_400;
        let now = 100 * day;
        let all = vec![mk("a1", "A", now - day), mk("a2", "A", now - 2 * day), mk("a3", "A", now - 3 * day), mk("b1", "B", now - 50 * day), mk("b2", "B", now - 200 * day)];
        let v = limit_per_channel(all.clone(), 2, 90, now);
        assert_eq!(v.iter().map(|e| e.video_id.as_str()).collect::<Vec<_>>(), ["a1", "a2", "b1"], "two per channel, newest first, b2 is too old");
        assert_eq!(limit_per_channel(all.clone(), 15, 0, now).len(), 5, "no age limit");
        assert!(limit_per_channel(vec![], 15, 90, now).is_empty());
        // a quiet channel is never crowded out by a busy one (the old overall cap did exactly that)
        let busy: Vec<Entry> = (0..100).map(|i| mk(&format!("x{i}"), "Busy", now - i)).collect();
        let mut both = busy;
        both.push(mk("q1", "Quiet", now - 40 * day));
        assert!(limit_per_channel(both, 15, 90, now).iter().any(|e| e.video_id == "q1"));
    }

    #[test]
    fn a_live_page_body_yields_the_watch_id_and_title_and_offline_pages_yield_nothing() {
        let live = r#"{"videoDetails":{"videoId":"ROboUHfPUrU","title":"NASA Live","isLive":true},"isLiveNow":true,liveStreamability}"#;
        let hit = live_hit_from_html(live).unwrap();
        assert_eq!((hit.video_id.as_str(), hit.title.as_str()), ("ROboUHfPUrU", "NASA Live"));
        assert!(live_hit_from_html("<html>not live</html>").is_none());
        let base = vec![Entry { video_id: "AAA".into(), title: "Old".into(), channel: "Blender".into(), channel_id: "UC1".into(), published: 1, views: None, short: false, live: false }];
        // Mark an existing id.
        let marked = apply_live_probes_hits(base.clone(), vec![("UC1".into(), LiveHit { video_id: "AAA".into(), title: "Old".into() })]);
        assert!(marked[0].live);
        // Insert a stream that was not in the RSS feed.
        let inserted = apply_live_probes_hits(base, vec![("UC1".into(), LiveHit { video_id: "LIVEVIDEO1".into(), title: "Now".into() })]);
        assert!(inserted[0].live && inserted[0].video_id == "LIVEVIDEO1" && inserted[0].channel == "Blender");
    }

    /// Test helper: same as [`apply_live_probes`] with pre-baked hits (no network).
    fn apply_live_probes_hits(mut entries: Vec<Entry>, hits: Vec<(String, LiveHit)>) -> Vec<Entry> {
        let now = 1_700_000_000i64;
        for (channel_id, hit) in hits {
            if let Some(e) = entries.iter_mut().find(|e| e.video_id == hit.video_id) {
                e.live = true;
                continue;
            }
            let channel = entries.iter().find(|e| e.channel_id == channel_id).map(|e| e.channel.clone()).unwrap_or_default();
            entries.insert(0, Entry { video_id: hit.video_id, title: hit.title, channel, channel_id, published: now, views: None, short: false, live: true });
        }
        entries
    }

    #[test]
    fn a_shorts_link_marks_the_entry_as_a_short() {
        let xml = "<feed><entry><yt:videoId>s1</yt:videoId><yt:channelId>UC1</yt:channelId><title>t</title><link rel=\"alternate\" href=\"https://www.youtube.com/shorts/s1\"/><author><name>N</name></author><published>2026-11-15T10:00:00+00:00</published></entry><entry><yt:videoId>w1</yt:videoId><yt:channelId>UC1</yt:channelId><title>t</title><link rel=\"alternate\" href=\"https://www.youtube.com/watch?v=w1\"/><author><name>N</name></author><published>2026-11-15T10:00:00+00:00</published></entry></feed>";
        let v = parse_rss(xml);
        assert_eq!((v[0].short, v[1].short), (true, false));
    }

    #[test]
    fn after_a_video_the_channels_newest_unwatched_other_video_plays_and_nothing_loops() {
        let mk = |id: &str, ch: &str, t: i64, short: bool| Entry { video_id: id.into(), title: id.into(), channel: ch.into(), channel_id: ch.into(), published: t, views: None, short, live: false };
        let all = vec![mk("a3", "A", 30, false), mk("a2", "A", 20, false), mk("a1", "A", 10, false), mk("as", "A", 40, true), mk("b1", "B", 50, false)];
        let none: HashSet<String> = HashSet::new();
        assert_eq!(next_on_channel(&all, &none, "a3").map(|e| e.video_id.as_str()), Some("a2"), "next newest, Short skipped, other channel ignored");
        let seen: HashSet<String> = ["a2".to_string()].into();
        assert_eq!(next_on_channel(&all, &seen, "a3").map(|e| e.video_id.as_str()), Some("a1"), "watched ones are skipped");
        let all_seen: HashSet<String> = ["a1".to_string(), "a2".to_string()].into();
        assert!(next_on_channel(&all, &all_seen, "a3").is_none(), "nothing left: stop");
        assert!(next_on_channel(&all, &none, "unknown").is_none());
        assert!(next_on_channel(&all, &none, "b1").is_none(), "a channel with one video has no next");
    }
}
