//! Home's updates: one large, artwork-led update at a time, changing every four seconds (the picture fills the card: a dimmed
//! backdrop wash, the poster large beside the words). Sources, in order: system notices, WNY Now weather alerts, what you were
//! watching, new on the server, new series to add, WNY Now news, aircraft, border waits and current conditions; an "all quiet"
//! card when there is nothing. With the focus on the card, Left and Right step through it (and it holds still); OK opens the
//! update. Everything that decides what is shown (slides, order, timing, counter) is a plain function, tested without a window.

use gtk::prelude::*;
use gtk4 as gtk;
use leanback::notify::{Kind, Notice};
use leanback::screen::ShelfCard;
use nv::cameras::{aircraft, border, chyron, chyron_feed, geo, live, tour, weather};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;

/// How long each update stays up.
pub const SLIDE_MS: u64 = 4000;
/// The magazine face for headlines (installed on the box), falling back to any serif.
const SERIF: &str = "\"IBM Plex Serif\", \"Noto Serif\", serif";
const WNY_REFRESH_SECS: u64 = 600;

/// An aircraft in focus for the wireframe (equal when it is the same aircraft).
#[derive(Debug, Clone)]
pub struct Plane(pub aircraft3d::panel::Focus);

impl PartialEq for Plane {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

fn plane(a: &aircraft::Aircraft) -> Plane {
    Plane(aircraft3d::panel::Focus {
        id: a.hex.clone(),
        kind: a.kind.clone(),
        callsign: a.callsign.clone(),
        registration: a.registration.clone(),
        description: a.description.clone(),
        operator: a.operator.clone(),
        track_deg: a.track_deg,
        vertical_rate_fpm: a.vertical_rate_fpm.map(|v| v as f64),
        ground_speed_kt: a.ground_speed_kt,
        squawk: a.squawk.clone(),
        emergency: a.emergency,
    })
}

/// What OK does on an update.
#[derive(Debug, Clone, PartialEq)]
pub enum Open {
    Nothing,
    Settings,
    Wny,
    /// Start a library item: (id, title).
    Play(String, String),
    /// A show's episode page: (spec, title).
    Show(String, String),
    /// The Sonarr request page for a new series (its TVDB id): OK there adds it.
    Request(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Amber,
    Red,
    Blue,
    Green,
}

impl Tone {
    fn class(self) -> &'static str {
        match self {
            Tone::Amber => "lb-up-amber",
            Tone::Red => "lb-up-red",
            Tone::Blue => "lb-up-blue",
            Tone::Green => "lb-up-green",
        }
    }
}

/// The colour of the frame round the card: grey normally; a warning colour for an alert or emergency; marquee lights for media
/// added in the last 24 hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    Grey,
    Red,
    Amber,
    Blue,
    Marquee,
}

impl Frame {
    fn class(self) -> &'static str {
        match self {
            Frame::Grey => "lb-frame-grey",
            Frame::Red => "lb-frame-red",
            Frame::Amber => "lb-frame-amber",
            Frame::Blue => "lb-frame-blue",
            Frame::Marquee => "lb-frame-marquee",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Slide {
    pub tag: String,
    pub title: String,
    pub line: String,
    pub blurb: String,
    pub art: Option<String>,
    pub tone: Tone,
    pub open: Open,
    /// Text-only magazine layout (news: no picture, the words carry the card).
    pub magazine: bool,
    /// How old a news headline is ("12 min ago").
    pub age: String,
    /// An aircraft slide shows its spinning wireframe where the poster would be.
    pub plane: Option<Plane>,
    pub frame: Frame,
    /// A new Extreme or Severe alert, or an aircraft emergency: the carousel jumps to it once and holds 12 seconds.
    pub urgent: bool,
    /// A stable id, so an urgent slide is only jumped to once.
    pub key: String,
    /// How long it stays (0: the usual four seconds). Service cards stay twice as long.
    pub hold_ms: u64,
    /// For a card that opens Settings: the row that fixes it ("" opens Settings where it was).
    pub settings_row: &'static str,
}

fn slide(tag: &str, title: &str, line: &str, blurb: &str, art: Option<String>, tone: Tone, open: Open) -> Slide {
    Slide { tag: tag.into(), title: title.into(), line: line.into(), blurb: blurb.into(), art, tone, open, magazine: false, age: String::new(), plane: None, frame: Frame::Grey, urgent: false, key: String::new(), hold_ms: 0, settings_row: "" }
}

/// How long a service card stays: twice the usual.
pub const SERVICE_MS: u64 = SLIDE_MS * 2;
/// How long a service counts as "busy" after its last change.
const BUSY_MS: u64 = 40_000;

/// What the pop-ins used to show, as plain inputs for the service cards.
#[derive(Debug, Clone, Default)]
pub struct Services {
    pub cache: Vec<(String, u8, String)>,
    pub cache_failed: usize,
    pub prowlarr: Option<mde_media_core::arr::ProwlarrSnapshot>,
    pub nzb: Option<mde_media_core::arr::NzbSnapshot>,
    /// (name, line) for Sonarr, Radarr and the rest, from the server report.
    pub health: Vec<(String, String)>,
    /// The server report's rows (label, value).
    pub host: Vec<(String, String)>,
    /// (service, host:port).
    pub addresses: Vec<(String, String)>,
    /// "Checked 12:31", from the poller.
    pub checked: String,
}

/// Split a health line ("OK · v4.0.1 · detail", "2 issues · v4", "Not reachable · why") into (status, version, issues, detail).
pub fn parse_health(line: &str) -> (String, String, String, String) {
    let parts: Vec<&str> = line.split(" \u{b7} ").collect();
    let first = parts.first().copied().unwrap_or("");
    let down = first.starts_with("Not reachable");
    let version = parts.iter().find(|p| p.starts_with('v') && p[1..].chars().next().is_some_and(|c| c.is_ascii_digit())).map(|v| v.to_string()).unwrap_or_default();
    let detail = parts.iter().skip(1).filter(|p| **p != version).cloned().collect::<Vec<_>>().join("  \u{b7}  ");
    let issues = if down { String::new() } else if first == "OK" { "None".into() } else { first.to_string() };
    (if down { "Not reachable".into() } else { "Online".into() }, version, issues, detail)
}

/// The standard block every service card carries: status, version, address, issues and when it was last checked.
pub fn standard_block(name: &str, sv: &Services) -> Vec<String> {
    let line = sv.health.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, l)| l.as_str());
    let mut out = Vec::new();
    match line {
        Some(l) => {
            let (status, version, issues, detail) = parse_health(l);
            out.push(format!("Status  \u{b7}  {status}"));
            if !version.is_empty() {
                out.push(format!("Version  \u{b7}  {version}"));
            }
            if !issues.is_empty() {
                out.push(format!("Issues  \u{b7}  {issues}"));
            }
            if !detail.is_empty() {
                out.push(format!("Detail  \u{b7}  {detail}"));
            }
        }
        None => out.push("Status  \u{b7}  No report yet".to_string()),
    }
    if let Some((_, a)) = sv.addresses.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        out.push(format!("Address  \u{b7}  {a}"));
    }
    if !sv.checked.is_empty() {
        out.push(sv.checked.clone());
    }
    out
}

/// One orange service card.
fn service(tag: &str, title: &str, line: &str, blurb: String, icon_tag: &str, red: bool) -> Slide {
    let mut sl = slide(tag, title, line, &blurb, None, if red { Tone::Red } else { Tone::Amber }, Open::Settings);
    sl.frame = if red { Frame::Red } else { Frame::Amber };
    sl.hold_ms = SERVICE_MS;
    sl.key = format!("svc:{icon_tag}");
    sl
}

