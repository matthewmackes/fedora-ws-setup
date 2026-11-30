//! The Scanner panel (W915, Q10, Q11, Q20, Q21): the police and fire feeds that cover the focused
//! camera, silent until asked. Selecting a feed either plays it (a direct stream, or Broadcastify with
//! the user's own account) or opens Broadcastify's own player (the default). Once something is
//! playing it keeps playing as the user changes cameras. Pure model; the app does the playing.

use super::feeds::{for_camera, is_continuous};
use super::model::{AudioFeed, Camera, FeedSource, Service};
use leanback::screen::{Effect, Legend, Route, Screen};
use leanback::Action;

/// What the user has set up: Broadcastify account in Settings turns link-out into in-app playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Access {
    pub broadcastify_account: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub feed_id: String,
    pub name: String,
    pub service: Service,
    pub source: FeedSource,
    pub miles: f64,
    /// "Recent calls" (clips) rather than a continuous stream.
    pub clips_only: bool,
    /// What OK does with this row.
    pub action: RowAction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowAction {
    /// Play in the app.
    Play,
    /// Open this URL in the browser (Broadcastify's own player).
    LinkOut(String),
    /// Nothing to do (no stream and no page known).
    None,
}

pub struct ScannerPanel {
    rows: Vec<Row>,
    cursor: usize,
    playing: Option<String>,
    empty_police: bool,
    empty_fire: bool,
}

/// Broadcastify's own page for a feed id like `bcfy:1775`.
pub fn broadcastify_page(f: &AudioFeed) -> Option<String> {
    let id = f.id.strip_prefix("bcfy:")?;
    id.chars().all(|c| c.is_ascii_digit()).then(|| format!("https://www.broadcastify.com/listen/feed/{id}"))
}

fn action_for(f: &AudioFeed, access: Access) -> RowAction {
    match f.source {
        FeedSource::Broadcastify => {
            if access.broadcastify_account && f.stream_url.is_some() {
                RowAction::Play
            } else {
                broadcastify_page(f).map(RowAction::LinkOut).unwrap_or(RowAction::None)
            }
        }
        FeedSource::Direct => if f.stream_url.is_some() { RowAction::Play } else { RowAction::None },
        // OpenMHz is clips: played in the app from the call list.
        FeedSource::OpenMhz => if f.stream_url.is_some() { RowAction::Play } else { RowAction::None },
    }
}

impl ScannerPanel {
    /// Build for a camera. `playing` is the feed that keeps playing across cameras (Q20).
    pub fn for_camera(feeds: &[AudioFeed], cam: &Camera, access: Access, playing: Option<String>) -> Self {
        let (police, fire) = for_camera(feeds, cam);
        let mk = |c: &super::feeds::Cover| Row { feed_id: c.feed.id.clone(), name: c.feed.name.clone(), service: c.feed.service, source: c.feed.source, miles: c.miles, clips_only: !is_continuous(c.feed) && c.feed.source == FeedSource::OpenMhz, action: action_for(c.feed, access) };
        // A combined feed covers both services and appears once.
        let mut seen = std::collections::HashSet::new();
        let rows: Vec<Row> = police.iter().chain(fire.iter()).filter(|c| seen.insert(c.feed.id.clone())).map(mk).collect();
        Self { cursor: 0, playing, empty_police: police.is_empty(), empty_fire: fire.is_empty(), rows }
    }

