//! Recording an HLS stream to a file (EPIC-CACHE C2 and C7). The stream's segments are MPEG-TS, so recording is "fetch each new
//! segment once and append it": no decoding, no re-encoding. Where the stream marks an ad break (`#EXT-X-CUE-OUT` ... `#EXT-X-CUE-IN`,
//! or a daterange with `SCTE35-OUT` / `SCTE35-IN`) the break's segments are left out. DRM streams (`#EXT-X-KEY` other than NONE)
//! are refused: nothing here gets around copy protection.

use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub bandwidth: u64,
    pub height: u32,
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub uri: String,
    pub secs: f64,
    /// Inside a marked ad break.
    pub ad: bool,
    /// The `#EXT-X-KEY` line in force for this segment (standard AES-128 only), to hand on to a player as it is.
    pub key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Media {
    pub target_secs: f64,
    pub first_seq: u64,
    pub segments: Vec<Segment>,
    pub ended: bool,
    /// An `#EXT-X-KEY` that is not NONE: protected content.
    pub encrypted: bool,
    /// A key that is anything but plain HLS AES-128 (SAMPLE-AES, a key format of a DRM system): never relayed or recorded.
    pub drm: bool,
}

fn attr<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=");
    let at = line.find(&key)? + key.len();
    let rest = &line[at..];
    if let Some(q) = rest.strip_prefix('"') {
        q.split('"').next()
    } else {
        rest.split(',').next()
    }
}

/// The variants of a master playlist (empty when the text is a media playlist itself).
pub fn parse_master(text: &str) -> Vec<Variant> {
    let mut out = Vec::new();
    let mut lines = text.lines().map(str::trim);
    while let Some(l) = lines.next() {
        if let Some(info) = l.strip_prefix("#EXT-X-STREAM-INF:") {
            let bandwidth = attr(info, "BANDWIDTH").and_then(|v| v.parse().ok()).unwrap_or(0);
            let height = attr(info, "RESOLUTION").and_then(|r| r.split('x').nth(1)).and_then(|h| h.parse().ok()).unwrap_or(0);
            if let Some(uri) = lines.by_ref().find(|n| !n.is_empty() && !n.starts_with('#')) {
                out.push(Variant { bandwidth, height, uri: uri.to_string() });
            }
        }
    }
    out
}

/// The best variant not taller than `max_height` (unknown heights count as small), else the smallest one there is.
pub fn pick_variant(vars: &[Variant], max_height: u32) -> Option<&Variant> {
    vars.iter().filter(|v| v.height <= max_height).max_by_key(|v| (v.height, v.bandwidth)).or_else(|| vars.iter().min_by_key(|v| (v.height, v.bandwidth)))
}

pub fn parse_media(text: &str) -> Media {
    let mut m = Media { target_secs: 6.0, ..Default::default() };
    let mut in_ad = false;
    let mut pending_secs: Option<f64> = None;
    let mut cur_key: Option<String> = None;
    for l in text.lines().map(str::trim) {
        if let Some(v) = l.strip_prefix("#EXT-X-TARGETDURATION:") {
            m.target_secs = v.parse().unwrap_or(6.0);
        } else if let Some(v) = l.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            m.first_seq = v.parse().unwrap_or(0);
        } else if l.starts_with("#EXT-X-ENDLIST") {
            m.ended = true;
        } else if let Some(k) = l.strip_prefix("#EXT-X-KEY:") {
            let method = attr(k, "METHOD").unwrap_or("NONE");
            if method != "NONE" {
                m.encrypted = true;
            }
            if method != "NONE" && (method != "AES-128" || attr(k, "KEYFORMAT").is_some_and(|f| f != "identity")) {
                m.drm = true;
            }
            cur_key = (method == "AES-128").then(|| l.to_string());
        } else if l.starts_with("#EXT-X-CUE-OUT") {
            // Also the "-CONT" form: a recording that joins part-way through a break only ever sees that one.
            in_ad = true;
        } else if l.starts_with("#EXT-X-CUE-IN") {
            in_ad = false;
        } else if l.starts_with("#EXT-X-DATERANGE") {
            if l.contains("SCTE35-OUT") {
                in_ad = true;
            } else if l.contains("SCTE35-IN") {
                in_ad = false;
            }
        } else if let Some(v) = l.strip_prefix("#EXTINF:") {
            pending_secs = v.split(',').next().and_then(|d| d.parse().ok());
        } else if !l.is_empty() && !l.starts_with('#') {
            if let Some(secs) = pending_secs.take() {
                m.segments.push(Segment { uri: l.to_string(), secs, ad: in_ad, key: cur_key.clone() });
            }
        }
    }
    m
}