/// The service cards for what is going on now, one per busy service (Ring Cache, Prowlarr, NZBGet, Sonarr/Radarr, the server). Pure:
/// `prowlarr_busy` says Prowlarr did something lately (the caller keeps that clock).
pub fn service_slides(sv: &Services, prowlarr_busy: bool) -> Vec<Slide> {
    let mut out = Vec::new();
    if !sv.cache.is_empty() || sv.cache_failed > 0 {
        let first = sv.cache.first().map(|(t, p, _)| format!("{t}  \u{b7}  {p}%")).unwrap_or_default();
        let n = sv.cache.len();
        let blurb = sv.cache.iter().take(4).map(|(t, p, sp)| format!("{t}  \u{b7}  {p}%{}", if sp.is_empty() { String::new() } else { format!("  \u{b7}  {sp}") })).collect::<Vec<_>>().join("\n");
        let line = if n == 0 { format!("{} failed", sv.cache_failed) } else { format!("{n} caching now") };
        let _ = first;
        let blurb = [blurb, format!("Status  \u{b7}  {}", if sv.cache_failed > 0 && n == 0 { "Failed" } else { "Caching" }), format!("Jobs  \u{b7}  {n} running, {} failed", sv.cache_failed)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
        out.push(service("RING CACHE", "Ring Cache", &line, blurb, "cache", sv.cache_failed > 0 && n == 0));
    }
    if let Some(p) = &sv.prowlarr {
        let failing = p.failing();
        if prowlarr_busy || failing > 0 {
            let on = p.indexers.iter().filter(|i| i.enabled).count();
            let line = format!("{}  \u{b7}  {on} indexer{}", p.word(), if on == 1 { "" } else { "s" });
            let mut lines: Vec<String> = p.indexers.iter().take(4).map(|i| {
                let (state, facts, _) = crate::prowlarr_widget::indexer_lines(i);
                format!("{}  \u{b7}  {state}  \u{b7}  {facts}", i.name)
            }).collect();
            if let Some(l) = &p.last {
                lines.push(l.clone());
            }
            lines.extend(standard_block("Prowlarr", sv));
            out.push(service("PROWLARR", "Prowlarr", &line, lines.join("\n"), "prowlarr", failing > 0));
        }
    }
    if let Some(n) = &sv.nzb {
        if n.active() > 0 || (n.paused && !n.queue.is_empty()) {
            let line = if n.paused { "Paused".to_string() } else { format!("{}  \u{b7}  {} left", crate::nzbget_widget::speed_text(n.rate_bps), crate::nzbget_widget::size_text(n.remaining_mb)) };
            let mut lines: Vec<String> = n.queue.iter().take(3).map(|q| format!("{}  \u{b7}  {}%", q.name, q.percent)).collect();
            if let Some(s) = &n.server {
                lines.push(format!("{}  \u{b7}  {}", s.address(), s.detail()));
            }
            lines.extend(standard_block("NZBGet", sv));
            out.push(service("NZBGET", "NZBGet downloads", &line, lines.join("\n"), "nzbget", false));
        }
    }
    for (name, line) in &sv.health {
        let down = line.starts_with("Not reachable");
        let issues = line.contains("issue");
        if (down || issues) && matches!(name.as_str(), "Sonarr" | "Radarr") {
            out.push(service(&name.to_uppercase(), name, line.split(" \u{b7} ").next().unwrap_or(line), standard_block(name, sv).join("\n"), &name.to_lowercase(), down));
        }
    }
    let host_wants = |label: &str| sv.host.iter().find(|(l, _)| l.starts_with(label)).map(|(_, v)| v.clone());
    let waiting = host_wants("OS updates").is_some_and(|v| v.contains("waiting")) || host_wants("Container updates").is_some_and(|v| v.contains("waiting") && !v.starts_with("None"));
    let pods_sick = host_wants("Containers").is_some_and(|v| v.contains("need attention"));
    let nearly_full = sv.host.iter().any(|(l, v)| l.starts_with("Disk") && v.contains("nearly full"));
    let unreachable = sv.host.iter().any(|(l, v)| l == "Server" && v.starts_with("Not reachable"));
    if waiting || nearly_full || unreachable || pods_sick {
        let line = if unreachable { "Not reachable".to_string() } else if nearly_full { "A disk is nearly full".to_string() } else if pods_sick { "A service needs attention".to_string() } else { "Updates waiting".to_string() };
        let blurb = sv.host.iter().filter(|(l, _)| l.starts_with("System") || l.starts_with("Disk") || l.contains("updates") || l.starts_with("Restart") || l == "Containers").map(|(l, v)| format!("{l}  \u{b7}  {v}")).collect::<Vec<_>>().join("\n");
        let mut blurb = blurb;
        let status = if unreachable { "Not reachable" } else { "Online" };
        blurb = format!("Status  \u{b7}  {status}\n{blurb}");
        if let Some((_, a)) = sv.addresses.iter().find(|(n, _)| n == "Jellyfin") {
            blurb.push_str(&format!("\nAddress  \u{b7}  {}", a.split(':').next().unwrap_or(a)));
        }
        if !sv.checked.is_empty() {
            blurb.push_str(&format!("\n{}", sv.checked));
        }
        out.push(service("BACK END SERVER", "Server", &line, blurb, "server", unreachable || nearly_full || pods_sick));
    }
    out
}

/// What WNY Now knows right now (fetched in the background).
#[derive(Debug, Clone, Default)]
pub struct Wny {
    pub alerts: Vec<weather::Alert>,
    pub news: Vec<chyron::Item>,
    pub aircraft: Vec<aircraft::Aircraft>,
    pub border: Vec<(String, border::Crossing)>,
    pub conditions: Option<weather::Conditions>,
}

fn card_slide(tag: &str, c: &ShelfCard, tone: Tone) -> Slide {
    let play = c.play.clone().unwrap_or_default();
    let open = match (play.strip_prefix(crate::jf::PLAY_PREFIX), play.strip_prefix("show:")) {
        (Some(id), _) => Open::Play(id.to_string(), c.title.clone()),
        (_, Some(spec)) => Open::Show(spec.to_string(), c.title.clone()),
        _ => Open::Nothing,
    };
    slide(tag, &c.title, &c.subtitle, &c.blurb, c.art_url.clone(), tone, open)
}

fn alert_tone(s: weather::Severity) -> Tone {
    match s {
        weather::Severity::Extreme | weather::Severity::Severe => Tone::Red,
        weather::Severity::Moderate => Tone::Amber,
        _ => Tone::Blue,
    }
}

fn wait_text(c: &border::Crossing) -> String {
    format!("{} {}", c.name, border::label(&c.passenger))
}

/// The conditions line, e.g. "34\u{b0}F  wind 12 mph".
/// The live radar picture over the Buffalo area (NOAA's map service): the real art for weather cards.
fn radar_art() -> String {
    weather::radar_url(weather::area_bbox(), 900)
}

fn conditions_slide(c: &weather::Conditions) -> Slide {
    let temp = c.temp_f.map(|t| format!("{}\u{b0}F", t.round() as i64)).unwrap_or_else(|| "Buffalo".into());
    slide("BUFFALO NOW", &temp, &c.summary, &weather::badge(c), Some(radar_art()), Tone::Blue, Open::Wny)
}

/// Every slide, in order. `notices` are the unread-first system notices; empty sources are skipped; nothing at all gives the
/// "all quiet" card.
pub fn build_slides(notices: &[Notice], resume: &[ShelfCard], recent: &[(ShelfCard, i64)], series: &[mde_media_core::tvmaze::NewShow], wny: &Wny, today: chrono::NaiveDate, now_unix: i64) -> Vec<Slide> {
    let mut out = Vec::new();
    for n in notices.iter().take(8) {
        let tag = match n.kind {
            Kind::Update => "SYSTEM \u{b7} UPDATE",
            Kind::DiskFull => "SYSTEM \u{b7} DISK",
            Kind::ServerOffline => "SYSTEM \u{b7} SERVER",
            Kind::Info => "SYSTEM",
        };
        let mut sl = slide(tag, &n.text, "", "", None, if n.read { Tone::Blue } else { Tone::Amber }, Open::Settings);
        // OK lands on the Settings row that deals with it.
        sl.settings_row = match n.kind {
            Kind::Update => "system.install",
            Kind::DiskFull => "storage.fill",
            Kind::ServerOffline => "accounts.find",
            Kind::Info => "",
        };
        sl.frame = match n.kind {
            Kind::DiskFull | Kind::ServerOffline => Frame::Red,
            Kind::Update => Frame::Amber,
            Kind::Info => Frame::Grey,
        };
        out.push(sl);
    }
    for a in wny.alerts.iter().take(4) {
        let ends = a.ends.as_deref().map(|e| format!("Until {e}")).unwrap_or_default();
        let mut sl = slide("WEATHER ALERT", &a.event, &a.area, &format!("{} {}", a.headline, ends).trim().to_string(), Some(radar_art()), alert_tone(a.severity), Open::Wny);
        sl.frame = match a.severity {
            weather::Severity::Extreme | weather::Severity::Severe => Frame::Red,
            weather::Severity::Moderate => Frame::Amber,
            _ => Frame::Blue,
        };
        sl.urgent = matches!(a.severity, weather::Severity::Extreme | weather::Severity::Severe);
        sl.key = format!("alert:{}", a.id);
        out.push(sl);
    }
    for c in resume.iter().take(5) {
        out.push(card_slide("PICK UP WHERE YOU LEFT OFF", c, Tone::Amber));
    }
    for (c, added) in recent.iter().take(8) {
        let mut sl = card_slide("NEW ON YOUR SERVER", c, Tone::Amber);
        // Added in the last 24 hours: marquee lights round the frame.
        if *added > 0 && now_unix - *added >= 0 && now_unix - *added <= 86_400 {
            sl.frame = Frame::Marquee;
        }
        out.push(sl);
    }
    for s in series.iter().take(10) {
        out.push(slide("NEW SERIES TO ADD", &s.title, &crate::hero::premiere_line(&s.premiered, &s.network, today), &s.summary, s.image.clone(), Tone::Amber, Open::Request(s.tvdb.clone())));
    }
    for i in wny.news.iter().filter(|i| matches!(i.kind, chyron::Kind::News)).take(6) {
        let when = i.note.clone().or_else(|| i.published.map(|p| age_text(p, now_unix))).unwrap_or_default();
        let mut sl = slide("WNY NEWS", &i.text, &i.source, i.summary.as_deref().unwrap_or(""), None, Tone::Blue, Open::Wny);
        sl.age = when;
        sl.magazine = true;
        out.push(sl);
    }
    // Every aircraft worth a stop gets its own card, with its wireframe turning.
    for a in tour::notable_aircraft(&wny.aircraft, 6) {
        let named = a.kind.as_deref().and_then(aircraft3d::catalog::model_for).map(|c| aircraft3d::catalog::display_name(c.model).to_string());
        let title = a.description.clone().or(named).or_else(|| a.kind.clone()).unwrap_or_else(|| a.callsign.clone());
        let mut sl = slide("IN THE AIR OVER WNY", &title, &a.callsign, &aircraft::caption(a), None, if a.emergency { Tone::Red } else { Tone::Blue }, Open::Wny);
        sl.plane = Some(plane(a));
        // An emergency: the aircraft says so, or its squawk is hijack (7500), radio failure (7600) or general emergency (7700).
        let emergency = a.emergency || matches!(a.squawk.as_deref(), Some("7500" | "7600" | "7700"));
        if emergency {
            sl.frame = Frame::Red;
            sl.tone = Tone::Red;
            sl.urgent = true;
            sl.key = format!("emergency:{}", a.hex);
        }
        out.push(sl);
    }
    if !wny.border.is_empty() {
        let line = wny.border.iter().map(|(_, c)| wait_text(c)).collect::<Vec<_>>().join("   \u{b7}   ");
        let nexus = wny.border.iter().map(|(_, c)| format!("{} NEXUS {}", c.name, border::label(&c.nexus))).collect::<Vec<_>>().join("   \u{b7}   ");
        let mut sl = slide("BORDER WAITS", "Crossing into Canada", &line, &nexus, None, Tone::Green, Open::Wny);
        if wny.border.iter().any(|(_, c)| c.passenger == border::Wait::Closed) {
            sl.frame = Frame::Amber;
        }
        out.push(sl);
    }
    if let Some(c) = &wny.conditions {
        out.push(conditions_slide(c));
    }
    if out.is_empty() {
        out.push(slide("ALL QUIET", "Nothing needs your attention", "", "", None, Tone::Blue, Open::Nothing));
    }
    let _ = today;
    out
}

/// How old a headline is: "12 min ago", "3 h ago", "yesterday"; empty when it is in the future.
pub fn age_text(published: i64, now: i64) -> String {
    let secs = now - published;
    match secs {
        s if s < 0 => String::new(),
        s if s < 90 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3600),
        s if s < 172_800 => "yesterday".into(),
        s => format!("{} days ago", s / 86_400),
    }
}

