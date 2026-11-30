//! The key card and the hint line (W983). Nothing is labelled on the map itself, so when a key is pressed a
//! small card fades in that names every symbol currently on screen (and only those), plus a line of hints for
//! what the keys do right now. Both fade out after six seconds of quiet; while the tour runs they are not shown.
//!
//! Pure: which entries, what the hints say, and how opaque they are at a given moment.

use super::model::{CameraKind, Service};
use super::pins::{Kind, Pin};
use super::sheet::Tab;
use super::theme::{self, Rgb};

/// One line of the card: an icon, its name, and a tint when the colour means something.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub icon: &'static str,
    pub label: String,
    pub tint: Option<Rgb>,
}

/// What is on screen right now.
#[derive(Debug, Clone, Default)]
pub struct Visible<'a> {
    /// The pins on the window.
    pub pins: &'a [&'a Pin],
    pub planes: usize,
    pub emergency: bool,
    pub radar: bool,
    pub wind: bool,
    /// The events of the alerts shaded on the map.
    pub alerts: &'a [&'a str],
}

fn push_once(v: &mut Vec<Entry>, e: Entry) {
    if !v.iter().any(|x| x.icon == e.icon && x.label == e.label) {
        v.push(e);
    }
}

/// The entries for what is visible, in a stable order: cameras, bridges, Home, feeds, conditions pins, then
/// aircraft, radar, wind, then each alert. Empty when nothing is on screen.
pub fn entries(v: &Visible) -> Vec<Entry> {
    let mut out = Vec::new();
    let kind_pins = |f: &dyn Fn(&Kind) -> bool| v.pins.iter().any(|p| f(&p.kind));
    if kind_pins(&|k| matches!(k, Kind::Camera(_))) {
        // One line per camera kind that is shown, each with its badge.
        for (ck, name) in [(CameraKind::Traffic, "Traffic camera"), (CameraKind::Weather, "Weather camera"), (CameraKind::Scenic, "Scenic camera"), (CameraKind::Harbour, "Harbour camera"), (CameraKind::City, "City camera")] {
            if kind_pins(&|k| *k == Kind::Camera(ck)) {
                push_once(&mut out, Entry { icon: Kind::Camera(ck).badge().unwrap_or("cctv"), label: name.into(), tint: None });
            }
        }
    }
    if kind_pins(&|k| matches!(k, Kind::Border)) {
        push_once(&mut out, Entry { icon: "landmark", label: "Border crossing (wait time)".into(), tint: None });
    }
    if kind_pins(&|k| matches!(k, Kind::Home)) {
        push_once(&mut out, Entry { icon: "house", label: "Home".into(), tint: None });
    }
    for (svc, name) in [(Service::Police, "Police scanner feed"), (Service::Fire, "Fire scanner feed"), (Service::Combined, "Police and fire feed")] {
        if kind_pins(&|k| *k == Kind::Feed(svc)) {
            push_once(&mut out, Entry { icon: Kind::Feed(svc).icon(), label: name.into(), tint: None });
        }
    }
    for p in v.pins {
        match &p.kind {
            Kind::Airport(cat) => push_once(&mut out, Entry { icon: "tower-control", label: format!("Airport, {cat} (not VFR)"), tint: theme::flight_category(cat) }),
            Kind::Quake => push_once(&mut out, Entry { icon: "activity", label: "Earthquake, M2.5 or more".into(), tint: Some(theme::c(theme::STATE_STALE)) }),
            Kind::Gauge(stage) => push_once(&mut out, Entry { icon: "gauge", label: format!("River gauge at {stage} stage or above"), tint: Some(theme::c(theme::STATE_STALE)) }),
            _ => {}
        }
    }
    if v.planes > 0 {
        push_once(&mut out, Entry { icon: "plane", label: "Aircraft (colour = altitude)".into(), tint: Some(theme::altitude_colour(Some(15_000))) });
    }
    if v.emergency {
        push_once(&mut out, Entry { icon: "plane", label: "Aircraft emergency".into(), tint: Some(theme::c(theme::EMERGENCY)) });
    }
    if v.radar {
        push_once(&mut out, Entry { icon: "radar", label: "Radar echoes (last hour looping)".into(), tint: None });
    }
    if v.wind {
        push_once(&mut out, Entry { icon: "wind", label: "Wind flow".into(), tint: None });
    }
    for ev in v.alerts {
        push_once(&mut out, Entry { icon: super::hud::hazard_icon(ev), label: format!("{ev} (shaded)"), tint: theme::hazard_colour(ev) });
    }
    out
}

