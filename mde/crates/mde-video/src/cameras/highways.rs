//! The highway skeleton for WNY Now (W969): motorways and trunk routes with a route number
//! (I-90, I-190, I-290, I-990, NY 33, NY 400, NY 5, US 219 ...), drawn as thin lines with a numbered
//! shield at sparse intervals. Data: `data/cameras/highways.json`, built by `tools/build_highways.py`
//! from OpenStreetMap (ODbL).
//!
//! Pure: this module decides what to draw and where shield labels could go; the canvas draws it and
//! the label placer (W970) decides which shields survive.

use super::scope::Scope;
use serde::Deserialize;
use std::sync::OnceLock;

const HIGHWAYS_JSON: &str = include_str!("../../data/cameras/highways.json");

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Highway {
    /// "I 90", "US 219", "NY 33".
    pub r#ref: String,
    /// "motorway" or "trunk".
    pub class: String,
    #[serde(default)]
    pub name: String,
    /// Polylines of `[lon, lat]`.
    pub lines: Vec<Vec<[f64; 2]>>,
}

#[derive(Deserialize)]
struct File {
    roads: Vec<Highway>,
}

pub fn all() -> &'static [Highway] {
    static H: OnceLock<Vec<Highway>> = OnceLock::new();
    H.get_or_init(|| serde_json::from_str::<File>(HIGHWAYS_JSON).expect("highways.json").roads)
}

/// Which kind of route a shield stands for (drawn with its own tile style).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShieldKind {
    Interstate,
    Us,
    State,
}

/// The number on a shield: "I 90" -> "90", "US 219" -> "219", "NY 33" -> "33"; a letter suffix stays
/// ("NY 5A" -> "5A").
pub fn shield_text(r: &str) -> &str {
    // "NY 19 Truck" -> "19": the number is the first word after the prefix.
    r.split_once(' ').and_then(|(_, n)| n.split_whitespace().next()).unwrap_or(r).trim()
}

pub fn shield_kind(r: &str) -> ShieldKind {
    if r.starts_with("I ") || r.starts_with("I-") {
        ShieldKind::Interstate
    } else if r.starts_with("US") {
        ShieldKind::Us
    } else {
        ShieldKind::State
    }
}

