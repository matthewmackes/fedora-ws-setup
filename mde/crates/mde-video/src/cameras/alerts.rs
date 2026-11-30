//! The single alert pipeline (W987, rule R-W6). NWS land alerts, NWS Great Lakes marine alerts and the IPAWS
//! archive are fetched ONCE per round (every 120 s); the ticker, the takeover, the map shading, the alert pill
//! and the tour all read what that round produced. Before this, the ticker and the old tab each fetched the land
//! alerts on their own, with different thresholds.
//!
//! Also here: the takeover. A new Severe or Extreme alert interrupts the tour with a band in its hazard colour, the
//! affected area flashing three times, and (if enabled) a chime; after 30 s the band collapses into the ticker and
//! the tour resumes with the alert weighted high. Pure, with injected time.

use super::chyron::{self, Item, Kind};
use super::motion::{ease_in_out_cubic, ease_out_cubic};
use super::weather::{Alert, Severity};
use std::collections::HashSet;

/// How often the pipeline fetches.
pub const INTERVAL_SECS: i64 = 120;
/// How long the takeover band stays up.
pub const TAKEOVER_SECS: f64 = 30.0;
/// The wipe down and the collapse away.
pub const BAND_SECS: f64 = 0.45;
/// The affected area flashes this many times in the first seconds.
pub const FLASHES: u32 = 3;
pub const FLASH_PERIOD_SECS: f64 = 1.0;

/// One fetch's worth of alerts, from all three sources.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Round {
    /// NWS land alerts for the eight WNY counties, worst first (with polygons and zones for the map).
    pub land: Vec<Alert>,
    /// NWS Great Lakes marine alerts that touch our end of Lake Erie, as ticker items.
    pub marine: Vec<Item>,
    /// IPAWS (Amber Alerts, civil emergencies) as ticker items.
    pub ipaws: Vec<Item>,
}

impl Round {
    /// Every alert as ticker items, in one list (land, marine, IPAWS).
    pub fn items(&self, now_unix: i64) -> Vec<Item> {
        let mut v = chyron::alert_items(&self.land, now_unix);
        v.extend(self.marine.iter().cloned());
        v.extend(self.ipaws.iter().cloned());
        v
    }

    /// Every alert as a banner candidate (land alerts keep their id so the tour can spotlight them).
    pub fn banners(&self) -> Vec<Banner> {
        let mut v: Vec<Banner> = self
            .land
            .iter()
            .map(|a| Banner { id: format!("nws:{}", a.id), severity: a.severity, event: a.event.clone(), area: a.area.clone(), alert_id: Some(a.id.clone()) })
            .collect();
        for it in self.marine.iter().chain(self.ipaws.iter()) {
            let Kind::Alert(sev) = it.kind else { continue };
            let (event, area) = it.text.split_once(": ").map(|(e, a)| (e.to_string(), a.to_string())).unwrap_or((it.text.clone(), String::new()));
            v.push(Banner { id: format!("{}:{}", it.source, it.text), severity: sev, event, area, alert_id: None });
        }
        v
    }
}

/// Fetch one round. Each source is asked exactly once, however many consumers there are; a source that fails
/// (`None`) simply contributes nothing this round. `land` is already parsed; `marine` and `ipaws` are raw JSON.
pub fn fetch_round_with(land: impl FnOnce() -> Vec<Alert>, marine: impl FnOnce() -> Option<String>, ipaws: impl FnOnce() -> Option<String>) -> Round {
    Round { land: land(), marine: marine().map(|b| chyron::parse_marine(&b)).unwrap_or_default(), ipaws: ipaws().map(|b| chyron::parse_ipaws(&b)).unwrap_or_default() }
}

/// When the next round is due.
pub fn due(last_ok_unix: Option<i64>, now_unix: i64) -> bool {
    last_ok_unix.map_or(true, |t| now_unix - t >= INTERVAL_SECS)
}

