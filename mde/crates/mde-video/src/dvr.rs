//! DVR (W771): scheduled recordings and series rules on a Jellyfin server with Live TV tuners.

use crate::model::*;
use anyhow::Result;
use mde_media_core::jellyfin::Client;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Timer {
    pub id: String,
    pub name: String,
    pub channel: String,
    /// Unix seconds.
    pub start: i64,
    pub end: i64,
    pub status: String,
    /// Belongs to a series rule.
    pub series_timer_id: Option<String>,
}

fn unix(s: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(s).map(|d| d.timestamp()).or_else(|_| chrono::NaiveDateTime::parse_from_str(s.trim_end_matches('Z').split('.').next().unwrap_or(s), "%Y-%m-%dT%H:%M:%S").map(|n| n.and_utc().timestamp())).unwrap_or(0)
}

pub fn parse_timers(v: &Value) -> Vec<Timer> {
    let mut out: Vec<Timer> = v["Items"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| {
                    Some(Timer {
                        id: t["Id"].as_str()?.to_string(),
                        name: t["Name"].as_str().unwrap_or("Recording").to_string(),
                        channel: t["ChannelName"].as_str().unwrap_or("").to_string(),
                        start: unix(t["StartDate"].as_str().unwrap_or("")),
                        end: unix(t["EndDate"].as_str().unwrap_or("")),
                        status: t["Status"].as_str().unwrap_or("New").to_string(),
                        series_timer_id: t["SeriesTimerId"].as_str().map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|t| t.start);
    out
}

/// "Mon 21:00–22:00" style label for a timer, in the given UTC offset (seconds).
pub fn when_label(t: &Timer, utc_offset_secs: i32) -> String {
    let off = chrono::FixedOffset::east_opt(utc_offset_secs).unwrap_or(chrono::FixedOffset::east_opt(0).unwrap());
    let (s, e) = (chrono::DateTime::from_timestamp(t.start, 0).map(|d| d.with_timezone(&off)), chrono::DateTime::from_timestamp(t.end, 0).map(|d| d.with_timezone(&off)));
    match (s, e) {
        (Some(s), Some(e)) => format!("{} {}–{}", s.format("%a %d %b"), s.format("%H:%M"), e.format("%H:%M")),
        _ => String::new(),
    }
}

/// Scheduled recordings, soonest first.
pub fn timers(c: &Client) -> Result<Vec<Timer>> {
    Ok(parse_timers(&c.get("/LiveTv/Timers")?))
}

/// Cancel a scheduled recording.
pub fn cancel(c: &Client, timer_id: &str) -> Result<()> {
    c.delete(&format!("/LiveTv/Timers/{timer_id}"))
}

/// Record a guide programme: fetch the server's defaults for it, then create the timer.
/// `series` makes it a series rule (every episode) instead of a single recording.
pub fn record_program(c: &Client, program_id: &str, series: bool) -> Result<()> {
    let defaults = c.get(&format!("/LiveTv/Timers/Defaults?programId={program_id}"))?;
    c.post_json(if series { "/LiveTv/SeriesTimers" } else { "/LiveTv/Timers" }, defaults)?;
    Ok(())
}

/// Finished recordings as playable items.
pub fn recordings(c: &Client) -> Result<Vec<Item>> {
    let v = c.get(&format!("/LiveTv/Recordings?userId={}&Fields=Overview,MediaSources", c.user_id()))?;
    Ok(v["Items"].as_array().map(|a| a.iter().map(|i| crate::backend::item_from_json(i, "recordings")).map(|mut it| { it.kind = ItemKind::Recording; it }).collect()).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timers_parse_sorted_soonest_first_and_skip_idless_and_when_labels_use_the_given_offset() {
        // Merged from `timers_parse_sorted_soonest_first_and_skip_idless` and `when_labels_use_the_given_offset`; each runs in its own closure.
        (|| {
        let v = serde_json::json!({"Items": [
            {"Id":"b","Name":"News","ChannelName":"ONE","StartDate":"2026-12-02T21:00:00.0000000Z","EndDate":"2026-12-02T22:00:00.0000000Z","Status":"New","SeriesTimerId":"s1"},
            {"Id":"a","Name":"Film","StartDate":"2026-12-01T20:00:00Z","EndDate":"2026-12-01T22:00:00Z"},
            {"Name":"no id"}]});
        let t = parse_timers(&v);
        assert_eq!(t.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!((t[1].channel.as_str(), t[1].series_timer_id.as_deref(), t[0].status.as_str()), ("ONE", Some("s1"), "New"));
        assert_eq!(t[0].end - t[0].start, 7200);
        assert!(parse_timers(&serde_json::json!({})).is_empty());
    })();
        (|| {
        let t = Timer { id: "a".into(), name: "x".into(), channel: String::new(), start: unix("2026-12-01T20:00:00Z"), end: unix("2026-12-01T22:30:00Z"), status: String::new(), series_timer_id: None };
        assert_eq!(when_label(&t, 0), "Tue 01 Dec 20:00–22:30");
        assert_eq!(when_label(&t, 3600), "Tue 01 Dec 21:00–23:30");
    })();
    }
}
