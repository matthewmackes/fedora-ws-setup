//! SponsorBlock: community-marked segments (sponsors, intros, outros...) for YouTube videos.
//!
//! Privacy: the service is queried by the first 4 hex characters of the video id's SHA-256, never the
//! id itself, so it cannot tell which video is being watched. It answers with every video sharing that
//! prefix and we pick ours locally.

use anyhow::{Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;

const API: &str = "https://sponsor.ajay.app";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Sponsor,
    SelfPromo,
    Interaction,
    Intro,
    Outro,
    Preview,
    OffTopic,
}

impl Category {
    pub const ALL: [Category; 7] = [Category::Sponsor, Category::SelfPromo, Category::Interaction, Category::Intro, Category::Outro, Category::Preview, Category::OffTopic];

    pub fn api_name(self) -> &'static str {
        match self {
            Category::Sponsor => "sponsor",
            Category::SelfPromo => "selfpromo",
            Category::Interaction => "interaction",
            Category::Intro => "intro",
            Category::Outro => "outro",
            Category::Preview => "preview",
            Category::OffTopic => "music_offtopic",
        }
    }

    fn parse(s: &str) -> Option<Category> {
        Category::ALL.into_iter().find(|c| c.api_name() == s)
    }

    /// Sponsors skip by themselves; everything else only offers a button.
    pub fn auto_skip(self) -> bool {
        self == Category::Sponsor
    }

    pub fn label(self) -> &'static str {
        match self {
            Category::Sponsor => "Skip Sponsor",
            Category::SelfPromo => "Skip Self-promotion",
            Category::Interaction => "Skip Reminder",
            Category::Intro => "Skip Intro",
            Category::Outro => "Skip Outro",
            Category::Preview => "Skip Recap",
            Category::OffTopic => "Skip Non-music",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Seg {
    pub category: Category,
    pub start: f64,
    pub end: f64,
}

/// First 4 hex characters of the SHA-256 of the video id.
pub fn hash_prefix(video_id: &str) -> String {
    hex::encode(Sha256::digest(video_id.as_bytes()))[..4].to_string()
}

pub fn url(video_id: &str) -> String {
    let cats: Vec<String> = Category::ALL.iter().map(|c| format!("\"{}\"", c.api_name())).collect();
    let q = format!("[{}]", cats.join(","));
    format!("{API}/api/skipSegments/{}?categories={}&actionTypes=%5B%22skip%22%5D&service=YouTube", hash_prefix(video_id), urlencoding::encode(&q))
}

/// Pick this video's skip segments out of a hash-prefix reply. Bad, tiny and overlapping entries are dropped.
pub fn parse(json: &str, video_id: &str) -> Vec<Seg> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let mut out: Vec<Seg> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["videoID"] == video_id)
        .flat_map(|e| e["segments"].as_array().cloned().unwrap_or_default())
        .filter(|s| s["actionType"].as_str().unwrap_or("skip") == "skip")
        .filter(|s| s["votes"].as_i64().unwrap_or(0) >= 0)
        .filter_map(|s| {
            let cat = Category::parse(s["category"].as_str()?)?;
            let (a, b) = (s["segment"][0].as_f64()?, s["segment"][1].as_f64()?);
            // A skip shorter than a second is noise; an inverted pair is garbage.
            (a >= 0.0 && b - a >= 1.0).then_some(Seg { category: cat, start: a, end: b })
        })
        .collect();
    out.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    // Overlaps: keep the earlier segment (skipping it already covers the later one's start).
    let mut kept: Vec<Seg> = Vec::new();
    for s in out {
        if kept.last().is_some_and(|l| s.start < l.end) {
            continue;
        }
        kept.push(s);
    }
    kept
}

/// Look up segments. An unknown video (HTTP 404) is simply "no segments".
pub fn fetch(video_id: &str) -> Result<Vec<Seg>> {
    match ureq::get(&url(video_id)).timeout(Duration::from_secs(6)).call() {
        Ok(r) => Ok(parse(&r.into_string().context("reading SponsorBlock reply")?, video_id)),
        Err(ureq::Error::Status(404, _)) => Ok(vec![]),
        Err(ureq::Error::Status(code, _)) => anyhow::bail!("SponsorBlock answered HTTP {code}"),
        Err(e) => anyhow::bail!("could not reach SponsorBlock ({})", e.kind()),
    }
}

