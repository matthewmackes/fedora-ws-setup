//! The words around a camera picture (polish round 4): name, kind, source, distance, how often it
//! refreshes, how old the picture is (and a warning when it is stale), and how many scanner feeds cover
//! the spot. Pure, so it is tested; the view only shows it. Output is Pango markup (escaped).

use super::feeds;
use super::model::{AudioFeed, Camera, CameraKind, Media};

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The kind's map colour as a hex string, matching the pin colours.
pub fn kind_hex(k: CameraKind) -> &'static str {
    match k {
        CameraKind::Traffic => "#f2bf33",
        CameraKind::Weather => "#66bff2",
        CameraKind::Scenic => "#73d98c",
        CameraKind::Harbour => "#8c99f2",
        CameraKind::City => "#d98cd9",
    }
}

/// Seconds a still may be old, as a multiple of its refresh interval, before it is called old.
pub const STALE_FACTOR: f64 = 3.0;

/// First line: "● I-190 at Church St · Traffic · 511NY · 0.4 mi".
pub fn headline(cam: &Camera, miles: f64) -> String {
    format!("<span foreground='{}'>●</span> <b>{}</b>  <small>{} · {} · {:.1} mi</small>", kind_hex(cam.kind), esc(&cam.name), cam.kind.label(), esc(&cam.source), miles)
}

/// Second line: how fresh it is.
pub fn freshness(cam: &Camera, age_secs: Option<f64>, loading: bool) -> String {
    let every = match &cam.media {
        Media::Still { every_secs, .. } => Some(*every_secs as f64),
        Media::Stream(_) => None,
    };
    match (age_secs, every) {
        _ if loading && age_secs.is_none() => "Loading…".to_string(),
        (None, _) => "Waiting for the first picture…".to_string(),
        (Some(a), Some(e)) if a > e.max(2.0) * STALE_FACTOR => format!("<span foreground='#f2a33c'>Old picture ({}), refreshing every {e:.0} s</span>", picture_age(a)),
        (Some(a), Some(e)) => format!("Updated {} · refreshes every {e:.0} s", super::status::ago(a)),
        (Some(_), None) => "Live".to_string(),
    }
}

/// How old a picture is, in words that never contradict "old": seconds under a minute, then minutes.
pub fn picture_age(secs: f64) -> String {
    let s = secs.max(0.0);
    if s < 60.0 { format!("{} s old", s.round() as i64) } else if s < 3600.0 { format!("{} min old", (s / 60.0).round() as i64) } else { format!("{} h old", (s / 3600.0).round() as i64) }
}

/// Third line: the scanner feeds that cover this camera ("3 scanner feeds cover this area — F2"), or nothing.
pub fn scanner_hint(feeds_all: &[AudioFeed], cam: &Camera) -> Option<String> {
    let (police, fire) = feeds::for_camera(feeds_all, cam);
    let mut ids = std::collections::HashSet::new();
    for c in police.iter().chain(fire.iter()) {
        ids.insert(c.feed.id.clone());
    }
    match ids.len() {
        0 => None,
        1 => Some("1 scanner feed covers this area (F2)".into()),
        n => Some(format!("{n} scanner feeds cover this area (F2)")),
    }
}

/// All the lines, joined for the info label.
pub fn info(cam: &Camera, miles: f64, age_secs: Option<f64>, loading: bool, feeds_all: &[AudioFeed], weather: Option<&str>) -> String {
    let mut lines = vec![headline(cam, miles), freshness(cam, age_secs, loading)];
    if let Some(w) = weather.filter(|w| !w.is_empty()) {
        lines.push(format!("Nearby: {}", esc(w)));
    }
    if let Some(h) = scanner_hint(feeds_all, cam) {
        lines.push(h);
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::model::{FeedSource, Service, SourceClass};

    fn cam() -> Camera {
        Camera { id: "c".into(), name: "I-190 at Church St & Elm".into(), kind: CameraKind::Traffic, source: "511NY".into(), class: SourceClass::Official, lat: 42.8864, lon: -78.8784, state: "NY".into(), county: None, media: Media::Still { url: "https://x/a.jpg".into(), every_secs: 10 } }
    }

    fn feed(id: &str, service: Service) -> AudioFeed {
        AudioFeed { id: id.into(), name: id.into(), service, source: FeedSource::Broadcastify, lat: 42.8864, lon: -78.8784, coverage_miles: 8.0, stream_url: None }
    }

    #[test]
    fn the_headline_has_kind_colour_name_source_and_dista_and_freshness_goes_from_loading_to_updated_to_old() {
        // Merged from `the_headline_has_kind_colour_name_source_and_distance_and_escapes_markup` and `freshness_goes_from_loading_to_updated_to_old`; each runs in its own closure.
        (|| {
        let h = headline(&cam(), 0.44);
        assert!(h.contains("#f2bf33") && h.contains("Traffic") && h.contains("511NY") && h.contains("0.4 mi"));
        assert!(h.contains("Church St &amp; Elm"), "{h}");
    })();
        (|| {
        let c = cam();
        assert_eq!(freshness(&c, None, true), "Loading…");
        assert_eq!(freshness(&c, None, false), "Waiting for the first picture…");
        assert_eq!(freshness(&c, Some(4.0), false), "Updated just now · refreshes every 10 s");
        assert!(freshness(&c, Some(30.0), false).starts_with("Updated "), "30 s is within three refreshes");
        let old = freshness(&c, Some(120.0), false);
        assert!(old.contains("Old picture") && old.contains("2 min old") && old.contains("every 10 s"), "{old}");
        assert!(freshness(&c, Some(40.0), false).contains("40 s old"), "never \"old (just now)\"");
        assert_eq!(picture_age(12.0), "12 s old");
        assert_eq!(picture_age(7200.0), "2 h old");
    })();
    }

    #[test]
    fn a_live_stream_just_says_live_and_the_scanner_hint_counts_each_feed_once() {
        // Merged from `a_live_stream_just_says_live` and `the_scanner_hint_counts_each_feed_once`; each runs in its own closure.
        (|| {
        let mut c = cam();
        c.media = Media::Stream("https://x/s.m3u8".into());
        assert_eq!(freshness(&c, Some(1.0), false), "Live");
    })();
        (|| {
        let c = cam();
        assert_eq!(scanner_hint(&[], &c), None);
        assert_eq!(scanner_hint(&[feed("a", Service::Police)], &c).as_deref(), Some("1 scanner feed covers this area (F2)"));
        // A combined feed covers police and fire but is one feed.
        assert_eq!(scanner_hint(&[feed("a", Service::Combined), feed("b", Service::Fire)], &c).as_deref(), Some("2 scanner feeds cover this area (F2)"));
    })();
    }

    #[test]
    fn the_full_info_has_all_the_lines_in_order() {
        let t = info(&cam(), 0.4, Some(3.0), false, &[feed("a", Service::Police)], Some("KBUF 46°F, Cloudy"));
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].contains("I-190") && lines[1].starts_with("Updated") && lines[2] == "Nearby: KBUF 46°F, Cloudy" && lines[3].contains("scanner feed"));
        let bare = info(&cam(), 0.4, None, true, &[], None);
        assert_eq!(bare.lines().count(), 2, "no weather and no feeds means just two lines");
    }
}
