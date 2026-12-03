//! What Home shows beside the rail entry that has something to show: for Video, the newest videos from the viewer's
//! YouTube subscriptions (the feed cache that `neighbourhood-video` keeps), read straight from its JSON so the host
//! needs no dependency on the app. Pure parsing here; the window caches the result and re-reads it once a minute.

use serde_json::Value;

/// How many lines Home previews.
pub const LINES: usize = 5;
/// "Channel: Title", the age shown as `2 h ago`.
fn age(now_s: i64, then_s: i64) -> String {
    let d = (now_s - then_s).max(0);
    match d {
        0..=89 => "just now".into(),
        90..=3_599 => format!("{} min ago", d / 60),
        3_600..=86_399 => format!("{} h ago", d / 3_600),
        _ => format!("{} d ago", d / 86_400),
    }
}

/// The preview lines from the feed cache's JSON (`{"fetched_at":..,"entries":[{"title","channel","published"},..]}`),
/// newest first, at most [`LINES`]. Anything unreadable gives no lines (Home just shows the description).
pub fn video_lines(json: &str, now_s: i64) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    let mut entries: Vec<(i64, String, String)> = v["entries"]
        .as_array()
        .map(|a| a.iter().filter_map(|e| Some((e["published"].as_i64()?, e["channel"].as_str()?.to_string(), e["title"].as_str()?.to_string()))).collect())
        .unwrap_or_default();
    entries.sort_by(|a, b| b.0.cmp(&a.0));
    entries.into_iter().take(LINES).map(|(t, ch, title)| format!("{}: {}  ({})", clip(&ch, 28), clip(&title, 40), age(now_s, t))).collect()
}

/// One selectable line: the video to open and what to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub video_id: String,
    pub label: String,
}

/// Like [`video_lines`] but keeps each video's id (only plain 11-character ids, the same rule Video's deep link applies),
/// so a line can be opened.
pub fn video_items(json: &str, now_s: i64) -> Vec<Item> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    let mut entries: Vec<(i64, String, String, String)> = v["entries"]
        .as_array()
        .map(|a| a.iter().filter_map(|e| Some((e["published"].as_i64()?, e["channel"].as_str()?.to_string(), e["title"].as_str()?.to_string(), e["video_id"].as_str()?.to_string()))).collect())
        .unwrap_or_default();
    entries.retain(|e| e.3.len() == 11 && e.3.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    entries.sort_by(|a, b| b.0.cmp(&a.0));
    entries.into_iter().take(LINES).map(|(t, ch, title, id)| Item { video_id: id, label: format!("{}: {}  ({})", clip(&ch, 28), clip(&title, 40), age(now_s, t)) }).collect()
}

/// Shorten a title to `max` characters with an ellipsis, on a character boundary.
fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{}\u{2026}", cut.trim_end())
    }
}

/// Where the Video app keeps the feed cache.
pub fn feed_path() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()).map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))?;
    Some(base.join("neighbourhood-video").join("youtube-feed.json"))
}

/// A cache of the lines that is re-read at most every `every_s` seconds.
#[derive(Debug, Default)]
pub struct Preview {
    read_at: Option<i64>,
    items: Vec<Item>,
}

impl Preview {
    /// The items, re-read when `every_s` seconds have passed. The second value is true when this call re-read them.
    pub fn video(&mut self, now_s: i64, every_s: i64) -> (&[Item], bool) {
        let due = self.read_at.map_or(true, |t| now_s - t >= every_s);
        if due {
            self.items = feed_path().and_then(|p| std::fs::read_to_string(p).ok()).map(|j| video_items(&j, now_s)).unwrap_or_default();
            self.read_at = Some(now_s);
        }
        (&self.items, due)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = r#"{"fetched_at":1,"entries":[
        {"video_id":"a","title":"Older video","channel":"Chan A","channel_id":"UC1","published":1000,"views":null},
        {"video_id":"b","title":"Newest video","channel":"Chan B","channel_id":"UC2","published":9000,"views":5},
        {"video_id":"c","title":"Middle","channel":"Chan C","channel_id":"UC3","published":5000}]}"#;

    #[test]
    fn the_newest_videos_come_first_with_their_age() {
        let l = video_lines(FEED, 9_000 + 7_200);
        assert_eq!(l.len(), 3);
        assert_eq!(l[0], "Chan B: Newest video  (2 h ago)");
        assert!(l[1].starts_with("Chan C: Middle") && l[2].starts_with("Chan A: Older"));
    }

    #[test]
    fn at_most_five_lines_long_titles_are_clipped_and_junk_gives_nothing() {
        let many: Vec<String> = (0..9).map(|i| format!(r#"{{"title":"{}","channel":"C","published":{i}}}"#, "x".repeat(100))).collect();
        let j = format!(r#"{{"entries":[{}]}}"#, many.join(","));
        let l = video_lines(&j, 100);
        assert_eq!(l.len(), LINES);
        assert!(l[0].contains('\u{2026}') && l[0].chars().count() < 100, "{}", l[0]);
        for junk in ["", "not json", "{}", r#"{"entries":"no"}"#, r#"{"entries":[{"title":1}]}"#] {
            assert!(video_lines(junk, 0).is_empty(), "{junk:?}");
        }
    }

    #[test]
    fn ages_read_naturally_and_a_future_time_is_just_now() {
        assert_eq!(age(100, 100), "just now");
        assert_eq!(age(100, 500), "just now", "clock skew never goes negative");
        assert_eq!(age(10_000, 10_000 - 600), "10 min ago");
        assert_eq!(age(200_000, 200_000 - 90_000), "1 d ago");
        assert_eq!(clip("héllo wörld", 5), "héll\u{2026}", "cuts on a character boundary");
    }

    #[test]
    fn items_keep_the_video_id_and_drop_entries_without_a_plain_one() {
        let j = r#"{"entries":[
            {"video_id":"dQw4w9WgXcQ","title":"Good","channel":"C","published":10},
            {"video_id":"bad id","title":"Odd","channel":"C","published":20},
            {"video_id":"short","title":"Short","channel":"C","published":30}]}"#;
        let items = video_items(j, 100);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].video_id, "dQw4w9WgXcQ");
        assert!(items[0].label.starts_with("C: Good"));
    }

    #[test]
    fn the_preview_is_read_at_most_once_per_interval() {
        let mut p = Preview::default();
        let _ = p.video(1_000, 60);
        assert_eq!(p.read_at, Some(1_000));
        let _ = p.video(1_030, 60);
        assert_eq!(p.read_at, Some(1_000), "30 s later: not re-read");
        let _ = p.video(1_060, 60);
        assert_eq!(p.read_at, Some(1_060));
    }
}
