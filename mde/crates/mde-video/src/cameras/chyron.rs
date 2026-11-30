//! The news chyron: a ticker of weather alerts and public news headlines, kept current. Alerts come
//! first and in red; headlines follow, newest first, from public RSS feeds (headline and source
//! only, linked back to the publisher). Pure model: parsing, ordering, ageing and scrolling.

use super::weather::{Alert, Severity};

/// News older than this is dropped from the ticker.
pub const NEWS_MAX_AGE_SECS: i64 = 12 * 3600;
/// How many headlines to keep per source, so one chatty feed cannot fill the ticker.
pub const PER_SOURCE: usize = 6;
/// Share of the normal scroll speed when only headlines are showing.
pub const CALM_FACTOR: f64 = 0.6;

pub const SEPARATOR: &str = "   ◆   ";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    News,
    Alert(Severity),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub source: String,
    pub text: String,
    /// Unix seconds, when known.
    pub published: Option<i64>,
    /// Alerts: when they end.
    pub expires: Option<i64>,
    pub url: Option<String>,
    /// A short note shown after the text: how old a headline is ("12m"), or when an alert ends ("until 4:00 pm"). Set by [`order`].
    pub note: Option<String>,
    /// A short description from the feed (a headline's summary), for the reading card; plain text.
    pub summary: Option<String>,
}

/// The note a source gets in the scroll while its feed is down (Q11 B): "WIVB: unavailable, retrying".
/// It has no date, so it never ages out and sits after the real headlines.
pub fn down_item(source: &str) -> Item {
    Item { kind: Kind::News, source: source.into(), text: "unavailable, retrying".into(), published: None, expires: None, url: None, note: None, summary: None }
}

impl Item {
    pub fn is_alert(&self) -> bool {
        matches!(self.kind, Kind::Alert(_))
    }

    /// "WIVB: headline" or "LAKE EFFECT SNOW WARNING: Erie".
    pub fn line(&self) -> String {
        let base = if self.is_alert() { self.text.clone() } else { format!("{}: {}", self.source, self.text) };
        match &self.note {
            Some(n) => format!("{base} · {n}"),
            None => base,
        }
    }
}

// ----------------------------------------------------------------- parse ---

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parse an RSS 2.0 feed into news items for `source`. Items without a title are skipped; the
/// publication time is read when it is in RFC 2822 form.
/// A feed description cut to a sentence or two for a card (about 320 characters, at a sentence end when there is one).
pub fn clip_summary(text: &str) -> String {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= 320 {
        return t;
    }
    let cut: String = t.chars().take(320).collect();
    match cut.rfind(|c| c == '.' || c == '!' || c == '?') {
        Some(i) if i > 120 => cut[..=i].to_string(),
        _ => format!("{}…", cut.trim_end()),
    }
}

pub fn parse_rss(xml: &str, source: &str) -> Vec<Item> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return vec![] };
    doc.descendants()
        .filter(|n| n.has_tag_name("item"))
        .filter_map(|it| {
            let child = |tag: &str| it.children().find(|c| c.has_tag_name(tag)).and_then(|c| c.text()).map(|t| t.trim().to_string());
            let title = strip_tags(&child("title")?);
            if title.is_empty() {
                return None;
            }
            let published = child("pubDate").and_then(|d| chrono::DateTime::parse_from_rfc2822(&d).ok()).map(|d| d.timestamp());
            Some(Item { kind: Kind::News, source: source.to_string(), text: title, published, expires: None, url: child("link"), note: None, summary: child("description").map(|d| clip_summary(&strip_tags(&d))).filter(|d| !d.is_empty()) })
        })
        .collect()
}