/// As the player's segment type (so the existing Skip button logic is reused).
pub fn to_segments(segs: &[Seg]) -> Vec<crate::model::Segment> {
    use crate::model::SegmentKind as K;
    segs.iter()
        .map(|s| crate::model::Segment {
            kind: match s.category {
                Category::Sponsor => K::Sponsor,
                Category::SelfPromo => K::SelfPromo,
                Category::Interaction => K::Interaction,
                Category::Intro => K::Intro,
                Category::Outro => K::Outro,
                Category::Preview => K::Recap,
                Category::OffTopic => K::OffTopic,
            },
            start_secs: s.start,
            end_secs: s.end,
        })
        .collect()
}

/// The segment that contains `pos`, if any.
pub fn at(segs: &[Seg], pos: f64) -> Option<&Seg> {
    segs.iter().find(|s| pos >= s.start && pos < s.end - 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_four_character_hash_prefix_is_sent() {
        // sha256("dQw4w9WgXcQ") starts 5f6b; sha256("HOfdboHvshg") starts 1f6d (computed independently).
        assert_eq!(hash_prefix("dQw4w9WgXcQ"), "5f6b");
        assert_eq!(hash_prefix("HOfdboHvshg"), "1f6d");
        let u = url("dQw4w9WgXcQ");
        assert!(!u.contains("dQw4w9WgXcQ"), "the video id must never appear in the request: {u}");
        let prefix = hash_prefix("dQw4w9WgXcQ");
        assert_eq!(prefix.len(), 4);
        assert!(prefix.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(u.contains(&format!("/skipSegments/{prefix}?")));
        assert!(u.contains("sponsor") && u.contains("service=YouTube") && u.contains("%22skip%22"));
    }

    const REPLY: &str = r#"[
      {"videoID":"other","segments":[{"category":"sponsor","actionType":"skip","segment":[1,9],"votes":3}]},
      {"videoID":"mine","segments":[
        {"category":"sponsor","actionType":"skip","segment":[60.5,90.25],"votes":10},
        {"category":"intro","actionType":"skip","segment":[0,12],"votes":2},
        {"category":"selfpromo","actionType":"skip","segment":[200,230],"votes":0},
        {"category":"sponsor","actionType":"skip","segment":[70,80],"votes":5},
        {"category":"outro","actionType":"mute","segment":[300,320],"votes":5},
        {"category":"preview","actionType":"skip","segment":[400,400.4],"votes":5},
        {"category":"sponsor","actionType":"skip","segment":[500,520],"votes":-2},
        {"category":"weird","actionType":"skip","segment":[600,620],"votes":5}
      ]}]"#;

    #[test]
    fn picks_our_video_and_drops_bad_entries_and_only_sponsors_skip_automatically() {
        // Merged from `picks_our_video_and_drops_bad_entries` and `only_sponsors_skip_automatically`; each runs in its own closure.
        (|| {
        let s = parse(REPLY, "mine");
        assert_eq!(s.iter().map(|x| (x.category, x.start, x.end)).collect::<Vec<_>>(), vec![
            (Category::Intro, 0.0, 12.0),
            (Category::Sponsor, 60.5, 90.25),
            (Category::SelfPromo, 200.0, 230.0),
        ], "other videos, mute-only, sub-second, down-voted, unknown categories and overlaps are dropped; sorted by time");
        assert!(parse(REPLY, "nobody").is_empty() && parse("junk", "mine").is_empty() && parse("{}", "mine").is_empty());
    })();
        (|| {
        assert!(Category::Sponsor.auto_skip());
        for c in Category::ALL.into_iter().filter(|c| *c != Category::Sponsor) {
            assert!(!c.auto_skip(), "{c:?} only offers a button");
        }
        assert_eq!(Category::Intro.label(), "Skip Intro");
        assert_eq!(Category::OffTopic.api_name(), "music_offtopic");
    })();
    }

    #[test]
    fn segments_convert_for_the_player_and_position_lookup_leaves_a_margin_at_the_end() {
        // Merged from `segments_convert_for_the_player` and `position_lookup_leaves_a_margin_at_the_end`; each runs in its own closure.
        (|| {
        let m = to_segments(&parse(REPLY, "mine"));
        assert_eq!(m.len(), 3);
        assert_eq!((m[0].kind, m[1].kind, m[2].kind), (crate::model::SegmentKind::Intro, crate::model::SegmentKind::Sponsor, crate::model::SegmentKind::SelfPromo));
        assert_eq!((m[1].start_secs, m[1].end_secs), (60.5, 90.25));
    })();
        (|| {
        let s = parse(REPLY, "mine");
        assert_eq!(at(&s, 61.0).map(|x| x.category), Some(Category::Sponsor));
        assert_eq!(at(&s, 90.0), None, "within half a second of the end: already done");
        assert_eq!(at(&s, 120.0), None);
        assert_eq!(at(&s, 0.0).map(|x| x.category), Some(Category::Intro));
    })();
    }
}
