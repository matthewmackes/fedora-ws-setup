//! Bundled terrain and boundaries for the WNY Now scope (W967): the US land polygon (Canada is left
//! blank), the county and lake-zone outlines that alerts shade, and the hillshade image. All of it is
//! compiled in, built by `tools/build_boundaries.py` and `tools/build_hillshade.py`.

use super::geo::LatLon;
use super::mapdata::ring_contains;
use super::scope::Scope;
use serde::Deserialize;
use std::sync::OnceLock;

const COUNTIES_JSON: &str = include_str!("../../data/cameras/counties.json");
const MARINE_JSON: &str = include_str!("../../data/cameras/marine_zones.json");
const BORDER_JSON: &str = include_str!("../../data/cameras/border.json");
const LAKES_JSON: &str = include_str!("../../data/cameras/lakes.json");
/// The shading image: greyscale + alpha PNG, flat ground transparent.
pub const HILLSHADE_PNG: &[u8] = include_bytes!("../../data/cameras/hillshade.png");
/// The image covers this many miles either side of Buffalo, in the scope's own projection.
pub const HILLSHADE_HALF_MILES: f64 = 60.0;

/// An NWS zone (a county or a lake forecast zone) outline: `id` is the UGC code alerts carry
/// (`NYC029`, `LEZ041`), and each ring is `[lon, lat]` points.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Zone {
    pub id: String,
    pub name: String,
    pub rings: Vec<Vec<[f64; 2]>>,
}

#[derive(Deserialize)]
struct Counties {
    counties: Vec<Zone>,
}

#[derive(Deserialize)]
struct Marine {
    zones: Vec<Zone>,
}

/// A lake outline: the first ring is the shore, any others are islands (fill even-odd).
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Lake {
    pub name: String,
    pub rings: Vec<Vec<[f64; 2]>>,
}

/// A river centreline (draw it as a wide stroke: see [`River::width_miles`]).
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct River {
    pub name: String,
    pub line: Vec<[f64; 2]>,
}

impl River {
    /// How wide to draw the Niagara River at a latitude: the upper river above the Falls is about half a
    /// mile across; below them it runs in a gorge about a sixth of that.
    pub fn width_miles(lat: f64) -> f64 {
        if lat > 43.085 { 0.15 } else { 0.5 }
    }
}

#[derive(Deserialize)]
struct Lakes {
    lakes: Vec<Lake>,
    #[serde(default)]
    rivers: Vec<River>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Border {
    pub us: Vec<Vec<[f64; 2]>>,
    pub canada: Vec<Vec<[f64; 2]>>,
}

#[derive(Debug)]
pub struct Terrain {
    pub counties: Vec<Zone>,
    pub marine: Vec<Zone>,
    pub border: Border,
    /// Lake Erie and Lake Ontario to about 20 m (OpenStreetMap).
    pub lakes: Vec<Lake>,
    /// The Niagara River centreline pieces (OpenStreetMap).
    pub rivers: Vec<River>,
}

/// The bundled data, parsed once.
pub fn get() -> &'static Terrain {
    static T: OnceLock<Terrain> = OnceLock::new();
    T.get_or_init(|| {
        let lakes = serde_json::from_str::<Lakes>(LAKES_JSON).expect("lakes.json");
        Terrain {
        counties: serde_json::from_str::<Counties>(COUNTIES_JSON).expect("counties.json").counties,
        marine: serde_json::from_str::<Marine>(MARINE_JSON).expect("marine_zones.json").zones,
        border: serde_json::from_str(BORDER_JSON).expect("border.json"),
        lakes: lakes.lakes,
        rivers: lakes.rivers,
        }
    })
}

impl Terrain {
    /// The outline of a zone by its UGC code (`NYC029`, `LEZ041`), counties and lake zones alike.
    pub fn zone(&self, id: &str) -> Option<&Zone> {
        self.counties.iter().chain(self.marine.iter()).find(|z| z.id.eq_ignore_ascii_case(id))
    }

    /// Is the point on US land (inside the US polygon)? Water inside the polygon counts; the lakes
    /// are drawn over it. Used to keep land fill and terrain off the Canadian side.
    pub fn is_us(&self, p: LatLon) -> bool {
        // The county outlines follow the shore and the Niagara River closely; the Natural Earth
        // polygons only have to cover the rest.
        self.counties.iter().any(|c| c.rings.iter().any(|r| ring_contains(r, p))) || self.border.us.iter().any(|r| ring_contains(r, p)) && !self.is_canada_strict(p)
    }

