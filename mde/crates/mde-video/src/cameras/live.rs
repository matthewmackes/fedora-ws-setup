//! Network fetching for the keyless official sources (CBP border waits, NWS conditions and alerts).
//! Each call is small and blocking: the app runs them on worker threads. Only coordinates, station
//! ids and a generic User-Agent are sent (R-C4). Anything that fails returns `None` or an empty
//! list; nothing is invented (R-C3).

use super::border::{self, Crossing, CROSSINGS};
use super::weather::{self, Alert, Conditions, Station};
use std::io::Read;
use std::time::Duration;

const MAX_BODY: u64 = 4_000_000;

fn get(url: &str, ua: &str) -> Option<String> {
    let resp = ureq::get(url).set("User-Agent", ua).set("Accept", "application/geo+json, application/json, application/xml, text/xml, */*").timeout(Duration::from_secs(15)).call().ok()?;
    let mut s = String::new();
    resp.into_reader().take(MAX_BODY).read_to_string(&mut s).ok()?;
    Some(s)
}

/// Current wait at each of the three crossings, by port number.
pub fn border_waits() -> Vec<(String, Crossing)> {
    CROSSINGS.iter().filter_map(|(port, ..)| get(&border::feed_url(port), border::USER_AGENT).and_then(|x| border::parse(&x)).map(|c| (port.to_string(), c))).collect()
}

/// NWS stations near a point (`/points/{lat},{lon}` → its observation stations).
pub fn stations_near(lat: f64, lon: f64) -> Vec<Station> {
    let Some(points) = get(&format!("https://api.weather.gov/points/{lat:.4},{lon:.4}"), weather::USER_AGENT) else { return vec![] };
    let url = serde_json::from_str::<serde_json::Value>(&points).ok().and_then(|v| v["properties"]["observationStations"].as_str().map(String::from));
    url.and_then(|u| get(&u, weather::USER_AGENT)).map(|b| weather::parse_stations(&b)).unwrap_or_default()
}

pub fn conditions(station: &str) -> Option<Conditions> {
    // Station ids are letters and digits only; anything else never reaches a URL.
    if station.is_empty() || !station.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    get(&format!("https://api.weather.gov/stations/{station}/observations/latest"), weather::USER_AGENT).and_then(|b| weather::parse_conditions(&b, station))
}

/// A station's recent temperatures (about the last day), (unix time, °F) oldest first, for the history store's backfill.
pub fn temperature_history(station: &str) -> Vec<(i64, f64)> {
    if station.is_empty() || !station.chars().all(|c| c.is_ascii_alphanumeric()) {
        return vec![];
    }
    get(&format!("https://api.weather.gov/stations/{station}/observations?limit=30"), weather::USER_AGENT).map(|b| super::history::parse_nws_temperatures(&b)).unwrap_or_default()
}

/// Active alerts for New York, filtered to the Western New York counties.
pub fn alerts() -> Vec<Alert> {
    get("https://api.weather.gov/alerts/active?area=NY", weather::USER_AGENT).map(|b| weather::parse_alerts(&b, &weather::WNY_COUNTIES)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn station_ids_cannot_inject_into_a_url() {
        assert!(conditions("").is_none());
        assert!(conditions("KBUF/../../etc").is_none());
        assert!(conditions("K BUF").is_none());
        assert!(conditions("KBUF?x=1").is_none());
    }

    /// Live: `cargo test -p mde-video live_ -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_border_waits() {
        let w = border_waits();
        for (port, c) in &w {
            println!("{port} {} passenger {} nexus {} hours {} updated {:?}", c.name, border::label(&c.passenger), border::label(&c.nexus), c.hours, c.updated);
        }
        assert!(w.len() >= 2, "got {} crossings", w.len());
        assert!(w.iter().any(|(_, c)| c.name == "Peace Bridge"));
    }

    #[test]
    #[ignore]
    fn live_conditions_for_the_nearest_station() {
        let stations = stations_near(42.8864, -78.8784);
        assert!(!stations.is_empty(), "no stations near Buffalo");
        let (st, d) = weather::nearest_station(&stations, super::super::geo::BUFFALO).unwrap();
        println!("nearest station {} {} ({d:.1} mi)", st.id, st.name);
        let c = conditions(&st.id).expect("conditions");
        println!("{}: {}", st.id, weather::badge(&c));
        assert!(c.temp_f.is_some());
    }

    #[test]
    #[ignore]
    fn live_alerts_parse() {
        let a = alerts();
        println!("{} alerts for WNY counties", a.len());
        for x in a.iter().take(5) {
            println!("  {:?} {} | {}", x.severity, x.event, x.area);
        }
    }
}
