//! What each tab of the WNY Now bottom sheet lists (W980, W982): plain rows built from the data the map
//! already has, so the view only draws them and every tab's content is tested. A row says what it is (an
//! icon), its name, a second line of detail, and a value on the right; "unknown" values are left out or say
//! so, never shown as zero (rule R-C3).
//!
//! Settings carries the credits (rule R-W5): nothing is credited on the map itself, so About lists everyone.

use super::aircraft::{self, Aircraft};
use super::border::{Crossing, Wait};
use super::config::{mask, CameraConfig};
use super::geo::{miles_from_buffalo, Band, LatLon};
use super::layers::{self, Gauge, Lake, Metar, Quake};
use super::model::{AudioFeed, Camera, Service};
use super::pins::Kind;
use super::sheet::Tab;
use super::theme::{self, Rgb};

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub icon: Option<&'static str>,
    pub title: String,
    pub detail: String,
    pub value: String,
    /// A meaning-bearing tint for the icon and value (flight category, a long wait), if any.
    pub tint: Option<Rgb>,
    /// A section heading: drawn as a label, never takes the cursor.
    pub heading: bool,
}

impl Row {
    fn new(icon: &'static str, title: impl Into<String>, detail: impl Into<String>, value: impl Into<String>) -> Self {
        Row { icon: Some(icon), title: title.into(), detail: detail.into(), value: value.into(), tint: None, heading: false }
    }

    fn heading(title: &str) -> Self {
        Row { icon: None, title: title.to_string(), detail: String::new(), value: String::new(), tint: None, heading: true }
    }

    fn tinted(mut self, t: Rgb) -> Self {
        self.tint = Some(t);
        self
    }
}

/// Indices of the rows that can take the cursor (headings cannot).
pub fn selectable(rows: &[Row]) -> Vec<usize> {
    rows.iter().enumerate().filter(|(_, r)| !r.heading).map(|(i, _)| i).collect()
}

/// Everything the tabs list.
pub struct Data<'a> {
    pub now_unix: i64,
    pub lake: &'a Lake,
    pub metars: &'a [Metar],
    pub gauges: &'a [Gauge],
    pub quakes: &'a [Quake],
    pub aircraft: &'a [Aircraft],
    pub crossings: &'a [Crossing],
    pub cameras: &'a [Camera],
    pub feeds: &'a [AudioFeed],
    pub config: &'a CameraConfig,
    pub tour_on: bool,
    pub chime_on: bool,
    pub ticker_on: bool,
    /// Where the scanner list is centred (the focused pin, else Buffalo).
    pub around: LatLon,
}

fn wait_text(w: &Wait) -> (String, Option<u32>) {
    match w {
        Wait::Delay { minutes: 0, .. } => ("no wait".into(), Some(0)),
        Wait::Delay { minutes, .. } => (format!("{minutes} min"), Some(*minutes)),
        Wait::Closed => ("closed".into(), None),
        Wait::Unknown => ("—".into(), None),
    }
}

pub fn rows_for(tab: Tab, d: &Data) -> Vec<Row> {
    match tab {
        Tab::Menu => vec![], // the menu is a grid of tiles (sheet::MENU), not rows
        Tab::Conditions => conditions(d),
        Tab::Scanner => scanner(d),
        Tab::Aircraft => aircraft_rows(d),
        Tab::Bridges => bridges(d),
        Tab::Distance => distance(d),
        Tab::Settings => settings(d),
    }
}

fn conditions(d: &Data) -> Vec<Row> {
    let mut v = vec![Row::heading("LAKE ERIE"), Row::new("waves", "Buffalo", layers::lake_line(d.lake), "")];
    v.push(Row::heading("AIRPORTS"));
    for m in d.metars {
        let mut r = Row::new("tower-control", m.id.clone(), layers::metar_line(m), m.category.clone());
        if let Some(c) = theme::flight_category(&m.category) {
            r = r.tinted(c);
        }
        v.push(r);
    }
    if !d.gauges.is_empty() {
        v.push(Row::heading("RIVERS"));
        for g in d.gauges {
            v.push(Row::new("gauge", g.site.clone(), layers::gauge_line(g), ""));
        }
    }
    v.push(Row::heading("EARTHQUAKES"));
    v.push(Row::new("activity", "Within 300 km", layers::quake_line(d.quakes, d.now_unix * 1000), ""));
    v.push(Row::heading("SUN AND MOON"));
    v.push(Row::new("sunrise", "Today", layers::sun_line(d.now_unix), ""));
    v
}

