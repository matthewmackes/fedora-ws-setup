//! Demo scenarios and demo command-line flags (W965). Every WNY Now screen can be opened with
//! fixed, offline data so it can be photographed and reviewed the same way every time:
//!
//! `neighbourhood-video --demo-wnynow --scenario storm --state card-alert --freeze`
//!
//! `Scenario` builds a complete `Fixture` (aircraft, weather, alerts, bridges, news, lake, airports,
//! gauges, a camera list and which layers are stale) from nothing but code, so a frame never
//! depends on the network or the time of day. `DemoArgs` parses the flags.

use super::aircraft::Aircraft;
use super::border::{Crossing, Wait};
use super::chyron::{Item, Kind};
use super::geo::{in_area, LatLon};
use super::layers::{Gauge, Lake, Metar, Quake};
use super::model::{Camera, CameraKind, Media, SourceClass};
use super::weather::{Alert, Conditions, Severity};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    /// Clear and quiet: light traffic, no alerts.
    Calm,
    /// Thunderstorms: severe warnings, gusts, low visibility, IFR.
    Storm,
    /// A Lake Effect Snow Warning on the south towns, snow falling, strong west wind.
    LakeEffect,
    /// A squawk-7700 aircraft over the area, otherwise calm.
    Emergency,
    /// Every layer old or down, so the stale and failure states show.
    Stale,
    /// Calm, at 2 am local: the night tint.
    Night,
}

impl Scenario {
    pub const ALL: [Scenario; 6] = [Scenario::Calm, Scenario::Storm, Scenario::LakeEffect, Scenario::Emergency, Scenario::Stale, Scenario::Night];

    pub fn name(self) -> &'static str {
        match self {
            Scenario::Calm => "calm",
            Scenario::Storm => "storm",
            Scenario::LakeEffect => "lake-effect",
            Scenario::Emergency => "emergency",
            Scenario::Stale => "stale",
            Scenario::Night => "night",
        }
    }

    pub fn parse(s: &str) -> Option<Scenario> {
        Scenario::ALL.into_iter().find(|x| x.name() == s)
    }
}

/// Which screen or state to open. Each is added by its item; the harness parses all of them now so
/// the flag set is fixed, and a state whose view is not built yet says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoState {
    Tour,
    Overview,
    SheetMenu,
    SheetConditions,
    SheetScanner,
    SheetAircraft,
    SheetBridges,
    SheetDistance,
    SheetSettings,
    CardIntro,
    CardWeather,
    CardAircraft,
    CardBridges,
    CardAlert,
    CardHeadline,
    CardCamera,
    CardLakeEffect,
    CameraView,
    Takeover,
    KeyCard,
    Fullscreen,
}

impl DemoState {
    pub const ALL: [DemoState; 21] = [
        DemoState::Tour,
        DemoState::Overview,
        DemoState::SheetMenu,
        DemoState::SheetConditions,
        DemoState::SheetScanner,
        DemoState::SheetAircraft,
        DemoState::SheetBridges,
        DemoState::SheetDistance,
        DemoState::SheetSettings,
        DemoState::CardIntro,
        DemoState::CardWeather,
        DemoState::CardAircraft,
        DemoState::CardBridges,
        DemoState::CardAlert,
        DemoState::CardHeadline,
        DemoState::CardCamera,
        DemoState::CardLakeEffect,
        DemoState::CameraView,
        DemoState::Takeover,
        DemoState::KeyCard,
        DemoState::Fullscreen,
    ];

    pub fn name(self) -> &'static str {
        match self {
            DemoState::Tour => "tour",
            DemoState::Overview => "overview",
            DemoState::SheetMenu => "sheet-menu",
            DemoState::SheetConditions => "sheet-conditions",
            DemoState::SheetScanner => "sheet-scanner",
            DemoState::SheetAircraft => "sheet-aircraft",
            DemoState::SheetBridges => "sheet-bridges",
            DemoState::SheetDistance => "sheet-distance",
            DemoState::SheetSettings => "sheet-settings",
            DemoState::CardIntro => "card-intro",
            DemoState::CardWeather => "card-weather",
            DemoState::CardAircraft => "card-aircraft",
            DemoState::CardBridges => "card-bridges",
            DemoState::CardAlert => "card-alert",
            DemoState::CardHeadline => "card-headline",
            DemoState::CardCamera => "card-camera",
            DemoState::CardLakeEffect => "card-lake-effect",
            DemoState::CameraView => "camera-view",
            DemoState::Takeover => "takeover",
            DemoState::KeyCard => "keycard",
            DemoState::Fullscreen => "fullscreen",
        }
    }

    pub fn parse(s: &str) -> Option<DemoState> {
        DemoState::ALL.into_iter().find(|x| x.name() == s)
    }
}

