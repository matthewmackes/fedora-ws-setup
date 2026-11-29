//! Live aircraft overlay (ADS-B). Keyless open feeds: adsb.fi open data first (it adds the aircraft
//! type and operator), adsb.lol as a fallback, both in the same "readsb v2" JSON shape. Positions are
//! dead-reckoned between polls so planes glide instead of jumping. Pure parsing and motion here;
//! fetching is in [`fetch`].

use super::geo::{miles_from_buffalo, LatLon, RADIUS_MILES};
use serde_json::Value;

/// adsb.fi asks for at most one request per second; polling is far slower than that.
pub const POLL_SECS: f64 = 5.0;
/// A plane not heard from for this long is dropped from the map.
pub const STALE_SECS: f64 = 60.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Aircraft {
    pub hex: String,
    pub callsign: String,
    pub registration: Option<String>,
    pub kind: Option<String>,
    /// e.g. "DE HAVILLAND DHC-8-400 Dash 8".
    pub description: Option<String>,
    pub operator: Option<String>,
    pub pos: LatLon,
    /// Barometric altitude in feet; `None` when unknown, `Some(0)` with `on_ground` when on the ground.
    pub altitude_ft: Option<i64>,
    pub on_ground: bool,
    pub ground_speed_kt: Option<f64>,
    pub track_deg: Option<f64>,
    /// Feet per minute (negative = descending).
    pub vertical_rate_fpm: Option<i64>,
    pub squawk: Option<String>,
    pub emergency: bool,
    /// Seconds since the position was last updated, at fetch time.
    pub age_secs: f64,
}

