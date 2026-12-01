//! Weather overlay data (Q9: radar, per-camera conditions, alerts, lake-effect bands).
//!
//! Free US government services, no key: api.weather.gov (conditions, alerts) and NOAA's radar
//! map service (a transparent PNG for any area). Parsers here are pure and tested on real response
//! shapes; the fetching lives with the app. Only coordinates and a generic User-Agent are sent (R8).

use super::geo::{miles_between, LatLon};
use serde_json::Value;

/// NWS asks every client to identify itself. A generic name, no contact details.
pub const USER_AGENT: &str = "neighbourhood-video weather overlay";

#[derive(Debug, Clone, PartialEq)]
pub struct Station {
    pub id: String,
    pub name: String,
    pub pos: LatLon,
}

/// Parse `GET /gridpoints/.../stations` or `/points/<lat>,<lon>` → `observationStations` replies:
/// a GeoJSON FeatureCollection of stations.
pub fn parse_stations(json: &str) -> Vec<Station> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    v["features"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    let id = f["properties"]["stationIdentifier"].as_str()?.to_string();
                    let name = f["properties"]["name"].as_str().unwrap_or(&id).to_string();
                    let c = f["geometry"]["coordinates"].as_array()?;
                    Some(Station { id, name, pos: LatLon::new(c.get(1)?.as_f64()?, c.first()?.as_f64()?)? })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The station nearest `at`, and how far it is.
pub fn nearest_station(stations: &[Station], at: LatLon) -> Option<(&Station, f64)> {
    stations
        .iter()
        .map(|s| (s, miles_between(s.pos, at)))
        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
}

/// The `n` stations nearest `at`, nearest first.
pub fn nearest_stations(stations: &[Station], at: LatLon, n: usize) -> Vec<&Station> {
    let mut v: Vec<(&Station, f64)> = stations.iter().map(|s| (s, miles_between(s.pos, at))).collect();
    v.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    v.into_iter().take(n).map(|(s, _)| s).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conditions {
    pub station: String,
    pub timestamp: String,
    pub summary: String,
    pub temp_f: Option<f64>,
    pub wind_mph: Option<f64>,
    pub wind_from_deg: Option<f64>,
    pub visibility_miles: Option<f64>,
}

fn value_of(v: &Value, field: &str) -> Option<f64> {
    v[field]["value"].as_f64()
}

/// Parse `GET /stations/{id}/observations/latest`. Missing readings stay `None` (a station often
/// omits wind); nothing is invented.
pub fn parse_conditions(json: &str, station: &str) -> Option<Conditions> {
    let v: Value = serde_json::from_str(json).ok()?;
    let p = &v["properties"];
    if p.is_null() {
        return None;
    }
    Some(Conditions {
        station: station.to_string(),
        timestamp: p["timestamp"].as_str().unwrap_or("").to_string(),
        summary: p["textDescription"].as_str().unwrap_or("").to_string(),
        temp_f: value_of(p, "temperature").map(|c| c * 9.0 / 5.0 + 32.0),
        wind_mph: value_of(p, "windSpeed").map(|kmh| kmh * 0.621_371),
        wind_from_deg: value_of(p, "windDirection"),
        visibility_miles: value_of(p, "visibility").map(|m| m / 1609.344),
    })
}

/// How long ago the observation was taken ("12 min ago"), from its RFC 3339 timestamp.
pub fn observed_ago(c: &Conditions, now_unix: i64) -> Option<String> {
    let t = chrono::DateTime::parse_from_rfc3339(&c.timestamp).ok()?.timestamp();
    Some(super::status::ago((now_unix - t) as f64))
}

/// "46°F, wind 12 mph, Mostly Cloudy" for a pin badge.
pub fn badge(c: &Conditions) -> String {
    let mut parts = Vec::new();
    if let Some(t) = c.temp_f {
        parts.push(format!("{}°F", t.round() as i64));
    }
    if let Some(w) = c.wind_mph {
        if w >= 1.0 {
            parts.push(format!("wind {} mph", w.round() as i64));
        }
    }
    if !c.summary.is_empty() {
        parts.push(c.summary.clone());
    }
    parts.join(", ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Unknown,
    Minor,
    Moderate,
    Severe,
    Extreme,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub id: String,
    pub event: String,
    pub severity: Severity,
    pub headline: String,
    pub area: String,
    pub ends: Option<String>,
    /// UGC zone/county codes it covers (e.g. NYC029 = Erie County), used to place it on the map.
    pub zones: Vec<String>,
    /// The warning polygon(s) as rings of `[lon, lat]`, when the NWS gave one (warnings usually do;
    /// zone-based alerts and advisories do not). Exterior rings only.
    pub polygon: Vec<Vec<[f64; 2]>>,
}

/// Parse `GET /alerts/active?area=NY` and keep only alerts that touch `counties` (NWS UGC county
/// codes such as `NYC029`) when a list is given. Worst first.
pub fn parse_alerts(json: &str, counties: &[&str]) -> Vec<Alert> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    let mut out: Vec<Alert> = v["features"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    let p = &f["properties"];
                    let zones: Vec<String> = p["geocode"]["UGC"].as_array().map(|z| z.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default();
                    if !counties.is_empty() && !zones.iter().any(|z| counties.contains(&z.as_str())) {
                        return None;
                    }
                    Some(Alert {
                        id: p["id"].as_str().unwrap_or("").to_string(),
                        event: p["event"].as_str()?.to_string(),
                        severity: match p["severity"].as_str() {
                            Some("Minor") => Severity::Minor,
                            Some("Moderate") => Severity::Moderate,
                            Some("Severe") => Severity::Severe,
                            Some("Extreme") => Severity::Extreme,
                            _ => Severity::Unknown,
                        },
                        headline: p["headline"].as_str().unwrap_or("").to_string(),
                        area: p["areaDesc"].as_str().unwrap_or("").to_string(),
                        ends: p["ends"].as_str().or_else(|| p["expires"].as_str()).map(String::from),
                        zones,
                        polygon: polygon_rings(&f["geometry"]),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| b.severity.cmp(&a.severity).then_with(|| a.event.cmp(&b.event)));
    out
}

/// The exterior rings of a GeoJSON `Polygon` or `MultiPolygon` as `[lon, lat]` points (none for null).
pub fn polygon_rings(geometry: &Value) -> Vec<Vec<[f64; 2]>> {
    let ring = |r: &Value| -> Option<Vec<[f64; 2]>> {
        let pts: Vec<[f64; 2]> = r.as_array()?.iter().filter_map(|p| Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?])).collect();
        (pts.len() >= 3).then_some(pts)
    };
    match geometry["type"].as_str() {
        Some("Polygon") => geometry["coordinates"].get(0).and_then(ring).into_iter().collect(),
        Some("MultiPolygon") => geometry["coordinates"].as_array().map(|ps| ps.iter().filter_map(|p| p.get(0).and_then(ring)).collect()).unwrap_or_default(),
        _ => vec![],
    }
}

/// NWS county codes (UGC) of the Western New York counties inside the 50-mile area.
pub const WNY_COUNTIES: [&str; 8] = ["NYC029", "NYC063", "NYC009", "NYC013", "NYC003", "NYC037", "NYC073", "NYC121"];
// Erie 029, Niagara 063, Cattaraugus 009, Chautauqua 013, Allegany 003, Genesee 037, Orleans 073, Wyoming 121.

/// Lake-effect snow is the one alert Buffalo cares most about.
pub fn is_lake_effect(a: &Alert) -> bool {
    let e = a.event.to_lowercase();
    e.contains("lake effect") || e.contains("lake-effect")
}

/// A radar PNG (transparent where there is no echo) for a lat/lon box, from NOAA's map service.
/// `bbox` is (west, south, east, north) in degrees.
pub fn radar_url(bbox: (f64, f64, f64, f64), width: u32) -> String {
    let (w, s, e, n) = bbox;
    // Keep the pixel aspect true to the ground: a degree of longitude is shorter at 43° N.
    let aspect = ((n - s) / ((e - w) * (((s + n) / 2.0).to_radians().cos()))).clamp(0.2, 5.0);
    let height = (width as f64 * aspect).round().max(1.0) as u32;
    format!(
        "https://mapservices.weather.noaa.gov/eventdriven/rest/services/radar/radar_base_reflectivity/MapServer/export?bbox={w:.4},{s:.4},{e:.4},{n:.4}&bboxSR=4326&imageSR=4326&size={width},{height}&format=png32&transparent=true&f=image"
    )
}

/// The lat/lon box that covers the 50-mile area (a little more, so the circle is inside it).
pub fn area_bbox() -> (f64, f64, f64, f64) {
    use super::geo::{BUFFALO, RADIUS_MILES};
    let dlat = RADIUS_MILES / 69.0 * 1.05;
    let dlon = dlat / BUFFALO.lat.to_radians().cos();
    (BUFFALO.lon - dlon, BUFFALO.lat - dlat, BUFFALO.lon + dlon, BUFFALO.lat + dlat)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATIONS: &str = r#"{"features":[
      {"geometry":{"type":"Point","coordinates":[-78.7358,42.9408]},"properties":{"stationIdentifier":"KBUF","name":"Buffalo Niagara International Airport"}},
      {"geometry":{"type":"Point","coordinates":[-78.9482,43.1075]},"properties":{"stationIdentifier":"KIAG","name":"Niagara Falls International Airport"}},
      {"geometry":{"type":"Point","coordinates":[-79.2724,42.4933]},"properties":{"stationIdentifier":"KDKK","name":"Dunkirk Chautauqua County Airport"}},
      {"geometry":{"type":"Point"},"properties":{"stationIdentifier":"BAD"}}]}"#;

    const OBS: &str = r#"{"properties":{"timestamp":"2026-11-29T03:20:00+00:00","textDescription":"Mostly Cloudy",
      "temperature":{"unitCode":"wmoUnit:degC","value":8,"qualityControl":"V"},
      "windSpeed":{"unitCode":"wmoUnit:km_h-1","value":null,"qualityControl":"Z"},
      "windDirection":{"unitCode":"wmoUnit:degree_(angle)","value":null,"qualityControl":"Z"},
      "visibility":{"unitCode":"wmoUnit:m","value":16090,"qualityControl":"C"}}}"#;

    const ALERTS: &str = r#"{"features":[
      {"properties":{"id":"a1","event":"Lake Effect Snow Warning","severity":"Severe","headline":"Lake Effect Snow Warning issued","areaDesc":"Southern Erie; Genesee","expires":"2026-11-30T12:00:00-05:00","geocode":{"UGC":["NYC029","NYC037"]}}},
      {"properties":{"id":"a2","event":"Wind Advisory","severity":"Minor","headline":"Wind Advisory","areaDesc":"Monroe","ends":null,"expires":"2026-11-29T20:00:00-05:00","geocode":{"UGC":["NYC055"]}}},
      {"properties":{"id":"a3","event":"Winter Storm Watch","severity":"Moderate","headline":"Winter Storm Watch","areaDesc":"Niagara","expires":"2026-12-01T00:00:00-05:00","geocode":{"UGC":["NYC063"]}}}]}"#;

    #[test]
    fn stations_parse_and_bad_ones_are_skipped_and_the_nearest_station_serves_each_camera() {
        // Merged from `stations_parse_and_bad_ones_are_skipped` and `the_nearest_station_serves_each_camera`; each runs in its own closure.
        (|| {
        let s = parse_stations(STATIONS);
        assert_eq!(s.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), vec!["KBUF", "KIAG", "KDKK"]);
        assert!((s[0].pos.lat - 42.9408).abs() < 1e-9 && (s[0].pos.lon + 78.7358).abs() < 1e-9, "GeoJSON is lon,lat");
        assert!(parse_stations("not json").is_empty());
    })();
        (|| {
        let s = parse_stations(STATIONS);
        let (st, d) = nearest_station(&s, LatLon::new(43.09, -79.04).unwrap()).unwrap();
        assert_eq!(st.id, "KIAG", "Niagara Falls camera uses the Niagara Falls airport");
        assert!(d < 6.0);
        assert_eq!(nearest_station(&s, LatLon::new(42.50, -79.30).unwrap()).unwrap().0.id, "KDKK");
        assert!(nearest_station(&[], LatLon::new(42.0, -78.0).unwrap()).is_none());
    })();
    }

    #[test]
    fn conditions_convert_units_and_keep_missing_as_none_and_the_observation_age_is_worded() {
        // Merged from `conditions_convert_units_and_keep_missing_as_none` and `the_observation_age_is_worded`; each runs in its own closure.
        (|| {
        let c = parse_conditions(OBS, "KBUF").unwrap();
        assert_eq!(c.summary, "Mostly Cloudy");
        assert!((c.temp_f.unwrap() - 46.4).abs() < 1e-6, "8 °C is 46.4 °F");
        assert_eq!(c.wind_mph, None, "no wind reported means no wind shown, not 0");
        assert!((c.visibility_miles.unwrap() - 10.0).abs() < 0.01);
        assert_eq!(badge(&c), "46°F, Mostly Cloudy");
        assert!(parse_conditions("{}", "X").is_none());
    })();
        (|| {
        let c = parse_conditions(OBS, "KBUF").unwrap(); // 2026-11-29T03:20:00+00:00
        let t = chrono::DateTime::parse_from_rfc3339("2026-11-29T03:20:00+00:00").unwrap().timestamp();
        assert_eq!(observed_ago(&c, t + 12 * 60).as_deref(), Some("12 min ago"));
        assert_eq!(observed_ago(&c, t + 5).as_deref(), Some("just now"));
        let bad = Conditions { timestamp: "nonsense".into(), ..c };
        assert_eq!(observed_ago(&bad, t), None);
    })();
    }

    #[test]
    fn wind_is_converted_from_kmh_and_alerts_are_filtered_to_wny_and_worst_first() {
        // Merged from `wind_is_converted_from_kmh` and `alerts_are_filtered_to_wny_and_worst_first`; each runs in its own closure.
        (|| {
        let json = r#"{"properties":{"timestamp":"t","textDescription":"Snow","temperature":{"value":-2},"windSpeed":{"value":32.0},"windDirection":{"value":250}}}"#;
        let c = parse_conditions(json, "KBUF").unwrap();
        assert!((c.wind_mph.unwrap() - 19.9).abs() < 0.1);
        assert_eq!(badge(&c), "28°F, wind 20 mph, Snow");
    })();
        (|| {
        let a = parse_alerts(ALERTS, &WNY_COUNTIES);
        assert_eq!(a.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), vec!["a1", "a3"], "Monroe County is outside");
        assert_eq!(a[0].severity, Severity::Severe);
        assert!(is_lake_effect(&a[0]) && !is_lake_effect(&a[1]));
        assert_eq!(a[0].ends.as_deref(), Some("2026-11-30T12:00:00-05:00"));
        assert_eq!(parse_alerts(ALERTS, &[]).len(), 3, "no filter keeps everything");
        assert!(parse_alerts("[]", &[]).is_empty());
    })();
    }

    #[test]
    fn the_radar_url_covers_the_area_with_true_aspect() {
        let url = radar_url(area_bbox(), 800);
        assert!(url.starts_with("https://mapservices.weather.noaa.gov/"));
        assert!(url.contains("transparent=true") && url.contains("bboxSR=4326"));
        let (w, s, e, n) = area_bbox();
        assert!(w < -79.5 && e > -78.2 && s < 42.2 && n > 43.6, "{:?}", (w, s, e, n));
        let size = url.split("size=").nth(1).unwrap().split('&').next().unwrap();
        let (sw, sh): (f64, f64) = { let mut it = size.split(','); (it.next().unwrap().parse().unwrap(), it.next().unwrap().parse().unwrap()) };
        assert!((sw / sh - 1.0).abs() < 0.05, "a 50-mile square area is near-square on screen: {size}");
    }
}