fn scanner(d: &Data) -> Vec<Row> {
    let mut feeds: Vec<(&AudioFeed, f64)> = d.feeds.iter().filter_map(|f| f.pos().map(|p| (f, super::geo::miles_between(p, d.around)))).collect();
    feeds.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut v = vec![Row::heading("NEAREST FEEDS (opens Broadcastify in your browser)")];
    for (f, miles) in feeds.into_iter().take(12) {
        let kind = Kind::Feed(f.service);
        let svc = match f.service {
            Service::Police => "Police",
            Service::Fire => "Fire",
            Service::Combined => "Police and fire",
        };
        v.push(Row::new(kind.icon(), f.name.clone(), format!("{svc} · covers {:.0} mi", f.coverage_miles), format!("{miles:.1} mi")));
    }
    if v.len() == 1 {
        v.push(Row::new("radio", "No feed covers this area", "Try a pin nearby", ""));
    }
    v
}

fn aircraft_rows(d: &Data) -> Vec<Row> {
    let mut planes: Vec<&Aircraft> = d.aircraft.iter().filter(|a| !a.on_ground).collect();
    planes.sort_by(|a, b| miles_from_buffalo(a.pos).partial_cmp(&miles_from_buffalo(b.pos)).unwrap_or(std::cmp::Ordering::Equal));
    let mut v = Vec::new();
    // Buffalo and Niagara Falls traffic, as far as it can be told from the tracks: labelled inferred, never reported.
    let board = super::infer::board(d.aircraft);
    if !board.is_empty() {
        v.push(Row::heading("ARRIVALS AND DEPARTURES (inferred from tracks)"));
        for (callsign, i) in board {
            v.push(Row::new("plane", callsign, i.text(), "inferred"));
        }
    }
    v.push(Row::heading("NEAREST FIRST"));
    for a in planes {
        let who = [a.kind.as_deref(), a.operator.as_deref().filter(|o| !o.is_empty())].iter().flatten().copied().collect::<Vec<_>>().join(" · ");
        let speed = a.ground_speed_kt.map(|s| format!(" · {} kt", s.round() as i64)).unwrap_or_default();
        let mut r = Row::new("plane", a.callsign.clone(), who, format!("{}{}{speed}", aircraft::altitude_label(a), aircraft::trend(a)));
        if a.emergency {
            r = r.tinted(theme::c(theme::EMERGENCY));
        }
        v.push(r);
    }
    if v.last().is_some_and(|r| r.heading) {
        v.push(Row::new("plane", "No aircraft in the area", "", ""));
    }
    v
}

fn bridges(d: &Data) -> Vec<Row> {
    d.crossings
        .iter()
        .map(|c| {
            let (pass, mins) = wait_text(&c.passenger);
            let (nexus, _) = wait_text(&c.nexus);
            let (comm, _) = wait_text(&c.commercial);
            let lanes = match c.passenger {
                Wait::Delay { lanes_open, .. } => format!(" · {lanes_open} lanes open"),
                _ => String::new(),
            };
            let updated = c.updated.as_deref().map(|u| format!(" · updated {u}")).unwrap_or_default();
            let mut r = Row::new("landmark", c.name.clone(), format!("NEXUS {nexus} · commercial {comm}{lanes}{updated}"), pass);
            if mins.is_some_and(|m| m >= super::summary::NOTABLE_WAIT_MIN) {
                r = r.tinted(theme::c(theme::STATE_STALE));
            }
            r
        })
        .collect()
}

fn distance(d: &Data) -> Vec<Row> {
    let mut by: Vec<(Band, Vec<(&Camera, f64)>)> = vec![(Band::Near, vec![]), (Band::Mid, vec![]), (Band::Far, vec![])];
    for c in d.cameras {
        if let (Some(b), Some(m)) = (c.band(), c.miles()) {
            if let Some(slot) = by.iter_mut().find(|(x, _)| *x == b) {
                slot.1.push((c, m));
            }
        }
    }
    let mut v = Vec::new();
    for (band, mut list) in by {
        list.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        v.push(Row::heading(&format!("{} · {}", band.label().to_uppercase(), list.len())));
        for (c, m) in list {
            v.push(Row::new(Kind::Camera(c.kind).badge().unwrap_or("cctv"), c.name.clone(), format!("{} · {}", c.kind.label(), c.source), format!("{m:.1} mi")));
        }
    }
    if d.cameras.is_empty() {
        v.push(Row::new("cctv", "No cameras yet", "They appear as their sources are connected", ""));
    }
    v
}