/// The feed's own channel logo (`<channel><image><url>`): the image a publisher offers for showing with
/// its headlines. http(s) only.
pub fn parse_channel_logo(xml: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let channel = doc.descendants().find(|n| n.has_tag_name("channel"))?;
    let url = channel.children().find(|n| n.has_tag_name("image"))?.children().find(|n| n.has_tag_name("url"))?.text()?.trim().to_string();
    (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
}

/// Turn NWS alerts into ticker items. Minor alerts (a wind advisory) are included but sort after the
/// serious ones.
pub fn alert_items(alerts: &[Alert], now: i64) -> Vec<Item> {
    alerts
        .iter()
        .map(|a| Item {
            kind: Kind::Alert(a.severity),
            source: "NWS".into(),
            text: format!("{}: {}", a.event.to_uppercase(), a.area),
            published: Some(now),
            expires: a.ends.as_deref().and_then(|e| chrono::DateTime::parse_from_rfc3339(e).ok()).map(|d| d.timestamp()),
            url: None,
            note: None,
            summary: None,
        })
        .collect()
}

// --------------------------------------------------- public alert feeds ---

/// NWS county codes (SAME form) for the eight Western New York counties, for the IPAWS filter.
pub const WNY_SAME: [&str; 8] = ["036029", "036063", "036009", "036013", "036003", "036037", "036073", "036121"];

/// Words that put a Great Lakes marine alert near Buffalo (Lake Erie east end, the Niagara River mouth).
pub const MARINE_KEYWORDS: [&str; 4] = ["Buffalo", "Dunkirk", "Niagara River", "Ripley"];

fn severity_of(s: &str) -> Severity {
    match s {
        "Extreme" => Severity::Extreme,
        "Severe" => Severity::Severe,
        "Moderate" => Severity::Moderate,
        "Minor" => Severity::Minor,
        _ => Severity::Unknown,
    }
}

/// OpenFEMA's IPAWS archive (Amber Alerts, civil emergencies and the like, keyless JSON) for alerts
/// sent since `since` (ISO 8601, e.g. `2026-11-28T00:00:00.000z`) that name any WNY county.
pub fn ipaws_url(since: &str) -> String {
    let counties = WNY_SAME.iter().map(|c| format!("contains(originalMessage,'{c}')")).collect::<Vec<_>>().join(" or ");
    let filter = format!("sent ge '{since}' and ({counties}) and status eq 'Actual' and msgType ne 'Cancel'");
    format!("https://www.fema.gov/api/open/v1/IpawsArchivedAlerts?$top=25&$orderby=sent%20desc&$select=id,sent,status,msgType,info&$filter={}", filter.replace(' ', "%20").replace('\'', "%27"))
}

/// Parse an IPAWS reply into alert items. An Amber Alert ("Child Abduction Emergency") is always
/// shown as extreme. Alerts already past their expiry are dropped later by [`order`].
pub fn parse_ipaws(json: &str) -> Vec<Item> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return vec![] };
    let Some(records) = v.get("IpawsArchivedAlerts").and_then(|r| r.as_array()) else { return vec![] };
    records
        .iter()
        .filter_map(|r| {
            let info = r.get("info")?.as_array()?.first()?;
            let event = info.get("event")?.as_str()?.trim().to_string();
            let amber = event.to_lowercase().contains("child abduction") || event.to_lowercase().contains("amber");
            let sev = if amber { Severity::Extreme } else { severity_of(info.get("severity").and_then(|s| s.as_str()).unwrap_or("")) };
            let area = info.get("area").and_then(|a| a.as_array()).and_then(|a| a.first()).and_then(|a| a.get("areaDesc")).and_then(|d| d.as_str()).unwrap_or("");
            let sent = r.get("sent").and_then(|s| s.as_str()).and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map(|d| d.timestamp());
            let expires = info.get("expires").and_then(|s| s.as_str()).and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map(|d| d.timestamp());
            Some(Item { kind: Kind::Alert(sev), source: "IPAWS".into(), text: if area.is_empty() { event.to_uppercase() } else { format!("{}: {}", event.to_uppercase(), area) }, published: sent, expires, url: None, note: None, summary: None })
        })
        .collect()
}

