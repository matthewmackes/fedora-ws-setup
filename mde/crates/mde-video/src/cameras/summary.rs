//! The one-line situation summary for WNY Now (W992): a sentence built by rules from the most notable
//! facts, shown in the HUD and as the first card of each tour cycle, e.g.
//! "Lake Effect Snow Warning · Peace Bridge 45 min · 24°F falling · 9 aircraft".
//!
//! No AI: facts are picked in a fixed priority order and the least important are dropped to fit.

use super::aircraft::Aircraft;
use super::border::{Crossing, Wait};
use super::motion::Trend;
use super::weather::{Alert, Conditions, Severity};

/// The longest summary, in characters.
pub const MAX_CHARS: usize = 90;
/// A bridge wait this long (minutes) is worth a mention.
pub const NOTABLE_WAIT_MIN: u32 = 20;

pub struct Input<'a> {
    pub alerts: &'a [Alert],
    pub aircraft: &'a [Aircraft],
    pub crossings: &'a [Crossing],
    pub conditions: Option<&'a Conditions>,
    /// Which way the temperature has been moving, if it moved lately.
    pub temp_trend: Option<Trend>,
}

fn alert_fact(alerts: &[Alert]) -> Option<String> {
    let worst = alerts.iter().max_by(|a, b| a.severity.cmp(&b.severity).then_with(|| b.event.cmp(&a.event)))?;
    // Advisories and statements are routine; a summary leads with a warning/watch, or anything Severe or worse.
    let notable = worst.severity >= Severity::Moderate || worst.event.contains("Warning") || worst.event.contains("Watch") || worst.event.contains("Emergency");
    if !notable {
        return None;
    }
    let more = alerts.len() - 1;
    Some(if more > 0 { format!("{} (+{more})", worst.event) } else { worst.event.clone() })
}

fn emergency_fact(aircraft: &[Aircraft]) -> Option<String> {
    let a = aircraft.iter().find(|a| a.emergency)?;
    Some(format!("Aircraft emergency {}", a.callsign))
}

fn bridge_fact(crossings: &[Crossing]) -> Option<String> {
    let (name, mins) = crossings
        .iter()
        .filter_map(|c| match c.passenger {
            Wait::Delay { minutes, .. } => Some((c.name.as_str(), minutes)),
            _ => None,
        })
        .max_by_key(|(_, m)| *m)?;
    (mins >= NOTABLE_WAIT_MIN).then(|| format!("{name} {mins} min"))
}

fn weather_fact(c: &Conditions, trend: Option<Trend>) -> Option<String> {
    let t = c.temp_f?.round() as i64;
    Some(match trend {
        Some(Trend::Down) => format!("{t}°F falling"),
        Some(Trend::Up) => format!("{t}°F rising"),
        None => format!("{t}°F {}", c.summary.to_lowercase()),
    })
}

fn aircraft_fact(aircraft: &[Aircraft]) -> Option<String> {
    let n = aircraft.iter().filter(|a| !a.on_ground).count();
    (n > 0).then(|| format!("{n} aircraft"))
}