/// Parsed demo flags.
#[derive(Debug, Clone, PartialEq)]
pub struct DemoArgs {
    pub scenario: Scenario,
    pub state: Option<DemoState>,
    /// Stop all motion at its rest state, so a screenshot shows the final layout (rule R-W2).
    pub freeze: bool,
    pub perf: bool,
    pub zoom: Option<f64>,
    pub exit_after: Option<u32>,
    /// Timed actions for driving a screen without a keyboard: `--script 1000:out,2500:cycle`.
    pub script: Vec<(u32, String)>,
    /// Fetch the real last hour of radar instead of the scenario's offline loop.
    pub live_radar: bool,
}

impl DemoArgs {
    /// Parse the flags after `--demo-wnynow`. An unknown scenario, state or a missing value is an
    /// error whose text lists the valid choices.
    pub fn parse(args: &[String]) -> Result<DemoArgs, String> {
        let mut out = DemoArgs { scenario: Scenario::Calm, state: None, freeze: false, perf: false, zoom: None, exit_after: None, script: vec![], live_radar: false };
        let mut it = args.iter().peekable();
        let value = |name: &str, v: Option<&String>| v.cloned().ok_or_else(|| format!("{name} needs a value"));
        while let Some(a) = it.next() {
            match a.as_str() {
                "--freeze" => out.freeze = true,
                "--perf" => out.perf = true,
                "--live-radar" => out.live_radar = true,
                "--night" => out.scenario = Scenario::Night,
                "--scenario" => {
                    let v = value("--scenario", it.next())?;
                    out.scenario = Scenario::parse(&v).ok_or_else(|| format!("unknown scenario {v:?}; choose one of: {}", Scenario::ALL.map(|s| s.name()).join(", ")))?;
                }
                "--state" => {
                    let v = value("--state", it.next())?;
                    out.state = Some(DemoState::parse(&v).ok_or_else(|| format!("unknown state {v:?}; choose one of: {}", DemoState::ALL.map(|s| s.name()).join(", ")))?);
                }
                "--zoom" => {
                    let v = value("--zoom", it.next())?;
                    out.zoom = Some(v.parse::<f64>().ok().filter(|z| *z > 0.0).ok_or_else(|| format!("--zoom needs a number of miles, got {v:?}"))?);
                }
                "--script" => {
                    let v = value("--script", it.next())?;
                    for part in v.split(',').filter(|p| !p.is_empty()) {
                        let (ms, action) = part.split_once(':').ok_or_else(|| format!("--script entries look like 1000:out, got {part:?}"))?;
                        let ms = ms.parse::<u32>().map_err(|_| format!("--script time must be whole milliseconds, got {ms:?}"))?;
                        if action.is_empty() {
                            return Err(format!("--script entry {part:?} has no action"));
                        }
                        out.script.push((ms, action.to_string()));
                    }
                }
                "--exit-after" => {
                    let v = value("--exit-after", it.next())?;
                    out.exit_after = Some(v.parse::<u32>().map_err(|_| format!("--exit-after needs whole seconds, got {v:?}"))?);
                }
                _ => {} // the program name, --demo-wnynow, and flags other demos own
            }
        }
        Ok(out)
    }
}

