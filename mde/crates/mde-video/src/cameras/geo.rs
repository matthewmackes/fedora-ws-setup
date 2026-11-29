//! Geography: Buffalo, great-circle distance, the distance bands and a map projection.

/// Buffalo city centre (Niagara Square).
pub const BUFFALO: LatLon = LatLon { lat: 42.8864, lon: -78.8784 };
/// Radius of the Cameras area.
pub const RADIUS_MILES: f64 = 50.0;
const EARTH_MILES: f64 = 3958.8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

impl LatLon {
    pub fn new(lat: f64, lon: f64) -> Option<Self> {
        ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some(Self { lat, lon })
    }
}

/// Great-circle distance in miles (haversine).
pub fn miles_between(a: LatLon, b: LatLon) -> f64 {
    let (la1, la2) = (a.lat.to_radians(), b.lat.to_radians());
    let (dlat, dlon) = ((b.lat - a.lat).to_radians(), (b.lon - a.lon).to_radians());
    let h = (dlat / 2.0).sin().powi(2) + la1.cos() * la2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * EARTH_MILES * h.sqrt().asin()
}

pub fn miles_from_buffalo(p: LatLon) -> f64 {
    miles_between(BUFFALO, p)
}

pub fn in_area(p: LatLon) -> bool {
    miles_from_buffalo(p) <= RADIUS_MILES
}

/// Longitude east of this is Canada along the Niagara/Lake Ontario shore is NOT how it works: the
/// border is not a meridian. The US-only rule (Q5) is applied by the camera's own state field (see
/// [`crate::cameras::model::Camera::state`]), never by coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Band {
    Near,
    Mid,
    Far,
}

impl Band {
    pub const ALL: [Band; 3] = [Band::Near, Band::Mid, Band::Far];

    pub fn of(miles: f64) -> Option<Band> {
        match miles {
            m if m < 0.0 || m.is_nan() => None,
            m if m <= 10.0 => Some(Band::Near),
            m if m <= 25.0 => Some(Band::Mid),
            m if m <= RADIUS_MILES => Some(Band::Far),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Band::Near => "0–10 miles",
            Band::Mid => "10–25 miles",
            Band::Far => "25–50 miles",
        }
    }
}

/// An equirectangular projection around Buffalo, accurate enough for a 50-mile map. `x` runs east,
/// `y` runs south (screen convention), both in miles from the centre.
pub fn project(p: LatLon) -> (f64, f64) {
    let miles_per_deg_lat = EARTH_MILES.to_radians();
    let x = (p.lon - BUFFALO.lon) * miles_per_deg_lat * BUFFALO.lat.to_radians().cos();
    let y = -(p.lat - BUFFALO.lat) * miles_per_deg_lat;
    (x, y)
}

/// Pixel position on a square map of `size` px whose edge is 2 × `RADIUS_MILES` (the circle touches
/// the edges). `None` outside the map.
pub fn to_pixels(p: LatLon, size: f64) -> Option<(f64, f64)> {
    let (x, y) = project(p);
    let scale = size / (2.0 * RADIUS_MILES);
    let (px, py) = (size / 2.0 + x * scale, size / 2.0 + y * scale);
    ((0.0..=size).contains(&px) && (0.0..=size).contains(&py)).then_some((px, py))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(lat: f64, lon: f64) -> LatLon {
        LatLon::new(lat, lon).unwrap()
    }

    #[test]
    fn known_distances_from_buffalo_and_distance_is_symmetric_and_zero_at_the_centre() {
        // Merged from `known_distances_from_buffalo` and `distance_is_symmetric_and_zero_at_the_centre`; each runs in its own closure.
        (|| {
        // Niagara Falls NY ~ 17 mi, Rochester ~ 65 mi, Jamestown ~ 62 mi, Lockport ~ 23 mi.
        let niagara = miles_from_buffalo(p(43.0962, -79.0377));
        assert!((14.0..=18.0).contains(&niagara), "{niagara}");
        let lockport = miles_from_buffalo(p(43.1706, -78.6903));
        assert!((19.0..=24.0).contains(&lockport), "{lockport}");
        assert!(miles_from_buffalo(p(43.1566, -77.6088)) > 55.0, "Rochester is outside");
        assert!(!in_area(p(42.0970, -79.2353)), "Jamestown is outside");
        assert!(in_area(p(42.4895, -79.3349)), "Dunkirk is inside");
    })();
        (|| {
        let a = p(42.9, -78.7);
        assert!((miles_between(a, BUFFALO) - miles_between(BUFFALO, a)).abs() < 1e-9);
        assert!(miles_from_buffalo(BUFFALO) < 1e-9);
    })();
    }

    #[test]
    fn bands_split_at_ten_and_twenty_five_miles_and_bad_coordinates_are_rejected() {
        // Merged from `bands_split_at_ten_and_twenty_five_miles` and `bad_coordinates_are_rejected`; each runs in its own closure.
        (|| {
        assert_eq!(Band::of(0.0), Some(Band::Near));
        assert_eq!(Band::of(10.0), Some(Band::Near));
        assert_eq!(Band::of(10.01), Some(Band::Mid));
        assert_eq!(Band::of(25.0), Some(Band::Mid));
        assert_eq!(Band::of(25.01), Some(Band::Far));
        assert_eq!(Band::of(50.0), Some(Band::Far));
        assert_eq!(Band::of(50.01), None);
        assert_eq!(Band::of(-1.0), None);
        assert_eq!(Band::of(f64::NAN), None);
    })();
        (|| {
        assert!(LatLon::new(91.0, 0.0).is_none());
        assert!(LatLon::new(0.0, 181.0).is_none());
    })();
    }

    #[test]
    fn projection_puts_buffalo_in_the_middle_and_north_up_and_the_map_edge_is_fifty_miles() {
        // Merged from `projection_puts_buffalo_in_the_middle_and_north_up` and `the_map_edge_is_fifty_miles`; each runs in its own closure.
        (|| {
        let (x, y) = to_pixels(BUFFALO, 800.0).unwrap();
        assert!((x - 400.0).abs() < 1e-6 && (y - 400.0).abs() < 1e-6);
        let (_, ny) = to_pixels(p(43.0962, -79.0377), 800.0).unwrap();
        assert!(ny < 400.0, "Niagara Falls is north of Buffalo, so higher on screen");
        let (ex, _) = to_pixels(p(42.8864, -78.5), 800.0).unwrap();
        assert!(ex > 400.0, "east is to the right");
    })();
        (|| {
        // ~50 miles due north of Buffalo lands on the top edge.
        let dlat = RADIUS_MILES / EARTH_MILES.to_radians();
        // Just inside the edge (exactly 50.000 miles can round to a hair outside).
        let (_, y) = to_pixels(p(BUFFALO.lat + dlat * 0.999, BUFFALO.lon), 800.0).unwrap();
        assert!(y.abs() < 1.5, "{y}");
        assert!(to_pixels(p(BUFFALO.lat + dlat * 1.2, BUFFALO.lon), 800.0).is_none(), "beyond the edge");
    })();
    }
}