fn num(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(|x| x.as_f64())
}

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Parse a readsb-style reply (`{"ac":[...]}` from adsb.lol or `{"aircraft":[...]}` from adsb.fi).
/// Planes without a position are skipped; nothing is guessed.
pub fn parse(json: &str) -> Vec<Aircraft> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    let list = v.get("ac").or_else(|| v.get("aircraft")).and_then(|a| a.as_array());
    list.map(|a| {
        a.iter()
            .filter_map(|p| {
                let pos = LatLon::new(num(p, "lat")?, num(p, "lon")?)?;
                let hex = text(p, "hex")?;
                let (altitude_ft, on_ground) = match p.get("alt_baro") {
                    Some(Value::String(s)) if s == "ground" => (Some(0), true),
                    Some(x) => (x.as_f64().map(|f| f.round() as i64), false),
                    None => (None, false),
                };
                let squawk = text(p, "squawk");
                let emergency = matches!(squawk.as_deref(), Some("7500") | Some("7600") | Some("7700")) || p.get("emergency").and_then(|e| e.as_str()).is_some_and(|e| e != "none");
                Some(Aircraft {
                    callsign: text(p, "flight").unwrap_or_else(|| hex.to_uppercase()),
                    registration: text(p, "r"),
                    kind: text(p, "t"),
                    description: text(p, "desc"),
                    operator: text(p, "ownOp"),
                    pos,
                    altitude_ft,
                    on_ground,
                    ground_speed_kt: num(p, "gs"),
                    track_deg: num(p, "track"),
                    vertical_rate_fpm: num(p, "baro_rate").map(|f| f.round() as i64),
                    squawk,
                    emergency,
                    age_secs: num(p, "seen_pos").unwrap_or(0.0),
                    hex,
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Keep only planes inside the 50-mile area.
pub fn in_area(list: Vec<Aircraft>) -> Vec<Aircraft> {
    list.into_iter().filter(|a| miles_from_buffalo(a.pos) <= RADIUS_MILES).collect()
}

/// Where the plane probably is `dt` seconds after the fix, flying straight at its ground speed.
/// A plane on the ground, or with no speed or heading, stays put.
pub fn dead_reckon(a: &Aircraft, dt: f64) -> LatLon {
    let (Some(gs), Some(track)) = (a.ground_speed_kt, a.track_deg) else { return a.pos };
    if a.on_ground || gs < 5.0 || dt <= 0.0 {
        return a.pos;
    }
    let miles = gs * 1.150_78 * dt / 3600.0; // knots → mph → miles
    let rad = track.to_radians();
    let dlat = miles * rad.cos() / 69.0;
    let dlon = miles * rad.sin() / (69.0 * a.pos.lat.to_radians().cos());
    LatLon::new((a.pos.lat + dlat).clamp(-90.0, 90.0), (a.pos.lon + dlon).clamp(-180.0, 180.0)).unwrap_or(a.pos)
}

/// "FL240", "6,900 ft" or "ground".
pub fn altitude_label(a: &Aircraft) -> String {
    if a.on_ground {
        return "ground".into();
    }
    match a.altitude_ft {
        Some(ft) if ft >= 18_000 => format!("FL{:03}", ft / 100),
        Some(ft) => {
            let s = ft.to_string();
            let (head, tail) = s.split_at(s.len().saturating_sub(3));
            if head.is_empty() || head == "-" { format!("{ft} ft") } else { format!("{head},{tail} ft") }
        }
        None => "alt ?".into(),
    }
}

/// "↑" climbing, "↓" descending, "" level (±300 fpm).
pub fn trend(a: &Aircraft) -> &'static str {
    match a.vertical_rate_fpm {
        Some(v) if v > 300 => "↑",
        Some(v) if v < -300 => "↓",
        _ => "",
    }
}

/// A one-line description for the caption.
pub fn caption(a: &Aircraft) -> String {
    let mut parts = vec![a.callsign.clone()];
    if let Some(d) = a.description.as_ref().or(a.kind.as_ref()) {
        parts.push(d.clone());
    }
    if let Some(o) = &a.operator {
        parts.push(o.clone());
    }
    parts.push(format!("{}{}", altitude_label(a), trend(a)));
    if let Some(g) = a.ground_speed_kt {
        parts.push(format!("{} kt", g.round() as i64));
    }
    if a.emergency {
        parts.push("EMERGENCY".into());
    }
    parts.join("  ·  ")
}

/// The map's aircraft state: the latest fix per plane, dead-reckoned to "now", stale ones dropped.
#[derive(Debug, Default)]
pub struct Tracker {
    fixes: std::collections::HashMap<String, (Aircraft, f64)>, // hex -> (fix, time received)
}

impl Tracker {
    pub fn update(&mut self, list: Vec<Aircraft>, now: f64) {
        for a in list {
            self.fixes.insert(a.hex.clone(), (a, now));
        }
        self.fixes.retain(|_, (a, t)| now - *t - a.age_secs.min(0.0) < STALE_SECS);
    }

    /// Planes with their estimated positions at `now`, sorted by callsign so draw order is stable.
    pub fn now(&self, now: f64) -> Vec<(Aircraft, LatLon)> {
        let mut v: Vec<(Aircraft, LatLon)> = self.fixes.values().filter(|(a, t)| now - t < STALE_SECS + a.age_secs).map(|(a, t)| (a.clone(), dead_reckon(a, (now - t) + a.age_secs))).collect();
        v.sort_by(|a, b| a.0.callsign.cmp(&b.0.callsign).then_with(|| a.0.hex.cmp(&b.0.hex)));
        v
    }

    pub fn len(&self) -> usize {
        self.fixes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fixes.is_empty()
    }
}

pub fn urls(center: LatLon, radius_nm: u32) -> [String; 2] {
    [
        format!("https://opendata.adsb.fi/api/v2/lat/{:.4}/lon/{:.4}/dist/{radius_nm}", center.lat, center.lon),
        format!("https://api.adsb.lol/v2/point/{:.4}/{:.4}/{radius_nm}", center.lat, center.lon),
    ]
}

/// Fetch aircraft around Buffalo (50 mi is about 43 nautical miles; ask for 45 and filter). Tries adsb.fi
/// then adsb.lol. `None` when neither answered (so the status line can say so); `Some(empty)` is a
/// genuinely quiet sky.
pub fn fetch() -> Option<Vec<Aircraft>> {
    use std::io::Read;
    for url in urls(super::geo::BUFFALO, 45) {
        let Ok(resp) = ureq::get(&url).set("User-Agent", "neighbourhood-video aircraft overlay").timeout(std::time::Duration::from_secs(10)).call() else { continue };
        let mut body = String::new();
        if resp.into_reader().take(4_000_000).read_to_string(&mut body).is_err() {
            continue;
        }
        let list = in_area(parse(&body));
        if !list.is_empty() || body.contains("\"ac\"") || body.contains("\"aircraft\"") {
            return Some(list);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const FI: &str = r#"{"now": 1795925824.001, "aircraft":[
      {"hex":"c060b3","type":"adsb_icao","flight":"POE2449 ","r":"C-GKQC","t":"DH8D","desc":"DE HAVILLAND DHC-8-400 Dash 8","ownOp":"Porter Airlines Inc.","alt_baro":6925,"gs":218.0,"track":90.0,"baro_rate":-1152,"squawk":"6556","emergency":"none","lat":42.9,"lon":-78.9,"seen_pos":2.0},
      {"hex":"a1b2c3","flight":"N123AB","alt_baro":"ground","gs":3.0,"lat":42.94,"lon":-78.73},
      {"hex":"abcdef","flight":"MAYDAY1","alt_baro":22000,"squawk":"7700","lat":43.0,"lon":-79.0,"gs":400.0,"track":0.0},
      {"hex":"nopos1","flight":"NOPOS"},
      {"flight":"NOHEX","lat":42.9,"lon":-78.9}]}"#;

    #[test]
    fn parses_adsbfi_and_skips_planes_without_position_or_id_and_parses_the_adsblol_shape_too() {
        // Merged from `parses_adsbfi_and_skips_planes_without_position_or_id` and `parses_the_adsblol_shape_too`; each runs in its own closure.
        (|| {
        let a = parse(FI);
        assert_eq!(a.len(), 3, "the plane with no position and the one with no hex are skipped");
        let p = &a[0];
        assert_eq!((p.callsign.as_str(), p.kind.as_deref(), p.operator.as_deref()), ("POE2449", Some("DH8D"), Some("Porter Airlines Inc.")));
        assert_eq!(p.altitude_ft, Some(6925));
        assert_eq!(p.vertical_rate_fpm, Some(-1152));
        assert!(!p.emergency);
    })();
        (|| {
        let a = parse(r#"{"ac":[{"hex":"c060b3","flight":"POE2449 ","lat":43.4,"lon":-79.6,"alt_baro":6925}]}"#);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].callsign, "POE2449");
        assert!(parse("not json").is_empty());
        assert!(parse("{}").is_empty());
    })();
    }

    #[test]
    fn ground_and_emergency_are_recognised_and_altitude_labels() {
        // Merged from `ground_and_emergency_are_recognised` and `altitude_labels`; each runs in its own closure.
        (|| {
        let a = parse(FI);
        let g = a.iter().find(|p| p.hex == "a1b2c3").unwrap();
        assert!(g.on_ground);
        assert_eq!(altitude_label(g), "ground");
        let e = a.iter().find(|p| p.hex == "abcdef").unwrap();
        assert!(e.emergency, "squawk 7700 is a general emergency");
        assert!(caption(e).contains("EMERGENCY"));
    })();
        (|| {
        let mk = |ft| Aircraft { altitude_ft: Some(ft), ..parse(FI)[0].clone() };
        assert_eq!(altitude_label(&mk(6925)), "6,925 ft");
        assert_eq!(altitude_label(&mk(900)), "900 ft");
        assert_eq!(altitude_label(&mk(24000)), "FL240");
        assert_eq!(altitude_label(&Aircraft { altitude_ft: None, on_ground: false, ..parse(FI)[0].clone() }), "alt ?");
    })();
    }

    #[test]
    fn dead_reckoning_moves_along_the_heading_and_a_plane_on_the_ground_or_without_a_heading_stays_put() {
        // Merged from `dead_reckoning_moves_along_the_heading` and `a_plane_on_the_ground_or_without_a_heading_stays_put`; each runs in its own closure.
        (|| {
        let p = parse(FI)[0].clone(); // 218 kt due east
        let moved = dead_reckon(&p, 60.0);
        assert!(moved.lon > p.pos.lon, "east");
        assert!((moved.lat - p.pos.lat).abs() < 1e-3, "no north-south drift");
        let miles = crate::cameras::geo::miles_between(p.pos, moved);
        assert!((miles - 4.2).abs() < 0.2, "218 kt for a minute is about 4.2 miles, got {miles}");
    })();
        (|| {
        let g = parse(FI).into_iter().find(|p| p.hex == "a1b2c3").unwrap();
        assert_eq!(dead_reckon(&g, 60.0), g.pos);
        let mut p = parse(FI)[0].clone();
        p.track_deg = None;
        assert_eq!(dead_reckon(&p, 60.0), p.pos);
    })();
    }

    #[test]
    fn only_planes_in_the_fifty_mile_area_are_kept_and_the_tracker_glides_and_forgets_stale_planes() {
        // Merged from `only_planes_in_the_fifty_mile_area_are_kept` and `the_tracker_glides_and_forgets_stale_planes`; each runs in its own closure.
        (|| {
        let far = r#"{"ac":[{"hex":"1","lat":45.5,"lon":-75.7},{"hex":"2","lat":42.94,"lon":-78.73}]}"#;
        let kept = in_area(parse(far));
        assert_eq!(kept.iter().map(|a| a.hex.as_str()).collect::<Vec<_>>(), vec!["2"]);
    })();
        (|| {
        let mut t = Tracker::default();
        t.update(parse(FI), 0.0);
        assert_eq!(t.len(), 3);
        let p0 = t.now(0.0).into_iter().find(|(a, _)| a.hex == "c060b3").unwrap().1;
        let p5 = t.now(5.0).into_iter().find(|(a, _)| a.hex == "c060b3").unwrap().1;
        assert!(p5.lon > p0.lon, "it keeps moving between polls");
        // A new poll that no longer lists a plane: it lingers for a while, then goes.
        t.update(vec![], 30.0);
        assert!(t.now(30.0).iter().any(|(a, _)| a.hex == "c060b3"), "still shown after 30 s");
        t.update(vec![], 200.0);
        assert!(t.is_empty(), "dropped once stale");
    })();
    }

    #[test]
    fn urls_use_both_keyless_feeds_and_only_coordinates() {
        let u = urls(crate::cameras::geo::BUFFALO, 45);
        assert!(u[0].starts_with("https://opendata.adsb.fi/") && u[1].starts_with("https://api.adsb.lol/"));
        assert!(u.iter().all(|x| x.contains("42.8864") && x.contains("78.8784")));
    }

    /// Live: `cargo test -p mde-video live_aircraft -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_aircraft_over_wny() {
        let a = fetch().expect("a feed answered");
        println!("{} aircraft within 50 miles of Buffalo", a.len());
        for p in a.iter().take(8) {
            println!("  {}", caption(p));
        }
        assert!(!a.is_empty(), "there is almost always something in the air");
    }
}