/// "3 / 12".
pub fn counter_text(idx: usize, len: usize) -> String {
    format!("{} / {}", idx.min(len.saturating_sub(1)) + 1, len.max(1))
}

/// The timer: which update is up and since when.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Carousel {
    pub idx: usize,
    at_ms: u64,
    /// How long the update on screen stays (an urgent one is held longer); back to four seconds after it.
    hold_ms: u64,
}

/// How long an urgent update is held.
pub const URGENT_MS: u64 = 12_000;

impl Carousel {
    /// Advance when four seconds are up (never while `paused`, which also restarts the count). True when the update changed.
    pub fn tick(&mut self, now_ms: u64, len: usize, paused: bool) -> bool {
        self.tick_for(now_ms, len, paused, SLIDE_MS)
    }

    /// As `tick`, with `base` as the time this update stays (unless an urgent hold is on).
    pub fn tick_for(&mut self, now_ms: u64, len: usize, paused: bool, base: u64) -> bool {
        if len == 0 {
            self.idx = 0;
            return false;
        }
        if self.idx >= len {
            self.idx = 0;
        }
        if paused || self.at_ms == 0 {
            self.at_ms = now_ms.max(1);
            return false;
        }
        let stay = if self.hold_ms > 0 { self.hold_ms } else { base };
        if len > 1 && now_ms.saturating_sub(self.at_ms) >= stay {
            self.idx = (self.idx + 1) % len;
            self.at_ms = now_ms;
            self.hold_ms = 0;
            return true;
        }
        false
    }

    /// Jump to an update and keep it for `ms`.
    pub fn hold(&mut self, idx: usize, now_ms: u64, ms: u64, len: usize) {
        if len == 0 {
            return;
        }
        self.idx = idx.min(len - 1);
        self.at_ms = now_ms.max(1);
        self.hold_ms = ms;
    }

    /// Step by hand; wraps round.
    pub fn step(&mut self, delta: i32, now_ms: u64, len: usize) {
        if len == 0 {
            return;
        }
        self.idx = ((self.idx as i64 + delta as i64).rem_euclid(len as i64)) as usize;
        self.at_ms = now_ms.max(1);
        self.hold_ms = 0;
    }
}

// ---- WNY Now data, fetched in the background ----

#[derive(Default)]
struct Store {
    data: Wny,
    station: Option<String>,
    loaded_at: Option<std::time::Instant>,
    loading: bool,
}

