//! The offline map's geometry (Q7/Q8: minimal, bundled, no tile downloads): the lake outlines and
//! the Niagara River from Natural Earth (public domain), clipped to the 50-mile area, plus the
//! distance rings. Nothing here touches the network.

use super::geo::{to_pixels, LatLon, RADIUS_MILES};
use serde::Deserialize;

const WATER_JSON: &str = include_str!("../../data/cameras/water.json");

#[derive(Debug, Clone, Deserialize)]
pub struct Lake {
    pub name: String,
    pub ring: Vec<[f64; 2]>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct River {
    pub name: String,
    pub line: Vec<[f64; 2]>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Water {
    pub lakes: Vec<Lake>,
    pub rivers: Vec<River>,
}

pub fn water() -> Water {
    serde_json::from_str(WATER_JSON).expect("bundled water.json is valid")
}

/// Even-odd point-in-polygon on (lon, lat) rings.
pub fn ring_contains(ring: &[[f64; 2]], p: LatLon) -> bool {
    let mut inside = false;
    let n = ring.len();
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (xi, yi, xj, yj) = (ring[i][0], ring[i][1], ring[j][0], ring[j][1]);
        if (yi > p.lat) != (yj > p.lat) && p.lon < (xj - xi) * (p.lat - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub fn is_water(w: &Water, p: LatLon) -> bool {
    w.lakes.iter().any(|l| ring_contains(&l.ring, p))
}

/// A polyline in map pixels. Points outside the square map are kept (the view clips), so a shoreline
/// that leaves the picture still draws up to the edge.
pub fn to_screen(points: &[[f64; 2]], size: f64) -> Vec<(f64, f64)> {
    let scale = size / (2.0 * RADIUS_MILES);
    points
        .iter()
        .filter_map(|p| LatLon::new(p[1], p[0]))
        .map(|ll| {
            let (x, y) = super::geo::project(ll);
            (size / 2.0 + x * scale, size / 2.0 + y * scale)
        })
        .collect()
}

/// The three distance rings (10, 25 and 50 miles) as radii in pixels.
pub fn ring_radii(size: f64) -> [f64; 3] {
    let scale = size / (2.0 * RADIUS_MILES);
    [10.0 * scale, 25.0 * scale, 50.0 * scale]
}

/// Where to draw the radar PNG (requested for [`super::weather::area_bbox`]) on a square map of
/// `size` px, as (x, y, width, height). It extends a little beyond the 50-mile square, so the view
/// clips it. Uses the same projection as pins and shorelines, so echoes land on the right towns.
pub fn radar_rect(size: f64) -> (f64, f64, f64, f64) {
    let (w, s, e, n) = super::weather::area_bbox();
    let (x0, y0) = to_screen(&[[w, n]], size)[0];
    let (x1, y1) = to_screen(&[[e, s]], size)[0];
    (x0, y0, x1 - x0, y1 - y0)
}

/// A camera's position on the map, or `None` when it falls outside.
pub fn pin(p: LatLon, size: f64) -> Option<(f64, f64)> {
    to_pixels(p, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(lat: f64, lon: f64) -> LatLon {
        LatLon::new(lat, lon).unwrap()
    }

    #[test]
    fn the_bundled_water_loads_and_is_small() {
        let w = water();
        let names: Vec<&str> = w.lakes.iter().map(|l| l.name.as_str()).collect();
        assert!(names.contains(&"Lake Erie") && names.contains(&"Lake Ontario"));
        assert!(w.rivers.iter().any(|r| r.name == "Niagara River" && r.line.len() >= 3));
        assert!(WATER_JSON.len() < 20_000, "an offline map should stay tiny: {} bytes", WATER_JSON.len());
    }

    #[test]
    fn open_lake_is_water_and_inland_is_land() {
        let w = water();
        assert!(is_water(&w, p(42.72, -79.25)), "open Lake Erie between Dunkirk and Fort Erie");
        assert!(!is_water(&w, p(42.55, -79.05)), "Hamburg shore is land");
        assert!(is_water(&w, p(43.45, -78.80)), "open Lake Ontario off Olcott");
        assert!(!is_water(&w, p(42.70, -78.60)), "East Aurora is land");
        assert!(!is_water(&w, p(43.17, -78.69)), "Lockport is land");
    }

    #[test]
    fn rings_are_ten_twenty_five_and_fifty_miles() {
        let r = ring_radii(1000.0);
        assert_eq!(r, [100.0, 250.0, 500.0]);
    }

    #[test]
    fn lake_erie_runs_along_the_south_west_of_the_map() {
        let w = water();
        let erie = w.lakes.iter().find(|l| l.name == "Lake Erie").unwrap();
        let px = to_screen(&erie.ring, 800.0);
        assert!(px.iter().any(|(x, y)| *x < 400.0 && *y > 400.0), "water south-west of Buffalo");
    }

    #[test]
    fn the_radar_image_is_placed_by_the_same_projection() {
        let (x, y, w, h) = radar_rect(800.0);
        assert!(x < 0.0 && y < 0.0, "a little larger than the map on every side: {:?}", (x, y));
        assert!(x + w > 800.0 && y + h > 800.0);
        // Buffalo (the map centre) sits in the middle of the radar image.
        assert!((x + w / 2.0 - 400.0).abs() < 1.0 && (y + h / 2.0 - 400.0).abs() < 1.0);
        // About 5 % margin, from the bbox padding.
        assert!((w / 800.0 - 1.05).abs() < 0.02, "{}", w / 800.0);
    }

    #[test]
    fn pins_use_the_same_projection_as_the_outlines() {
        let (x, y) = pin(p(42.8864, -78.8784), 800.0).unwrap();
        assert!((x - 400.0).abs() < 1e-6 && (y - 400.0).abs() < 1e-6);
        assert!(pin(p(45.0, -78.88), 800.0).is_none(), "north of the map");
    }
}