/// Everything a scenario shows. Built from nothing, so it is the same every run.
#[derive(Debug, Clone, PartialEq)]
pub struct Fixture {
    pub scenario: Scenario,
    /// The instant the scene is "at", Unix seconds.
    pub now_unix: i64,
    pub aircraft: Vec<Aircraft>,
    pub conditions: Conditions,
    pub alerts: Vec<Alert>,
    pub crossings: Vec<Crossing>,
    pub cameras: Vec<Camera>,
    pub news: Vec<Item>,
    pub lake: Lake,
    pub metars: Vec<Metar>,
    pub gauges: Vec<Gauge>,
    pub quakes: Vec<Quake>,
    /// Layers to show as stale (old data) and as down (no answer), by their health-icon names.
    pub stale_layers: Vec<&'static str>,
    pub down_layers: Vec<&'static str>,
    /// Radar echo cells for the offline loop: (centre x, centre y, radius, peak dBZ) as window fractions.
    pub radar_cells: Vec<(f64, f64, f64, f64)>,
    /// How far the cells move east per frame, as a window fraction.
    pub radar_drift: f64,
}

/// Unix seconds for 2026-11-29 at `h_utc`:00 UTC (17 is noon Eastern, 7 is 2 am Eastern).
fn unix(h_utc: u32) -> i64 {
    chrono::TimeZone::with_ymd_and_hms(&chrono::Utc, 2026, 11, 29, h_utc, 0, 0).unwrap().timestamp()
}

fn plane(hex: &str, callsign: &str, kind: &str, operator: &str, lat: f64, lon: f64, alt: i64, track: f64, gs: f64, vs: i64) -> Aircraft {
    Aircraft {
        hex: hex.into(),
        callsign: callsign.into(),
        registration: Some(format!("N{}", &hex[..4].to_uppercase())),
        kind: Some(kind.into()),
        description: None,
        operator: Some(operator.into()),
        pos: LatLon { lat, lon },
        altitude_ft: Some(alt),
        on_ground: false,
        ground_speed_kt: Some(gs),
        track_deg: Some(track),
        vertical_rate_fpm: Some(vs),
        squawk: Some("1200".into()),
        emergency: false,
        age_secs: 1.0,
    }
}

fn camera(id: &str, name: &str, kind: CameraKind, lat: f64, lon: f64) -> Camera {
    Camera {
        id: id.into(),
        name: name.into(),
        kind,
        source: "demo".into(),
        class: SourceClass::Official,
        lat,
        lon,
        state: "NY".into(),
        county: Some("Erie".into()),
        media: Media::Still { url: "https://example.invalid/demo.jpg".into(), every_secs: 10 },
    }
}

fn wait(minutes: u32, lanes: u32) -> Wait {
    Wait::Delay { minutes, lanes_open: lanes }
}

fn alert(id: &str, event: &str, severity: Severity, area: &str, zones: &[&str]) -> Alert {
    Alert { id: id.into(), event: event.into(), severity, headline: format!("{event} issued for {area}"), area: area.into(), ends: Some("4:00 PM EST".into()), zones: zones.iter().map(|z| z.to_string()).collect(), polygon: vec![] }
}

fn story(source: &str, text: &str, age_min: i64, now: i64) -> Item {
    Item { kind: Kind::News, source: source.into(), text: text.into(), published: Some(now - age_min * 60), expires: None, url: Some("https://example.invalid/story".into()), note: None, summary: None }
}

/// The demo cameras (the same twelve every scenario, so a camera screen is comparable).
fn cameras() -> Vec<Camera> {
    vec![
        camera("dt1", "I-190 at Church St", CameraKind::Traffic, 42.8864, -78.8784),
        camera("dt2", "Skyway", CameraKind::Traffic, 42.8790, -78.8700),
        camera("dt3", "Canalside", CameraKind::Scenic, 42.8780, -78.8760),
        camera("harbor", "Outer Harbor", CameraKind::Harbour, 42.8500, -78.8900),
        camera("peace", "Peace Bridge plaza", CameraKind::Traffic, 42.9066, -78.9055),
        camera("niagara", "Niagara Falls Blvd", CameraKind::Traffic, 43.0962, -79.0377),
        camera("fortniagara", "Fort Niagara lighthouse", CameraKind::Scenic, 43.2620, -79.0630),
        camera("lockport", "Lockport locks", CameraKind::Scenic, 43.1706, -78.6903),
        camera("kbski", "Kissing Bridge", CameraKind::Weather, 42.5890, -78.6430),
        camera("holival", "Holiday Valley", CameraKind::Weather, 42.2660, -78.6690),
        camera("dunkirk", "Dunkirk pier", CameraKind::Harbour, 42.4895, -79.3349),
        camera("batavia", "Batavia Thruway", CameraKind::Traffic, 42.9980, -78.1870),
    ]
}