static STORE: Mutex<Store> = Mutex::new(Store { data: Wny { alerts: Vec::new(), news: Vec::new(), aircraft: Vec::new(), border: Vec::new(), conditions: None }, station: None, loaded_at: None, loading: false });

/// The latest WNY Now facts; starts a refresh in the background when they are ten minutes old.
pub fn wny_now() -> Wny {
    let Ok(mut g) = STORE.lock() else { return Wny::default() };
    let due = g.loaded_at.map_or(true, |t| t.elapsed().as_secs() >= WNY_REFRESH_SECS);
    if due && !g.loading {
        g.loading = true;
        let station = g.station.clone();
        std::thread::spawn(move || {
            let alerts = live::alerts();
            let station = station.or_else(|| weather::nearest_station(&live::stations_near(geo::BUFFALO.lat, geo::BUFFALO.lon), geo::BUFFALO).map(|(s, _)| s.id.clone()));
            let conditions = station.as_deref().and_then(live::conditions);
            let border = live::border_waits();
            let aircraft = aircraft::fetch().unwrap_or_default();
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let news = chyron_feed::fetch_news(&mut chyron_feed::Backoff::default(), now).items;
            if let Ok(mut g) = STORE.lock() {
                g.data = Wny { alerts, news, aircraft, border, conditions };
                g.station = station;
                g.loaded_at = Some(std::time::Instant::now());
                g.loading = false;
            }
        });
    }
    g.data.clone()
}

/// The server's newest and resumable items (read only), fetched in the background every ten minutes; empty without a server.
#[derive(Default)]
struct Library {
    recent: Vec<(ShelfCard, i64)>,
    resume: Vec<ShelfCard>,
    loaded_at: Option<std::time::Instant>,
    loading: bool,
}

static LIBRARY: Mutex<Library> = Mutex::new(Library { recent: Vec::new(), resume: Vec::new(), loaded_at: None, loading: false });

pub fn library_cards() -> (Vec<(ShelfCard, i64)>, Vec<ShelfCard>) {
    let Ok(mut g) = LIBRARY.lock() else { return (Vec::new(), Vec::new()) };
    let due = g.loaded_at.map_or(true, |t| t.elapsed().as_secs() >= WNY_REFRESH_SECS);
    if due && !g.loading {
        g.loading = true;
        std::thread::spawn(|| {
            let recent = crate::jf::recent_cards_dated(8);
            let resume = crate::jf::resume_cards(5);
            if let Ok(mut g) = LIBRARY.lock() {
                g.recent = recent;
                g.resume = resume;
                g.loaded_at = Some(std::time::Instant::now());
                g.loading = false;
            }
        });
    }
    (g.recent.clone(), g.resume.clone())
}

// ---- The widget ----

pub fn css(scale: f64) -> String {
    let px = |v: f64| (v * scale).round() as i32;
    format!(
        ".lb-up {{ background: rgba(8,10,13,0.96); border-radius: {r}px; border: {fw}px solid #4a525c; }} \
         .lb-frame-red {{ border-color: #e5483c; box-shadow: 0 0 {glow}px alpha(#e5483c, 0.5); }} \
         .lb-frame-amber {{ border-color: #ff9a1f; box-shadow: 0 0 {glow}px alpha(#ff9a1f, 0.4); }} \
         .lb-frame-blue {{ border-color: #6cc4ff; box-shadow: 0 0 {glow}px alpha(#6cc4ff, 0.35); }} \
         .lb-frame-marquee {{ border-color: #2a2f36; }} \
         .lb-up.lb-up-focus {{ border-width: {ring}px; border-color: #aab1ba; }} \
         .lb-up.lb-frame-red.lb-up-focus {{ border-color: #ff7b6e; }} \
         .lb-up.lb-frame-amber.lb-up-focus {{ border-color: #ffb84d; }} \
         .lb-up.lb-frame-blue.lb-up-focus {{ border-color: #9bd6ff; }} \
         .lb-up.lb-frame-marquee.lb-up-focus {{ border-color: #3a3f47; }} \
         .lb-home-rail {{ transition: opacity 150ms ease; }} \
         .lb-rail-dim {{ opacity: 0.25; }} \
         .lb-wallpaper-scrim {{ transition: opacity 300ms ease; }} \
         .lb-wallpaper-scrim.lb-lifted {{ opacity: 0.62; }} \
         .lb-up-wash {{ opacity: 0.62; }} \
         .lb-up-shade {{ background-image: linear-gradient(to right, rgba(8,10,13,0.0), rgba(8,10,13,0.82) 42%); }} \
         .lb-up-tag {{ font-size: {tag}px; font-weight: 700; letter-spacing: 4px; color: #ff9a1f; }} \
         .lb-up-red .lb-up-tag {{ color: #ff6b5e; }} .lb-up-blue .lb-up-tag {{ color: #6cc4ff; }} .lb-up-green .lb-up-tag {{ color: #5fd38d; }} \
         .lb-up-title {{ font-size: {title}px; font-weight: 800; color: #ffffff; text-shadow: 0 2px 10px rgba(0,0,0,0.7); }} \
         .lb-up-line {{ font-size: {line}px; font-weight: 600; color: #ffb347; }} \
         .lb-up-red .lb-up-line {{ color: #ff9b91; }} .lb-up-blue .lb-up-line {{ color: #9bd6ff; }} .lb-up-green .lb-up-line {{ color: #9be8bb; }} \
         .lb-up-blurb {{ font-size: {blurb}px; color: alpha(white, 0.86); }} \
         .lb-up-count {{ background: rgba(8,10,13,0.85); border-radius: 999px; padding: 2px {pp}px; font-size: {tag}px; font-weight: 700; border: 2px solid alpha(white, 0.2); }} \
         .lb-mag {{ background: #0e1013; }} \
         .lb-mag-source {{ font-size: {tag}px; font-weight: 700; letter-spacing: 6px; color: #ff9a1f; }} \
         .lb-mag-age {{ font-size: {tag}px; color: alpha(white, 0.6); letter-spacing: 2px; }} \
         .lb-mag-rule {{ background: alpha(white, 0.28); min-height: 2px; }} \
         .lb-mag-rule-thick {{ background: #ff9a1f; min-height: {thick}px; min-width: {rw}px; border-radius: 999px; }} \
         .lb-mag-head {{ font-family: {SERIF}; font-size: {mh}px; font-weight: 700; color: #ffffff; line-height: 1.12; }} \
         .lb-mag-deck {{ font-family: {SERIF}; font-size: {md}px; font-style: italic; color: alpha(white, 0.86); line-height: 1.4; }} \
         .lb-mag-mark {{ font-family: {SERIF}; font-size: {mm}px; font-weight: 800; color: alpha(white, 0.04); }} \
         .lb-mag-head-long {{ font-size: {mhl}px; }} \
         .lb-mag-kicker {{ font-size: {tag}px; font-weight: 700; letter-spacing: 4px; color: #ff9a1f; }} \
         .lb-up-art {{ border-radius: {pr}px; }} \
         .lb-up-tile {{ border-radius: {pr}px; background: alpha(white, 0.06); border: 2px solid alpha(white, 0.14); }}",
        r = px(20.0),
        ring = px(6.0).max(4),
        fw = px(4.0).max(3),
        glow = px(22.0),
        tag = px(22.0),
        title = px(64.0),
        line = px(32.0),
        blurb = px(26.0),
        pp = px(16.0),
        pr = px(14.0),
        thick = px(6.0).max(4),
        rw = px(120.0),
        mh = px(84.0),
        mhl = px(64.0),
        md = px(32.0),
        mm = px(400.0),
    )
}

pub fn install(scale: f64) {
    let p = gtk::CssProvider::new();
    p.load_from_string(&css(scale));
    if let Some(d) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&d, &p, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 30);
    }
}