/// What the takeover can announce.
#[derive(Debug, Clone, PartialEq)]
pub struct Banner {
    /// Stable across rounds, so one alert never takes over twice.
    pub id: String,
    pub severity: Severity,
    pub event: String,
    pub area: String,
    /// The land alert behind it, when there is one (the tour can spotlight and the map can shade it).
    pub alert_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A takeover began. `chime` says to play the sound (Severe or worse, and the chime is enabled).
    Started { banner: Banner, chime: bool },
    /// The band collapsed; the tour resumes.
    Ended { banner: Banner },
}

/// What to draw at an instant.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub banner: Banner,
    /// 0 to 1: how far the band is wiped down (eases out in, eases in-out away).
    pub band: f64,
    /// 0 to 1: the flash level of the affected area (three pulses in the first three seconds, then 0).
    pub flash: f64,
    /// Seconds since it started.
    pub age: f64,
}

#[derive(Debug)]
pub struct Takeover {
    min: Severity,
    pub chime_on: bool,
    seen: HashSet<String>,
    primed: bool,
    active: Option<(Banner, f64)>,
}

impl Takeover {
    pub fn new(min: Severity, chime_on: bool) -> Self {
        Takeover { min, chime_on, seen: HashSet::new(), primed: false, active: None }
    }

    /// A round arrived. The FIRST one only records what is already in force (a console switched on during a
    /// warning does not blare; the pill, shading and tour already show it). Later rounds announce each new alert
    /// at or above the minimum severity once. The worst new one wins; it replaces a takeover in progress only if it
    /// is at least as severe. Call this only with a round that was fetched successfully.
    pub fn observe(&mut self, now: f64, banners: &[Banner]) -> Vec<Event> {
        let mut out = vec![];
        let mut fresh: Vec<&Banner> = banners.iter().filter(|b| b.severity >= self.min && !self.seen.contains(&b.id)).collect();
        // Worst first; among equals the earlier-listed one (the land list is already worst first).
        fresh.sort_by(|a, b| b.severity.cmp(&a.severity));
        if self.primed {
            if let Some(b) = fresh.first() {
                let replaces = self.active.as_ref().map_or(true, |(cur, _)| b.severity >= cur.severity);
                if replaces {
                    if let Some((old, _)) = self.active.take() {
                        out.push(Event::Ended { banner: old });
                    }
                    self.active = Some(((*b).clone(), now));
                    out.push(Event::Started { banner: (*b).clone(), chime: self.chime_on && b.severity >= Severity::Severe });
                }
            }
        }
        for b in banners {
            if b.severity >= self.min {
                self.seen.insert(b.id.clone());
            }
        }
        self.primed = true;
        out
    }

