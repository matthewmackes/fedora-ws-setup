//! The offline map's geometry (Q7/Q8: minimal, bundled, no tile downloads): the lake outlines and
//! the Niagara River from Natural Earth (public domain), clipped to the 50-mile area, plus the
//! distance rings. Nothing here touches the network.

use super::geo::{to_pixels, LatLon, RADIUS_MILES};
use serde::Deserialize;

const WATER_JSON: &str = include_str!("../../data/cameras/water.json");
const ROADS_JSON: &str = include_str!("../../data/cameras/roads.json");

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

/// One named road: its short display name, its highway reference, and its centreline pieces as
/// (lon, lat) polylines (an OpenStreetMap way each).
#[derive(Debug, Clone, Deserialize)]
pub struct Road {
    pub name: String,
    #[serde(default)]
    pub r#ref: String,
    pub lines: Vec<Vec<[f64; 2]>>,
}

#[derive(Debug, Clone, Deserialize)]
struct RoadFile {
    roads: Vec<Road>,
}

pub fn roads() -> Vec<Road> {
    serde_json::from_str::<RoadFile>(ROADS_JSON).expect("bundled roads.json is valid").roads
}

/// The label a road gets on the map ("Niagara Falls Boulevard" → "Niagara Falls Blvd").
pub fn road_label(name: &str) -> String {
    name.replace("Boulevard", "Blvd").replace("Road", "Rd").replace("Drive", "Dr")
}