    /// Inside the Canadian polygon and in no US county.
    fn is_canada_strict(&self, p: LatLon) -> bool {
        self.border.canada.iter().any(|r| ring_contains(r, p)) && !self.counties.iter().any(|c| c.rings.iter().any(|r| ring_contains(r, p)))
    }

    /// Is the point on open water of Lake Erie or Lake Ontario? Even-odd over the shore and island rings,
    /// so an island is land.
    pub fn is_lake(&self, p: LatLon) -> bool {
        self.lakes.iter().any(|l| l.rings.iter().filter(|r| ring_contains(r, p)).count() % 2 == 1)
    }

    pub fn is_canada(&self, p: LatLon) -> bool {
        self.border.canada.iter().any(|r| ring_contains(r, p))
    }
}

/// Where the hillshade image goes in a window, as (x, y, width, height) pixels.
pub fn hillshade_rect(scope: &Scope) -> (f64, f64, f64, f64) {
    let side = 2.0 * HILLSHADE_HALF_MILES * scope.px_per_mile();
    let (cx, cy) = scope.centre();
    (cx - side / 2.0, cy - side / 2.0, side, side)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::geo::BUFFALO;

    fn p(lat: f64, lon: f64) -> LatLon {
        LatLon { lat, lon }
    }

    #[test]
    fn the_bundled_counties_cover_the_area_with_their_ugc_codes() {
        let t = get();
        assert_eq!(t.counties.len(), 10);
        for id in ["NYC029", "NYC063", "NYC037", "NYC073", "NYC121", "NYC009", "NYC013", "NYC003", "NYC051", "NYC055"] {
            assert!(t.zone(id).is_some(), "{id}");
        }
        let erie = t.zone("NYC029").unwrap();
        assert_eq!(erie.name, "Erie");
        assert!(erie.rings.iter().any(|r| ring_contains(r, BUFFALO)), "Buffalo is in Erie County");
        assert!(t.zone("nyc029").is_some(), "case-insensitive");
        assert!(t.zone("NYC999").is_none());
    }

    #[test]
    fn niagara_falls_is_in_niagara_county_and_not_in_erie() {
        let t = get();
        let falls = p(43.0962, -79.0377);
        assert!(t.zone("NYC063").unwrap().rings.iter().any(|r| ring_contains(r, falls)));
        assert!(!t.zone("NYC029").unwrap().rings.iter().any(|r| ring_contains(r, falls)));
    }

    #[test]
    fn lake_zones_the_alerts_name_are_bundled() {
        let t = get();
        for id in ["LEZ020", "LEZ040", "LEZ041", "LOZ030", "LOZ042"] {
            let z = t.zone(id).unwrap_or_else(|| panic!("{id}"));
            assert!(!z.rings.is_empty() && z.rings.iter().all(|r| r.len() >= 4), "{id} is a real polygon");
        }
        // Dunkirk to Buffalo is a Lake Erie zone: a point just off Hamburg's shore is in it.
        assert!(t.zone("LEZ041").unwrap().rings.iter().any(|r| ring_contains(r, p(42.75, -79.05))));
    }

    #[test]
    fn land_is_us_only_buffalo_yes_fort_erie_no() {
        let t = get();
        assert!(t.is_us(BUFFALO));
        assert!(t.is_us(p(43.0962, -79.0377)), "Niagara Falls NY");
        assert!(t.is_us(p(42.4895, -79.3349)), "Dunkirk");
        assert!(!t.is_us(p(42.9060, -78.9330)), "Fort Erie, Ontario is not US");
        assert!(t.is_canada(p(42.9060, -78.9330)));
        assert!(!t.is_canada(BUFFALO));
        let notl = p(43.2556, -79.0716); // Niagara-on-the-Lake, Ontario
        assert!(t.is_canada(notl) && !t.is_us(notl), "Niagara-on-the-Lake is Canadian land");
    }

    #[test]
    fn the_lake_outlines_are_detailed_and_tell_water_from_land() {
        let t = get();
        assert_eq!(t.lakes.len(), 2);
        let points: usize = t.lakes.iter().map(|l| l.rings[0].len()).sum();
        assert!(points > 4000, "{points} shore points: the old outlines had a few hundred");
        assert!(t.is_lake(p(42.50, -79.40)), "open Lake Erie");
        assert!(t.is_lake(p(43.60, -78.50)), "open Lake Ontario");
        assert!(t.is_lake(p(42.83, -78.95)), "just off Buffalo's shore");
        assert!(!t.is_lake(BUFFALO), "Niagara Square is land");
        assert!(!t.is_lake(p(43.0962, -79.0377)), "Niagara Falls is land");
        assert!(!t.is_lake(p(42.4795, -79.3339)), "downtown Dunkirk is land");
        assert!(t.is_lake(p(42.5200, -79.4500)), "and the water off Dunkirk is lake");
        // Grand Island's neighbour, the Ontario peninsula, is land.
        assert!(!t.is_lake(p(43.0, -79.2)), "Ontario peninsula inland");
    }

    #[test]
    fn the_niagara_river_is_bundled_and_narrows_into_the_gorge_below_the_falls() {
        let t = get();
        assert!(!t.rivers.is_empty());
        assert!(t.rivers.iter().all(|r| r.name == "Niagara River" && r.line.len() >= 2));
        // The river runs from Buffalo's end of it to Lake Ontario: pieces reach both latitudes.
        let lats: Vec<f64> = t.rivers.iter().flat_map(|r| r.line.iter().map(|p| p[1])).collect();
        assert!(lats.iter().any(|l| *l < 42.95), "the Buffalo end");
        assert!(lats.iter().any(|l| *l > 43.24), "the Lake Ontario end");
        assert_eq!(River::width_miles(42.95), 0.5, "wide above the Falls");
        assert_eq!(River::width_miles(43.2), 0.15, "a gorge below them");
    }

    #[test]
    fn every_bundled_point_is_inside_the_clip_box_and_finite() {
        let t = get();
        let all = t.counties.iter().chain(t.marine.iter()).flat_map(|z| z.rings.iter()).chain(t.border.us.iter()).chain(t.border.canada.iter()).chain(t.lakes.iter().flat_map(|l| l.rings.iter()));
        for ring in all {
            assert!(ring.len() >= 4, "closed ring");
            assert_eq!(ring.first(), ring.last(), "rings are closed");
            for [lon, lat] in ring {
                assert!(lon.is_finite() && lat.is_finite());
                assert!((-80.3..=-77.3).contains(lon) && (41.9..=43.8).contains(lat), "{lon},{lat}");
            }
        }
    }

    #[test]
    fn the_hillshade_is_a_768_square_grey_alpha_png_of_a_sensible_size() {
        assert_eq!(&HILLSHADE_PNG[..8], b"\x89PNG\r\n\x1a\n");
        assert!(HILLSHADE_PNG.len() < 400_000, "{} bytes", HILLSHADE_PNG.len());
        let img = image::load_from_memory(HILLSHADE_PNG).expect("decodes").to_luma_alpha8();
        assert_eq!((img.width(), img.height()), (768, 768));
        let alphas: Vec<u8> = img.pixels().map(|p| p.0[1]).collect();
        assert!(alphas.iter().any(|a| *a > 40), "there is relief");
        assert!(alphas.iter().all(|a| *a <= 150), "and it is capped");
        let clear = alphas.iter().filter(|a| **a == 0).count();
        assert!(clear > alphas.len() / 10, "flat ground and water are transparent: {clear}");
    }

    #[test]
    fn the_hillshade_covers_120_miles_centred_on_the_scope() {
        let s = Scope::new(1000.0, 800.0, 10.0);
        let (x, y, w, h) = hillshade_rect(&s);
        assert!((w - 120.0 * s.px_per_mile()).abs() < 1e-9 && (h - w).abs() < 1e-9);
        assert!((x + w / 2.0 - 500.0).abs() < 1e-9 && (y + h / 2.0 - 400.0).abs() < 1e-9, "centred on Buffalo");
        // It reaches well past the 50-mile circle at every zoom.
        assert!(x < 500.0 - s.scope_radius_px() && y < 400.0 - s.scope_radius_px());
    }
}
