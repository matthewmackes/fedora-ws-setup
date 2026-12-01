//! Where active alerts apply, for the WNY Now map (W977): each alert becomes a shaded area in its official
//! NWS hazard colour: the warning's own polygon when the NWS gave one, otherwise the outlines of the
//! counties and lake forecast zones it names. The canvas fills them faintly and runs a slow hatch over them.
//!
//! Pure: the data (counties, zones) comes from `terrain`, the colours from `theme`.

use super::terrain::Terrain;
use super::theme::{self, Rgb};
use super::weather::{Alert, Severity};

/// One alert's footprint.
#[derive(Debug, Clone, PartialEq)]
pub struct Shade {
    pub alert_id: String,
    pub event: String,
    pub severity: Severity,
    /// The official hazard colour (a severity colour when the NWS table does not know the event).
    pub colour: Rgb,
    /// Rings of `[lon, lat]`; fill them together (nonzero) so shared county edges leave no seam.
    pub rings: Vec<Vec<[f64; 2]>>,
    /// Where the rings came from.
    pub source: Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The alert's own warning polygon.
    Polygon,
    /// County and lake-zone outlines named by its UGC codes.
    Zones,
}

/// The areas to shade, least severe first so the worst alert is painted last and shows on top where they
/// overlap. An alert whose zones are not in the bundled data (outside the area) and that has no polygon
/// has no shade.
pub fn shades(alerts: &[Alert], terrain: &Terrain) -> Vec<Shade> {
    let mut out: Vec<Shade> = alerts
        .iter()
        .filter_map(|a| {
            let (rings, source) = if !a.polygon.is_empty() {
                (a.polygon.clone(), Source::Polygon)
            } else {
                let rings: Vec<Vec<[f64; 2]>> = a.zones.iter().filter_map(|z| terrain.zone(z)).flat_map(|z| z.rings.iter().cloned()).collect();
                (rings, Source::Zones)
            };
            (!rings.is_empty()).then(|| Shade { alert_id: a.id.clone(), event: a.event.clone(), severity: a.severity, colour: theme::alert_colour(&a.event, a.severity), rings, source })
        })
        .collect();
    out.sort_by(|a, b| a.severity.cmp(&b.severity).then_with(|| a.event.cmp(&b.event)));
    out
}

/// Fill opacity for a shade: stronger for worse alerts, but always a veil, never a block.
pub fn fill_alpha(severity: Severity) -> f64 {
    match severity {
        // A faint tint inside the weather opacity budget (`precip::ALERT_FILL_MAX`); the outline carries the severity.
        Severity::Extreme => 0.10,
        Severity::Severe => 0.09,
        Severity::Moderate => 0.08,
        Severity::Minor | Severity::Unknown => 0.06,
    }
}

/// Spacing of the hatch lines in px at 1080p, and how fast they drift (px per second).
pub const HATCH_GAP: f64 = 14.0;
pub const HATCH_SPEED: f64 = 6.0;

/// The hatch's offset along its normal at `now_ms`, wrapped to one gap: the lines creep slowly, and at 0
/// (frozen) they sit at rest.
pub fn hatch_offset(now_ms: u64, scale: f64) -> f64 {
    let gap = HATCH_GAP * scale;
    (now_ms as f64 / 1000.0 * HATCH_SPEED * scale).rem_euclid(gap)
}