pub fn join(base: &str, link: &str) -> Result<String> {
    Ok(url::Url::parse(base).context("playlist address")?.join(link).context("segment address")?.to_string())
}

pub fn get_text(http: &ureq::Agent, url: &str) -> Result<String> {
    Ok(get_text_at(http, url)?.0)
}

/// The text and the address it was finally served from (after redirects): relative links in it are relative to that address.
pub fn get_text_at(http: &ureq::Agent, url: &str) -> Result<(String, String)> {
    let resp = http.get(url).call().with_context(|| format!("fetch {url}"))?;
    let at = resp.get_url().to_string();
    let mut t = String::new();
    resp.into_reader().take(2_000_000).read_to_string(&mut t)?;
    Ok((t, at))
}

/// Record `master_url` into `out` until `until` (unix seconds; `None` = until the stream ends), `stop` is set, or the stream stops
/// delivering. Adds the bytes written to `bytes` as it goes. Returns the number of ad seconds that were left out.
pub fn record(master_url: &str, out: &Path, until: Option<i64>, max_height: u32, stop: &AtomicBool, bytes: &AtomicU64) -> Result<f64> {
    let http = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).user_agent("MDELeanback/2026 (recorder)").build();
    let top = get_text(&http, master_url)?;
    let vars = parse_master(&top);
    let media_url = match pick_variant(&vars, max_height) {
        Some(v) => join(master_url, &v.uri)?,
        None => master_url.to_string(),
    };
    let mut file = std::fs::File::create(out).with_context(|| format!("create {}", out.display()))?;
    let mut next_seq: Option<u64> = None;
    let mut skipped_ads = 0.0;
    let mut last_new = Instant::now();
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if until.is_some_and(|u| chrono::Utc::now().timestamp() >= u) {
            break;
        }
        let text = get_text(&http, &media_url)?;
        let m = parse_media(&text);
        if m.encrypted {
            bail!("this stream is copy-protected, so it is not recorded");
        }
        // Segments are told apart by their sequence number (the addresses can change on every fetch of the playlist). A live
        // recording starts from now: on the first look only the last two segments are taken.
        let start = *next_seq.get_or_insert(m.first_seq + m.segments.len().saturating_sub(2) as u64);
        let mut got = false;
        for (i, seg) in m.segments.iter().enumerate() {
            let seq = m.first_seq + i as u64;
            if seq < start.max(next_seq.unwrap_or(0)) {
                continue;
            }
            next_seq = Some(seq + 1);
            let url = join(&media_url, &seg.uri)?;
            got = true;
            if seg.ad {
                skipped_ads += seg.secs;
                continue;
            }
            let mut data = Vec::new();
            http.get(&url).call().with_context(|| format!("segment {url}"))?.into_reader().take(64 * 1024 * 1024).read_to_end(&mut data)?;
            file.write_all(&data)?;
            bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
        }
        if got {
            last_new = Instant::now();
        }
        if m.ended {
            break;
        }
        if last_new.elapsed() > Duration::from_secs(90) {
            bail!("the stream stopped delivering");
        }
        std::thread::sleep(Duration::from_millis((m.target_secs * 500.0).clamp(1000.0, 5000.0) as u64));
    }
    file.flush()?;
    Ok(skipped_ads)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_master_playlist_gives_its_variants_and_the_best_one_under_the_cap_is_picked() {
        let m = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=900000,RESOLUTION=640x360\nlow/p.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=3000000,RESOLUTION=1280x720\nmid/p.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=8000000,RESOLUTION=3840x2160\nhuge/p.m3u8\n";
        let v = parse_master(m);
        assert_eq!(v.len(), 3);
        assert_eq!(pick_variant(&v, 1080).unwrap().uri, "mid/p.m3u8");
        assert_eq!(pick_variant(&v, 240).unwrap().uri, "low/p.m3u8", "nothing fits: the smallest");
        assert!(parse_master("#EXTM3U\n#EXTINF:6,\na.ts\n").is_empty());
    }

    #[test]
    fn segments_inside_a_marked_ad_break_are_flagged_and_the_rest_are_not() {
        let m = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:40\n#EXTINF:6.0,\na.ts\n#EXT-X-CUE-OUT:DURATION=12\n#EXTINF:6.0,\nad1.ts\n#EXT-X-CUE-OUT-CONT:6/12\n#EXTINF:6.0,\nad2.ts\n#EXT-X-CUE-IN\n#EXTINF:5.5,\nb.ts\n";
        let p = parse_media(m);
        assert_eq!((p.first_seq, p.target_secs, p.ended), (40, 6.0, false));
        assert_eq!(p.segments.iter().map(|s| (s.uri.as_str(), s.ad)).collect::<Vec<_>>(), [("a.ts", false), ("ad1.ts", true), ("ad2.ts", true), ("b.ts", false)]);
        let d = parse_media("#EXTINF:4,\nx.ts\n#EXT-X-DATERANGE:ID=\"1\",SCTE35-OUT=0xFC\n#EXTINF:4,\ny.ts\n#EXT-X-DATERANGE:ID=\"1\",SCTE35-IN=0xFC\n#EXTINF:4,\nz.ts\n#EXT-X-ENDLIST\n");
        assert_eq!(d.segments.iter().map(|s| s.ad).collect::<Vec<_>>(), [false, true, false], "SCTE-35 markers work too");
        assert!(d.ended);
    }

    #[test]
    fn protected_streams_are_recognised_and_plain_keys_are_not() {
        assert!(parse_media("#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:4,\na.ts\n").encrypted);
        assert!(!parse_media("#EXT-X-KEY:METHOD=NONE\n#EXTINF:4,\na.ts\n").encrypted);
    }

    #[test]
    fn plain_aes128_is_told_apart_from_drm_and_its_key_line_travels_with_the_segment() {
        let m = parse_media("#EXT-X-KEY:METHOD=AES-128,URI=\"https://k/1\"\n#EXTINF:4,\na.ts\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:4,\nb.ts\n");
        assert!(m.encrypted && !m.drm);
        assert_eq!(m.segments[0].key.as_deref(), Some("#EXT-X-KEY:METHOD=AES-128,URI=\"https://k/1\""));
        assert_eq!(m.segments[1].key, None);
        assert!(parse_media("#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"x\"\n#EXTINF:4,\na.ts\n").drm);
        assert!(parse_media("#EXT-X-KEY:METHOD=AES-128,URI=\"x\",KEYFORMAT=\"com.apple.streamingkeydelivery\"\n#EXTINF:4,\na.ts\n").drm);
    }

    #[test]
    fn relative_and_absolute_segment_addresses_are_joined() {
        assert_eq!(join("https://h/live/p.m3u8?x=1", "seg/1.ts").unwrap(), "https://h/live/seg/1.ts");
        assert_eq!(join("https://h/live/p.m3u8", "/root/2.ts").unwrap(), "https://h/root/2.ts");
        assert_eq!(join("https://h/p.m3u8", "https://cdn/3.ts").unwrap(), "https://cdn/3.ts");
    }
}