/// What the keys do right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintState {
    /// The map, nothing focused.
    Map,
    /// A pin has the cursor.
    PinFocused,
    /// A cluster is fanned out and a member is selected.
    ClusterMember,
    /// The bottom sheet is up on this tab.
    Sheet(Tab),
}

pub fn hint_line(s: HintState) -> &'static str {
    match s {
        HintState::Map => "Arrows choose a pin  ·  + / - zoom  ·  M menu  ·  F1 weather  ·  F2 scanner  ·  F4 distance",
        HintState::PinFocused => "OK open  ·  Arrows move on  ·  Back drops the cursor  ·  M menu",
        HintState::ClusterMember => "Left / Right step through  ·  OK open  ·  Back closes the group",
        HintState::Sheet(Tab::Menu) => "Arrows choose  ·  OK select  ·  Back closes",
        HintState::Sheet(_) => "Left / Right tabs  ·  Up / Down choose  ·  OK select  ·  Back closes",
    }
}

/// Fades the card and hints in on input and out after quiet.
#[derive(Debug, Clone, Copy)]
pub struct Fader {
    last_input_ms: Option<u64>,
}

/// Fade in over this long after an input.
pub const FADE_IN_MS: u64 = 180;
/// Stay fully shown this long after the last input.
pub const HOLD_MS: u64 = 6000;
/// Then fade out over this long.
pub const FADE_OUT_MS: u64 = 500;

impl Default for Fader {
    fn default() -> Self {
        Fader { last_input_ms: None }
    }
}

impl Fader {
    /// Any key or pointer input.
    pub fn touch(&mut self, now_ms: u64) {
        self.last_input_ms = Some(now_ms);
    }

    /// 0.0 (hidden) to 1.0 (shown). Hidden before any input.
    pub fn opacity(&self, now_ms: u64) -> f64 {
        let Some(t) = self.last_input_ms else { return 0.0 };
        let age = now_ms.saturating_sub(t);
        if age < FADE_IN_MS {
            return age as f64 / FADE_IN_MS as f64;
        }
        if age < FADE_IN_MS + HOLD_MS {
            return 1.0;
        }
        let out = age - FADE_IN_MS - HOLD_MS;
        if out >= FADE_OUT_MS { 0.0 } else { 1.0 - out as f64 / FADE_OUT_MS as f64 }
    }

