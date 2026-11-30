//! What each tour stop shows (W986): the spotlight card's content and where the map flies to. Pure; the
//! view (`ui/wnynow/cards.rs`) draws the card with its wipe-in and type-on and animates the fly-to.
//!
//! Spec 6.4: situation intro, weather hero, aircraft ATC block, bridges, alert, headline, camera, lake effect.

use super::aircraft::{self, Aircraft};
use super::border::{Crossing, Wait};
use super::chyron::Item;
use super::geo::{miles_between, miles_from_buffalo, project, LatLon, BUFFALO};
use super::model::Camera;
use super::motion::bearing_deg;
use super::theme::{self, Rgb};
use super::tour::Stop;
use super::weather::{Alert, Conditions};
use super::zoom::STEPS;

/// Where the map should be while a card shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Focus {
    /// The point to centre on; `None` keeps Buffalo.
    pub at: Option<LatLon>,
    /// The view radius in miles (one of the zoom steps).
    pub miles: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub icon: &'static str,
    /// Typed on when the card appears.
    pub title: String,
    pub tint: Option<Rgb>,
    /// Label and value pairs; the values roll in.
    pub lines: Vec<(String, String)>,
    /// A sentence or two of prose (a headline, an alert's headline, the situation summary).
    pub body: Option<String>,
    pub focus: Focus,
    /// A sparkline under the lines (x and y 0.0-1.0, y up) with what it shows; empty draws nothing.
    pub spark: Vec<(f64, f64)>,
    pub spark_label: String,
}

/// What the cards draw on.
pub struct Data<'a> {
    pub summary: &'a str,
    pub conditions: Option<&'a Conditions>,
    pub alerts: &'a [Alert],
    pub aircraft: &'a [Aircraft],
    pub crossings: &'a [Crossing],
    pub cameras: &'a [Camera],
    pub headlines: &'a [Item],
    /// For an aircraft card's "inferred" line (W989): what the aircraft is doing near BUF/IAG, if known.
    pub inferred: &'a dyn Fn(&Aircraft) -> Option<String>,
    pub now_unix: i64,
    /// Shaded alert footprints by alert id: rings of `[lon, lat]`, to frame the area.
    pub alert_rings: &'a dyn Fn(&str) -> Vec<Vec<[f64; 2]>>,
    /// A stored series (see `history`), as (unix time, value) pairs oldest first; empty when there is none.
    pub series: &'a dyn Fn(&str) -> Vec<(i64, f64)>,
    /// The lake-effect band described from the radar (`band::describe`), when one was found.
    pub lake_band: Option<&'a str>,
}

/// The smallest zoom step whose view holds a thing `half_extent_miles` out from the centre, with a margin.
pub fn zoom_to_fit(half_extent_miles: f64) -> f64 {
    let need = half_extent_miles * 1.25;
    STEPS.iter().copied().find(|s| *s >= need).unwrap_or(STEPS[STEPS.len() - 1])
}