/// The point of a road nearest `at` (in lon, lat), for placing its label where the user is looking.
pub fn nearest_point(road: &Road, at: LatLon) -> Option<LatLon> {
    road.lines
        .iter()
        .flatten()
        .filter_map(|p| LatLon::new(p[1], p[0]))
        .min_by(|a, b| super::geo::miles_between(*a, at).partial_cmp(&super::geo::miles_between(*b, at)).unwrap_or(std::cmp::Ordering::Equal))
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

/// The zoom levels, as the view radius in miles (the short side of the window spans twice this): the first
/// ring (10 mi), the second (25 mi) and the whole 50-mile area.
pub const ZOOM_LEVELS: [f64; 3] = [10.0, 25.0, 50.0];

/// The default view: the first ring, unless a place that must stay in view (the user's home) is farther out;
/// then the smallest level that holds it with a little margin.
pub fn zoom_for(must_show_miles: Option<f64>) -> f64 {
    let need = must_show_miles.unwrap_or(0.0) * 1.15;
    ZOOM_LEVELS.iter().copied().find(|z| *z >= need).unwrap_or(ZOOM_LEVELS[2])
}

/// The next zoom level in (`closer`) or out, staying at the ends.
pub fn zoom_step(current: f64, closer: bool) -> f64 {
    let i = ZOOM_LEVELS.iter().position(|z| (*z - current).abs() < 1e-9).unwrap_or(0);
    let j = if closer { i.saturating_sub(1) } else { (i + 1).min(ZOOM_LEVELS.len() - 1) };
    ZOOM_LEVELS[j]
}

/// The pixel side of the 50-mile square when the window's short side shows `view_radius_miles` either way.
pub fn side_for(short_px: f64, view_radius_miles: f64) -> f64 {
    short_px * RADIUS_MILES / view_radius_miles.max(1.0)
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
    fn the_bundled_water_loads_and_is_small_and_the_four_requested_roads_are_bundled_and_run_where_they_should() {
        // Merged from `the_bundled_water_loads_and_is_small` and `the_four_requested_roads_are_bundled_and_run_where_they_should`; each runs in its own closure.
        (|| {
        let w = water();
        let names: Vec<&str> = w.lakes.iter().map(|l| l.name.as_str()).collect();
        assert!(names.contains(&"Lake Erie") && names.contains(&"Lake Ontario"));
        assert!(w.rivers.iter().any(|r| r.name == "Niagara River" && r.line.len() >= 3));
        assert!(WATER_JSON.len() < 20_000, "an offline map should stay tiny: {} bytes", WATER_JSON.len());
    })();
        (|| {
        let r = roads();
        let names: Vec<&str> = r.iter().map(|x| x.name.as_str()).collect();
        for want in ["Transit Road", "Maple Road", "Sheridan Drive", "Niagara Falls Boulevard"] {
            assert!(names.contains(&want), "{want} missing from {names:?}");
        }
        let get = |n: &str| r.iter().find(|x| x.name == n).unwrap();
        let lon_span = |x: &Road| { let v: Vec<f64> = x.lines.iter().flatten().map(|p| p[0]).collect(); v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min) };
        let lat_span = |x: &Road| { let v: Vec<f64> = x.lines.iter().flatten().map(|p| p[1]).collect(); v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min) };
        assert!(lat_span(get("Transit Road")) > 0.4 && lon_span(get("Transit Road")) < 0.1, "Transit Road runs north-south");
        assert!(lon_span(get("Sheridan Drive")) > 0.2 && lat_span(get("Sheridan Drive")) < 0.1, "Sheridan Drive runs east-west");
        assert!(lon_span(get("Maple Road")) > 0.1 && lat_span(get("Maple Road")) < 0.05, "Maple Road runs east-west through Amherst");
        assert!(lat_span(get("Niagara Falls Boulevard")) > 0.12, "Niagara Falls Boulevard runs toward the Falls");
        assert!(r.iter().all(|x| x.lines.iter().flatten().all(|p| LatLon::new(p[1], p[0]).is_some_and(super::super::geo::in_area))), "every point is inside the 50-mile area");
        assert!(ROADS_JSON.len() < 60_000, "still small: {} bytes", ROADS_JSON.len());
    })();
    }

    #[test]
    fn the_first_ring_is_the_default_view_and_home_can_wi_and_zooming_steps_through_the_three_levels_and_stops_a() {
        // Merged from `the_first_ring_is_the_default_view_and_home_can_widen_it` and `zooming_steps_through_the_three_levels_and_stops_at_the_ends`; each runs in its own closure.
        (|| {
        assert_eq!(zoom_for(None), 10.0, "zoomed to the first ring");
        assert_eq!(zoom_for(Some(6.0)), 10.0);
        assert_eq!(zoom_for(Some(9.0)), 25.0, "9 mi + margin does not fit the 10 mi view");
        assert_eq!(zoom_for(Some(20.0)), 25.0);
        assert_eq!(zoom_for(Some(30.0)), 50.0);
        assert_eq!(zoom_for(Some(80.0)), 50.0, "never wider than the whole area");
    })();
        (|| {
        assert_eq!(zoom_step(10.0, true), 10.0);
        assert_eq!(zoom_step(10.0, false), 25.0);
        assert_eq!(zoom_step(25.0, false), 50.0);
        assert_eq!(zoom_step(50.0, false), 50.0);
        assert_eq!(zoom_step(50.0, true), 25.0);
    })();
    }

    #[test]
    fn the_map_side_grows_as_the_view_closes_in_and_road_labels_are_short() {
        // Merged from `the_map_side_grows_as_the_view_closes_in` and `road_labels_are_short`; each runs in its own closure.
        (|| {
        assert_eq!(side_for(700.0, 50.0), 700.0, "the whole area fits the short side");
        assert_eq!(side_for(700.0, 10.0), 3500.0, "the first ring fills it: five times larger");
    })();
        (|| {
        assert_eq!(road_label("Niagara Falls Boulevard"), "Niagara Falls Blvd");
        assert_eq!(road_label("Transit Road"), "Transit Rd");
        assert_eq!(road_label("Sheridan Drive"), "Sheridan Dr");
    })();
    }

    #[test]
    fn a_road_label_goes_at_the_point_nearest_the_viewer_and_open_lake_is_water_and_inland_is_land() {
        // Merged from `a_road_label_goes_at_the_point_nearest_the_viewer` and `open_lake_is_water_and_inland_is_land`; each runs in its own closure.
        (|| {
        let r = roads();
        let transit = r.iter().find(|x| x.name == "Transit Road").unwrap();
        let near_south = nearest_point(transit, p(42.75, -78.70)).unwrap();
        let near_north = nearest_point(transit, p(43.30, -78.70)).unwrap();
        assert!(near_south.lat < near_north.lat, "the label follows where you look");
    })();
        (|| {
        let w = water();
        assert!(is_water(&w, p(42.72, -79.25)), "open Lake Erie between Dunkirk and Fort Erie");
        assert!(!is_water(&w, p(42.55, -79.05)), "Hamburg shore is land");
        assert!(is_water(&w, p(43.45, -78.80)), "open Lake Ontario off Olcott");
        assert!(!is_water(&w, p(42.70, -78.60)), "East Aurora is land");
        assert!(!is_water(&w, p(43.17, -78.69)), "Lockport is land");
    })();
    }

    #[test]
    fn rings_are_ten_twenty_five_and_fifty_miles_and_lake_erie_runs_along_the_south_west_of_the_map() {
        // Merged from `rings_are_ten_twenty_five_and_fifty_miles` and `lake_erie_runs_along_the_south_west_of_the_map`; each runs in its own closure.
        (|| {
        let r = ring_radii(1000.0);
        assert_eq!(r, [100.0, 250.0, 500.0]);
    })();
        (|| {
        let w = water();
        let erie = w.lakes.iter().find(|l| l.name == "Lake Erie").unwrap();
        let px = to_screen(&erie.ring, 800.0);
        assert!(px.iter().any(|(x, y)| *x < 400.0 && *y > 400.0), "water south-west of Buffalo");
    })();
    }

    #[test]
    fn the_radar_image_is_placed_by_the_same_projection_and_pins_use_the_same_projection_as_the_outlines() {
        // Merged from `the_radar_image_is_placed_by_the_same_projection` and `pins_use_the_same_projection_as_the_outlines`; each runs in its own closure.
        (|| {
        let (x, y, w, h) = radar_rect(800.0);
        assert!(x < 0.0 && y < 0.0, "a little larger than the map on every side: {:?}", (x, y));
        assert!(x + w > 800.0 && y + h > 800.0);
        // Buffalo (the map centre) sits in the middle of the radar image.
        assert!((x + w / 2.0 - 400.0).abs() < 1.0 && (y + h / 2.0 - 400.0).abs() < 1.0);
        // About 5 % margin, from the bbox padding.
        assert!((w / 800.0 - 1.05).abs() < 0.02, "{}", w / 800.0);
    })();
        (|| {
        let (x, y) = pin(p(42.8864, -78.8784), 800.0).unwrap();
        assert!((x - 400.0).abs() < 1e-6 && (y - 400.0).abs() < 1e-6);
        assert!(pin(p(45.0, -78.88), 800.0).is_none(), "north of the map");
    })();
    }
}