/// NWS marine alerts for the Great Lakes (`alerts/active?region=GL`). An alert covers a list of zones
/// separated by semicolons; only the New York segments that name the Buffalo end of Lake Erie or the
/// Niagara River mouth are kept, and only those are shown ("New Buffalo MI" is Michigan, and Lake
/// St. Clair is not ours).
pub fn parse_marine(json: &str) -> Vec<Item> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return vec![] };
    v["features"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    let p = &f["properties"];
                    let near: Vec<&str> = p["areaDesc"].as_str()?.split(';').map(str::trim).filter(|seg| {
                        let words: Vec<&str> = seg.split(|c: char| !c.is_alphanumeric()).collect();
                        words.contains(&"NY") && MARINE_KEYWORDS.iter().any(|k| seg.split(" to ").any(|part| part.trim_start().starts_with(k)))
                    }).collect();
                    if near.is_empty() {
                        return None;
                    }
                    let event = p["event"].as_str()?.to_uppercase();
                    let expires = p["ends"].as_str().or_else(|| p["expires"].as_str()).and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map(|d| d.timestamp());
                    // Drop the "beyond 5NM off shoreline to US-Canadian border" tail: it is detail, not place.
                    let place = near.iter().map(|s| s.split(" beyond ").next().unwrap_or(s).trim()).collect::<Vec<_>>().join("; ");
                    Some(Item { kind: Kind::Alert(severity_of(p["severity"].as_str().unwrap_or(""))), source: "NWS Marine".into(), text: format!("{event}: {place}"), published: None, expires, url: None, note: None, summary: None })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Where OK on a ticker item goes: the story's own address for news; the NWS Buffalo page for NWS alerts;
/// FEMA's alerts page for IPAWS. Only http(s) addresses are ever returned.
pub fn story_url(p: &Placed) -> Option<String> {
    let url = match (&p.url, p.source.as_str()) {
        (Some(u), _) => Some(u.clone()),
        (None, "NWS") | (None, "NWS Marine") => Some("https://www.weather.gov/buf/".to_string()),
        (None, "IPAWS") => Some("https://www.ready.gov/alerts".to_string()),
        _ => None,
    };
    url.filter(|u| u.starts_with("https://") || u.starts_with("http://"))
}

// -------------------------------------------------------------- ordering ---

fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Alerts (worst first) then news (newest first), with duplicates (the same story from two outlets,
/// or a feed repeating itself) dropped, old news and ended alerts removed, and at most
/// [`PER_SOURCE`] headlines per source.
pub fn order(items: Vec<Item>, now: i64) -> Vec<Item> {
    let mut seen = std::collections::HashSet::new();
    let mut per_source: std::collections::HashMap<String, usize> = Default::default();
    let mut alerts: Vec<Item> = Vec::new();
    let mut news: Vec<Item> = Vec::new();
    for it in items {
        if !seen.insert(norm(&it.text)) {
            continue;
        }
        match it.kind {
            Kind::Alert(_) => {
                if it.expires.is_some_and(|e| e <= now) {
                    continue;
                }
                alerts.push(it);
            }
            Kind::News => {
                if it.published.is_some_and(|p| now - p > NEWS_MAX_AGE_SECS) {
                    continue;
                }
                news.push(it);
            }
        }
    }
    alerts.sort_by(|a, b| b.kind.cmp(&a.kind).then_with(|| a.text.cmp(&b.text)));
    news.sort_by(|a, b| b.published.cmp(&a.published).then_with(|| a.source.cmp(&b.source)));
    let mut kept = Vec::new();
    for n in news {
        let c = per_source.entry(n.source.clone()).or_default();
        if *c < PER_SOURCE {
            *c += 1;
            kept.push(n);
        }
    }
    alerts.into_iter().chain(kept).map(|mut i| {
        i.note = note_for(&i, now);
        i
    }).collect()
}

/// "12m" / "3h" for a headline's age; "until 4:00 pm" (Eastern, by the stored time) for an alert that has an end.
pub fn note_for(i: &Item, now: i64) -> Option<String> {
    match i.kind {
        Kind::News => {
            let age = now - i.published?;
            if age < 90 { Some("now".into()) } else if age < 3600 { Some(format!("{}m", age / 60)) } else { Some(format!("{}h", age / 3600)) }
        }
        Kind::Alert(_) => {
            let end = i.expires?;
            let left = end - now;
            if left <= 0 { return None; }
            Some(if left < 3600 { format!("{} min left", (left + 59) / 60) } else if left < 86_400 { format!("{} h left", (left + 1799) / 3600) } else { format!("{} d left", left / 86_400) })
        }
    }
}

// ---------------------------------------------------------------- ticker ---

#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub text: String,
    pub x: f64,
    pub width: f64,
    pub alert: Option<Severity>,
    /// Who said it (for the logo shown on the left) and where the story lives.
    pub source: String,
    pub url: Option<String>,
}

#[derive(Debug)]
pub struct Ticker {
    items: Vec<Item>,
    offset: f64,
    /// Pixels per second.
    pub speed: f64,
    /// Width of one character in pixels (monospace face, so layout needs no font metrics).
    pub char_px: f64,
    paused: bool,
    /// A fresh list waiting for the scroll to come round to the start of the run (Q8: a newer story
    /// replaces the old one at the next gap, never under the reader's eyes).
    pending: Option<Vec<Item>>,
}

impl Ticker {
    pub fn new(speed: f64, char_px: f64) -> Self {
        Self { items: vec![], offset: 0.0, speed, char_px, paused: false, pending: None }
    }

    /// Replace the items. The scroll position is kept so a refresh does not jump the text back.
    pub fn set_items(&mut self, items: Vec<Item>) {
        // Nothing on show yet (or an identical list): take it now. Otherwise wait for the next wrap.
        if self.items.is_empty() || self.paused_at_start() {
            self.pending = None;
            self.install(items);
        } else if items != self.items {
            self.pending = Some(items);
        } else {
            self.pending = None;
        }
    }

    fn paused_at_start(&self) -> bool {
        self.offset == 0.0
    }

    /// Whether a fresh list is waiting for the next wrap.
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    fn install(&mut self, items: Vec<Item>) {
        self.items = items;
        let total = self.run_width();
        if total > 0.0 {
            self.offset %= total;
        } else {
            self.offset = 0.0;
        }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn set_paused(&mut self, p: bool) {
        self.paused = p;
    }

    fn lines(&self) -> Vec<String> {
        self.items.iter().map(|i| i.line()).collect()
    }

    /// Total width of one pass through all items, including separators.
    pub fn run_width(&self) -> f64 {
        let n = self.char_px * SEPARATOR.chars().count() as f64;
        self.lines().iter().map(|l| l.chars().count() as f64 * self.char_px + n).sum()
    }

    /// Calm: headlines only, no alert showing (Q10 B): the bar scrolls more slowly and is drawn dimmer.
    pub fn is_calm(&self) -> bool {
        !self.items.is_empty() && !self.items.iter().any(|i| matches!(i.kind, Kind::Alert(_)))
    }

    /// The scroll speed now: `speed`, or `CALM_FACTOR` of it when calm.
    pub fn effective_speed(&self) -> f64 {
        if self.is_calm() { self.speed * CALM_FACTOR } else { self.speed }
    }

    pub fn advance(&mut self, dt_secs: f64) {
        if self.paused || self.items.is_empty() {
            return;
        }
        let total = self.run_width();
        if total > 0.0 {
            let next = self.offset + self.effective_speed() * dt_secs.max(0.0);
            if next >= total {
                // The run came round: the waiting list replaces this one at the gap.
                if let Some(p) = self.pending.take() {
                    self.items = p;
                    self.offset = 0.0;
                    return;
                }
            }
            self.offset = next % total;
        }
    }

    /// The item at the left edge of a bar `width` px wide: the first one whose text has not fully scrolled
    /// out. This is the "source being displayed" for the logo, and the story OK opens.
    pub fn current(&self, width: f64) -> Option<Placed> {
        self.layout(width).into_iter().find(|p| p.x + p.width > 0.0)
    }

    /// The pieces of text to draw across a bar `width` px wide at the current scroll position. The run
    /// repeats seamlessly, so a short list still fills the bar.
    pub fn layout(&self, width: f64) -> Vec<Placed> {
        let total = self.run_width();
        if self.items.is_empty() || total <= 0.0 {
            return vec![];
        }
        let sep = self.char_px * SEPARATOR.chars().count() as f64;
        let mut out = Vec::new();
        let mut start = -self.offset;
        while start < width {
            let mut x = start;
            for it in &self.items {
                let line = it.line();
                let w = line.chars().count() as f64 * self.char_px;
                if x + w > 0.0 && x < width {
                    out.push(Placed { text: line, x, width: w, alert: if let Kind::Alert(s) = it.kind { Some(s) } else { None }, source: it.source.clone(), url: it.url.clone() });
                }
                x += w + sep;
            }
            start += total;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIVB: &str = r#"<?xml version="1.0"?><rss version="2.0" xmlns:content="x"><channel><title>WIVB</title>
      <item><title>Lake effect snow bands set to hit the Southtowns &amp; Chautauqua</title><link>https://www.wivb.com/a</link><pubDate>Sat, 28 Nov 2026 22:00:00 +0000</pubDate></item>
      <item><title><![CDATA[Bills <b>rally</b> past the Jets]]></title><link>https://www.wivb.com/b</link><pubDate>Sat, 28 Nov 2026 20:00:00 +0000</pubDate></item>
      <item><title>   </title></item>
      <item><link>https://www.wivb.com/notitle</link></item></channel></rss>"#;

    fn n(source: &str, text: &str, published: i64) -> Item {
        Item { kind: Kind::News, source: source.into(), text: text.into(), published: Some(published), expires: None, url: None, note: None, summary: None }
    }

    fn a(sev: Severity, text: &str, expires: Option<i64>) -> Item {
        Item { kind: Kind::Alert(sev), source: "NWS".into(), text: text.into(), published: Some(0), expires, url: None, note: None, summary: None }
    }

    #[test]
    fn rss_headlines_parse_cleanly_and_alerts_come_first_worst_first_then_news_newest_first() {
        // Merged from `rss_headlines_parse_cleanly` and `alerts_come_first_worst_first_then_news_newest_first`; each runs in its own closure.
        (|| {
        let items = parse_rss(WIVB, "WIVB");
        assert_eq!(items.len(), 2, "blank and missing titles are skipped");
        assert_eq!(items[0].text, "Lake effect snow bands set to hit the Southtowns & Chautauqua", "entities decoded");
        assert_eq!(items[1].text, "Bills rally past the Jets", "markup stripped from CDATA");
        assert_eq!(items[0].url.as_deref(), Some("https://www.wivb.com/a"));
        assert!(items[0].published.is_some());
        assert_eq!(items[0].line(), "WIVB: Lake effect snow bands set to hit the Southtowns & Chautauqua");
        assert!(parse_rss("not xml", "x").is_empty());
    })();
        (|| {
        let now = 1_000_000;
        let out = order(vec![n("WKBW", "old story", now - 7200), a(Severity::Minor, "WIND ADVISORY: Erie", None), n("WIVB", "new story", now - 60), a(Severity::Severe, "LAKE EFFECT SNOW WARNING: Erie", None)], now);
        let lines: Vec<String> = out.iter().map(|i| format!("{}: {}", i.source, i.text)).collect();
        assert_eq!(lines, vec!["NWS: LAKE EFFECT SNOW WARNING: Erie", "NWS: WIND ADVISORY: Erie", "WIVB: new story", "WKBW: old story"], "alerts first (worst first), then news newest first");
    })();
    }

    #[test]
    fn stale_news_and_ended_alerts_are_dropped_and_the_same_story_is_shown_once_and_one_feed_cannot_flood() {
        // Merged from `stale_news_and_ended_alerts_are_dropped` and `the_same_story_is_shown_once_and_one_feed_cannot_flood`; each runs in its own closure.
        (|| {
        let now = 1_000_000;
        let out = order(vec![n("A", "ancient", now - NEWS_MAX_AGE_SECS - 1), n("A", "fresh", now - 10), a(Severity::Severe, "ended", Some(now - 1)), a(Severity::Severe, "still on", Some(now + 100))], now);
        let t: Vec<&str> = out.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(t, vec!["still on", "fresh"]);
    })();
        (|| {
        let now = 1_000_000;
        let mut v = vec![n("WIVB", "Bills win!", now - 5), n("WGRZ", "Bills win", now - 6)];
        for i in 0..20 {
            v.push(n("WKBW", &format!("story {i}"), now - 100 - i));
        }
        let out = order(v, now);
        assert_eq!(out.iter().filter(|i| norm(&i.text) == "billswin").count(), 1, "duplicates across outlets collapse");
        assert_eq!(out.iter().filter(|i| i.source == "WKBW").count(), PER_SOURCE);
    })();
    }

    #[test]
    fn nws_alerts_become_red_items_with_their_end_time() {
        let al = vec![Alert { id: "1".into(), event: "Lake Effect Snow Warning".into(), severity: Severity::Severe, headline: String::new(), area: "Southern Erie".into(), ends: Some("2026-11-30T12:00:00-05:00".into()), zones: vec![], polygon: vec![] }];
        let it = alert_items(&al, 100);
        assert_eq!(it[0].line(), "LAKE EFFECT SNOW WARNING: Southern Erie");
        assert_eq!(it[0].kind, Kind::Alert(Severity::Severe));
        assert!(it[0].expires.is_some());
    }

    fn ticker() -> Ticker {
        let mut t = Ticker::new(100.0, 10.0);
        t.set_items(vec![a(Severity::Severe, "WARNING", None), n("WIVB", "short", 0)]);
        t
    }

    #[test]
    fn headlines_show_their_age_and_alerts_the_time_left_and_the_ticker_scrolls_left_and_wraps_seamlessly() {
        // Merged from `headlines_show_their_age_and_alerts_the_time_left` and `the_ticker_scrolls_left_and_wraps_seamlessly`; each runs in its own closure.
        (|| {
        let now = 1_000_000;
        let out = order(vec![n("A", "just now story", now - 30), n("B", "recent story", now - 12 * 60), n("C", "older story", now - 3 * 3600 - 10), a(Severity::Severe, "WARNING: Erie", Some(now + 3 * 3600)), a(Severity::Severe, "ALERT B", Some(now + 20 * 60)), a(Severity::Severe, "ALERT C", None)], now);
        let line = |t: &str| out.iter().find(|i| i.text == t).unwrap().line();
        assert_eq!(line("just now story"), "A: just now story · now");
        assert_eq!(line("recent story"), "B: recent story · 12m");
        assert_eq!(line("older story"), "C: older story · 3h");
        assert_eq!(line("WARNING: Erie"), "WARNING: Erie · 3 h left");
        assert_eq!(line("ALERT B"), "ALERT B · 20 min left");
        assert_eq!(line("ALERT C"), "ALERT C", "no end time, no note");
    })();
        (|| {
        let mut t = ticker();
        let total = t.run_width();
        let first = t.layout(400.0);
        assert!(first.iter().any(|p| p.alert == Some(Severity::Severe)), "alerts are marked for red");
        t.advance(1.0);
        let moved = t.layout(400.0);
        let x_of = |l: &[Placed], text: &str| l.iter().find(|p| p.text == text).map(|p| p.x);
        let (before, after) = (x_of(&first, "WIVB: short").unwrap(), x_of(&moved, "WIVB: short").unwrap());
        assert!((after - (before - 100.0)).abs() < 1e-9, "100 px/s to the left: {before} -> {after}");
        t.advance(total / 100.0);
        assert!(t.layout(400.0).iter().all(|p| p.x < 400.0), "after a full pass it has wrapped, not run off");
    })();
    }

    #[test]
    fn a_short_list_still_fills_the_bar_and_a_refresh_keeps_the_scroll_position_and_an_empty_list_is_harmless() {
        // Merged from `a_short_list_still_fills_the_bar` and `a_refresh_keeps_the_scroll_position_and_an_empty_list_is_harmless`; each runs in its own closure.
        (|| {
        let t = ticker();
        let placed = t.layout(2000.0);
        assert!(placed.len() > 2, "the run repeats to cover the width");
        assert!(placed.iter().all(|p| p.x < 2000.0));
    })();
        (|| {
        let mut t = ticker();
        t.advance(0.5);
        let x0 = t.layout(300.0)[0].x;
        t.set_items(vec![a(Severity::Severe, "WARNING", None), n("WIVB", "short", 0), n("WKBW", "one more", 0)]);
        assert!((t.layout(300.0)[0].x - x0).abs() < 1e-9, "the text does not jump back on refresh");
        let mut e = Ticker::new(100.0, 10.0);
        e.advance(5.0);
        assert!(e.layout(300.0).is_empty());
        assert_eq!(e.run_width(), 0.0);
    })();
    }

    #[test]
    fn a_newer_list_waits_for_the_next_gap_then_replaces__and_a_down_source_shows_a_note_that_sits_after_the_hea() {
        // Merged from `a_newer_list_waits_for_the_next_gap_then_replaces_the_old_one` and `a_down_source_shows_a_note_that_sits_after_the_headlines`; each runs in its own closure.
        (|| {
        let mut t = ticker();
        t.advance(0.5);
        let before = t.items().len();
        t.set_items(vec![n("NEW", "fresh story", 0)]);
        assert!(t.has_pending());
        assert_eq!(t.items().len(), before, "the old list stays on screen mid-scroll");
        t.advance(0.1);
        assert_eq!(t.items().len(), before, "still the old list before the run comes round");
        let total = t.run_width();
        t.advance(total / t.speed + 1.0);
        assert!(!t.has_pending());
        assert_eq!(t.items().len(), 1, "swapped in at the wrap");
        assert_eq!(t.items()[0].source, "NEW");
    })();
        (|| {
        let now = 1_000_000;
        let ordered = order(vec![down_item("WIVB"), n("WKBW", "real story", now - 60), a(Severity::Severe, "WARNING", None)], now);
        let lines: Vec<String> = ordered.iter().map(|i| i.line()).collect();
        assert_eq!(lines.last().unwrap(), "WIVB: unavailable, retrying", "{lines:?}");
        assert!(lines[0].starts_with("WARNING"), "alerts still come first: {lines:?}");
    })();
    }

    #[test]
    fn with_no_alerts_the_bar_is_calm_slower_and_dimmer_and_pausing_stops_the_scroll() {
        // Merged from `with_no_alerts_the_bar_is_calm_slower_and_dimmer` and `pausing_stops_the_scroll`; each runs in its own closure.
        (|| {
        let mut calm = Ticker::new(100.0, 10.0);
        calm.set_items(vec![n("WIVB", "a story", 0)]);
        assert!(calm.is_calm());
        assert!((calm.effective_speed() - 100.0 * CALM_FACTOR).abs() < 1e-9);
        let mut alerting = Ticker::new(100.0, 10.0);
        alerting.set_items(vec![a(Severity::Severe, "WARNING", None), n("WIVB", "a story", 0)]);
        assert!(!alerting.is_calm());
        assert_eq!(alerting.effective_speed(), 100.0);
        assert!(!Ticker::new(100.0, 10.0).is_calm(), "an empty bar is not 'calm', it is loading");
    })();
        (|| {
        let mut t = ticker();
        t.set_paused(true);
        let x0 = t.layout(300.0)[0].x;
        t.advance(10.0);
        assert_eq!(t.layout(300.0)[0].x, x0);
    })();
    }

    #[test]
    fn a_feeds_own_logo_is_read_from_the_channel_image_and_stories_open_at_the_publisher_and_alerts_at_the_we() {
        // Merged from `a_feeds_own_logo_is_read_from_the_channel_image` and `stories_open_at_the_publisher_and_alerts_at_the_weather_service`; each runs in its own closure.
        (|| {
        let xml = r#"<rss version="2.0"><channel><title>X</title><image><url>https://www.wivb.com/logo.png?w=32</url><title>X</title></image><item><title>a</title></item></channel></rss>"#;
        assert_eq!(parse_channel_logo(xml).as_deref(), Some("https://www.wivb.com/logo.png?w=32"));
        assert_eq!(parse_channel_logo("<rss><channel><title>X</title></channel></rss>"), None, "no image, no logo");
        let bad = r#"<rss><channel><image><url>javascript:alert(1)</url></image></channel></rss>"#;
        assert_eq!(parse_channel_logo(bad), None, "only http(s) logos");
        assert_eq!(parse_channel_logo("not xml"), None);
    })();
        (|| {
        let mk = |source: &str, url: Option<&str>| Placed { text: "t".into(), x: 0.0, width: 10.0, alert: None, source: source.into(), url: url.map(String::from) };
        assert_eq!(story_url(&mk("WIVB", Some("https://www.wivb.com/a"))).as_deref(), Some("https://www.wivb.com/a"));
        assert_eq!(story_url(&mk("NWS", None)).as_deref(), Some("https://www.weather.gov/buf/"));
        assert_eq!(story_url(&mk("NWS Marine", None)).as_deref(), Some("https://www.weather.gov/buf/"));
        assert_eq!(story_url(&mk("IPAWS", None)).as_deref(), Some("https://www.ready.gov/alerts"));
        assert_eq!(story_url(&mk("WKBW", None)), None, "no address, nothing to open");
        assert_eq!(story_url(&mk("WIVB", Some("javascript:alert(1)"))), None, "only web addresses");
        assert_eq!(story_url(&mk("WIVB", Some("file:///etc/passwd"))), None);
    })();
    }

    #[test]
    fn the_current_item_is_the_one_at_the_left_edge_with_its_source_and_story() {
        let mut t = Ticker::new(100.0, 10.0);
        let mut first = n("WIVB", "first story", 0);
        first.url = Some("https://www.wivb.com/a".into());
        t.set_items(vec![first, n("WKBW", "second story", 0)]);
        let cur = t.current(600.0).unwrap();
        assert_eq!((cur.source.as_str(), cur.url.as_deref()), ("WIVB", Some("https://www.wivb.com/a")));
        // (This list has no alert, so the bar is calm and scrolls at CALM_FACTOR of the speed.)
        t.advance((("WIVB: first story".chars().count() as f64) * 10.0 + 5.0) / (100.0 * CALM_FACTOR));
        t.advance((("WIVB: first story".chars().count() as f64) * 10.0 + 5.0) / 100.0);
        assert_eq!(t.current(600.0).unwrap().source, "WKBW");
        assert!(Ticker::new(100.0, 10.0).current(600.0).is_none());
    }

    const IPAWS: &str = r#"{"IpawsArchivedAlerts":[
      {"id":"1","sent":"2026-11-28T01:55:14.000Z","info":[{"event":"Child Abduction Emergency","severity":"Severe","expires":"2026-11-29T01:55:14-05:00","area":[{"areaDesc":"Erie, NY"}]}]},
      {"id":"2","sent":"2026-11-28T02:00:00.000Z","info":[{"event":"Civil Emergency Message","severity":"Moderate","area":[{"areaDesc":"Niagara, NY"}]}]},
      {"id":"3","info":[]},{"id":"4"}]}"#;

    #[test]
    fn ipaws_records_become_alert_items_and_amber_is_alwa_and_the_ipaws_query_names_every_wny_county_and_only_ac() {
        // Merged from `ipaws_records_become_alert_items_and_amber_is_always_extreme` and `the_ipaws_query_names_every_wny_county_and_only_actual_alerts`; each runs in its own closure.
        (|| {
        let items = parse_ipaws(IPAWS);
        assert_eq!(items.len(), 2, "records with no info are skipped");
        assert_eq!(items[0].kind, Kind::Alert(Severity::Extreme), "an Amber Alert is extreme whatever the feed says");
        assert_eq!(items[0].line(), "CHILD ABDUCTION EMERGENCY: Erie, NY");
        assert_eq!(items[1].kind, Kind::Alert(Severity::Moderate));
        assert!(items[0].expires.is_some() && items[1].expires.is_none());
        assert!(parse_ipaws("bad").is_empty());
    })();
        (|| {
        let u = ipaws_url("2026-11-28T00:00:00.000z");
        assert!(u.starts_with("https://www.fema.gov/api/open/v1/IpawsArchivedAlerts"));
        for c in WNY_SAME {
            assert!(u.contains(c), "{c}");
        }
        assert!(u.contains("Actual") && !u.contains(' '), "encoded and Actual only");
    })();
    }

    const MARINE: &str = r#"{"features":[
      {"properties":{"event":"Small Craft Advisory","severity":"Minor","areaDesc":"Ripley to Dunkirk NY; Dunkirk to Buffalo NY","ends":"2026-11-29T18:00:00-05:00"}},
      {"properties":{"event":"Gale Warning","severity":"Severe","areaDesc":"Lake Superior west of Marquette"}},
      {"properties":{"event":"Small Craft Advisory","severity":"Minor","areaDesc":"New Buffalo MI to St Joseph MI; Michigan City IN to New Buffalo MI"}},
      {"properties":{"event":"Small Craft Advisory","severity":"Minor","areaDesc":"Lake St. Clair Open Lake (U.S. Portion); Michigan Waters of Lake Erie from Detroit River to North Cape MI"}},
      {"properties":{"event":"Gale Watch","severity":"Moderate","areaDesc":"Niagara River to Hamlin Beach NY beyond 5NM off shoreline to US-Canadian border; Hamlin Beach to Sodus Bay NY beyond 5NM off shoreline to US-Canadian border"}}]}"#;

    #[test]
    fn marine_alerts_are_kept_only_for_new_york_waters_ne_and_all_three_alert_sources_sort_together_worst_first() {
        // Merged from `marine_alerts_are_kept_only_for_new_york_waters_near_buffalo_and_shortened` and `all_three_alert_sources_sort_together_worst_first`; each runs in its own closure.
        (|| {
        let items = parse_marine(MARINE);
        let t: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(t, vec!["SMALL CRAFT ADVISORY: Ripley to Dunkirk NY; Dunkirk to Buffalo NY", "GALE WATCH: Niagara River to Hamlin Beach NY"], "{t:?}");
        assert!(items[0].expires.is_some());
        assert_eq!(items[0].source, "NWS Marine");
    })();
        (|| {
        let now = 1_795_000_000;
        let mut all = parse_ipaws(IPAWS);
        all.extend(parse_marine(MARINE));
        all.push(n("WIVB", "a headline", now - 5));
        let out = order(all, now - 1_000_000_000_i64.min(now));
        assert!(out[0].is_alert() && out.last().unwrap().kind == Kind::News, "alerts first, news last");
        assert_eq!(out[0].kind, Kind::Alert(Severity::Extreme));
    })();
    }

    /// Live: `cargo test -p mde-video live_news -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_news() {
        use std::io::Read;
        let feeds = [("WIVB", "https://www.wivb.com/feed/"), ("WKBW", "https://www.wkbw.com/index.rss"), ("WGRZ", "https://www.wgrz.com/feeds/syndication/rss/news/local"), ("NPR", "https://feeds.npr.org/1001/rss.xml"), ("Buffalo News", "https://buffalonews.com/search/?f=rss&t=article&c=news/local&l=10&s=start_time&sd=desc"), ("Buffalo Rising", "https://www.buffalorising.com/feed/")];
        let mut all = Vec::new();
        for (name, url) in feeds {
            let resp = ureq::get(url).set("User-Agent", "neighbourhood-video news").set("Accept", "*/*").timeout(std::time::Duration::from_secs(15)).call();
            if let Err(e) = &resp { println!("{name}: request failed: {e}"); }
            let body = resp.ok().and_then(|r| {
                let mut b = Vec::new();
                r.into_reader().take(3_000_000).read_to_end(&mut b).ok()?;
                Some(String::from_utf8_lossy(&b).into_owned())
            });
            let items = body.map(|b| parse_rss(&b, name)).unwrap_or_default();
            println!("{name}: {} headlines", items.len());
            all.extend(items);
        }
        let now = chrono::Utc::now().timestamp();
        let ordered = order(all, now);
        for i in ordered.iter().take(8) {
            println!("  {}", i.line());
        }
        assert!(ordered.len() >= 6, "at least a few feeds answer");
    }

    #[test]
    fn a_feed_entrys_description_becomes_a_clean_short_summary_and_a_missing_one_is_none() {
        let xml = "<rss><channel><item><title>Big storm</title><link>https://x/1</link><description><![CDATA[<p>Snow is <b>coming</b> tonight.   Expect delays.</p>]]></description></item><item><title>No text</title></item></channel></rss>";
        let items = parse_rss(xml, "WIVB");
        assert_eq!(items[0].summary.as_deref(), Some("Snow is coming tonight. Expect delays."));
        assert_eq!(items[1].summary, None);
        // A long description is cut at a sentence end near the limit.
        let long = format!("{} End of sentence. {}", "word ".repeat(60), "more ".repeat(40));
        let c = clip_summary(&long);
        assert!(c.chars().count() <= 321, "{}", c.chars().count());
        assert!(c.ends_with('.') || c.ends_with('…'), "{c}");
        assert_eq!(clip_summary("  short   text "), "short text");
    }
}