    /// Is a frame-clock tick still needed to finish the fade?
    pub fn animating(&self, now_ms: u64) -> bool {
        self.last_input_ms.is_some_and(|t| now_ms.saturating_sub(t) < FADE_IN_MS + HOLD_MS + FADE_OUT_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::pins::from_fixture;
    use crate::cameras::scenario::{build, Scenario};

    fn visible_of<'a>(pins: &'a [&'a Pin], alerts: &'a [&'a str]) -> Visible<'a> {
        Visible { pins, planes: 6, emergency: false, radar: true, wind: true, alerts }
    }

    #[test]
    fn the_card_lists_only_what_is_on_screen_and_each_symbol_once() {
        let f = build(Scenario::Storm);
        let all = from_fixture(&f);
        let refs: Vec<&Pin> = all.iter().collect();
        let e = entries(&visible_of(&refs, &[]));
        let labels: Vec<&str> = e.iter().map(|x| x.label.as_str()).collect();
        for want in ["Traffic camera", "Weather camera", "Scenic camera", "Harbour camera", "Border crossing (wait time)", "Police scanner feed", "Fire scanner feed", "Police and fire feed", "Aircraft (colour = altitude)", "Radar echoes (last hour looping)", "Wind flow"] {
            assert!(labels.contains(&want), "{want} in {labels:?}");
        }
        assert!(labels.iter().any(|l| l.starts_with("Airport, IFR")) && labels.iter().any(|l| l.starts_with("Airport, MVFR")));
        let mut seen = std::collections::HashSet::new();
        assert!(e.iter().all(|x| seen.insert((x.icon, x.label.clone()))), "no duplicates");
        // Take the pins away and the cards for them go.
        let few: Vec<&Pin> = all.iter().filter(|p| matches!(p.kind, Kind::Border)).collect();
        let e2 = entries(&Visible { pins: &few, planes: 0, emergency: false, radar: false, wind: false, alerts: &[] });
        assert_eq!(e2.iter().map(|x| x.label.as_str()).collect::<Vec<_>>(), vec!["Border crossing (wait time)"]);
        assert!(entries(&Visible::default()).is_empty(), "nothing on screen, nothing to explain");
    }

    #[test]
    fn alerts_and_emergencies_appear_with_their_hazard_icon_and_colour() {
        let e = entries(&Visible { pins: &[], planes: 1, emergency: true, radar: false, wind: false, alerts: &["Lake Effect Snow Warning", "Small Craft Advisory"] });
        let les = e.iter().find(|x| x.label.starts_with("Lake Effect")).unwrap();
        assert_eq!(les.icon, "snowflake");
        assert_eq!(les.tint.map(|t| t.css()), Some("#008b8b".to_string()));
        assert_eq!(e.iter().find(|x| x.label.starts_with("Small Craft")).unwrap().icon, "sailboat");
        let em = e.iter().find(|x| x.label == "Aircraft emergency").unwrap();
        assert_eq!(em.tint, Some(theme::c(theme::EMERGENCY)));
        // Every icon the card uses is vendored.
        for x in &e {
            assert!(crate::cameras::lucide::NAMES.contains(&x.icon), "{}", x.icon);
        }
    }

    #[test]
    fn the_hints_follow_what_is_open_and_never_mention_a_key_that_does_nothing_there() {
        assert!(hint_line(HintState::Map).contains("M menu") && hint_line(HintState::Map).contains("F1"));
        assert!(hint_line(HintState::PinFocused).contains("OK open"));
        assert!(hint_line(HintState::ClusterMember).contains("step through"));
        assert!(hint_line(HintState::Sheet(Tab::Menu)).contains("Arrows choose"));
        assert!(hint_line(HintState::Sheet(Tab::Scanner)).contains("tabs"));
        // The map's hints do not leak into the sheet: no zoom keys there.
        assert!(!hint_line(HintState::Sheet(Tab::Conditions)).contains("zoom"));
        let all = [HintState::Map, HintState::PinFocused, HintState::ClusterMember, HintState::Sheet(Tab::Menu), HintState::Sheet(Tab::Aircraft)];
        let lines: std::collections::HashSet<_> = all.iter().map(|s| hint_line(*s)).collect();
        assert_eq!(lines.len(), 5, "each state says something different");
    }

    #[test]
    fn the_fader_is_hidden_until_input_fades_in_holds_six_seconds_then_fades_out() {
        let mut f = Fader::default();
        assert_eq!(f.opacity(1_000), 0.0, "hidden before any input");
        assert!(!f.animating(1_000));
        f.touch(10_000);
        assert_eq!(f.opacity(10_000), 0.0);
        assert!((f.opacity(10_090) - 0.5).abs() < 1e-9, "half way in");
        assert_eq!(f.opacity(10_200), 1.0);
        assert_eq!(f.opacity(10_180 + 5_999), 1.0, "held");
        assert!((f.opacity(10_180 + 6_000 + 250) - 0.5).abs() < 1e-9, "half way out");
        assert_eq!(f.opacity(10_180 + 6_000 + 500), 0.0);
        assert_eq!(f.opacity(99_999), 0.0);
        assert!(f.animating(10_180 + 6_000 + 499) && !f.animating(10_180 + 6_000 + 500));
        // New input during the fade-out brings it straight back and restarts the hold.
        f.touch(10_180 + 6_000 + 250);
        assert_eq!(f.opacity(10_180 + 6_000 + 250), 0.0, "restarts the fade in");
        assert_eq!(f.opacity(10_180 + 6_000 + 250 + 200), 1.0);
        for t in (0..40_000u64).step_by(113) {
            assert!((0.0..=1.0).contains(&f.opacity(t)));
        }
    }
}