fn traffic() -> Vec<Aircraft> {
    vec![
        plane("a1b2c3", "SWA1490", "B738", "Southwest Airlines", 42.9100, -78.7200, 7_175, 275.0, 210.0, -1_400),
        plane("a2c3d4", "DAL859", "A321", "Delta Air Lines", 43.1200, -79.2000, 34_000, 95.0, 450.0, 0),
        plane("a3d4e5", "UAL1414", "B739", "United Airlines", 42.6500, -78.2000, 29_900, 250.0, 430.0, 0),
        plane("a4e5f6", "JBU2210", "A320", "JetBlue", 42.9400, -78.5500, 3_200, 90.0, 170.0, 1_800),
        plane("a5f6a7", "N52719", "C172", "", 43.0500, -78.9500, 1_825, 160.0, 105.0, 0),
        plane("a6a7b8", "EDV5311", "CRJ9", "Endeavor Air", 42.4500, -78.9000, 18_500, 45.0, 380.0, 1_200),
    ]
}

fn metar(id: &str, temp: f64, dir: i64, kt: i64, gust: i64, vis: &str, cat: &str, raw: &str) -> Metar {
    Metar { id: id.into(), temp_f: Some(temp), wind_dir: Some(dir), wind_kt: Some(kt), gust_kt: Some(gust), visibility: vis.into(), category: cat.into(), raw: raw.into() }
}

fn base(scenario: Scenario, now: i64) -> Fixture {
    Fixture {
        scenario,
        now_unix: now,
        aircraft: traffic(),
        conditions: Conditions {
            station: "KBUF".into(),
            timestamp: "2026-11-29T17:00:00+00:00".into(),
            summary: "Mostly Cloudy".into(),
            temp_f: Some(41.0),
            wind_mph: Some(9.0),
            wind_from_deg: Some(250.0),
            visibility_miles: Some(10.0),
        },
        alerts: vec![],
        crossings: vec![
            Crossing { name: "Peace Bridge".into(), hours: "24 hrs".into(), passenger: wait(12, 4), nexus: wait(0, 1), commercial: wait(25, 2), updated: Some("11:45 AM".into()) },
            Crossing { name: "Rainbow Bridge".into(), hours: "24 hrs".into(), passenger: wait(5, 3), nexus: wait(0, 1), commercial: Wait::Closed, updated: Some("11:50 AM".into()) },
            Crossing { name: "Whirlpool Bridge".into(), hours: "6 am - 10 pm".into(), passenger: Wait::Unknown, nexus: wait(0, 1), commercial: Wait::Closed, updated: None },
        ],
        cameras: cameras(),
        news: vec![
            story("WIVB", "Bills prepare for Sunday game under clear skies", 14, now),
            story("WKBW", "Downtown streets reopen after water main repair", 41, now),
            story("NPR", "Congress returns to a crowded agenda", 95, now),
        ],
        lake: Lake { level_ft: Some(571.4), water_temp_f: Some(47.5), wind_kt: Some(8.0), gust_kt: Some(12.0), wind_from: Some("WSW".into()), time: Some("11:54".into()) },
        metars: vec![
            metar("KBUF", 41.0, 250, 8, 0, "10 SM", "VFR", "KBUF 291700Z 25008KT 10SM BKN050 05/M01 A3012"),
            metar("KIAG", 40.0, 240, 7, 0, "10 SM", "VFR", "KIAG 291700Z 24007KT 10SM SCT060 04/M02 A3013"),
            metar("KDKK", 42.0, 260, 9, 0, "10 SM", "VFR", "KDKK 291700Z 26009KT 10SM FEW045 06/M01 A3011"),
        ],
        gauges: vec![
            Gauge { site: "Buffalo Creek at Gardenville".into(), discharge_cfs: Some(180.0), height_ft: Some(2.4) },
            Gauge { site: "Cayuga Creek near Lancaster".into(), discharge_cfs: Some(95.0), height_ft: Some(1.9) },
        ],
        quakes: vec![],
        stale_layers: vec![],
        down_layers: vec![],
        // A weak patch of light rain far to the north-east.
        radar_cells: vec![(0.78, 0.25, 0.20, 17.0)],
        radar_drift: 0.004,
    }
}

