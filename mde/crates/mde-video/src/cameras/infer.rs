//! What an aircraft near Buffalo Niagara (KBUF) or Niagara Falls (KIAG) is probably doing (W989). ADS-B does not say
//! whether a plane is landing or taking off, so this is INFERRED from where it is, how high, which way it moves and
//! whether it is lined up with a runway; every line built from it is labelled "inferred" on screen (rule R-W1).
//! Pure and deterministic.

use super::aircraft::Aircraft;
use super::geo::{miles_between, project, LatLon};
use super::motion::bearing_deg;

pub struct Airport {
    pub code: &'static str,
    pub pos: LatLon,
    /// Runway headings in degrees true (each end listed: 5/23 is 50 and 230).
    pub runways: &'static [(&'static str, f64)],
}

pub const AIRPORTS: [Airport; 2] = [
    Airport { code: "BUF", pos: LatLon { lat: 42.9405, lon: -78.7322 }, runways: &[("5", 50.0), ("23", 230.0), ("14", 140.0), ("32", 320.0)] },
    Airport { code: "IAG", pos: LatLon { lat: 43.1073, lon: -78.9462 }, runways: &[("6", 60.0), ("24", 240.0)] },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Movement {
    Arriving,
    Departing,
    OnGround,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Inferred {
    pub airport: &'static str,
    pub movement: Movement,
    /// The runway it is lined up with, when it is.
    pub runway: Option<&'static str>,
}

impl Inferred {
    /// "Arriving BUF runway 23 (inferred)" without the suffix (the card adds it).
    pub fn text(&self) -> String {
        let what = match self.movement {
            Movement::Arriving => "Arriving",
            Movement::Departing => "Departing",
            Movement::OnGround => "On the ground at",
        };
        match (self.movement, self.runway) {
            (Movement::OnGround, _) => format!("{what} {}", self.airport),
            (_, Some(r)) => format!("{what} {} runway {r}", self.airport),
            (_, None) => format!("{what} {}", self.airport),
        }
    }
}

/// The smallest angle between two bearings, 0 to 180.
fn diff(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

fn bearing(from: LatLon, to: LatLon) -> f64 {
    let (fx, fy) = project(from);
    let (tx, ty) = project(to);
    bearing_deg(tx - fx, ty - fy)
}

/// What `a` is probably doing near an airport, or `None` (cruising, far away, or nothing to say).
pub fn infer(a: &Aircraft) -> Option<Inferred> {
    for ap in &AIRPORTS {
        let miles = miles_between(ap.pos, a.pos);
        if a.on_ground {
            if miles <= 1.5 {
                return Some(Inferred { airport: ap.code, movement: Movement::OnGround, runway: None });
            }
            continue;
        }
        let (alt, track) = (a.altitude_ft?, a.track_deg?);
        let vs = a.vertical_rate_fpm.unwrap_or(0);
        let away = bearing(ap.pos, a.pos);
        // The runway the track lines up with (within 20 degrees).
        let lined = ap.runways.iter().filter(|(_, h)| diff(track, *h) <= 20.0).min_by(|x, y| diff(track, x.1).partial_cmp(&diff(track, y.1)).unwrap_or(std::cmp::Ordering::Equal)).map(|(r, _)| *r);
        // Arriving: inside 14 miles, below 5000 ft, going down or low and slow, heading toward the field.
        let toward = diff(track, (away + 180.0).rem_euclid(360.0)) <= 35.0;
        if miles <= 14.0 && alt < 5000 && toward && (vs <= -300 || (alt < 2500 && lined.is_some() && vs <= 200)) {
            return Some(Inferred { airport: ap.code, movement: Movement::Arriving, runway: lined });
        }
        // Departing: inside 12 miles, below 8000 ft, climbing, heading away from the field.
        let leaving = diff(track, away) <= 35.0;
        if miles <= 12.0 && alt < 8000 && leaving && vs >= 300 {
            return Some(Inferred { airport: ap.code, movement: Movement::Departing, runway: lined });
        }
    }
    None
}

/// One line per aircraft that is arriving or departing: (callsign, inferred text), nearest the field first.
pub fn board(list: &[Aircraft]) -> Vec<(String, Inferred)> {
    let mut v: Vec<(String, Inferred, f64)> = list
        .iter()
        .filter_map(|a| {
            let i = infer(a)?;
            if i.movement == Movement::OnGround {
                return None;
            }
            let ap = AIRPORTS.iter().find(|x| x.code == i.airport)?;
            Some((a.callsign.clone(), i, miles_between(ap.pos, a.pos)))
        })
        .collect();
    v.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
    v.into_iter().map(|(c, i, _)| (c, i)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(lat: f64, lon: f64, alt: i64, track: f64, vs: i64, ground: bool) -> Aircraft {
        Aircraft { hex: "abc123".into(), callsign: "TST1".into(), registration: None, kind: None, description: None, operator: None, pos: LatLon { lat, lon }, altitude_ft: Some(alt), on_ground: ground, ground_speed_kt: Some(150.0), track_deg: Some(track), vertical_rate_fpm: Some(vs), squawk: None, emergency: false, age_secs: 0.0 }
    }

    /// A point `miles` from KBUF on the bearing `deg` (a flat-earth step is accurate enough at this range).
    fn from_buf(deg: f64, miles: f64) -> (f64, f64) {
        let b = AIRPORTS[0].pos;
        let (dy, dx) = (deg.to_radians().cos() * miles / 69.0, deg.to_radians().sin() * miles / (69.0 * b.lat.to_radians().cos()));
        (b.lat + dy, b.lon + dx)
    }

    #[test]
    fn a_plane_on_the_extended_centreline_of_each_runway_descending_is_arriving_on_that_runway() {
        // Runway 23 (heading 230): arrivals come from the north-east (bearing 50 from the field), flying 230.
        for (rw, heading) in [("23", 230.0), ("5", 50.0), ("14", 140.0), ("32", 320.0)] {
            let (lat, lon) = from_buf((heading + 180.0) % 360.0, 6.0);
            let i = infer(&plane(lat, lon, 2200, heading, -700, false)).unwrap_or_else(|| panic!("runway {rw}"));
            assert_eq!((i.airport, i.movement, i.runway), ("BUF", Movement::Arriving, Some(rw)));
            assert_eq!(i.text(), format!("Arriving BUF runway {rw}"));
        }
    }

    #[test]
    fn a_climbing_plane_flying_away_on_a_runway_heading_is_departing_and_one_flying_toward_is_not() {
        let (lat, lon) = from_buf(230.0, 4.0);
        let i = infer(&plane(lat, lon, 3500, 230.0, 1800, false)).unwrap();
        assert_eq!((i.movement, i.runway), (Movement::Departing, Some("23")));
        // The same spot, climbing but heading back toward the field: not a departure.
        assert!(infer(&plane(lat, lon, 3500, 50.0, 1800, false)).is_none());
    }

    #[test]
    fn cruising_traffic_far_away_high_up_or_level_is_never_labelled_and_the_ground_is_the_ground() {
        let (lat, lon) = from_buf(230.0, 6.0);
        assert!(infer(&plane(lat, lon, 34_000, 230.0, 0, false)).is_none(), "an overflight at altitude");
        assert!(infer(&plane(lat, lon, 4500, 90.0, 0, false)).is_none(), "level, not lined up");
        let (far_lat, far_lon) = from_buf(230.0, 40.0);
        assert!(infer(&plane(far_lat, far_lon, 2000, 230.0, -700, false)).is_none(), "too far to say");
        let g = infer(&plane(AIRPORTS[0].pos.lat, AIRPORTS[0].pos.lon, 0, 0.0, 0, true)).unwrap();
        assert_eq!((g.movement, g.text()), (Movement::OnGround, "On the ground at BUF".to_string()));
        // Niagara Falls has its own field.
        let iag = AIRPORTS[1].pos;
        let i = infer(&plane(iag.lat, iag.lon, 0, 0.0, 0, true)).unwrap();
        assert_eq!(i.airport, "IAG");
    }

    #[test]
    fn the_board_lists_arrivals_and_departures_nearest_first_without_the_parked() {
        let (a_lat, a_lon) = from_buf(50.0, 9.0);
        let (b_lat, b_lon) = from_buf(50.0, 3.0);
        let mut far = plane(a_lat, a_lon, 3000, 230.0, -600, false);
        far.callsign = "FAR1".into();
        let mut near = plane(b_lat, b_lon, 1200, 230.0, -600, false);
        near.callsign = "NEAR1".into();
        let parked = plane(AIRPORTS[0].pos.lat, AIRPORTS[0].pos.lon, 0, 0.0, 0, true);
        let b = board(&[far, near, parked]);
        assert_eq!(b.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["NEAR1", "FAR1"]);
    }
}
