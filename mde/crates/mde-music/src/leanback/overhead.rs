//! The Visual Stage's "Aircraft overhead" scene (W1085): which aircraft to show. The same live feed as WNY Now; the nearest
//! airborne aircraft to Buffalo whose type has a 3D model. Pure, so it is tested without a network.

use aircraft3d::{catalog, panel::Focus};
use nv::cameras::aircraft::Aircraft;
use nv::cameras::geo;

fn focus_of(a: &Aircraft) -> Focus {
    Focus {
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
    }
}

/// The `n` nearest airborne aircraft to Buffalo whose type has a model, nearest first (with the original records).
pub fn nearest(list: &[Aircraft], n: usize) -> Vec<&Aircraft> {
    let mut v: Vec<&Aircraft> = list.iter().filter(|a| !a.on_ground && a.kind.as_deref().and_then(catalog::model_for).is_some()).collect();
    v.sort_by(|a, b| geo::miles_from_buffalo(a.pos).partial_cmp(&geo::miles_from_buffalo(b.pos)).unwrap_or(std::cmp::Ordering::Equal));
    v.truncate(n);
    v
}

/// The aircraft to show: airborne, with a type that has a model, nearest to Buffalo; `None` when there is none.
pub fn nearest_focus(list: &[Aircraft]) -> Option<Focus> {
    nearest(list, 1).first().map(|a| focus_of(a))
}

fn compass(deg: f64) -> &'static str {
    ["north", "northeast", "east", "southeast", "south", "southwest", "west", "northwest"][(((deg.rem_euclid(360.0) + 22.5) / 45.0) as usize) % 8]
}

/// Happening Now items for the aircraft overhead (the nearest few with a model): a headline line, a summary for the card, and the
/// focus that gives the card its hologram. The item's `url` is `aircraft:<hex>` so the card can find its aircraft.
pub fn flight_items(list: &[Aircraft], now: i64, n: usize) -> Vec<(nv::cameras::chyron::Item, Focus)> {
    use nv::cameras::chyron::{Item, Kind};
    nearest(list, n)
        .into_iter()
        .map(|a| {
            let f = focus_of(a);
            let name = aircraft3d::panel::caption_for(&f);
            let alt = a.altitude_ft.map(|ft| format!(", {} ft", ft.to_string().as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap_or("")).collect::<Vec<_>>().join(","))).unwrap_or_default();
            let heading = a.track_deg.map(|t| format!(", heading {}", compass(t))).unwrap_or_default();
            let text = format!("Overhead: {}{}", if a.callsign.is_empty() { f.id.clone() } else { a.callsign.clone() }, alt);
            let speed = a.ground_speed_kt.map(|s| format!(" Ground speed {s:.0} kt.")).unwrap_or_default();
            let miles = geo::miles_from_buffalo(a.pos);
            let summary = format!("{name}{alt}{heading}. About {miles:.0} miles from Buffalo.{speed} Live ADS-B positions; as of the last refresh.");
            (Item { kind: Kind::News, source: "Aircraft".into(), text, published: Some(now), expires: None, url: Some(format!("aircraft:{}", a.hex)), note: None, summary: Some(summary) }, f)
        })
        .collect()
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

    #[test]
    fn the_nearest_few_become_items_with_a_summary_and_a_key_to_their_hologram() {
        let mut a1 = ac("one", Some("B738"), 42.95, -78.8, false);
        a1.callsign = "DAL1234".into();
        a1.altitude_ft = Some(12_345);
        a1.track_deg = Some(95.0);
        let items = flight_items(&[ac("two", Some("A320"), 43.3, -78.0, false), a1, ac("grounded", Some("A320"), 42.9, -78.88, true)], 500, 3);
        assert_eq!(items.len(), 2, "the grounded one is left out");
        let (item, focus) = &items[0];
        assert_eq!(focus.id, "one");
        assert_eq!(item.text, "Overhead: DAL1234, 12,345 ft");
        assert_eq!(item.url.as_deref(), Some("aircraft:one"));
        let s = item.summary.as_deref().unwrap();
        assert!(s.contains("heading east") && s.contains("miles from Buffalo") && s.contains("Ground speed 250 kt"), "{s}");
        assert_eq!(item.published, Some(500));
        assert_eq!(flight_items(&[], 0, 3).len(), 0);
        assert_eq!(compass(0.0), "north");
        assert_eq!(compass(350.0), "north");
        assert_eq!(compass(225.0), "southwest");
    }
}