    /// Advance the clock: ends the takeover after 30 s.
    pub fn advance(&mut self, now: f64) -> Vec<Event> {
        if let Some((b, t0)) = &self.active {
            if now - t0 >= TAKEOVER_SECS {
                let ended = Event::Ended { banner: b.clone() };
                self.active = None;
                return vec![ended];
            }
        }
        vec![]
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// The view a frozen screenshot shows: held band and the third flash at its peak.
    pub fn view_frozen(&self) -> Option<View> {
        let (_, t0) = self.active.as_ref()?;
        self.view(t0 + 2.5)
    }

    pub fn view(&self, now: f64) -> Option<View> {
        let (b, t0) = self.active.as_ref()?;
        let age = (now - t0).max(0.0);
        let left = TAKEOVER_SECS - age;
        let band = if age < BAND_SECS {
            ease_out_cubic(age / BAND_SECS)
        } else if left < BAND_SECS {
            1.0 - ease_in_out_cubic(((BAND_SECS - left.max(0.0)) / BAND_SECS).clamp(0.0, 1.0))
        } else {
            1.0
        };
        Some(View { banner: b.clone(), band, flash: flash_level(age), age })
    }
}

/// The flash level of the affected area at `age` seconds: `FLASHES` smooth pulses, then nothing.
pub fn flash_level(age: f64) -> f64 {
    let span = FLASHES as f64 * FLASH_PERIOD_SECS;
    if !(0.0..span).contains(&age) {
        return 0.0;
    }
    0.5 * (1.0 - (std::f64::consts::TAU * age / FLASH_PERIOD_SECS).cos())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn alert(id: &str, event: &str, sev: Severity) -> Alert {
        Alert { id: id.into(), event: event.into(), severity: sev, headline: String::new(), area: "Erie".into(), ends: None, zones: vec![], polygon: vec![] }
    }

    fn banner(id: &str, sev: Severity) -> Banner {
        Banner { id: id.into(), severity: sev, event: "Tornado Warning".into(), area: "Erie".into(), alert_id: Some(id.into()) }
    }

    #[test]
    fn one_round_asks_each_source_exactly_once_however_many_read_it() {
        let (l, m, i) = (Cell::new(0), Cell::new(0), Cell::new(0));
        let round = fetch_round_with(
            || {
                l.set(l.get() + 1);
                vec![alert("a", "Lake Effect Snow Warning", Severity::Severe)]
            },
            || {
                m.set(m.get() + 1);
                Some(r#"{"features":[{"properties":{"event":"Small Craft Advisory","severity":"Minor","areaDesc":"Buffalo NY to Dunkirk NY","ends":"2026-11-29T23:00:00-05:00"}}]}"#.into())
            },
            || {
                i.set(i.get() + 1);
                None
            },
        );
        assert_eq!((l.get(), m.get(), i.get()), (1, 1, 1));
        // The ticker, the takeover and the map all read the SAME round.
        let items = round.items(1_000);
        let banners = round.banners();
        assert_eq!(items.len(), 2, "land and marine; the failed IPAWS source contributes nothing");
        assert_eq!(banners.len(), 2);
        assert!(items[0].text.starts_with("LAKE EFFECT SNOW WARNING") && items[1].source == "NWS Marine");
        assert_eq!(banners[0].alert_id.as_deref(), Some("a"), "a land alert keeps its id for the tour and the map");
        assert_eq!(banners[1].alert_id, None);
        assert_eq!(round.land.len(), 1, "the map shades from the same list");
        // A fully failed round is just empty, never a panic.
        let empty = fetch_round_with(Vec::new, || None, || None);
        assert_eq!(empty, Round::default());
    }

    #[test]
    fn fetching_is_due_every_two_minutes() {
        assert!(due(None, 5));
        assert!(!due(Some(1_000), 1_000 + INTERVAL_SECS - 1));
        assert!(due(Some(1_000), 1_000 + INTERVAL_SECS));
    }

    #[test]
    fn a_new_severe_alert_takes_over_once_with_a_chime_and_never_again() {
        let mut t = Takeover::new(Severity::Severe, true);
        // The first round only records what is already in force.
        assert!(t.observe(0.0, &[banner("old", Severity::Extreme)]).is_empty());
        assert!(!t.is_active());
        // A new Severe alert arrives.
        let ev = t.observe(120.0, &[banner("old", Severity::Extreme), banner("new", Severity::Severe)]);
        assert_eq!(ev, vec![Event::Started { banner: banner("new", Severity::Severe), chime: true }]);
        assert!(t.is_active());
        // The same alert in the next round does nothing.
        assert!(t.observe(240.0, &[banner("new", Severity::Severe)]).is_empty());
        // Nor after it ends and it is still listed.
        let ended = t.advance(120.0 + TAKEOVER_SECS);
        assert_eq!(ended, vec![Event::Ended { banner: banner("new", Severity::Severe) }]);
        assert!(t.observe(360.0, &[banner("new", Severity::Severe)]).is_empty());
        assert!(!t.is_active());
    }

    #[test]
    fn minor_and_moderate_alerts_never_take_over_and_the_chime_follows_the_setting() {
        let mut t = Takeover::new(Severity::Severe, false);
        t.observe(0.0, &[]);
        assert!(t.observe(10.0, &[banner("adv", Severity::Minor), banner("wat", Severity::Moderate)]).is_empty());
        let ev = t.observe(20.0, &[banner("w", Severity::Extreme)]);
        assert_eq!(ev, vec![Event::Started { banner: banner("w", Severity::Extreme), chime: false }], "muted in Settings: the band shows, the chime does not");
        // An alert below the minimum that later escalates under a NEW id still counts as new.
        t.chime_on = true;
        t.advance(100.0);
        let ev = t.observe(130.0, &[banner("w2", Severity::Severe)]);
        assert!(matches!(&ev[0], Event::Started { chime: true, .. }));
    }

    #[test]
    fn the_worst_of_several_arrivals_wins_and_a_less_severe_one_does_not_replace_a_takeover() {
        let mut t = Takeover::new(Severity::Severe, true);
        t.observe(0.0, &[]);
        let ev = t.observe(10.0, &[banner("a", Severity::Severe), banner("b", Severity::Extreme)]);
        assert_eq!(ev.len(), 1);
        assert!(matches!(&ev[0], Event::Started { banner, .. } if banner.id == "b"), "the Extreme one wins");
        // A Severe one arriving during it does not displace it (but is marked seen).
        assert!(t.observe(20.0, &[banner("c", Severity::Severe)]).is_empty());
        assert_eq!(t.view(21.0).unwrap().banner.id, "b");
        // An equally severe new one does replace it, and the old one is reported ended.
        let ev = t.observe(30.0, &[banner("d", Severity::Extreme)]);
        assert_eq!(ev.len(), 2);
        assert!(matches!(&ev[0], Event::Ended { banner } if banner.id == "b"));
        assert!(matches!(&ev[1], Event::Started { banner, .. } if banner.id == "d"));
    }

    #[test]
    fn the_band_wipes_down_holds_and_collapses_and_the_area_flashes_three_times() {
        let mut t = Takeover::new(Severity::Severe, true);
        t.observe(0.0, &[]);
        t.observe(100.0, &[banner("w", Severity::Severe)]);
        let v = |s: f64| t.view(100.0 + s).unwrap();
        assert_eq!(v(0.0).band, 0.0);
        assert!(v(0.2).band > 0.5 && v(0.2).band < 1.0, "wiping down");
        assert_eq!(v(5.0).band, 1.0, "held");
        assert!(v(TAKEOVER_SECS - 0.2).band < 1.0 && v(TAKEOVER_SECS - 0.2).band > 0.0, "collapsing");
        assert!(v(TAKEOVER_SECS).band < 1e-9, "gone by the end");
        // Flashes: three pulses peaking at the half period, back to 0 between, silent afterwards.
        assert_eq!(flash_level(0.0), 0.0);
        assert!((flash_level(0.5) - 1.0).abs() < 1e-9 && (flash_level(1.5) - 1.0).abs() < 1e-9 && (flash_level(2.5) - 1.0).abs() < 1e-9);
        assert!(flash_level(1.0) < 1e-9 && flash_level(2.0) < 1e-9);
        assert_eq!(flash_level(3.0), 0.0);
        assert_eq!(flash_level(10.0), 0.0);
        assert_eq!(flash_level(-1.0), 0.0);
        assert_eq!(v(10.0).flash, 0.0);
        assert!((v(0.5).flash - 1.0).abs() < 1e-9);
        // Nothing active, nothing to draw.
        assert!(t.advance(100.0 + TAKEOVER_SECS).len() == 1 && t.view(200.0).is_none());
    }

    #[test]
    fn marine_and_ipaws_alerts_can_take_over_too_and_an_amber_alert_always_does() {
        let mut t = Takeover::new(Severity::Severe, true);
        t.observe(0.0, &[]);
        let round = Round {
            land: vec![],
            marine: vec![],
            ipaws: vec![Item { kind: Kind::Alert(Severity::Extreme), source: "IPAWS".into(), text: "CHILD ABDUCTION EMERGENCY: Erie".into(), published: Some(1), expires: None, url: None, note: None, summary: None }],
        };
        let ev = t.observe(60.0, &round.banners());
        match &ev[0] {
            Event::Started { banner, chime } => {
                assert_eq!((banner.event.as_str(), banner.area.as_str(), banner.alert_id.clone()), ("CHILD ABDUCTION EMERGENCY", "Erie", None));
                assert!(*chime);
            }
            other => panic!("{other:?}"),
        }
    }
}