    /// The panel for a point on the map (a border crossing or another feed's pin): the feeds that cover it.
    pub fn for_point(feeds: &[AudioFeed], at: super::geo::LatLon, access: Access, playing: Option<String>) -> Self {
        use super::model::{CameraKind, Media, SourceClass};
        let stand_in = Camera { id: "point".into(), name: "point".into(), kind: CameraKind::City, source: String::new(), class: SourceClass::Official, lat: at.lat, lon: at.lon, state: "NY".into(), county: None, media: Media::Still { url: String::new(), every_secs: 60 } };
        Self::for_camera(feeds, &stand_in, access, playing)
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn playing(&self) -> Option<&str> {
        self.playing.as_deref()
    }

    /// Plain words for an area nothing covers (R-C3: say so instead of guessing).
    pub fn empty_notes(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.empty_police {
            v.push("No police feed covers this area");
        }
        if self.empty_fire {
            v.push("No fire feed covers this area");
        }
        v
    }
}

impl Screen for ScannerPanel {
    fn route(&self) -> Route {
        Route::Other("cameras-scanner".into())
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        match action {
            Action::Up => self.cursor = self.cursor.saturating_sub(1),
            Action::Down => self.cursor = (self.cursor + 1).min(self.rows.len().saturating_sub(1)),
            // Number keys pick the Nth feed (1 = first, 0 = the tenth).
            Action::Digit(n) => {
                let idx = if n == 0 { 9 } else { n as usize - 1 };
                if idx < self.rows.len() {
                    self.cursor = idx;
                }
            }
            Action::Ok => {
                let Some(row) = self.rows.get(self.cursor) else { return vec![] };
                match &row.action {
                    RowAction::Play => {
                        self.playing = Some(row.feed_id.clone());
                        return vec![Effect::Custom(format!("scanner:play:{}", row.feed_id))];
                    }
                    RowAction::LinkOut(url) => return vec![Effect::Custom(format!("scanner:open:{url}"))],
                    RowAction::None => return vec![Effect::Toast("No stream or page is known for this feed".into())],
                }
            }
            // Red stops whatever is playing.
            Action::Red => {
                if self.playing.take().is_some() {
                    return vec![Effect::Custom("scanner:stop".into())];
                }
            }
            _ => {}
        }
        vec![]
    }

    fn legend(&self) -> Legend {
        Legend { red: self.playing.as_ref().map(|_| "Stop audio".to_string()), ..Default::default() }
    }

