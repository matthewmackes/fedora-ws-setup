//! Alerts in music (W1063): which alerts interrupt the music, announced once each, and the duck level.
//! Severe and Extreme alerts always interrupt; Moderate ones only when they are lake effect (the local winter hazard).

use nv::cameras::chyron::{Item, Kind};
use nv::cameras::weather::Severity;
use std::collections::HashSet;

/// How far the music is pulled down while an alert is announced, in dB, and the same as a gain.
pub const DUCK_DB: f64 = 12.0;
pub fn duck_gain() -> f64 {
    10f64.powf(-DUCK_DB / 20.0)
}
/// How long the music stays ducked, seconds.
pub const DUCK_SECS: u64 = 12;

pub fn interrupts(it: &Item) -> bool {
    match it.kind {
        Kind::Alert(Severity::Severe) | Kind::Alert(Severity::Extreme) => true,
        Kind::Alert(Severity::Moderate) => {
            let t = it.text.to_lowercase();
            t.contains("lake effect") || t.contains("lake-effect")
        }
        _ => false,
    }
}

#[derive(Default)]
pub struct Watcher {
    seen: HashSet<String>,
}

impl Watcher {
    /// The alerts in `items` that should interrupt and have not been announced before (each text once).
    pub fn fresh(&mut self, items: &[Item]) -> Vec<Item> {
        items.iter().filter(|i| interrupts(i)).filter(|i| self.seen.insert(format!("{}|{}", i.source, i.text))).cloned().collect()
    }
}

/// The volume to restore to: the pre-duck level, unless the person changed the volume meanwhile (then leave theirs alone).
pub fn restore_to(before: f64, ducked: f64, now: f64) -> Option<f64> {
    ((now - ducked).abs() < 1e-3).then_some(before)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(sev: Severity, text: &str) -> Item {
        Item { kind: Kind::Alert(sev), source: "NWS".into(), text: text.into(), published: None, expires: None, url: None, note: None, summary: None }
    }

    #[test]
    fn severe_and_extreme_interrupt_moderate_only_when_lake_effect_and_news_and_minor_never() {
        assert!(interrupts(&a(Severity::Extreme, "TORNADO WARNING: Erie")));
        assert!(interrupts(&a(Severity::Severe, "WINTER STORM WARNING: Niagara")));
        assert!(interrupts(&a(Severity::Moderate, "LAKE EFFECT SNOW WARNING: Erie")));
        assert!(!interrupts(&a(Severity::Moderate, "WIND ADVISORY: Erie")));
        assert!(!interrupts(&a(Severity::Minor, "FROST ADVISORY")));
        let news = Item { kind: Kind::News, ..a(Severity::Extreme, "x") };
        assert!(!interrupts(&news));
    }

    #[test]
    fn each_alert_is_announced_once_across_refreshes() {
        let mut w = Watcher::default();
        let list = vec![a(Severity::Severe, "STORM"), a(Severity::Minor, "FROST")];
        assert_eq!(w.fresh(&list).len(), 1);
        assert!(w.fresh(&list).is_empty(), "same list again: nothing new");
        let mut more = list.clone();
        more.push(a(Severity::Extreme, "TORNADO"));
        assert_eq!(w.fresh(&more).iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), ["TORNADO"]);
    }

    #[test]
    fn the_duck_is_twelve_db_down_and_restores_only_if_the_volume_was_left_alone() {
        assert!((20.0 * duck_gain().log10() + 12.0).abs() < 1e-9);
        assert_eq!(restore_to(0.8, 0.2, 0.2), Some(0.8));
        assert_eq!(restore_to(0.8, 0.2, 0.5), None, "the viewer changed it: leave it");
    }
}