/// The slow breath of the alert layer's opacity: a 6 s cycle between 0.75 and 1.0. (The hatch itself is baked;
/// redrawing hundreds of clipped lines every frame was the most expensive thing on the T480, so the area pulses
/// instead of its lines drifting.)
pub fn pulse(now_ms: u64) -> f64 {
    let phase = (now_ms % 6000) as f64 / 6000.0 * std::f64::consts::TAU;
    0.875 + 0.125 * phase.sin()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::scenario::{build, Scenario};
    use crate::cameras::terrain;

    #[test]
    fn a_lake_effect_warning_shades_the_south_towns_counties_in_its_official_colour() {
        let f = build(Scenario::LakeEffect);
        let sh = shades(&f.alerts, terrain::get());
        let les = sh.iter().find(|s| s.event == "Lake Effect Snow Warning").expect("the warning is shaded");
        assert_eq!(les.colour.css(), "#008b8b");
        assert_eq!(les.source, Source::Zones);
        // Erie, Wyoming, Chautauqua and Cattaraugus: four counties' worth of rings.
        let erie = terrain::get().zone("NYC029").unwrap().rings.len();
        assert!(les.rings.len() >= erie + 3, "{}", les.rings.len());
        assert!(les.rings.iter().any(|r| crate::cameras::mapdata::ring_contains(r, crate::cameras::geo::BUFFALO)), "Buffalo is under it");
    }

    #[test]
    fn a_marine_advisory_shades_its_lake_zone_and_the_worst_alert_is_painted_last() {
        let f = build(Scenario::Storm);
        let sh = shades(&f.alerts, terrain::get());
        let sca = sh.iter().find(|s| s.event == "Small Craft Advisory").expect("the lake zone is shaded");
        assert_eq!(sca.colour.css(), "#d8bfd8");
        // Least severe first, worst last.
        let sev: Vec<Severity> = sh.iter().map(|s| s.severity).collect();
        assert!(sev.windows(2).all(|w| w[0] <= w[1]), "{sev:?}");
        assert_eq!(sh.last().unwrap().severity, Severity::Severe);
    }

    #[test]
    fn a_warning_polygon_wins_over_its_zones_and_an_alert_with_no_known_area_has_no_shade() {
        let terr = terrain::get();
        let poly = vec![vec![[-78.9, 42.8], [-78.7, 42.8], [-78.7, 43.0], [-78.9, 43.0], [-78.9, 42.8]]];
        let mut a = crate::cameras::scenario::build(Scenario::Storm).alerts[0].clone();
        a.polygon = poly.clone();
        let sh = shades(&[a.clone()], terr);
        assert_eq!(sh[0].source, Source::Polygon);
        assert_eq!(sh[0].rings, poly, "the polygon, not the counties");
        let mut none = a;
        none.polygon.clear();
        none.zones = vec!["NYC999".into(), "ZZZ000".into()];
        assert!(shades(&[none], terr).is_empty(), "zones outside the bundled data: nothing to draw");
        assert!(shades(&[], terr).is_empty());
    }

    #[test]
    fn nws_warning_geometry_is_parsed_into_rings() {
        let json = r#"{"features":[{"geometry":{"type":"Polygon","coordinates":[[[-78.9,42.8],[-78.7,42.8],[-78.7,43.0],[-78.9,42.8]]]},
            "properties":{"id":"w1","event":"Severe Thunderstorm Warning","severity":"Severe","geocode":{"UGC":["NYC029"]}}},
            {"geometry":null,"properties":{"id":"a1","event":"Wind Advisory","severity":"Minor","geocode":{"UGC":["NYC029"]}}}]}"#;
        let alerts = crate::cameras::weather::parse_alerts(json, &[]);
        let svr = alerts.iter().find(|a| a.id == "w1").unwrap();
        assert_eq!(svr.polygon.len(), 1);
        assert_eq!(svr.polygon[0].len(), 4);
        assert!(alerts.iter().find(|a| a.id == "a1").unwrap().polygon.is_empty(), "an advisory has zones, not a polygon");
        // A multipolygon gives one ring per part; anything else gives none.
        let multi = serde_json::json!({"type":"MultiPolygon","coordinates":[[[[0.0,0.0],[1.0,0.0],[1.0,1.0],[0.0,0.0]]],[[[2.0,2.0],[3.0,2.0],[3.0,3.0],[2.0,2.0]]]]});
        assert_eq!(crate::cameras::weather::polygon_rings(&multi).len(), 2);
        assert!(crate::cameras::weather::polygon_rings(&serde_json::json!({"type":"Point","coordinates":[0,0]})).is_empty());
        assert!(crate::cameras::weather::polygon_rings(&serde_json::Value::Null).is_empty());
    }

    #[test]
    fn the_alert_layer_breathes_between_three_quarters_and_full_every_six_seconds() {
        let mut lo: f64 = 1.0;
        let mut hi: f64 = 0.0;
        for t in (0..6000).step_by(50) {
            let p = pulse(t);
            lo = lo.min(p);
            hi = hi.max(p);
        }
        assert!((lo - 0.75).abs() < 0.01 && (hi - 1.0).abs() < 0.01, "{lo} {hi}");
        assert!((pulse(0) - pulse(6000)).abs() < 1e-9, "a 6 s cycle");
        assert!((0.0..=1.0).contains(&pulse(123_456_789)));
    }

    #[test]
    fn worse_alerts_get_a_stronger_veil_and_the_hatch_creeps_then_wraps() {
        assert!(fill_alpha(Severity::Extreme) > fill_alpha(Severity::Severe));
        assert!(fill_alpha(Severity::Severe) > fill_alpha(Severity::Moderate));
        assert!(fill_alpha(Severity::Moderate) > fill_alpha(Severity::Minor));
        assert!(fill_alpha(Severity::Extreme) <= crate::cameras::precip::ALERT_FILL_MAX, "a veil, never a block");
        assert_eq!(hatch_offset(0, 1.0), 0.0, "at rest when frozen");
        assert!((hatch_offset(1000, 1.0) - 6.0).abs() < 1e-9);
        assert!(hatch_offset(10_000, 1.0) < HATCH_GAP && hatch_offset(10_000, 1.0) >= 0.0, "wraps within one gap");
        assert!((hatch_offset(1000, 2.0) - 12.0).abs() < 1e-9, "scales with the output");
    }
}