pub struct HomeUpdates {
    root: gtk::Overlay,
    stack: gtk::Stack,
    count: gtk::Label,
    slides: RefCell<Vec<Slide>>,
    sig: RefCell<String>,
    carousel: Cell<Carousel>,
    shown: Cell<Option<usize>>,
    serial: Cell<u32>,
    focused: Cell<bool>,
    scale: f64,
    end: i32,
    end_wide: i32,
    /// One wireframe panel, moved into whichever aircraft card is up.
    model: Rc<aircraft3d::panel::ModelPanel>,
    /// Urgent updates already jumped to, and one waiting to be jumped to.
    seen: RefCell<std::collections::HashSet<String>>,
    jump: Cell<Option<usize>>,
    /// Prowlarr's last change: (signature, when).
    prowlarr_seen: Cell<(u64, u64)>,
}

impl HomeUpdates {
    /// Margins keep the card clear of the rail (`start`), the picture-in-picture column (`end`, or `end_wide` without it), the top edge and the strip.
    pub fn new(scale: f64, start: i32, end: i32, end_wide: i32, top: i32, bottom: i32) -> Rc<Self> {
        let stack = gtk::Stack::new();
        stack.set_hexpand(true);
        stack.set_vexpand(true);
        stack.set_transition_type(gtk::StackTransitionType::SlideLeft);
        stack.set_transition_duration(450);
        let count = gtk::Label::new(None);
        count.add_css_class("lb-up-count");
        count.set_halign(gtk::Align::End);
        count.set_valign(gtk::Align::Start);
        count.set_margin_top((18.0 * scale) as i32);
        count.set_margin_end((18.0 * scale) as i32);
        count.set_can_target(false);
        let root = gtk::Overlay::new();
        root.set_child(Some(&stack));
        root.add_overlay(&count);
        root.set_halign(gtk::Align::Fill);
        root.set_valign(gtk::Align::Fill);
        root.set_margin_start(start);
        root.set_margin_end(end);
        root.set_margin_top(top);
        root.set_margin_bottom(bottom);
        root.set_can_target(false);
        root.set_visible(false);
        Rc::new(Self { root, stack, count, slides: RefCell::new(Vec::new()), sig: RefCell::new(String::new()), carousel: Cell::new(Carousel::default()), shown: Cell::new(None), serial: Cell::new(0), focused: Cell::new(false), scale, end, end_wide, model: aircraft3d::panel::ModelPanel::new_art((640.0 * scale) as i32, (540.0 * scale) as i32), seen: RefCell::new(Default::default()), jump: Cell::new(None), prowlarr_seen: Cell::new((0, 0)) })
    }

    pub fn widget(&self) -> &gtk::Overlay {
        &self.root
    }

    pub fn set_visible(&self, on: bool) {
        self.root.set_visible(on);
    }

    pub fn set_wide(&self, wide: bool) {
        let m = if wide { self.end_wide } else { self.end };
        if self.root.margin_end() != m {
            self.root.set_margin_end(m);
        }
    }

    pub fn has_focus(&self) -> bool {
        self.focused.get()
    }

    pub fn set_focus(&self, on: bool, now_ms: u64) {
        if self.focused.get() != on {
            self.focused.set(on);
            let mut c = self.carousel.get();
            c.step(0, now_ms, self.slides.borrow().len());
            self.carousel.set(c);
            self.shown.set(None);
        }
    }

    pub fn len(&self) -> usize {
        self.slides.borrow().len()
    }

    pub fn step(&self, delta: i32, now_ms: u64) {
        let mut c = self.carousel.get();
        c.step(delta, now_ms, self.slides.borrow().len());
        self.carousel.set(c);
    }

    /// The update on screen (what OK opens).
    pub fn current(&self) -> Option<Slide> {
        self.slides.borrow().get(self.carousel.get().idx).cloned()
    }

    pub fn at_first(&self) -> bool {
        self.carousel.get().idx == 0
    }

    /// Replace the slides when what they say has changed; keeps the position when it can.
    pub fn set_slides(&self, slides: Vec<Slide>) {
        let sig = format!("{slides:?}");
        if *self.sig.borrow() == sig {
            return;
        }
        *self.sig.borrow_mut() = sig;
        // A new urgent update (a severe alert, an emergency) is jumped to once.
        for (i, sl) in slides.iter().enumerate() {
            if sl.urgent && !sl.key.is_empty() && self.seen.borrow_mut().insert(sl.key.clone()) {
                self.jump.set(Some(i));
            }
        }
        *self.slides.borrow_mut() = slides;
        self.shown.set(None);
    }

    /// The service cards for now, from what the pop-ins read; Prowlarr counts as busy for 40 s after a change.
    pub fn services(&self, now_ms: u64, sv: &Services) -> Vec<Slide> {
        let mut busy = false;
        if let Some(p) = &sv.prowlarr {
            let (sig, at) = self.prowlarr_seen.get();
            let now_sig = p.signature();
            if now_sig != sig {
                // The first look is not a change.
                self.prowlarr_seen.set((now_sig, if sig == 0 { 0 } else { now_ms }));
            }
            let at = self.prowlarr_seen.get().1;
            let _ = at;
            busy = self.prowlarr_seen.get().1 > 0 && now_ms.saturating_sub(self.prowlarr_seen.get().1) < BUSY_MS;
        }
        service_slides(sv, busy)
    }