/// Build the fixture for a scenario.
pub fn build(s: Scenario) -> Fixture {
    let noon = unix(17); // 12:00 EST
    match s {
        Scenario::Calm => base(s, noon),
        Scenario::Night => base(s, unix(7)), // 02:00 EST
        Scenario::Storm => {
            let mut f = base(s, noon);
            f.conditions.summary = "Thunderstorm".into();
            f.conditions.temp_f = Some(68.0);
            f.conditions.wind_mph = Some(24.0);
            f.conditions.visibility_miles = Some(2.5);
            f.alerts = vec![
                alert("w-1", "Severe Thunderstorm Warning", Severity::Severe, "Erie and Niagara Counties", &["NYC029", "NYC063"]),
                alert("w-2", "Flash Flood Warning", Severity::Severe, "Erie County", &["NYC029"]),
                alert("w-3", "Small Craft Advisory", Severity::Minor, "Lake Erie, Buffalo to Dunkirk", &["LEZ040"]),
            ];
            f.metars = vec![
                metar("KBUF", 68.0, 220, 18, 32, "2 1/2 SM", "IFR", "KBUF 291700Z 22018G32KT 2 1/2SM +TSRA BKN015CB 20/18 A2961"),
                metar("KIAG", 67.0, 230, 16, 28, "4 SM", "MVFR", "KIAG 291700Z 23016G28KT 4SM TSRA BKN025CB 19/17 A2963"),
                metar("KDKK", 66.0, 240, 14, 0, "8 SM", "VFR", "KDKK 291700Z 24014KT 8SM SCT040 19/16 A2965"),
            ];
            f.radar_cells = vec![(0.30, 0.55, 0.20, 52.0), (0.52, 0.40, 0.15, 46.0), (0.72, 0.62, 0.13, 40.0), (0.15, 0.30, 0.10, 34.0)];
            f.radar_drift = 0.02;
            f.gauges[0].height_ft = Some(6.8);
            f.gauges[0].discharge_cfs = Some(1_450.0);
            f.news.insert(0, story("WGRZ", "Storms bring flooding to south towns", 6, noon));
            f
        }
        Scenario::LakeEffect => {
            let mut f = base(s, noon);
            f.conditions.summary = "Heavy Snow".into();
            f.conditions.temp_f = Some(24.0);
            f.conditions.wind_mph = Some(26.0);
            f.conditions.wind_from_deg = Some(240.0);
            f.conditions.visibility_miles = Some(1.5);
            f.alerts = vec![
                alert("le-1", "Lake Effect Snow Warning", Severity::Moderate, "Southern Erie, Wyoming and Chautauqua Counties", &["NYC029", "NYC121", "NYC013", "NYC009"]),
                alert("le-2", "Wind Advisory", Severity::Minor, "Erie County", &["NYC029"]),
            ];
            f.metars = vec![
                metar("KBUF", 24.0, 240, 22, 34, "1 1/2 SM", "IFR", "KBUF 291700Z 24022G34KT 1 1/2SM -SN BKN012 M04/M07 A2988"),
                metar("KIAG", 22.0, 250, 18, 0, "3 SM", "MVFR", "KIAG 291700Z 25018KT 3SM -SN BKN020 M05/M08 A2990"),
                metar("KDKK", 23.0, 250, 20, 30, "1 SM", "IFR", "KDKK 291700Z 25020G30KT 1SM SN OVC008 M05/M07 A2989"),
            ];
            // A band off Lake Erie: a line of cells from the south-west across the south towns.
            f.radar_cells = vec![(0.22, 0.78, 0.11, 30.0), (0.34, 0.68, 0.11, 34.0), (0.46, 0.58, 0.11, 37.0), (0.58, 0.49, 0.11, 34.0), (0.70, 0.40, 0.11, 30.0)];
            f.radar_drift = 0.004;
            f.lake.water_temp_f = Some(49.0);
            f.news.insert(0, story("WKBW", "Lake effect snow band settles over southern Erie County", 9, noon));
            f
        }
        Scenario::Emergency => {
            let mut f = base(s, noon);
            let mut p = plane("c0ffee", "N421MD", "C525", "", 42.9500, -78.7300, 4_200, 270.0, 190.0, -1_000);
            p.squawk = Some("7700".into());
            p.emergency = true;
            f.aircraft.push(p);
            f
        }
        Scenario::Stale => {
            let mut f = base(s, noon);
            f.conditions.timestamp = "2026-11-29T14:15:00+00:00".into(); // an hour and three quarters old
            f.stale_layers = vec!["weather", "border"];
            f.down_layers = vec!["aircraft", "radar", "news"];
            f.aircraft.clear();
            f.news.clear();
            f.radar_cells.clear();
            f
        }
    }
}