    fn focused(&self) -> Option<u32> {
        (!self.rows.is_empty()).then_some(self.cursor as u32)
    }
}

/// Most rows shown at once; the rest scroll with the cursor ("+N more").
pub const WINDOW: usize = 10;

fn esc(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn service_tag(s: Service) -> (&'static str, &'static str) {
    // (word, the map's triangle colour)
    match s {
        Service::Police => ("police", "#5999fa"),
        Service::Fire => ("fire", "#ed544d"),
        Service::Combined => ("police+fire", "#b880f2"),
    }
}

/// The panel as Pango markup (polish round 5): a title with the place, rows numbered for the 1-9 keys,
/// each tagged in its map colour, the playing feed marked, a window of at most [`WINDOW`] rows around the
/// cursor, a note that feeds can be delayed, and plain words when nothing covers the place.
pub fn panel_markup(p: &ScannerPanel, place: &str) -> String {
    let mut m = format!("<b>SCANNER</b>  <small>near {}</small>\n<small>Up/Down choose · Enter opens Broadcastify · Esc closes</small>\n", esc(place));
    let rows = p.rows();
    if rows.is_empty() {
        m.push('\n');
    }
    let start = if rows.len() <= WINDOW { 0 } else { p.cursor().saturating_sub(WINDOW / 2).min(rows.len() - WINDOW) };
    let end = (start + WINDOW).min(rows.len());
    if start > 0 {
        m.push_str(&format!("<small>   ↑ {start} more</small>\n"));
    }
    for (i, r) in rows.iter().enumerate().take(end).skip(start) {
        let (word, colour) = service_tag(r.service);
        let playing = if p.playing() == Some(r.feed_id.as_str()) { "♪ " } else { "" };
        let num = if i < 9 { format!("{}", i + 1) } else if i == 9 { "0".into() } else { " ".into() };
        let clip = if r.clips_only { ", recent calls" } else { "" };
        let line = format!("{}{num} {playing}<span foreground='{colour}'>▲</span> {}  <small>{word}{clip} · {:.0} mi</small>", if i == p.cursor() { "▶ " } else { "   " }, esc(&r.name), r.miles);
        m.push_str(&if i == p.cursor() { format!("<b>{line}</b>\n") } else { format!("{line}\n") });
    }
    if end < rows.len() {
        m.push_str(&format!("<small>   ↓ {} more</small>\n", rows.len() - end));
    }
    for note in p.empty_notes() {
        m.push_str(&format!("\n<i>{note}. Try a pin nearby.</i>"));
    }
    if !rows.is_empty() {
        m.push_str("\n<small>Some feeds run behind real time; Broadcastify premium is live.</small>");
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::model::{CameraKind, Media, SourceClass};
    use leanback::testkit::Harness;

    fn feed(id: &str, service: Service, source: FeedSource, lat: f64, lon: f64, url: Option<&str>) -> AudioFeed {
        AudioFeed { id: id.into(), name: id.into(), service, source, lat, lon, coverage_miles: 10.0, stream_url: url.map(String::from) }
    }

    fn cam() -> Camera {
        Camera { id: "c".into(), name: "c".into(), kind: CameraKind::Traffic, source: "s".into(), class: SourceClass::Official, lat: 42.89, lon: -78.88, state: "NY".into(), county: None, media: Media::Still { url: "https://x/a.jpg".into(), every_secs: 10 } }
    }

    fn feeds() -> Vec<AudioFeed> {
        vec![
            feed("bcfy:1775", Service::Police, FeedSource::Broadcastify, 42.89, -78.88, Some("https://stream.example/1775")),
            feed("direct-1", Service::Fire, FeedSource::Direct, 42.89, -78.88, Some("https://agency.example/live")),
            feed("omhz-1", Service::Police, FeedSource::OpenMhz, 42.89, -78.88, Some("https://openmhz.example/clips")),
        ]
    }

    #[test]
    fn broadcastify_links_out_by_default_and_plays_with_an_account_and_nothing_plays_until_the_user_asks() {
        // Merged from `broadcastify_links_out_by_default_and_plays_with_an_account` and `nothing_plays_until_the_user_asks`; each runs in its own closure.
        (|| {
        let p = ScannerPanel::for_camera(&feeds(), &cam(), Access::default(), None);
        let b = p.rows().iter().find(|r| r.feed_id == "bcfy:1775").unwrap();
        assert_eq!(b.action, RowAction::LinkOut("https://www.broadcastify.com/listen/feed/1775".into()));
        let p = ScannerPanel::for_camera(&feeds(), &cam(), Access { broadcastify_account: true }, None);
        assert_eq!(p.rows().iter().find(|r| r.feed_id == "bcfy:1775").unwrap().action, RowAction::Play);
    })();
        (|| {
        let p = ScannerPanel::for_camera(&feeds(), &cam(), Access::default(), None);
        assert_eq!(p.playing(), None, "Q20: silent until asked");
    })();
    }

    #[test]
    fn ok_on_a_direct_feed_plays_it_and_red_stops_it_and_a_playing_feed_survives_a_camera_change() {
        // Merged from `ok_on_a_direct_feed_plays_it_and_red_stops_it` and `a_playing_feed_survives_a_camera_change`; each runs in its own closure.
        (|| {
        let mut h = Harness::new(Box::new(ScannerPanel::for_camera(&feeds(), &cam(), Access::default(), None)));
        // Rows are police first (nearest, ties by reliability), then fire: the direct fire feed is last.
        h.run("Down Down Ok");
        assert!(h.effects.iter().any(|e| matches!(e, Effect::Custom(c) if c == "scanner:play:direct-1")), "{:?}", h.effects);
        h.run("Red");
        assert!(h.took(&Effect::Custom("scanner:stop".into())));
    })();
        (|| {
        let p = ScannerPanel::for_camera(&feeds(), &cam(), Access::default(), Some("direct-1".into()));
        assert_eq!(p.playing(), Some("direct-1"));
        assert_eq!(p.legend().red.as_deref(), Some("Stop audio"));
    })();
    }

    #[test]
    fn an_uncovered_area_says_so_plainly_and_a_feed_with_no_stream_and_no_page_cannot_be_played() {
        // Merged from `an_uncovered_area_says_so_plainly` and `a_feed_with_no_stream_and_no_page_cannot_be_played`; each runs in its own closure.
        (|| {
        let mut far = cam();
        far.lat = 42.30;
        far.lon = -79.0;
        let p = ScannerPanel::for_camera(&feeds(), &far, Access::default(), None);
        assert!(p.rows().is_empty());
        assert_eq!(p.empty_notes(), vec!["No police feed covers this area", "No fire feed covers this area"]);
        let mut h = Harness::new(Box::new(p));
        h.run("Ok Down Up");
        assert!(h.effects.is_empty(), "nothing to select, nothing happens");
    })();
        (|| {
        let f = vec![feed("odd", Service::Fire, FeedSource::Direct, 42.89, -78.88, None)];
        let mut h = Harness::new(Box::new(ScannerPanel::for_camera(&f, &cam(), Access::default(), None)));
        h.run("Ok");
        assert!(h.effects.iter().any(|e| matches!(e, Effect::Toast(_))));
    })();
    }

    #[test]
    fn number_keys_pick_the_nth_feed() {
        let mut h = Harness::new(Box::new(ScannerPanel::for_camera(&feeds(), &cam(), Access::default(), None)));
        h.run("Digit3");
        assert_eq!(h.focused(), Some(2));
        h.run("Digit9");
        assert_eq!(h.focused(), Some(2), "a number past the end does nothing");
    }

    fn many_feeds(n: usize) -> Vec<AudioFeed> {
        (0..n).map(|i| feed(&format!("bcfy:{}", 100 + i), if i % 2 == 0 { Service::Police } else { Service::Fire }, FeedSource::Broadcastify, 42.89 + i as f64 * 0.001, -78.88, None)).collect()
    }

    #[test]
    fn the_panel_text_has_title_numbers_colour_tags_and_t_and_long_lists_show_a_window_around_the_cursor_with_co() {
        // Merged from `the_panel_text_has_title_numbers_colour_tags_and_the_delay_note` and `long_lists_show_a_window_around_the_cursor_with_counts`; each runs in its own closure.
        (|| {
        let p = ScannerPanel::for_camera(&feeds(), &cam(), Access::default(), Some("direct-1".into()));
        let m = panel_markup(&p, "Peace Bridge & Co");
        assert!(m.contains("near Peace Bridge &amp; Co"), "{m}");
        assert!(m.contains("▶ 1 ") && m.contains("   2 "), "rows are numbered for the 1-9 keys: {m}");
        assert!(m.contains("#5999fa") && m.contains("#ed544d"), "police blue and fire red tags");
        assert!(m.contains("♪ ") , "the playing feed is marked");
        assert!(m.contains("behind real time"));
    })();
        (|| {
        let f = many_feeds(25);
        let mut p = ScannerPanel::for_camera(&f, &cam(), Access::default(), None);
        let first = panel_markup(&p, "x");
        assert_eq!(first.matches("▲").count(), WINDOW, "never more than the window");
        assert!(first.contains("↓ 15 more") && !first.contains("↑"), "{first}");
        for _ in 0..14 {
            p.handle(Action::Down, 0);
        }
        let mid = panel_markup(&p, "x");
        assert!(mid.contains("↑ ") && mid.contains("↓ "), "more on both sides in the middle");
        assert!(mid.contains("▶ "), "the cursor row is always inside the window");
        for _ in 0..20 {
            p.handle(Action::Down, 0);
        }
        let end = panel_markup(&p, "x");
        assert!(end.contains("↑ 15 more") && !end.contains("↓"), "{end}");
    })();
    }

    #[test]
    fn an_uncovered_place_says_so_and_offers_a_way_forward_and_a_combined_feed_is_listed_once() {
        // Merged from `an_uncovered_place_says_so_and_offers_a_way_forward` and `a_combined_feed_is_listed_once`; each runs in its own closure.
        (|| {
        let mut far = cam();
        far.lat = 42.30;
        far.lon = -79.0;
        let m = panel_markup(&ScannerPanel::for_camera(&feeds(), &far, Access::default(), None), "Lake Erie");
        assert!(m.contains("No police feed covers this area. Try a pin nearby.") && m.contains("No fire feed"), "{m}");
        assert!(!m.contains("behind real time"), "no delay note when there is nothing to listen to");
    })();
        (|| {
        let f = vec![feed("bcfy:26933", Service::Combined, FeedSource::Broadcastify, 42.89, -78.88, None)];
        let p = ScannerPanel::for_camera(&f, &cam(), Access::default(), None);
        assert_eq!(p.rows().len(), 1);
        assert!(p.empty_notes().is_empty(), "it covers both, so neither is empty");
    })();
    }

    #[test]
    fn openmhz_is_marked_as_recent_calls_and_only_numeric_broadcastify_ids_become_links() {
        // Merged from `openmhz_is_marked_as_recent_calls` and `only_numeric_broadcastify_ids_become_links`; each runs in its own closure.
        (|| {
        let p = ScannerPanel::for_camera(&feeds(), &cam(), Access::default(), None);
        assert!(p.rows().iter().find(|r| r.feed_id == "omhz-1").unwrap().clips_only);
        assert!(!p.rows().iter().find(|r| r.feed_id == "bcfy:1775").unwrap().clips_only);
    })();
        (|| {
        let f = vec![feed("bcfy:12;rm -rf", Service::Police, FeedSource::Broadcastify, 42.89, -78.88, None)];
        let p = ScannerPanel::for_camera(&f, &cam(), Access::default(), None);
        assert_eq!(p.rows()[0].action, RowAction::None, "a malformed id never becomes a URL");
    })();
    }
}