    /// Called about four times a second: advance the timer and draw the update when it changed.
    pub fn tick(self: &Rc<Self>, now_ms: u64, reduced_motion: bool) {
        let len = self.slides.borrow().len();
        let mut c = self.carousel.get();
        if let (Some(i), false) = (self.jump.get(), self.focused.get()) {
            self.jump.set(None);
            c.hold(i, now_ms, URGENT_MS, len);
        }
        let base = self.slides.borrow().get(c.idx.min(len.saturating_sub(1))).map(|x| x.hold_ms).filter(|h| *h > 0).unwrap_or(SLIDE_MS);
        c.tick_for(now_ms, len, self.focused.get(), base);
        self.carousel.set(c);
        if len == 0 {
            return;
        }
        let idx = c.idx.min(len - 1);
        if self.shown.get() == Some(idx) {
            return;
        }
        let first = self.shown.get().is_none() && self.stack.visible_child().is_none();
        self.shown.set(Some(idx));
        let slide = self.slides.borrow()[idx].clone();
        if slide.plane.is_none() {
            self.model.hide();
        }
        let card = self.card(&slide);
        let old = self.stack.visible_child();
        let n = self.serial.get() + 1;
        self.serial.set(n);
        let name = format!("s{n}");
        self.stack.set_transition_type(if reduced_motion || first { gtk::StackTransitionType::None } else { gtk::StackTransitionType::SlideLeft });
        self.stack.add_named(&card, Some(&name));
        self.stack.set_visible_child_name(&name);
        self.count.set_text(&counter_text(idx, len));
        if let Some(old) = old {
            let stack = self.stack.clone();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || {
                if old.parent().is_some() {
                    stack.remove(&old);
                }
            });
        }
    }

    /// One large artwork-led card: the art washes the whole card, the poster stands large beside the words.
    fn card(&self, s: &Slide) -> gtk::Overlay {
        if s.magazine {
            return self.magazine_card(s);
        }
        let sc = self.scale;
        let card = gtk::Overlay::new();
        card.add_css_class("lb-up");
        card.add_css_class(s.tone.class());
        card.add_css_class(s.frame.class());
        if self.focused.get() {
            card.add_css_class("lb-up-focus");
        }
        card.set_overflow(gtk::Overflow::Hidden);
        if s.frame == Frame::Marquee {
            card.add_overlay(&marquee());
        }
        let base = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.set_child(Some(&base));
        let has_art = s.art.as_deref().is_some_and(|u| !u.is_empty());
        if has_art {
            let wash = gtk::Picture::new();
            wash.add_css_class("lb-up-wash");
            wash.set_content_fit(gtk::ContentFit::Cover);
            wash.set_can_shrink(true);
            crate::load_art(s.art.as_deref(), &wash);
            card.add_overlay(&wash);
        }
        let shade = gtk::Box::new(gtk::Orientation::Vertical, 0);
        shade.add_css_class("lb-up-shade");
        card.add_overlay(&shade);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, (40.0 * sc) as i32);
        row.set_margin_start((40.0 * sc) as i32);
        row.set_margin_end((40.0 * sc) as i32);
        row.set_margin_top((40.0 * sc) as i32);
        row.set_margin_bottom((40.0 * sc) as i32);
        // The artwork: the poster as large as the card allows; without a picture, a large tile with the kind's icon.
        let art_w = (520.0 * sc) as i32;
        let art_h = (780.0 * sc) as i32;
        if has_art {
            let pic = gtk::Picture::new();
            pic.add_css_class("lb-up-art");
            pic.set_size_request(art_w, art_h);
            pic.set_content_fit(gtk::ContentFit::Cover);
            pic.set_can_shrink(true);
            pic.set_overflow(gtk::Overflow::Hidden);
            pic.set_halign(gtk::Align::Start);
            pic.set_valign(gtk::Align::Center);
            crate::load_art(s.art.as_deref(), &pic);
            row.append(&pic);
        } else {
            let tile = gtk::Overlay::new();
            tile.add_css_class("lb-up-tile");
            // An aircraft's wireframe is wide: its tile is wider and shorter than a poster.
            if s.plane.is_some() {
                tile.set_size_request((660.0 * sc) as i32, (560.0 * sc) as i32);
            } else {
                tile.set_size_request(art_w, art_h);
            }
            tile.set_valign(gtk::Align::Center);
            let icon = crate::icons::picture(icon_for(&s.tag), (220.0 * sc) as i32, crate::icons::ACCENT);
            icon.set_vexpand(true);
            tile.set_child(Some(&icon));
            if let Some(p) = &s.plane {
                // The aircraft's wireframe turns here (the icon shows through when its type has no model).
                let w = self.model.widget.clone();
                if let Some(parent) = w.parent() {
                    match parent.downcast::<gtk::Overlay>() {
                        Ok(o) => o.remove_overlay(&w),
                        Err(other) => {
                            if let Ok(b) = other.downcast::<gtk::Box>() {
                                b.remove(&w);
                            }
                        }
                    }
                }
                tile.add_overlay(&w);
                self.model.show(&p.0);
                // The icon only stands in when this type has no model.
                icon.set_visible(!self.model.widget.is_visible());
            }
            row.append(&tile);
        }
        let words = gtk::Box::new(gtk::Orientation::Vertical, (14.0 * sc) as i32);
        words.set_hexpand(true);
        words.set_valign(gtk::Align::Center);
        let tag = gtk::Label::builder().label(s.tag.as_str()).xalign(0.0).build();
        tag.add_css_class("lb-up-tag");
        words.append(&tag);
        let title = gtk::Label::builder().label(s.title.as_str()).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).build();
        title.add_css_class("lb-up-title");
        words.append(&title);
        if !s.line.is_empty() {
            let line = gtk::Label::builder().label(s.line.as_str()).xalign(0.0).wrap(true).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).build();
            line.add_css_class("lb-up-line");
            words.append(&line);
        }
        if !s.blurb.is_empty() {
            let blurb = gtk::Label::builder().label(s.blurb.as_str()).xalign(0.0).wrap(true).lines(5).ellipsize(gtk::pango::EllipsizeMode::End).build();
            blurb.add_css_class("lb-up-blurb");
            words.append(&blurb);
        }
        row.append(&words);
        card.add_overlay(&row);
        card
    }
}

impl HomeUpdates {
    /// A news card laid out like a magazine page: no picture, so the words are placed with care. A masthead line (source and age)
    /// over a hairline, a large serif headline, a short thick rule, the deck in italic serif, the kicker at the foot, and the
    /// source's first letter as a huge, faint watermark at the right.
    fn magazine_card(&self, s: &Slide) -> gtk::Overlay {
        let sc = self.scale;
        let m = |v: f64| (v * sc) as i32;
        let card = gtk::Overlay::new();
        card.add_css_class("lb-up");
        card.add_css_class("lb-mag");
        card.add_css_class(s.tone.class());
        card.add_css_class(s.frame.class());
        if self.focused.get() {
            card.add_css_class("lb-up-focus");
        }
        if s.frame == Frame::Marquee {
            card.add_overlay(&marquee());
        }
        card.set_overflow(gtk::Overflow::Hidden);
        card.set_child(Some(&gtk::Box::new(gtk::Orientation::Vertical, 0)));
        // The watermark: the source's first letter, huge and faint, bleeding off the lower right.
        let initial: String = s.line.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        let mark = gtk::Label::new(Some(&initial));
        mark.add_css_class("lb-mag-mark");
        mark.set_halign(gtk::Align::End);
        mark.set_valign(gtk::Align::End);
        mark.set_margin_end(-m(40.0));
        mark.set_margin_bottom(-m(190.0));
        mark.set_can_target(false);
        card.add_overlay(&mark);
        let page = gtk::Box::new(gtk::Orientation::Vertical, m(22.0));
        page.set_margin_start(m(72.0));
        page.set_margin_end(m(160.0));
        page.set_margin_top(m(56.0));
        page.set_margin_bottom(m(52.0));
        // Masthead: SOURCE ........ age, over a hairline.
        let mast = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let src = gtk::Label::builder().label(s.line.to_uppercase()).xalign(0.0).hexpand(true).build();
        src.add_css_class("lb-mag-source");
        mast.append(&src);
        if !s.age.is_empty() {
            let age = gtk::Label::builder().label(s.age.to_uppercase()).xalign(1.0).build();
            age.add_css_class("lb-mag-age");
            mast.append(&age);
        }
        page.append(&mast);
        let rule = gtk::Box::new(gtk::Orientation::Vertical, 0);
        rule.add_css_class("lb-mag-rule");
        page.append(&rule);
        // The headline takes the room it needs, centred in the page between the masthead and the deck.
        let head = gtk::Label::builder().label(s.title.as_str()).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(4).ellipsize(gtk::pango::EllipsizeMode::End).vexpand(true).valign(gtk::Align::End).build();
        head.add_css_class("lb-mag-head");
        if s.title.chars().count() > 60 {
            head.add_css_class("lb-mag-head-long");
        }
        page.append(&head);
        let thick = gtk::Box::new(gtk::Orientation::Vertical, 0);
        thick.add_css_class("lb-mag-rule-thick");
        thick.set_halign(gtk::Align::Start);
        page.append(&thick);
        let deck_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        deck_box.set_vexpand(true);
        deck_box.set_valign(gtk::Align::Start);
        if !s.blurb.is_empty() {
            let deck = gtk::Label::builder().label(s.blurb.as_str()).xalign(0.0).wrap(true).lines(4).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(52).build();
            deck.add_css_class("lb-mag-deck");
            deck_box.append(&deck);
        }
        page.append(&deck_box);
        let kicker = gtk::Label::builder().label(s.tag.as_str()).xalign(0.0).build();
        kicker.add_css_class("lb-mag-kicker");
        page.append(&kicker);
        card.add_overlay(&page);
        card
    }
}