/// Who is credited, in About (rule R-W5: nothing on the map itself). Every data source and licence the screen uses.
pub const CREDITS: [(&str, &str); 14] = [
    ("map-pin", "Map data © OpenStreetMap contributors (ODbL)"),
    ("map-pin", "Boundaries: US Census / NWS zones, Natural Earth (public domain)"),
    ("mountain", "Terrain: AWS Terrain Tiles (SRTM, USGS 3DEP and other open sources)"),
    ("cloud", "Weather: National Weather Service, NOAA, NCEP (public domain)"),
    ("radar", "Radar: NOAA MRMS via NCEP"),
    ("gauge", "Rivers and earthquakes: USGS (public domain)"),
    ("landmark", "Border waits: US Customs and Border Protection"),
    ("siren", "Alerts: FEMA IPAWS, NWS"),
    ("plane", "Aircraft: adsb.fi and adsb.lol open data"),
    ("radio", "Scanner feeds: Broadcastify (link out)"),
    ("newspaper", "Headlines: WIVB, WKBW, WGRZ, The Buffalo News, Buffalo Rising, NPR"),
    ("info", "Icons: Lucide (ISC licence)"),
    ("info", "Fonts: JetBrains Mono, Rubik, Inter (SIL Open Font Licence)"),
    ("info", "Sun, moon and wind arrow computed on this machine"),
];