/// True when every aircraft, camera and crossing of a fixture is inside the 50-mile area.
pub fn all_in_area(f: &Fixture) -> bool {
    f.aircraft.iter().all(|a| in_area(a.pos)) && f.cameras.iter().all(|c| in_area(LatLon { lat: c.lat, lon: c.lon }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::theme::tint;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn every_scenario_builds_the_same_every_time_and_stays_inside_the_area() {
        for s in Scenario::ALL {
            let (a, b) = (build(s), build(s));
            assert_eq!(a, b, "{s:?} is deterministic");
            assert_eq!(a.scenario, s);
            assert!(all_in_area(&a), "{s:?}");
            assert_eq!(a.cameras.len(), 12);
            assert_eq!(a.crossings.len(), 3);
            let ids: std::collections::HashSet<_> = a.alerts.iter().map(|x| x.id.clone()).collect();
            assert_eq!(ids.len(), a.alerts.len(), "alert ids are unique");
        }
    }

    #[test]
    fn calm_has_no_alerts_and_the_storm_has_severe_ones_in_the_hazard_table() {
        assert!(build(Scenario::Calm).alerts.is_empty());
        let storm = build(Scenario::Storm);
        assert!(storm.alerts.iter().any(|a| a.severity == Severity::Severe));
        for a in &storm.alerts {
            assert!(crate::cameras::theme::hazard_colour(&a.event).is_some(), "{} must have an official colour", a.event);
        }
        assert!(storm.metars.iter().any(|m| m.category == "IFR"));
    }

    #[test]
    fn lake_effect_has_the_warning_on_the_south_towns_with_snow_and_a_west_wind() {
        let f = build(Scenario::LakeEffect);
        let w = f.alerts.iter().find(|a| a.event == "Lake Effect Snow Warning").expect("the warning");
        assert!(w.zones.contains(&"NYC029".to_string()), "Erie County");
        assert_eq!(crate::cameras::theme::hazard_colour(&w.event).unwrap().css(), "#008b8b");
        assert!(f.conditions.summary.contains("Snow"));
        assert!(f.conditions.wind_from_deg.unwrap() > 200.0 && f.conditions.wind_from_deg.unwrap() < 290.0, "westerly");
        assert!(f.conditions.temp_f.unwrap() < 32.0);
    }

    #[test]
    fn the_emergency_scenario_has_exactly_one_squawk_7700_plane() {
        let f = build(Scenario::Emergency);
        let em: Vec<_> = f.aircraft.iter().filter(|a| a.emergency).collect();
        assert_eq!(em.len(), 1);
        assert_eq!(em[0].squawk.as_deref(), Some("7700"));
        assert_eq!(build(Scenario::Calm).aircraft.iter().filter(|a| a.emergency).count(), 0);
    }

    #[test]
    fn the_stale_scenario_marks_layers_stale_and_down_and_drops_their_data() {
        let f = build(Scenario::Stale);
        assert!(f.stale_layers.contains(&"weather") && f.down_layers.contains(&"aircraft"));
        assert!(f.aircraft.is_empty() && f.news.is_empty());
        for l in &f.stale_layers {
            assert!(!f.down_layers.contains(l), "{l} is stale or down, not both");
        }
        assert!(build(Scenario::Calm).stale_layers.is_empty());
    }

    #[test]
    fn night_is_at_two_am_local_and_the_others_at_noon() {
        // Local = UTC-5 in late November; minutes after local midnight.
        let local_min = |f: &Fixture| (((f.now_unix - 5 * 3600).rem_euclid(86_400)) / 60) as f64;
        let night = build(Scenario::Night);
        assert_eq!(local_min(&night), 120.0);
        assert_eq!(local_min(&build(Scenario::Calm)), 720.0);
        let sun = Some((7.0 * 60.0 + 10.0, 16.0 * 60.0 + 50.0));
        assert_eq!(tint(local_min(&night), sun).night, 1.0);
        assert_eq!(tint(local_min(&build(Scenario::Calm)), sun).night, 0.0);
    }

    #[test]
    fn storms_and_lake_effect_have_radar_and_the_stale_scenario_has_none() {
        assert!(build(Scenario::Storm).radar_cells.iter().any(|c| c.3 >= 50.0), "a storm has a strong core");
        let le = build(Scenario::LakeEffect);
        assert!(le.radar_cells.len() >= 4, "a band is a line of cells");
        assert!(le.radar_cells.iter().all(|c| c.3 < 45.0), "snow is not as strong as thunderstorms");
        assert!(build(Scenario::Stale).radar_cells.is_empty(), "the radar layer is down");
        assert!(build(Scenario::Calm).radar_cells.iter().all(|c| c.3 < 30.0), "calm weather is light");
    }

    #[test]
    fn scenario_and_state_names_round_trip_and_are_unique() {
        for s in Scenario::ALL {
            assert_eq!(Scenario::parse(s.name()), Some(s));
        }
        for st in DemoState::ALL {
            assert_eq!(DemoState::parse(st.name()), Some(st));
        }
        let names: std::collections::HashSet<_> = DemoState::ALL.iter().map(|s| s.name()).collect();
        assert_eq!(names.len(), DemoState::ALL.len());
        assert_eq!(Scenario::parse("blizzard"), None);
        assert_eq!(DemoState::parse(""), None);
    }

    #[test]
    fn flags_parse_and_bad_ones_say_what_is_valid() {
        let a = DemoArgs::parse(&args(&["nv", "--demo-wnynow", "--scenario", "storm", "--state", "card-alert", "--freeze", "--perf", "--zoom", "10", "--exit-after", "5"])).unwrap();
        assert_eq!(a, DemoArgs { scenario: Scenario::Storm, state: Some(DemoState::CardAlert), freeze: true, perf: true, zoom: Some(10.0), exit_after: Some(5), script: vec![], live_radar: false });
        let d = DemoArgs::parse(&args(&["nv", "--demo-wnynow"])).unwrap();
        assert_eq!((d.scenario, d.state, d.freeze, d.zoom), (Scenario::Calm, None, false, None));
        assert_eq!(DemoArgs::parse(&args(&["--night"])).unwrap().scenario, Scenario::Night);
        let e = DemoArgs::parse(&args(&["--scenario", "blizzard"])).unwrap_err();
        assert!(e.contains("blizzard") && e.contains("lake-effect") && e.contains("storm"), "{e}");
        let e = DemoArgs::parse(&args(&["--state", "nope"])).unwrap_err();
        assert!(e.contains("card-alert") && e.contains("takeover"), "{e}");
        assert!(DemoArgs::parse(&args(&["--scenario"])).unwrap_err().contains("needs a value"));
        assert!(DemoArgs::parse(&args(&["--zoom", "-3"])).is_err());
        assert!(DemoArgs::parse(&args(&["--zoom", "far"])).is_err());
        assert!(DemoArgs::parse(&args(&["--exit-after", "x"])).is_err());
        assert!(DemoArgs::parse(&args(&["--live-radar"])).unwrap().live_radar);
        let s = DemoArgs::parse(&args(&["--script", "1000:out,2500:cycle"])).unwrap();
        assert_eq!(s.script, vec![(1000, "out".to_string()), (2500, "cycle".to_string())]);
        assert!(DemoArgs::parse(&args(&["--script", "out"])).is_err(), "needs a time");
        assert!(DemoArgs::parse(&args(&["--script", "x:out"])).is_err());
        assert!(DemoArgs::parse(&args(&["--script", "100:"])).is_err());
    }
}