/// Marquee lights round the frame: bulbs in a ring, every third one lit, the lit ones running round (like a theatre sign).
fn marquee() -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_can_target(false);
    area.set_hexpand(true);
    area.set_vexpand(true);
    area.set_draw_func(|a, cr, w, h| {
        let scale = (h as f64 / 880.0).clamp(0.5, 3.0);
        let reduced = gtk::Settings::default().map(|s| !s.is_gtk_enable_animations()).unwrap_or(false);
        let t = gtk::glib::monotonic_time() as f64 / 1_000_000.0;
        let phase = if reduced { 0 } else { (t * 6.0) as usize };
        let _ = a;
        for (x, y, lit) in marquee_bulbs(w as f64, h as f64, 28.0 * scale, 9.0 * scale, phase) {
            if lit {
                cr.set_source_rgba(1.0, 0.82, 0.36, 0.28);
                cr.arc(x, y, 9.0 * scale, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
                cr.set_source_rgba(1.0, 0.92, 0.6, 1.0);
                cr.arc(x, y, 4.5 * scale, 0.0, std::f64::consts::TAU);
            } else {
                cr.set_source_rgba(0.55, 0.45, 0.2, 0.55);
                cr.arc(x, y, 3.0 * scale, 0.0, std::f64::consts::TAU);
            }
            let _ = cr.fill();
        }
    });
    let reduced = gtk::Settings::default().map(|s| !s.is_gtk_enable_animations()).unwrap_or(false);
    if !reduced {
        let last = Cell::new(-1i64);
        area.add_tick_callback(move |w, clock| {
            let step = clock.frame_time() / 160_000;
            if step != last.get() {
                last.set(step);
                w.queue_draw();
            }
            gtk::glib::ControlFlow::Continue
        });
    }
    area
}

/// The bulb positions round a `w` x `h` frame, `inset` in from the edge and about `step` apart, each with whether it is lit at
/// `phase` (every third bulb, the lit ones moving one place per phase). The count is a multiple of three so the run is seamless.
pub fn marquee_bulbs(w: f64, h: f64, step: f64, inset: f64, phase: usize) -> Vec<(f64, f64, bool)> {
    let (iw, ih) = ((w - 2.0 * inset).max(1.0), (h - 2.0 * inset).max(1.0));
    let perimeter = 2.0 * (iw + ih);
    let n = ((perimeter / step / 3.0).round() as usize).max(1) * 3;
    (0..n)
        .map(|i| {
            let d = perimeter * i as f64 / n as f64;
            let (x, y) = if d < iw {
                (d, 0.0)
            } else if d < iw + ih {
                (iw, d - iw)
            } else if d < 2.0 * iw + ih {
                (iw - (d - iw - ih), ih)
            } else {
                (0.0, ih - (d - 2.0 * iw - ih))
            };
            (inset + x, inset + y, (i + phase) % 3 == 0)
        })
        .collect()
}

