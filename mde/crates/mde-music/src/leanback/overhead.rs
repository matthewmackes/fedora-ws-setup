//! The Visual Stage's "Aircraft overhead" scene (W1085): which aircraft to show. The same live feed as WNY Now; the nearest
//! airborne aircraft to Buffalo whose type has a 3D model. Pure, so it is tested without a network.

use aircraft3d::{catalog, panel::Focus};
use nv::cameras::aircraft::Aircraft;
use nv::cameras::geo;

/// The aircraft to show: airborne, with a type that has a model, nearest to Buffalo; `None` when there is none.
pub fn nearest_focus(list: &[Aircraft]) -> Option<Focus> {
    list.iter()
        .filter(|a| !a.on_ground && a.kind.as_deref().and_then(catalog::model_for).is_some())
        .min_by(|a, b| geo::miles_from_buffalo(a.pos).partial_cmp(&geo::miles_from_buffalo(b.pos)).unwrap_or(std::cmp::Ordering::Equal))
        .map(|a| Focus {
            id: a.hex.clone(),
            kind: a.kind.clone(),
            callsign: a.callsign.clone(),
            registration: a.registration.clone(),
            description: a.description.clone(),
            operator: a.operator.clone(),
            track_deg: a.track_deg,
            vertical_rate_fpm: a.vertical_rate_fpm.map(|v| v as f64),
            ground_speed_kt: a.ground_speed_kt,
            squawk: a.squawk.clone(),
            emergency: a.emergency,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ac(hex: &str, kind: Option<&str>, lat: f64, lon: f64, ground: bool) -> Aircraft {
        Aircraft { hex: hex.into(), callsign: format!("TST{hex}"), registration: None, kind: kind.map(String::from), description: None, operator: None, pos: geo::LatLon::new(lat, lon).unwrap(), altitude_ft: Some(10_000), on_ground: ground, ground_speed_kt: Some(250.0), track_deg: Some(45.0), vertical_rate_fpm: Some(0), squawk: None, emergency: false, age_secs: 1.0 }
    }

    #[test]
    fn the_nearest_airborne_aircraft_with_a_model_is_chosen_and_the_rest_are_skipped() {
        let list = vec![
            ac("far", Some("B738"), 43.4, -78.0, false),
            ac("near-no-model", Some("ZZZZ"), 42.89, -78.88, false),
            ac("near-grounded", Some("A320"), 42.89, -78.88, true),
            ac("untyped", None, 42.89, -78.88, false),
            ac("good", Some("E75L"), 42.95, -78.7, false),
        ];
        let f = nearest_focus(&list).unwrap();
        assert_eq!((f.id.as_str(), f.kind.as_deref()), ("good", Some("E75L")));
        assert_eq!(f.track_deg, Some(45.0));
        assert!(nearest_focus(&[]).is_none());
        assert!(nearest_focus(&[ac("x", Some("ZZZZ"), 42.9, -78.9, false)]).is_none(), "nothing with a model: no scene");
    }
}