/// The summary: facts in priority order (alert, emergency, bridge wait, weather, aircraft), joined with " · ",
/// adding each only while the whole stays within [`MAX_CHARS`]. "All quiet" when there is nothing to say.
pub fn summarise(i: &Input) -> String {
    let facts = [
        alert_fact(i.alerts),
        emergency_fact(i.aircraft),
        bridge_fact(i.crossings),
        i.conditions.and_then(|c| weather_fact(c, i.temp_trend)),
        aircraft_fact(i.aircraft),
    ];
    let mut out = String::new();
    for f in facts.into_iter().flatten() {
        let next = if out.is_empty() { f.clone() } else { format!("{out} · {f}") };
        if next.chars().count() <= MAX_CHARS {
            out = next;
        } else if out.is_empty() {
            // Even the top fact alone is too long: cut it.
            out = f.chars().take(MAX_CHARS - 1).collect::<String>() + "…";
        }
    }
    if out.is_empty() { "All quiet".to_string() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::scenario::{build, Scenario};

    fn for_scenario(s: Scenario, trend: Option<Trend>) -> String {
        let f = build(s);
        summarise(&Input { alerts: &f.alerts, aircraft: &f.aircraft, crossings: &f.crossings, conditions: Some(&f.conditions), temp_trend: trend })
    }

    #[test]
    fn each_scenario_gets_the_sentence_its_facts_deserve() {
        assert_eq!(for_scenario(Scenario::Calm, None), "41°F mostly cloudy · 6 aircraft");
        assert_eq!(for_scenario(Scenario::Calm, Some(Trend::Down)), "41°F falling · 6 aircraft");
        let le = for_scenario(Scenario::LakeEffect, Some(Trend::Down));
        assert!(le.starts_with("Lake Effect Snow Warning (+1)"), "{le}");
        assert!(le.contains("24°F falling") && le.contains("aircraft"), "{le}");
        let storm = for_scenario(Scenario::Storm, None);
        assert!(storm.starts_with("Severe Thunderstorm Warning (+2)") || storm.starts_with("Flash Flood Warning (+2)"), "{storm}");
        let em = for_scenario(Scenario::Emergency, None);
        assert!(em.starts_with("Aircraft emergency N421MD"), "{em}");
    }

    #[test]
    fn warnings_lead_but_routine_advisories_do_not() {
        let f = build(Scenario::Storm);
        let adv: Vec<Alert> = f.alerts.iter().filter(|a| a.event == "Small Craft Advisory").cloned().collect();
        let s = summarise(&Input { alerts: &adv, aircraft: &[], crossings: &[], conditions: None, temp_trend: None });
        assert_eq!(s, "All quiet", "a minor advisory alone is not worth leading with");
        // A Minor event named Watch is.
        let mut w = adv[0].clone();
        w.event = "Flood Watch".into();
        let s = summarise(&Input { alerts: &[w], aircraft: &[], crossings: &[], conditions: None, temp_trend: None });
        assert_eq!(s, "Flood Watch");
    }

    #[test]
    fn a_long_bridge_wait_is_mentioned_and_a_short_one_is_not() {
        let mut f = build(Scenario::Calm);
        assert!(!for_scenario(Scenario::Calm, None).contains("Bridge"), "12 minutes is routine");
        f.crossings[0].passenger = Wait::Delay { minutes: 45, lanes_open: 2 };
        f.crossings[1].passenger = Wait::Delay { minutes: 30, lanes_open: 2 };
        let s = summarise(&Input { alerts: &[], aircraft: &[], crossings: &f.crossings, conditions: None, temp_trend: None });
        assert_eq!(s, "Peace Bridge 45 min", "the longest wait wins");
        f.crossings[0].passenger = Wait::Unknown;
        f.crossings[1].passenger = Wait::Closed;
        let s = summarise(&Input { alerts: &[], aircraft: &[], crossings: &f.crossings, conditions: None, temp_trend: None });
        assert_eq!(s, "All quiet", "unknown and closed are not waits");
    }

    #[test]
    fn the_summary_never_exceeds_the_limit_and_drops_the_least_important_facts_first() {
        let f = build(Scenario::LakeEffect);
        let mut al = f.alerts[0].clone();
        al.event = "A Very Long Hypothetical Event Name That Goes On And On Warning Issued".into();
        let s = summarise(&Input { alerts: &[al.clone()], aircraft: &f.aircraft, crossings: &f.crossings, conditions: Some(&f.conditions), temp_trend: Some(Trend::Down) });
        assert!(s.chars().count() <= MAX_CHARS, "{} chars: {s}", s.chars().count());
        assert!(s.starts_with("A Very Long Hypothetical"), "the alert stays: it is first");
        // A single absurdly long fact is cut with an ellipsis.
        al.event = "W".repeat(200) + " Warning";
        let s = summarise(&Input { alerts: &[al], aircraft: &[], crossings: &[], conditions: None, temp_trend: None });
        assert!(s.chars().count() <= MAX_CHARS && s.ends_with('…'), "{s}");
        // Every scenario respects the limit.
        for sc in Scenario::ALL {
            assert!(for_scenario(sc, Some(Trend::Up)).chars().count() <= MAX_CHARS);
        }
    }

    #[test]
    fn nothing_known_is_all_quiet_and_planes_on_the_ground_are_not_counted() {
        assert_eq!(summarise(&Input { alerts: &[], aircraft: &[], crossings: &[], conditions: None, temp_trend: None }), "All quiet");
        let mut f = build(Scenario::Calm);
        for a in &mut f.aircraft {
            a.on_ground = true;
        }
        let s = summarise(&Input { alerts: &[], aircraft: &f.aircraft, crossings: &[], conditions: None, temp_trend: None });
        assert_eq!(s, "All quiet");
        // Unknown temperature is simply left out, never shown as zero.
        let mut c = f.conditions.clone();
        c.temp_f = None;
        let s = summarise(&Input { alerts: &[], aircraft: &[], crossings: &[], conditions: Some(&c), temp_trend: None });
        assert_eq!(s, "All quiet");
    }
}