/// The big icon for a card with no picture, by its tag.
fn icon_for(tag: &str) -> crate::icons::Icon {
    use crate::icons::Icon;
    if tag.starts_with("WEATHER") || tag.starts_with("BUFFALO") {
        Icon::Weather
    } else if tag.starts_with("BORDER") {
        Icon::Earth
    } else if tag.starts_with("IN THE AIR") {
        Icon::Broadcast
    } else if tag.starts_with("WNY NEWS") {
        Icon::Info
    } else if tag.starts_with("SYSTEM") {
        Icon::Bell
    } else if tag.starts_with("NEW SERIES") {
        Icon::Tv
    } else if tag.starts_with("NEW ON") || tag.starts_with("PICK UP") {
        Icon::Video
    } else {
        Icon::Home
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(text: &str, kind: Kind) -> Notice {
        Notice { id: 1, key: text.into(), kind, text: text.into(), read: false, at_ms: 0 }
    }

    fn today() -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(2026, 12, 8).unwrap()
    }

    #[test]
    fn nothing_to_show_gives_one_all_quiet_card() {
        let s = build_slides(&[], &[], &[], &[], &Wny::default(), today(), 0);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].tag, "ALL QUIET");
    }

    #[test]
    fn notices_lead_then_alerts_then_the_library_and_the_wny_facts_close() {
        let c = |t: &str| ShelfCard { title: t.into(), play: Some("jf:abc".into()), ..Default::default() };
        let wny = Wny {
            alerts: vec![weather::Alert { id: "1".into(), event: "Lake Effect Snow Warning".into(), severity: weather::Severity::Severe, headline: "Heavy snow".into(), area: "Erie".into(), ends: None, zones: vec![], polygon: vec![] }],
            conditions: Some(weather::Conditions { station: "KBUF".into(), timestamp: String::new(), summary: "Snow".into(), temp_f: Some(28.0), wind_mph: Some(12.0), wind_from_deg: None, visibility_miles: Some(2.0) }),
            ..Default::default()
        };
        let s = build_slides(&[notice("Update ready", Kind::Update)], &[c("Resume film")], &[(c("New film"), 0)], &[], &wny, today(), 0);
        let tags: Vec<&str> = s.iter().map(|x| x.tag.as_str()).collect();
        assert_eq!(tags, ["SYSTEM \u{b7} UPDATE", "WEATHER ALERT", "PICK UP WHERE YOU LEFT OFF", "NEW ON YOUR SERVER", "BUFFALO NOW"]);
        assert_eq!(s[1].tone, Tone::Red, "a severe alert is red");
        assert_eq!(s[2].open, Open::Play("abc".into(), "Resume film".into()));
        assert_eq!(s[4].title, "28\u{b0}F");
    }

    #[test]
    fn news_is_a_text_only_magazine_slide_with_the_source_and_age() {
        let item = chyron::Item { kind: chyron::Kind::News, source: "WIVB".into(), text: "Bridge reopens after crash".into(), published: Some(1000), expires: None, url: None, note: None, summary: Some("Lanes are open again.".into()) };
        let wny = Wny { news: vec![item], ..Default::default() };
        let s = build_slides(&[], &[], &[], &[], &wny, today(), 1000 + 7200);
        assert_eq!(s.len(), 1);
        assert!(s[0].magazine && s[0].art.is_none());
        assert_eq!((s[0].line.as_str(), s[0].tag.as_str(), s[0].age.as_str()), ("WIVB", "WNY NEWS", "2 h ago"));
        assert_eq!(s[0].blurb, "Lanes are open again.");
    }

    #[test]
    fn every_notable_aircraft_gets_a_card_carrying_its_wireframe_focus() {
        let ac = |hex: &str, alt: i64| aircraft::Aircraft {
            hex: hex.into(),
            callsign: format!("N{hex}"),
            registration: None,
            kind: Some("B738".into()),
            description: Some("BOEING 737-800".into()),
            operator: None,
            pos: geo::BUFFALO,
            altitude_ft: Some(alt),
            on_ground: false,
            ground_speed_kt: Some(250.0),
            track_deg: Some(90.0),
            vertical_rate_fpm: Some(-500),
            squawk: None,
            emergency: false,
            age_secs: 1.0,
        };
        let wny = Wny { aircraft: vec![ac("a1", 3000), ac("b2", 5000)], ..Default::default() };
        let s = build_slides(&[], &[], &[], &[], &wny, today(), 0);
        let planes: Vec<&str> = s.iter().filter_map(|x| x.plane.as_ref().map(|p| p.0.id.as_str())).collect();
        assert_eq!(planes.len(), 2);
        assert!(s.iter().all(|x| x.tag == "IN THE AIR OVER WNY"));
    }

    #[test]
    fn a_notice_card_names_the_settings_row_that_fixes_it() {
        let rows: Vec<&str> = build_slides(&[notice("Disk 95 % full", Kind::DiskFull), notice("Update ready", Kind::Update), notice("Jellyfin offline", Kind::ServerOffline), notice("Hello", Kind::Info)], &[], &[], &[], &Wny::default(), today(), 0).iter().map(|s| s.settings_row).collect();
        assert_eq!(&rows[..4], ["storage.fill", "system.install", "accounts.find", ""]);
    }

    #[test]
    fn frames_are_grey_unless_an_alert_an_emergency_a_closure_or_new_media() {
        let alert = |sev| weather::Alert { id: "a".into(), event: "Warning".into(), severity: sev, headline: String::new(), area: String::new(), ends: None, zones: vec![], polygon: vec![] };
        let wny = Wny { alerts: vec![alert(weather::Severity::Severe), alert(weather::Severity::Moderate), alert(weather::Severity::Minor)], ..Default::default() };
        let c = ShelfCard { title: "Film".into(), ..Default::default() };
        let now = 1_000_000;
        let s = build_slides(&[notice("Disk 95 % full", Kind::DiskFull), notice("Hello", Kind::Info)], &[], &[(c.clone(), now - 3600), (c, now - 3 * 86_400)], &[], &wny, today(), now);
        let frames: Vec<Frame> = s.iter().map(|x| x.frame).collect();
        assert_eq!(frames, [Frame::Red, Frame::Grey, Frame::Red, Frame::Amber, Frame::Blue, Frame::Marquee, Frame::Grey]);
        assert!(s[2].urgent && !s[3].urgent, "only severe and extreme alerts interrupt");
    }

    #[test]
    fn service_cards_appear_only_when_busy_and_stay_twice_as_long() {
        let none = service_slides(&Services::default(), false);
        assert!(none.is_empty(), "nothing busy, no cards");
        let sv = Services { cache: vec![("Film".into(), 40, "3 MB/s".into())], health: vec![("Sonarr".into(), "2 issues \u{b7} v4".into()), ("Radarr".into(), "OK \u{b7} v5".into())], host: vec![("OS updates".into(), "5 packages waiting".into())], ..Default::default() };
        let s = service_slides(&sv, false);
        let tags: Vec<&str> = s.iter().map(|x| x.tag.as_str()).collect();
        assert_eq!(tags, ["RING CACHE", "SONARR", "BACK END SERVER"]);
        assert!(s.iter().all(|x| x.hold_ms == SERVICE_MS && x.frame == Frame::Amber));
        let mut c = Carousel::default();
        c.tick_for(1000, 3, false, SERVICE_MS);
        assert!(!c.tick_for(8900, 3, false, SERVICE_MS) && c.tick_for(9000, 3, false, SERVICE_MS));
    }

    #[test]
    fn every_service_card_carries_the_standard_block() {
        let sv = Services {
            health: vec![("Sonarr".into(), "2 issues \u{b7} v4.0.9 \u{b7} indexer down".into()), ("Radarr".into(), "Not reachable \u{b7} timed out".into()), ("Prowlarr".into(), "OK \u{b7} v1.2".into())],
            addresses: vec![("Sonarr".into(), "172.20.0.2:8989".into())],
            checked: "Checked 12:31".into(),
            ..Default::default()
        };
        let s = standard_block("Sonarr", &sv);
        assert_eq!(s, ["Status  \u{b7}  Online", "Version  \u{b7}  v4.0.9", "Issues  \u{b7}  2 issues", "Detail  \u{b7}  indexer down", "Address  \u{b7}  172.20.0.2:8989", "Checked 12:31"]);
        let r = standard_block("Radarr", &sv);
        assert_eq!(r[0], "Status  \u{b7}  Not reachable");
        assert!(r.iter().all(|l| !l.starts_with("Issues")));
        assert_eq!(standard_block("Prowlarr", &sv)[2], "Issues  \u{b7}  None");
        assert_eq!(standard_block("Nope", &sv)[0], "Status  \u{b7}  No report yet");
        let cards = service_slides(&sv, false);
        let sonarr = cards.iter().find(|c| c.tag == "SONARR").expect("a Sonarr card");
        assert!(sonarr.blurb.contains("Address  \u{b7}  172.20.0.2:8989") && sonarr.blurb.contains("Version"));
    }

    #[test]
    fn the_server_card_covers_sick_pods_and_container_updates() {
        let sick = Services { host: vec![("Containers".into(), "1 of 6 need attention: sonarr".into())], ..Default::default() };
        let c = service_slides(&sick, false);
        assert_eq!((c.len(), c[0].line.as_str()), (1, "A service needs attention"));
        let newer = Services { host: vec![("Container updates".into(), "2 waiting: sonarr, radarr".into())], ..Default::default() };
        assert_eq!(service_slides(&newer, false)[0].line, "Updates waiting");
        let fine = Services { host: vec![("Containers".into(), "All 6 running and healthy".into()), ("Container updates".into(), "None waiting".into())], ..Default::default() };
        assert!(service_slides(&fine, false).is_empty());
    }

    #[test]
    fn an_urgent_update_is_held_twelve_seconds_then_the_carousel_goes_on() {
        let mut c = Carousel::default();
        c.tick(1000, 5, false);
        c.hold(3, 2000, URGENT_MS, 5);
        assert!(!c.tick(13_900, 5, false));
        assert!(c.tick(14_000, 5, false));
        assert_eq!(c.idx, 4);
        assert!(!c.tick(17_900, 5, false) && c.tick(18_000, 5, false), "back to four seconds");
    }

    #[test]
    fn marquee_bulbs_go_round_with_every_third_lit() {
        let a = marquee_bulbs(1300.0, 880.0, 28.0, 9.0, 0);
        assert_eq!(a.len() % 3, 0);
        assert_eq!(a.iter().filter(|b| b.2).count(), a.len() / 3);
        let b = marquee_bulbs(1300.0, 880.0, 28.0, 9.0, 1);
        assert_ne!(a.iter().map(|x| x.2).collect::<Vec<_>>(), b.iter().map(|x| x.2).collect::<Vec<_>>(), "the lights run");
    }

    #[test]
    fn ages_read_in_plain_words() {
        assert_eq!(age_text(100, 130), "just now");
        assert_eq!(age_text(0, 720), "12 min ago");
        assert_eq!(age_text(0, 10_800), "3 h ago");
        assert_eq!(age_text(0, 100_000), "yesterday");
        assert_eq!(age_text(500, 100), "");
    }

    #[test]
    fn the_counter_reads_position_over_total() {
        assert_eq!(counter_text(2, 12), "3 / 12");
        assert_eq!(counter_text(0, 0), "1 / 1");
    }

    #[test]
    fn an_update_stays_four_seconds_then_the_next_comes_and_it_wraps() {
        let mut c = Carousel::default();
        assert!(!c.tick(1000, 3, false), "the first tick only starts the clock");
        assert!(!c.tick(4900, 3, false));
        assert!(c.tick(5000, 3, false));
        assert_eq!(c.idx, 1);
        assert!(c.tick(9000, 3, false) && c.tick(13_000, 3, false));
        assert_eq!(c.idx, 0, "wraps to the first");
    }

    #[test]
    fn a_focused_card_holds_still_and_gets_four_full_seconds_after_the_focus_leaves() {
        let mut c = Carousel::default();
        c.tick(1000, 3, false);
        assert!(!c.tick(20_000, 3, true), "paused");
        assert!(!c.tick(23_900, 3, false));
        assert!(c.tick(24_000, 3, false));
    }

    #[test]
    fn one_update_never_moves_and_stepping_wraps_both_ways() {
        let mut c = Carousel::default();
        c.tick(1000, 1, false);
        assert!(!c.tick(50_000, 1, false));
        let mut c = Carousel::default();
        c.step(-1, 1000, 4);
        assert_eq!(c.idx, 3);
        c.step(1, 2000, 4);
        assert_eq!(c.idx, 0);
    }
}