impl Highway {
    pub fn kind(&self) -> ShieldKind {
        shield_kind(&self.r#ref)
    }

    pub fn shield(&self) -> &str {
        shield_text(&self.r#ref)
    }

    pub fn is_motorway(&self) -> bool {
        self.class == "motorway"
    }
}

/// Line width (px at 1080p, scale applied by the caller) and opacity for a road at a zoom. Motorways
/// are a touch heavier than trunk roads, and everything thins as the view widens so 50 miles stays calm.
pub fn line_style(motorway: bool, view_miles: f64) -> (f64, f64) {
    let zoomed_in = ((50.0 - view_miles) / 45.0).clamp(0.0, 1.0); // 0 at 50 mi, 1 at 5 mi
    let base = if motorway { 1.4 } else { 1.0 };
    (base + 1.6 * zoomed_in, if motorway { 0.85 } else { 0.6 })
}

/// Pixel length of a polyline given in lon/lat.
fn px_line(scope: &Scope, line: &[[f64; 2]]) -> Vec<(f64, f64)> {
    line.iter().map(|p| scope.to_px(super::geo::LatLon { lat: p[1], lon: p[0] })).collect()
}

/// Candidate shield positions for a route: a point every `spacing_px` along each of its lines that is
/// inside the window (with `margin`), skipping any closer than half the spacing to one already chosen
/// (a motorway is two parallel one-way lines, so each shield would otherwise appear twice).
pub fn shield_positions(scope: &Scope, road: &Highway, spacing_px: f64, margin: f64) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    let near = |out: &[(f64, f64)], p: (f64, f64)| out.iter().any(|q| (q.0 - p.0).hypot(q.1 - p.1) < spacing_px / 2.0);
    for line in &road.lines {
        let pts = px_line(scope, line);
        let mut carried = spacing_px / 2.0; // the first shield sits half a spacing in, not on the very end
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let seg = (b.0 - a.0).hypot(b.1 - a.1);
            if seg == 0.0 {
                continue;
            }
            let mut at = carried;
            while at <= seg {
                let t = at / seg;
                let p = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                if scope.on_window(p.0, p.1, -margin) && scope.inside_scope(p.0, p.1) && !near(&out, p) {
                    out.push(p);
                }
                at += spacing_px;
            }
            carried = at - seg;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shields_show_just_the_route_number_and_know_their_kind() {
        assert_eq!(shield_text("I 90"), "90");
        assert_eq!(shield_text("US 219"), "219");
        assert_eq!(shield_text("NY 33"), "33");
        assert_eq!(shield_text("NY 5A"), "5A");
        assert_eq!(shield_text("NY 19 Truck"), "19", "a suffix word is not part of the number");
        assert_eq!(shield_text("Thruway"), "Thruway", "no space: left alone");
        assert_eq!(shield_kind("I 190"), ShieldKind::Interstate);
        assert_eq!(shield_kind("US 20"), ShieldKind::Us);
        assert_eq!(shield_kind("NY 400"), ShieldKind::State);
    }

    #[test]
    fn the_bundled_skeleton_has_the_routes_around_buffalo() {
        let refs: Vec<&str> = all().iter().map(|r| r.r#ref.as_str()).collect();
        for want in ["I 90", "I 190", "I 290", "I 990", "NY 33", "NY 400", "US 219"] {
            assert!(refs.contains(&want), "{want} missing from {refs:?}");
        }
        for r in all() {
            assert!(!r.lines.is_empty() && r.lines.iter().all(|l| l.len() >= 2), "{}", r.r#ref);
            assert!(["motorway", "trunk"].contains(&r.class.as_str()), "{} is {}", r.r#ref, r.class);
            for l in &r.lines {
                for [lon, lat] in l {
                    assert!((-80.3..=-77.3).contains(lon) && (41.9..=43.8).contains(lat), "{} {lon},{lat}", r.r#ref);
                }
            }
        }
    }

    #[test]
    fn the_interstate_190_really_runs_through_buffalo() {
        // I-190 passes within a mile of downtown (Niagara Square 42.8864, -78.8784).
        let road = all().iter().find(|r| r.r#ref == "I 190").unwrap();
        let near = road.lines.iter().flatten().any(|p| {
            let d = crate::cameras::geo::miles_between(crate::cameras::geo::BUFFALO, crate::cameras::geo::LatLon { lat: p[1], lon: p[0] });
            d < 1.5
        });
        assert!(near, "I-190 should pass close to downtown Buffalo");
    }

    #[test]
    fn lines_thin_as_the_view_widens_and_motorways_outweigh_trunks() {
        let (w50, _) = line_style(true, 50.0);
        let (w5, _) = line_style(true, 5.0);
        assert!(w5 > w50 * 1.8, "{w50} -> {w5}");
        for miles in [5.0, 10.0, 25.0, 50.0] {
            let (m, ma) = line_style(true, miles);
            let (t, ta) = line_style(false, miles);
            assert!(m > t && ma > ta, "{miles} mi");
        }
        assert!(line_style(true, 500.0).0 > 0.0 && line_style(true, 0.5).0.is_finite());
    }

    #[test]
    fn shields_are_spaced_inside_the_window_and_never_doubled_on_parallel_lines() {
        // A straight east-west road through the centre, drawn twice 6 px apart like a dual carriageway.
        let scope = Scope::new(1000.0, 800.0, 25.0);
        let y0 = 0.0;
        let a: Vec<[f64; 2]> = (0..=20).map(|i| [-79.3 + i as f64 * 0.04, 42.8864 + y0]).collect();
        let b: Vec<[f64; 2]> = a.iter().map(|p| [p[0], p[1] + 0.0001]).collect();
        let road = Highway { r#ref: "I 90".into(), class: "motorway".into(), name: String::new(), lines: vec![a, b] };
        let pos = shield_positions(&scope, &road, 200.0, 20.0);
        assert!(pos.len() >= 3, "{pos:?}");
        for (x, y) in &pos {
            assert!(scope.on_window(*x, *y, -20.0), "inside the window with margin: {x},{y}");
        }
        for (i, p) in pos.iter().enumerate() {
            for q in &pos[i + 1..] {
                assert!((p.0 - q.0).hypot(p.1 - q.1) >= 100.0 - 1e-6, "no two shields closer than half the spacing: {p:?} {q:?}");
            }
        }
        // A road wholly outside the window has none.
        let far = Highway { lines: vec![vec![[-70.0, 40.0], [-70.0, 41.0]]], ..road.clone() };
        assert!(shield_positions(&scope, &far, 200.0, 20.0).is_empty());
        // Deterministic.
        assert_eq!(pos, shield_positions(&scope, &road, 200.0, 20.0));
    }
}