fn settings(d: &Data) -> Vec<Row> {
    let key = match d.config.key_511() {
        Some(k) => format!("saved {}", mask(k)),
        None => "not set".to_string(),
    };
    let account = match (&d.config.broadcastify_user, d.config.has_broadcastify()) {
        (Some(u), true) => format!("signed in as {u}"),
        _ => "not set".to_string(),
    };
    let home = d.config.home.as_ref().map(|h| h.label.clone()).unwrap_or_else(|| "not set".into());
    let on = |b: bool| if b { "on" } else { "off" }.to_string();
    let mut v = vec![
        Row::new("keyboard", "511NY key", "Traffic cameras need it", key),
        Row::new("radio", "Broadcastify account", "For in-app listening later", account),
        Row::new("house", "Home", "Shown on the map, kept in view", home),
        Row::new("play", "Tour", "The map tours by itself", on(d.tour_on)),
        Row::new("siren", "Alert chime", "A quiet tone for Severe and above", on(d.chime_on)),
        Row::new("newspaper", "Ticker", "News and alerts along the bottom", on(d.ticker_on)),
        // W918: a link-out only; the map itself stays on NITTEC's site.
        Row::new("external-link", "NITTEC traffic map", "Opens nittec.org in the browser", "open"),
        Row::heading("ABOUT AND CREDITS"),
    ];
    for (icon, line) in CREDITS {
        v.push(Row::new(icon, line, "", ""));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::geo::BUFFALO;
    use crate::cameras::scenario::{build, Fixture, Scenario};

    fn data<'a>(f: &'a Fixture, cfg: &'a CameraConfig, feeds: &'a [AudioFeed]) -> Data<'a> {
        Data { now_unix: f.now_unix, lake: &f.lake, metars: &f.metars, gauges: &f.gauges, quakes: &f.quakes, aircraft: &f.aircraft, crossings: &f.crossings, cameras: &f.cameras, feeds, config: cfg, tour_on: true, chime_on: true, ticker_on: true, around: BUFFALO }
    }

    fn rows(s: Scenario, tab: Tab) -> Vec<Row> {
        let f = build(s);
        let cfg = CameraConfig::default();
        let feeds = crate::cameras::feeds::catalogue();
        rows_for(tab, &data(&f, &cfg, &feeds))
    }

    #[test]
    fn conditions_list_the_lake_every_airport_the_rivers_quakes_and_the_sun() {
        let r = rows(Scenario::Calm, Tab::Conditions);
        let titles: Vec<&str> = r.iter().map(|x| x.title.as_str()).collect();
        for want in ["LAKE ERIE", "AIRPORTS", "KBUF", "KIAG", "KDKK", "RIVERS", "EARTHQUAKES", "SUN AND MOON"] {
            assert!(titles.contains(&want), "{want} in {titles:?}");
        }
        assert!(r.iter().find(|x| x.title == "Buffalo").unwrap().detail.contains("571"), "the lake reading");
        // Flight categories tint their airport (IFR in the storm is not the VFR colour).
        let storm = rows(Scenario::Storm, Tab::Conditions);
        let kbuf = storm.iter().find(|x| x.title == "KBUF").unwrap();
        assert_eq!(kbuf.value, "IFR");
        assert_eq!(kbuf.tint, theme::flight_category("IFR"));
        assert!(r.iter().filter(|x| x.heading).all(|x| x.icon.is_none() && x.detail.is_empty()));
    }

    #[test]
    fn the_scanner_lists_the_nearest_feeds_first_with_their_service_icon_and_distance() {
        let r = rows(Scenario::Calm, Tab::Scanner);
        assert!(r[0].heading);
        let feeds: Vec<&Row> = r.iter().filter(|x| !x.heading).collect();
        assert_eq!(feeds.len(), 12);
        let miles: Vec<f64> = feeds.iter().map(|x| x.value.trim_end_matches(" mi").parse().unwrap()).collect();
        assert!(miles.windows(2).all(|w| w[0] <= w[1]), "nearest first: {miles:?}");
        assert!(feeds.iter().all(|x| ["shield", "flame", "radio"].contains(&x.icon.unwrap())));
        // No feeds at all says so plainly.
        let f = build(Scenario::Calm);
        let none = rows_for(Tab::Scanner, &data(&f, &CameraConfig::default(), &[]));
        assert_eq!(none[1].title, "No feed covers this area");
    }

    #[test]
    fn aircraft_are_listed_nearest_first_and_an_emergency_is_tinted() {
        let r = rows(Scenario::Emergency, Tab::Aircraft);
        let planes: Vec<&Row> = r.iter().filter(|x| !x.heading && x.value != "inferred").collect();
        assert_eq!(planes.len(), 7);
        let em = planes.iter().find(|x| x.title == "N421MD").unwrap();
        assert_eq!(em.tint, Some(theme::c(theme::EMERGENCY)));
        assert!(planes.iter().filter(|x| x.tint.is_some()).count() == 1);
        assert!(planes.iter().all(|x| x.icon == Some("plane")));
        let swa = planes.iter().find(|x| x.title == "SWA1490").unwrap();
        assert!(swa.value.contains("7,175 ft") && swa.value.contains("kt"), "{}", swa.value);
        assert!(swa.detail.contains("Southwest"), "{}", swa.detail);
        // Stale scenario: no aircraft says so.
        let none = rows(Scenario::Stale, Tab::Aircraft);
        assert_eq!(none[1].title, "No aircraft in the area");
    }

    #[test]
    fn bridges_show_all_three_waits_and_flag_a_long_one_but_not_an_unknown_one() {
        let mut f = build(Scenario::Calm);
        let cfg = CameraConfig::default();
        let r = rows_for(Tab::Bridges, &data(&f, &cfg, &[]));
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].title, "Peace Bridge");
        assert_eq!(r[0].value, "12 min");
        assert!(r[0].detail.contains("NEXUS no wait") && r[0].detail.contains("commercial 25 min") && r[0].detail.contains("4 lanes open"), "{}", r[0].detail);
        assert_eq!(r[2].value, "—", "unknown is a dash, never zero");
        assert!(r.iter().all(|x| x.tint.is_none()), "nothing long");
        f.crossings[0].passenger = Wait::Delay { minutes: 45, lanes_open: 2 };
        let r = rows_for(Tab::Bridges, &data(&f, &cfg, &[]));
        assert!(r[0].tint.is_some());
        assert_eq!(rows(Scenario::Calm, Tab::Bridges)[1].detail.contains("commercial closed"), true);
    }

    #[test]
    fn distance_groups_cameras_by_band_nearest_first_with_counts() {
        let r = rows(Scenario::Calm, Tab::Distance);
        let heads: Vec<&str> = r.iter().filter(|x| x.heading).map(|x| x.title.as_str()).collect();
        assert_eq!(heads.len(), 3);
        assert!(heads[0].starts_with("0–10 MILES") && heads[1].starts_with("10–25 MILES") && heads[2].starts_with("25–50 MILES"), "{heads:?}");
        let cams = r.iter().filter(|x| !x.heading).count();
        assert_eq!(cams, 12, "every demo camera is in a band");
        // Within a band, nearest first.
        let first_band: Vec<f64> = r.iter().skip(1).take_while(|x| !x.heading).map(|x| x.value.trim_end_matches(" mi").parse().unwrap()).collect();
        assert!(first_band.windows(2).all(|w| w[0] <= w[1]), "{first_band:?}");
        // Camera rows wear their kind's badge icon.
        assert!(r.iter().filter(|x| !x.heading).all(|x| ["car-front", "cloud-sun", "mountain", "anchor", "building-2"].contains(&x.icon.unwrap())));
        // No cameras at all says so.
        let f = build(Scenario::Calm);
        let none = rows_for(Tab::Distance, &Data { cameras: &[], ..data(&f, &CameraConfig::default(), &[]) });
        assert!(none.iter().any(|x| x.title == "No cameras yet"));
    }

    #[test]
    fn settings_say_what_is_set_without_showing_secrets_and_credit_everyone() {
        let f = build(Scenario::Calm);
        let feeds: Vec<AudioFeed> = vec![];
        let blank = rows_for(Tab::Settings, &data(&f, &CameraConfig::default(), &feeds));
        let val = |r: &[Row], t: &str| r.iter().find(|x| x.title == t).unwrap().value.clone();
        assert_eq!(val(&blank, "511NY key"), "not set");
        assert_eq!(val(&blank, "Broadcastify account"), "not set");
        assert_eq!(val(&blank, "Tour"), "on");
        assert_eq!(val(&blank, "NITTEC traffic map"), "open");
        let cfg = CameraConfig { ny511_key: Some("abcdef123456".into()), broadcastify_user: Some("matt".into()), broadcastify_password: Some("pw".into()), ..Default::default() };
        let set = rows_for(Tab::Settings, &data(&f, &cfg, &feeds));
        let key = val(&set, "511NY key");
        assert!(key.starts_with("saved ab") && !key.contains("abcdef123456") && !key.contains("cdef"), "the key is masked: {key}");
        assert_eq!(val(&set, "Broadcastify account"), "signed in as matt");
        assert!(!set.iter().any(|x| x.value.contains("pw") || x.detail.contains("pw")), "the password never shows");
        // About lists every credit rule R-W5 names.
        let credits: String = set.iter().map(|x| x.title.clone()).collect::<Vec<_>>().join("\n");
        for who in ["OpenStreetMap", "Lucide", "JetBrains Mono", "NOAA", "National Weather Service", "USGS", "Customs and Border", "FEMA", "adsb.fi", "adsb.lol", "Natural Earth"] {
            assert!(credits.contains(who), "{who} must be credited");
        }
        assert!(set.iter().any(|x| x.heading && x.title.contains("CREDITS")));
        for (icon, _) in CREDITS {
            assert!(crate::cameras::lucide::NAMES.contains(&icon), "{icon}");
        }
    }

    #[test]
    fn headings_never_take_the_cursor_and_every_other_row_does() {
        for tab in [Tab::Conditions, Tab::Scanner, Tab::Aircraft, Tab::Bridges, Tab::Distance, Tab::Settings] {
            let r = rows(Scenario::Calm, tab);
            let sel = selectable(&r);
            assert!(!sel.is_empty(), "{tab:?} has something to select");
            assert!(sel.iter().all(|&i| !r[i].heading));
            assert_eq!(sel.len(), r.iter().filter(|x| !x.heading).count());
        }
        assert!(rows(Scenario::Calm, Tab::Menu).is_empty(), "the menu is a grid, not rows");
    }

    #[test]
    fn every_icon_a_tab_uses_is_vendored() {
        let known = |i: Option<&str>| i.is_none_or(|n| crate::cameras::lucide::NAMES.contains(&n));
        for sc in Scenario::ALL {
            for tab in Tab::ALL {
                for r in rows(sc, tab) {
                    assert!(known(r.icon), "{:?}/{:?}: {:?}", sc, tab, r.icon);
                }
            }
        }
    }
}