/// The centre and the half-extent in miles (the larger of the east-west and north-south half-spans) of a set of
/// rings, in the scope's own frame.
pub fn frame_of(rings: &[Vec<[f64; 2]>]) -> Option<(LatLon, f64)> {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in rings.iter().flatten() {
        let (x, y) = project(LatLon { lat: p[1], lon: p[0] });
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    if x0 > x1 {
        return None;
    }
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let miles_per_deg_lat = 3958.8f64.to_radians();
    let centre = LatLon { lat: BUFFALO.lat - cy / miles_per_deg_lat, lon: BUFFALO.lon + cx / (miles_per_deg_lat * BUFFALO.lat.to_radians().cos()) };
    Some((centre, ((x1 - x0) / 2.0).max((y1 - y0) / 2.0)))
}

/// "12.4 mi NE of Buffalo".
pub fn distance_text(p: LatLon) -> String {
    let (e, s) = project(p);
    format!("{:.1} mi {} of Buffalo", miles_between(BUFFALO, p), super::hud::cardinal(bearing_deg(e, s)))
}

fn centred(miles: f64) -> Focus {
    Focus { at: None, miles }
}

pub fn card_for(stop: &Stop, d: &Data) -> Option<Card> {
    match stop {
        Stop::Overview => None,
        Stop::Intro => Some(Card { spark: vec![], spark_label: String::new(), icon: "radar", title: "WNY NOW".into(), tint: None, lines: vec![], body: Some(d.summary.to_string()), focus: centred(25.0) }),
        Stop::Weather => {
            let c = d.conditions?;
            let mut lines = vec![];
            if let Some((v, u)) = super::hud::temperature(c) {
                lines.push(("Temperature".to_string(), format!("{v} {u}")));
            }
            if let Some((v, u, from)) = super::hud::wind(c) {
                lines.push(("Wind".to_string(), format!("{v} {u} from the {from}").replace("  ", " ")));
            }
            if let Some(vis) = c.visibility_miles {
                lines.push(("Visibility".to_string(), format!("{vis:.1} mi")));
            }
            lines.push(("Station".to_string(), c.station.clone()));
            let temps = (d.series)("temp");
            let spark = super::history::sparkline(&temps, d.now_unix - super::history::KEEP_SECS, d.now_unix.max(temps.last().map(|p| p.0).unwrap_or(0)));
            let spark_label = if spark.is_empty() { String::new() } else { "TEMPERATURE, LAST 24 H".to_string() };
            Some(Card { spark, spark_label, icon: super::hud::weather_icon(&c.summary, false), title: c.summary.to_uppercase(), tint: None, lines, body: None, focus: centred(25.0) })
        }
        Stop::Aircraft(hex) => {
            let a = d.aircraft.iter().find(|a| &a.hex == hex)?;
            let who = [a.operator.as_deref().filter(|o| !o.is_empty()), a.kind.as_deref()].iter().flatten().copied().collect::<Vec<_>>().join(" · ");
            let mut lines = vec![("Type".to_string(), if who.is_empty() { "unknown".into() } else { who })];
            if let Some(r) = &a.registration {
                lines.push(("Registration".into(), r.clone()));
            }
            lines.push(("Altitude".into(), format!("{}{}", aircraft::altitude_label(a), aircraft::trend(a))));
            if let Some(gs) = a.ground_speed_kt {
                lines.push(("Ground speed".into(), format!("{} kt", gs.round() as i64)));
            }
            if let Some(vs) = a.vertical_rate_fpm {
                lines.push(("Vertical".into(), format!("{vs:+} fpm")));
            }
            if let Some(t) = a.track_deg {
                lines.push(("Heading".into(), format!("{:03}°", t.round() as i64 % 360)));
            }
            if let Some(sq) = &a.squawk {
                lines.push(("Squawk".into(), sq.clone()));
            }
            lines.push(("Position".into(), distance_text(a.pos)));
            // What it is doing near the airports is inferred, never reported: the card says so.
            let body = (d.inferred)(a).map(|s| format!("{s} (inferred)"));
            let tint = a.emergency.then(|| theme::c(theme::EMERGENCY));
            Some(Card { spark: vec![], spark_label: String::new(), icon: "plane", title: a.callsign.clone(), tint, lines, body, focus: Focus { at: Some(a.pos), miles: 10.0 } })
        }
        Stop::Bridges => {
            let mut lines = vec![];
            for c in d.crossings {
                let wait = match &c.passenger {
                    Wait::Delay { minutes: 0, .. } => "no wait".to_string(),
                    Wait::Delay { minutes, .. } => format!("{minutes} min"),
                    Wait::Closed => "closed".to_string(),
                    Wait::Unknown => "—".to_string(),
                };
                lines.push((c.name.clone(), wait));
            }
            let centre = super::border::CROSSINGS.iter().filter_map(|c| LatLon::new(c.2, c.3)).fold((0.0, 0.0, 0), |a, p| (a.0 + p.lat, a.1 + p.lon, a.2 + 1));
            let at = (centre.2 > 0).then(|| LatLon { lat: centre.0 / centre.2 as f64, lon: centre.1 / centre.2 as f64 });
            Some(Card { spark: vec![], spark_label: String::new(), icon: "landmark", title: "BORDER WAITS".into(), tint: None, lines, body: None, focus: Focus { at, miles: 10.0 } })
        }
        Stop::Bridge(name) => {
            let c = d.crossings.iter().find(|c| &c.name == name)?;
            let wait = |w: &Wait| match w {
                Wait::Delay { minutes: 0, lanes_open } => format!("no wait · {lanes_open} lanes open"),
                Wait::Delay { minutes, lanes_open: 0 } => format!("{minutes} min"),
                Wait::Delay { minutes, lanes_open } => format!("{minutes} min · {lanes_open} lane{} open", if *lanes_open == 1 { "" } else { "s" }),
                Wait::Closed => "closed".to_string(),
                Wait::Unknown => "not reported".to_string(),
            };
            let mut lines = vec![("Cars".to_string(), wait(&c.passenger)), ("NEXUS".to_string(), wait(&c.nexus)), ("Trucks".to_string(), wait(&c.commercial))];
            if !c.hours.is_empty() {
                lines.push(("Hours".to_string(), c.hours.clone()));
            }
            if let Some(u) = &c.updated {
                lines.push(("Updated".to_string(), u.clone()));
            }
            let at = super::border::CROSSINGS.iter().find(|x| x.1 == name).and_then(|x| LatLon::new(x.2, x.3));
            let from = d.now_unix - 6 * 3600;
            let recent: Vec<(i64, f64)> = (d.series)(&super::history::bridge_series(name)).into_iter().filter(|p| p.0 >= from).collect();
            let spark = super::history::sparkline(&recent, from, d.now_unix.max(recent.last().map(|p| p.0).unwrap_or(0)));
            let spark_label = if spark.is_empty() { String::new() } else { "CAR WAIT, LAST 6 H".to_string() };
            Some(Card { spark, spark_label, icon: "landmark", title: name.to_uppercase(), tint: None, lines, body: None, focus: Focus { at, miles: 5.0 } })
        }
        Stop::Alert(id) => alert_card(d.alerts.iter().find(|a| &a.id == id)?, d, false),
        Stop::LakeEffect => alert_card(d.alerts.iter().find(|a| super::weather::is_lake_effect(a))?, d, true),
        Stop::Headline(i) => {
            let h = d.headlines.get(*i)?;
            let mut lines = vec![("Source".to_string(), h.source.clone())];
            if let Some(n) = &h.note {
                lines.push(("Age".to_string(), n.clone()));
            }
            Some(Card { spark: vec![], spark_label: String::new(), icon: "newspaper", title: h.source.to_uppercase(), tint: None, lines, body: Some(h.text.clone()), focus: centred(25.0) })
        }
        Stop::Camera(id) => {
            let cam = d.cameras.iter().find(|c| format!("cam:{}", c.id) == *id || &c.id == id)?;
            let pos = cam.pos()?;
            let lines = vec![("Kind".to_string(), cam.kind.label().to_string()), ("Source".to_string(), cam.source.clone()), ("Distance".to_string(), format!("{:.1} mi", miles_from_buffalo(pos)))];
            Some(Card { spark: vec![], spark_label: String::new(), icon: "cctv", title: cam.name.clone(), tint: None, lines, body: None, focus: Focus { at: Some(pos), miles: 5.0 } })
        }
    }
}

fn alert_card(a: &Alert, d: &Data, lake_effect: bool) -> Option<Card> {
    let colour = theme::alert_colour(&a.event, a.severity);
    let mut lines = vec![("Area".to_string(), a.area.clone())];
    if let Some(e) = &a.ends {
        lines.push(("Until".to_string(), e.clone()));
    }
    lines.push(("Severity".to_string(), format!("{:?}", a.severity)));
    if lake_effect {
        if let Some(c) = d.conditions {
            if let Some((v, u, from)) = super::hud::wind(c) {
                lines.push(("Wind".to_string(), format!("{v} {u} {from}")));
            }
            if let Some(b) = d.lake_band {
                lines.push(("Band (inferred)".to_string(), b.to_string()));
            }
            if let Some(vis) = c.visibility_miles {
                lines.push(("Visibility".to_string(), format!("{vis:.1} mi")));
            }
        }
    }
    let rings = (d.alert_rings)(&a.id);
    let focus = match frame_of(&rings).or_else(|| frame_of(&a.polygon)) {
        Some((at, half)) => Focus { at: Some(at), miles: zoom_to_fit(half) },
        None => centred(25.0),
    };
    Some(Card { spark: vec![], spark_label: String::new(), icon: super::hud::hazard_icon(&a.event), title: a.event.to_uppercase(), tint: Some(colour), lines, body: Some(a.headline.clone()).filter(|s| !s.is_empty()), focus })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::scenario::{build, Fixture, Scenario};
    use crate::cameras::{alert_areas, terrain};

    fn card(f: &Fixture, stop: Stop) -> Option<Card> {
        let shades = alert_areas::shades(&f.alerts, terrain::get());
        let rings = move |id: &str| shades.iter().find(|s| s.alert_id == id).map(|s| s.rings.clone()).unwrap_or_default();
        let infer = |_: &Aircraft| None;
        let d = Data { summary: "Calm: 41°F · 6 aircraft", conditions: Some(&f.conditions), alerts: &f.alerts, aircraft: &f.aircraft, crossings: &f.crossings, cameras: &f.cameras, headlines: &f.news, inferred: &infer, now_unix: f.now_unix, alert_rings: &rings, series: &|_| vec![], lake_band: None };
        card_for(&stop, &d)
    }

    #[test]
    fn the_intro_carries_the_summary_and_the_overview_has_no_card() {
        let f = build(Scenario::Calm);
        let c = card(&f, Stop::Intro).unwrap();
        assert_eq!((c.icon, c.title.as_str()), ("radar", "WNY NOW"));
        assert_eq!(c.body.as_deref(), Some("Calm: 41°F · 6 aircraft"));
        assert!(card(&f, Stop::Overview).is_none());
    }

    #[test]
    fn the_weather_card_has_the_readings_and_never_invents_missing_ones() {
        let f = build(Scenario::LakeEffect);
        let c = card(&f, Stop::Weather).unwrap();
        assert_eq!(c.icon, "snowflake", "heavy snow is the snowflake");
        assert_eq!(c.title, "HEAVY SNOW");
        let get = |k: &str| c.lines.iter().find(|l| l.0 == k).map(|l| l.1.clone());
        assert_eq!(get("Temperature").as_deref(), Some("24 °F"));
        assert_eq!(get("Wind").as_deref(), Some("26 mph from the WSW"));
        assert_eq!(get("Visibility").as_deref(), Some("1.5 mi"));
        let mut g = f.clone();
        g.conditions.temp_f = None;
        g.conditions.visibility_miles = None;
        let c = card(&g, Stop::Weather).unwrap();
        assert!(!c.lines.iter().any(|l| l.0 == "Temperature" || l.0 == "Visibility"), "unknown readings are left out");
    }

    #[test]
    fn the_aircraft_card_is_an_atc_block_and_flies_to_the_plane() {
        let f = build(Scenario::Emergency);
        let c = card(&f, Stop::Aircraft("c0ffee".into())).unwrap();
        assert_eq!(c.title, "N421MD");
        assert_eq!(c.tint, Some(theme::c(theme::EMERGENCY)));
        let get = |k: &str| c.lines.iter().find(|l| l.0 == k).map(|l| l.1.clone()).unwrap_or_default();
        assert!(get("Altitude").starts_with("4,200 ft"), "{}", get("Altitude"));
        assert_eq!(get("Ground speed"), "190 kt");
        assert_eq!(get("Vertical"), "-1000 fpm");
        assert_eq!(get("Heading"), "270°");
        assert_eq!(get("Squawk"), "7700");
        assert!(get("Position").contains(" of Buffalo") && get("Position").contains("mi"), "{}", get("Position"));
        assert_eq!(c.focus.miles, 10.0);
        assert!(c.focus.at.is_some());
        // A plane that left the area has no card.
        assert!(card(&f, Stop::Aircraft("gone".into())).is_none());
        // The inferred line is labelled as inferred (rule R-W1).
        let infer = |_: &Aircraft| Some("Arriving BUF".to_string());
        let d = Data { summary: "", conditions: None, alerts: &[], aircraft: &f.aircraft, crossings: &[], cameras: &[], headlines: &[], inferred: &infer, now_unix: 0, alert_rings: &|_| vec![], series: &|_| vec![], lake_band: None };
        let c2 = card_for(&Stop::Aircraft("c0ffee".into()), &d).unwrap();
        assert_eq!(c2.body.as_deref(), Some("Arriving BUF (inferred)"));
    }

    #[test]
    fn the_bridges_card_lists_each_crossings_wait_and_centres_on_the_three() {
        let f = build(Scenario::Calm);
        let c = card(&f, Stop::Bridges).unwrap();
        assert_eq!(c.lines.len(), 3);
        assert_eq!(c.lines[0], ("Peace Bridge".to_string(), "12 min".to_string()));
        assert_eq!(c.lines[2].1, "—", "unknown stays a dash");
        let at = c.focus.at.unwrap();
        assert!(at.lat > 43.0 && at.lat < 43.1 && at.lon < -78.9 && at.lon > -79.1, "{at:?}");
    }

    #[test]
    fn an_alert_card_wears_the_hazard_colour_and_frames_its_area() {
        let f = build(Scenario::LakeEffect);
        let c = card(&f, Stop::LakeEffect).unwrap();
        assert_eq!(c.icon, "snowflake");
        assert_eq!(c.tint.map(|t| t.css()), Some("#008b8b".to_string()));
        assert_eq!(c.title, "LAKE EFFECT SNOW WARNING");
        assert!(c.lines.iter().any(|l| l.0 == "Wind") && c.lines.iter().any(|l| l.0 == "Visibility"), "lake-effect adds the wind and visibility");
        assert!(c.focus.at.is_some() && c.focus.miles >= 25.0, "four counties need a wide view: {:?}", c.focus);
        // An ordinary alert card has no extra weather lines.
        let s = build(Scenario::Storm);
        let plain = card(&s, Stop::Alert("w-3".into())).unwrap();
        assert!(!plain.lines.iter().any(|l| l.0 == "Wind"));
        assert_eq!(plain.icon, "sailboat");
        assert!(card(&s, Stop::Alert("nope".into())).is_none());
    }

    #[test]
    fn a_headline_card_shows_the_story_and_a_camera_card_flies_close() {
        let f = build(Scenario::Calm);
        let h = card(&f, Stop::Headline(0)).unwrap();
        assert_eq!(h.icon, "newspaper");
        assert!(h.body.as_deref().unwrap().contains("Bills"));
        assert!(card(&f, Stop::Headline(99)).is_none());
        let c = card(&f, Stop::Camera("cam:peace".into())).unwrap();
        assert_eq!(c.title, "Peace Bridge plaza");
        assert_eq!(c.focus.miles, 5.0);
        assert!(c.lines.iter().any(|l| l.0 == "Distance"));
        assert!(card(&f, Stop::Camera("cam:none".into())).is_none());
    }

    #[test]
    fn framing_picks_the_smallest_zoom_step_that_holds_the_area_with_a_margin() {
        assert_eq!(zoom_to_fit(3.0), 5.0);
        assert_eq!(zoom_to_fit(5.0), 10.0, "5 mi needs 6.25: the 10 step");
        assert_eq!(zoom_to_fit(15.0), 25.0);
        assert_eq!(zoom_to_fit(30.0), 50.0);
        assert_eq!(zoom_to_fit(500.0), 50.0, "capped at the widest");
        let ring = vec![vec![[-79.0, 42.8], [-78.8, 42.8], [-78.8, 43.0], [-79.0, 43.0]]];
        let (centre, half) = frame_of(&ring).unwrap();
        assert!((centre.lat - 42.9).abs() < 0.01 && (centre.lon + 78.9).abs() < 0.01);
        assert!((half - 0.1 * 69.0).abs() < 1.0, "{half}");
        assert!(frame_of(&[]).is_none());
        assert!(distance_text(LatLon { lat: 43.0962, lon: -79.0377 }).contains("NNW") || distance_text(LatLon { lat: 43.0962, lon: -79.0377 }).contains("NW"));
    }

    #[test]
    fn a_bridge_card_lists_every_lane_type_and_draws_a_sparkline_only_when_there_is_history() {
        let f = build(Scenario::Storm);
        let infer = |_: &Aircraft| None;
        let name = f.crossings.first().unwrap().name.clone();
        let now = f.now_unix;
        let none = Data { summary: "", conditions: None, alerts: &[], aircraft: &[], crossings: &f.crossings, cameras: &[], headlines: &[], inferred: &infer, now_unix: now, alert_rings: &|_| vec![], series: &|_| vec![], lake_band: None };
        let c = card_for(&Stop::Bridge(name.clone()), &none).unwrap();
        assert_eq!(c.title, name.to_uppercase());
        let labels: Vec<&str> = c.lines.iter().map(|l| l.0.as_str()).collect();
        assert!(labels.starts_with(&["Cars", "NEXUS", "Trucks"]), "{labels:?}");
        assert!(c.spark.is_empty() && c.spark_label.is_empty(), "no history, no sparkline");
        assert!(c.focus.at.is_some() && c.focus.miles == 5.0);
        let hist = |s: &str| if s == super::super::history::bridge_series(&name) { vec![(now - 3600 * 5, 5.0), (now - 3600 * 3, 20.0), (now - 60, 12.0)] } else { vec![] };
        let some = Data { series: &hist, ..none };
        let c = card_for(&Stop::Bridge(name.clone()), &some).unwrap();
        assert_eq!(c.spark.len(), 3);
        assert!(c.spark.iter().all(|p| (0.0..=1.0).contains(&p.0) && (0.0..=1.0).contains(&p.1)));
        assert!(c.spark_label.contains("6 H"));
        assert!(card_for(&Stop::Bridge("Nowhere Bridge".into()), &some).is_none());
    }
}
