//! The extra real-time layers (W920), all keyless official or public services: Lake Erie level, water
//! temperature and wind (NOAA CO-OPS, Buffalo station 9063020), airport weather (aviationweather.gov
//! METAR), FAA airport delays, USGS river gauges, USGS earthquakes, and sunrise/sunset/moon computed
//! offline. Pure parsers with fixtures taken from real responses; fetching is in [`fetch_all`].

use super::geo::{LatLon, BUFFALO};
use serde_json::Value;

pub const USER_AGENT: &str = "neighbourhood-video layers";
/// NOAA CO-OPS station at Buffalo (Lake Erie).
pub const BUFFALO_STATION: &str = "9063020";
/// USGS sites: Buffalo Creek at Gardenville, Cazenovia Creek at Ebenezer.
pub const RIVER_SITES: [&str; 2] = ["04214500", "04215000"];
/// Airports for weather: Buffalo, Niagara Falls, Dunkirk.
pub const METAR_IDS: [&str; 3] = ["KBUF", "KIAG", "KDKK"];

fn f(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(|x| x.as_str().and_then(|s| s.parse().ok()).or_else(|| x.as_f64()))
}

// ------------------------------------------------------------------ lake ---

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lake {
    /// Feet above the IGLD datum.
    pub level_ft: Option<f64>,
    pub water_temp_f: Option<f64>,
    pub wind_kt: Option<f64>,
    pub gust_kt: Option<f64>,
    pub wind_from: Option<String>,
    pub time: Option<String>,
}

/// One CO-OPS `datagetter` reply (`{"data":[{...}]}`): the newest reading's fields.
fn latest(json: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(json).ok()?;
    v.get("data")?.as_array()?.last().cloned()
}

pub fn parse_lake(level: &str, temp: &str, wind: &str) -> Lake {
    let (l, t, w) = (latest(level), latest(temp), latest(wind));
    Lake {
        level_ft: l.as_ref().and_then(|x| f(x, "v")),
        water_temp_f: t.as_ref().and_then(|x| f(x, "v")),
        // CO-OPS wind speed is in knots when units=english.
        wind_kt: w.as_ref().and_then(|x| f(x, "s")),
        gust_kt: w.as_ref().and_then(|x| f(x, "g")),
        wind_from: w.as_ref().and_then(|x| x.get("dr").and_then(|d| d.as_str()).map(String::from)),
        time: l.as_ref().and_then(|x| x.get("t").and_then(|d| d.as_str()).map(String::from)),
    }
}

pub fn lake_line(l: &Lake) -> String {
    let mut p = Vec::new();
    if let Some(v) = l.level_ft {
        p.push(format!("{v:.2} ft"));
    }
    if let Some(t) = l.water_temp_f {
        p.push(format!("water {t:.0}°F"));
    }
    if let (Some(d), Some(w)) = (&l.wind_from, l.wind_kt) {
        p.push(match l.gust_kt {
            Some(g) if g > w + 4.0 => format!("wind {d} {w:.0} kt G{g:.0}"),
            _ => format!("wind {d} {w:.0} kt"),
        });
    }
    if p.is_empty() { "no reading".into() } else { p.join(" · ") }
}

// ----------------------------------------------------------------- metar ---

#[derive(Debug, Clone, PartialEq)]
pub struct Metar {
    pub id: String,
    pub temp_f: Option<f64>,
    pub wind_dir: Option<i64>,
    pub wind_kt: Option<i64>,
    pub gust_kt: Option<i64>,
    pub visibility: String,
    /// VFR / MVFR / IFR / LIFR.
    pub category: String,
    pub raw: String,
}

pub fn parse_metars(json: &str) -> Vec<Metar> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    Some(Metar {
                        id: m.get("icaoId")?.as_str()?.to_string(),
                        temp_f: m.get("temp").and_then(|t| t.as_f64()).map(|c| c * 9.0 / 5.0 + 32.0),
                        wind_dir: m.get("wdir").and_then(|x| x.as_i64()),
                        wind_kt: m.get("wspd").and_then(|x| x.as_i64()),
                        gust_kt: m.get("wgst").and_then(|x| x.as_i64()),
                        visibility: m.get("visib").map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).unwrap_or_default(),
                        category: m.get("fltCat").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                        raw: m.get("rawOb").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn metar_line(m: &Metar) -> String {
    let mut p = vec![m.id.trim_start_matches('K').to_string()];
    if !m.category.is_empty() {
        p.push(m.category.clone());
    }
    if let Some(t) = m.temp_f {
        p.push(format!("{t:.0}°F"));
    }
    if let (Some(d), Some(s)) = (m.wind_dir, m.wind_kt) {
        p.push(match m.gust_kt {
            Some(g) => format!("{d:03}°/{s}G{g}"),
            None => format!("{d:03}°/{s}"),
        });
    }
    if !m.visibility.is_empty() {
        p.push(format!("vis {} mi", m.visibility));
    }
    p.join(" ")
}

// ------------------------------------------------------------------- FAA ---

/// Delays the FAA lists for one airport code, as short phrases ("Ground Delay Programs"). Empty when
/// the airport is not listed (no delay). The feed is scanned as text rather than parsed as strict XML,
/// because its free-text reasons can hold characters a strict parser rejects.
pub fn faa_delays_for(xml: &str, airport: &str) -> Vec<String> {
    let needle = format!("<ARPT>{airport}</ARPT>");
    xml.split("<Delay_type>")
        .skip(1)
        .filter(|block| block.contains(&needle))
        .map(|block| block.split("<Name>").nth(1).and_then(|r| r.split("</Name>").next()).unwrap_or("Delay").trim().to_string())
        .collect()
}

/// How many airports nationwide have any delay listed (context for the panel).
pub fn faa_total_airports(xml: &str) -> usize {
    let set: std::collections::BTreeSet<&str> = xml.split("<ARPT>").skip(1).filter_map(|r| r.split("</ARPT>").next()).map(str::trim).collect();
    set.len()
}

// ------------------------------------------------------------------ USGS ---

#[derive(Debug, Clone, PartialEq)]
pub struct Gauge {
    pub site: String,
    pub discharge_cfs: Option<f64>,
    pub height_ft: Option<f64>,
}

/// Parse a USGS instantaneous-values reply into one gauge per site.
pub fn parse_gauges(json: &str) -> Vec<Gauge> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    let mut by: Vec<Gauge> = Vec::new();
    let Some(series) = v["value"]["timeSeries"].as_array() else { return vec![] };
    for s in series {
        let site = s["sourceInfo"]["siteName"].as_str().unwrap_or("").to_string();
        if site.is_empty() {
            continue;
        }
        let var = s["variable"]["variableName"].as_str().unwrap_or("");
        let last = s["values"][0]["value"].as_array().and_then(|a| a.last()).and_then(|x| x["value"].as_str()).and_then(|t| t.parse::<f64>().ok());
        let g = match by.iter_mut().find(|g| g.site == site) {
            Some(g) => g,
            None => {
                by.push(Gauge { site: site.clone(), discharge_cfs: None, height_ft: None });
                by.last_mut().unwrap()
            }
        };
        if var.starts_with("Discharge") {
            g.discharge_cfs = last;
        } else if var.starts_with("Gage height") {
            g.height_ft = last;
        }
    }
    by
}

/// "BUFFALO CREEK AT GARDENVILLE NY" → "Buffalo Creek" (USGS names are in capitals and carry the place).
fn river_name(site: &str) -> String {
    let lower = site.to_lowercase();
    let cut = [" at ", " near "].iter().filter_map(|k| lower.find(k)).min().unwrap_or(lower.len());
    lower[..cut].split_whitespace().map(|w| { let mut c = w.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }).collect::<Vec<_>>().join(" ")
}

pub fn gauge_line(g: &Gauge) -> String {
    let name = river_name(&g.site);
    let mut p = vec![name];
    if let Some(q) = g.discharge_cfs {
        p.push(format!("{} cfs", group(q.round() as i64)));
    }
    if let Some(h) = g.height_ft {
        p.push(format!("{h:.1} ft"));
    }
    p.join(" ")
}

fn group(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}{}", if n < 0 { "-" } else { "" }, out.chars().rev().collect::<String>())
}

// ----------------------------------------------------------- earthquakes ---

#[derive(Debug, Clone, PartialEq)]
pub struct Quake {
    pub magnitude: f64,
    pub place: String,
    /// Milliseconds since the Unix epoch.
    pub time_ms: i64,
    /// Where it happened (USGS gives longitude, latitude, depth).
    pub pos: Option<LatLon>,
}

pub fn parse_quakes(json: &str) -> Vec<Quake> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    v["features"]
        .as_array()
        .map(|a| a.iter().filter_map(|q| Some(Quake {
            magnitude: q["properties"]["mag"].as_f64()?,
            place: q["properties"]["place"].as_str()?.to_string(),
            time_ms: q["properties"]["time"].as_i64()?,
            pos: q["geometry"]["coordinates"].as_array().and_then(|c| LatLon::new(c.get(1)?.as_f64()?, c.first()?.as_f64()?)),
        })).collect())
        .unwrap_or_default()
}

pub fn quake_line(q: &[Quake], now_ms: i64) -> String {
    match q.first() {
        None => "no earthquakes nearby".into(),
        Some(q) => {
            let hrs = ((now_ms - q.time_ms).max(0) as f64 / 3_600_000.0).round() as i64;
            format!("M{:.1} {} ({} h ago)", q.magnitude, q.place, hrs)
        }
    }
}

// ------------------------------------------------------------ sun & moon ---

/// Sunrise and sunset in minutes after local-clock midnight for a date at Buffalo, from the NOAA solar
/// equations (about a minute of accuracy). `utc_offset_hours` is the local offset (-5 EST, -4 EDT).
/// `None` when the sun does not rise or set.
pub fn sun_times(year: i32, month: u32, day: u32, utc_offset_hours: f64) -> Option<(f64, f64)> {
    let n = day_of_year(year, month, day) as f64;
    let g = (360.0 / 365.0 * (n - 1.0)).to_radians();
    let eqtime = 229.18 * (0.000075 + 0.001868 * g.cos() - 0.032077 * g.sin() - 0.014615 * (2.0 * g).cos() - 0.040849 * (2.0 * g).sin());
    let decl = 0.006918 - 0.399912 * g.cos() + 0.070257 * g.sin() - 0.006758 * (2.0 * g).cos() + 0.000907 * (2.0 * g).sin() - 0.002697 * (3.0 * g).cos() + 0.00148 * (3.0 * g).sin();
    let lat = BUFFALO.lat.to_radians();
    let cos_ha = (90.833f64.to_radians().cos() / (lat.cos() * decl.cos())) - lat.tan() * decl.tan();
    if !(-1.0..=1.0).contains(&cos_ha) {
        return None;
    }
    let ha = cos_ha.acos().to_degrees();
    let solar_noon_utc = 720.0 - 4.0 * BUFFALO.lon - eqtime; // minutes after UTC midnight
    let (rise_utc, set_utc) = (solar_noon_utc - 4.0 * ha, solar_noon_utc + 4.0 * ha);
    Some((rise_utc + utc_offset_hours * 60.0, set_utc + utc_offset_hours * 60.0))
}

fn day_of_year(y: i32, m: u32, d: u32) -> u32 {
    const CUM: [u32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    CUM[(m - 1) as usize] + d + u32::from(leap && m > 2)
}

pub fn clock(minutes: f64) -> String {
    let m = minutes.rem_euclid(1440.0).round() as i64;
    let (h, mm) = (m / 60 % 24, m % 60);
    let (h12, ap) = (if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "am" } else { "pm" });
    format!("{h12}:{mm:02} {ap}")
}

/// Moon phase as the fraction of the synodic month since the last new moon (0 = new, 0.5 = full), from a
/// known new moon (2000-01-06 18:14 UTC).
pub fn moon_age_fraction(unix_secs: i64) -> f64 {
    const SYNODIC: f64 = 29.530_588_853;
    let days = (unix_secs - 947_182_440) as f64 / 86_400.0;
    (days / SYNODIC).rem_euclid(1.0)
}

pub fn moon_name(frac: f64) -> &'static str {
    match (frac * 8.0 + 0.5) as u32 % 8 {
        0 => "new moon",
        1 => "waxing crescent",
        2 => "first quarter",
        3 => "waxing gibbous",
        4 => "full moon",
        5 => "waning gibbous",
        6 => "last quarter",
        _ => "waning crescent",
    }
}

// ----------------------------------------------------------------- fetch ---

/// Everything the conditions strip shows, as short lines. Pieces that fail to load are simply absent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Panel {
    pub lines: Vec<(String, String)>,
}

fn get(url: &str) -> Option<String> {
    use std::io::Read;
    let r = ureq::get(url).set("User-Agent", USER_AGENT).set("Accept", "*/*").timeout(std::time::Duration::from_secs(15)).call().ok()?;
    // Some feeds (the FAA's) carry bytes that are not valid UTF-8: read raw and convert leniently.
    let mut b = Vec::new();
    r.into_reader().take(4_000_000).read_to_end(&mut b).ok()?;
    Some(String::from_utf8_lossy(&b).into_owned())
}

/// The same readings as `fetch_all`, as data (for the WNY Now canvas) instead of text lines. A piece that fails to
/// load is absent (`None` / empty).
#[derive(Debug, Clone, Default)]
pub struct Readings {
    pub lake: Option<Lake>,
    pub metars: Vec<Metar>,
    pub gauges: Vec<Gauge>,
    pub quakes: Vec<Quake>,
}

impl Readings {
    pub fn is_empty(&self) -> bool {
        self.lake.is_none() && self.metars.is_empty() && self.gauges.is_empty() && self.quakes.is_empty()
    }
}

pub fn fetch_readings() -> Readings {
    let co = |product: &str| get(&format!("https://api.tidesandcurrents.noaa.gov/api/prod/datagetter?station={BUFFALO_STATION}&product={product}&datum=IGLD&units=english&time_zone=lst_ldt&format=json&date=latest"));
    let lake = match (co("water_level"), co("water_temperature"), co("wind")) {
        (Some(l), Some(t), Some(w)) => Some(parse_lake(&l, &t, &w)),
        _ => None,
    };
    let metars = get(&format!("https://aviationweather.gov/api/data/metar?ids={}&format=json", METAR_IDS.join(","))).map(|b| parse_metars(&b)).unwrap_or_default();
    let gauges = get(&format!("https://waterservices.usgs.gov/nwis/iv/?format=json&sites={}&parameterCd=00060,00065&siteStatus=active", RIVER_SITES.join(","))).map(|j| parse_gauges(&j)).unwrap_or_default();
    let quakes = get("https://earthquake.usgs.gov/fdsnws/event/1/query?format=geojson&latitude=42.89&longitude=-78.88&maxradiuskm=300&minmagnitude=1.5&limit=20&orderby=time").map(|j| parse_quakes(&j)).unwrap_or_default();
    Readings { lake, metars, gauges, quakes }
}

/// The last 24 hours of Lake Erie's water level at Buffalo, (unix time, feet), for the history store's backfill.
pub fn fetch_lake_history() -> Vec<(i64, f64)> {
    get(&format!("https://api.tidesandcurrents.noaa.gov/api/prod/datagetter?station={BUFFALO_STATION}&product=water_level&datum=IGLD&units=english&time_zone=gmt&format=json&range=24")).map(|j| super::history::parse_coops_series(&j)).unwrap_or_default()
}

pub fn fetch_all(now_unix: i64) -> Panel {
    let co = |product: &str| get(&format!("https://api.tidesandcurrents.noaa.gov/api/prod/datagetter?station={BUFFALO_STATION}&product={product}&datum=IGLD&units=english&time_zone=lst_ldt&format=json&date=latest"));
    let mut lines = Vec::new();
    if let (Some(l), Some(t), Some(w)) = (co("water_level"), co("water_temperature"), co("wind")) {
        lines.push(("LAKE ERIE".to_string(), lake_line(&parse_lake(&l, &t, &w))));
    }
    if let Some(b) = get(&format!("https://aviationweather.gov/api/data/metar?ids={}&format=json", METAR_IDS.join(","))) {
        for m in parse_metars(&b) {
            lines.push(("AIRPORT".to_string(), metar_line(&m)));
        }
    }
    // FAA airport delays: nasstatus.faa.gov answers 403 to this client (curl gets 200), so the feed is not
    // used; the parser stays for when that changes. Airport weather above carries the flight category.
    if let Some(j) = get(&format!("https://waterservices.usgs.gov/nwis/iv/?format=json&sites={}&parameterCd=00060,00065&siteStatus=active", RIVER_SITES.join(","))) {
        for g in parse_gauges(&j) {
            lines.push(("RIVER".to_string(), gauge_line(&g)));
        }
    }
    if let Some(j) = get("https://earthquake.usgs.gov/fdsnws/event/1/query?format=geojson&latitude=42.89&longitude=-78.88&maxradiuskm=300&minmagnitude=1.5&limit=1&orderby=time") {
        lines.push(("QUAKE".to_string(), quake_line(&parse_quakes(&j), now_unix * 1000)));
    }
    Panel { lines }
}

/// "Sunrise 7:16 am · Sunset 4:37 pm · waning crescent" for the day containing `unix_secs`, in Eastern time
/// (-5 h in winter, -4 h in summer, by the usual US rule: second Sunday of March to first of November).
pub fn sun_line(unix_secs: i64) -> String {
    use chrono::Datelike;
    let utc = chrono::DateTime::from_timestamp(unix_secs, 0).unwrap_or_default();
    let offset = if is_eastern_dst(utc) { -4.0 } else { -5.0 };
    let local = utc + chrono::Duration::minutes((offset * 60.0) as i64);
    let moon = moon_name(moon_age_fraction(unix_secs));
    match sun_times(local.year(), local.month(), local.day(), offset) {
        Some((r, s)) => format!("Sunrise {} · Sunset {} · {moon}", clock(r), clock(s)),
        None => moon.to_string(),
    }
}

/// US daylight time: from 2 am on the second Sunday of March to 2 am on the first Sunday of November.
pub fn is_eastern_dst(utc: chrono::DateTime<chrono::Utc>) -> bool {
    use chrono::{Datelike, TimeZone, Weekday};
    let y = utc.year();
    let nth_sunday = |month: u32, n: u32| {
        let first = chrono::NaiveDate::from_ymd_opt(y, month, 1).unwrap();
        let shift = (7 + Weekday::Sun.num_days_from_monday() as i64 - first.weekday().num_days_from_monday() as i64) % 7;
        first + chrono::Duration::days(shift + 7 * (n as i64 - 1))
    };
    // 2 am EST = 07:00 UTC (spring forward); 2 am EDT = 06:00 UTC (fall back).
    let start = chrono::Utc.from_utc_datetime(&nth_sunday(3, 2).and_hms_opt(7, 0, 0).unwrap());
    let end = chrono::Utc.from_utc_datetime(&nth_sunday(11, 1).and_hms_opt(6, 0, 0).unwrap());
    utc >= start && utc < end
}

/// Plane colour by altitude (the usual ADS-B ramp): low is warm, high is cool; emergencies are red elsewhere.
pub fn altitude_rgb(ft: Option<i64>) -> (f64, f64, f64) {
    match ft {
        None => (0.85, 0.85, 0.85),
        Some(f) if f < 2_000 => (1.00, 0.62, 0.20),
        Some(f) if f < 10_000 => (0.98, 0.85, 0.30),
        Some(f) if f < 20_000 => (0.55, 0.92, 0.45),
        Some(f) if f < 30_000 => (0.40, 0.85, 0.95),
        Some(_) => (0.70, 0.65, 1.00),
    }
}

/// A METAR flight category's colour, as a hex string for markup.
pub fn category_hex(cat: &str) -> &'static str {
    match cat {
        "VFR" => "#4cd964",
        "MVFR" => "#4a9bff",
        "IFR" => "#ff5a52",
        "LIFR" => "#d070ff",
        _ => "#9aa5b1",
    }
}

fn mk_esc(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The Conditions panel as markup: the layer lines grouped under headings, flight categories coloured, the
/// sun and moon line, and how old the data is.
pub fn conditions_markup(p: &Panel, sun: &str, age_secs: Option<f64>) -> String {
    let mut m = String::from("<b>CONDITIONS</b>  <small>Esc closes</small>\n");
    if p.lines.is_empty() {
        m.push_str("\n<i>Loading lake, airport, river and earthquake readings…</i>\n");
    }
    let mut last = "";
    for (k, v) in &p.lines {
        if k != last && !(k == "AIRPORT" && last == "AIRPORT") {
            m.push_str(&format!("\n<small><b>{}</b></small>\n", mk_esc(k)));
            last = k;
        }
        // Colour the flight category word at the start of an airport line ("BUF MVFR 46°F ...").
        let line = if k == "AIRPORT" {
            let mut parts = v.splitn(3, ' ');
            match (parts.next(), parts.next(), parts.next()) {
                (Some(id), Some(cat), Some(rest)) if matches!(cat, "VFR" | "MVFR" | "IFR" | "LIFR") => format!("{id} <span foreground='{}'><b>{cat}</b></span> {}", category_hex(cat), mk_esc(rest)),
                _ => mk_esc(v),
            }
        } else {
            mk_esc(v)
        };
        m.push_str(&format!("   {line}\n"));
    }
    m.push_str(&format!("\n<small><b>SUN AND MOON</b></small>\n   {}\n", mk_esc(sun)));
    if let Some(a) = age_secs {
        m.push_str(&format!("\n<small>Readings {}</small>", super::status::ago(a)));
    }
    m
}

/// The map key, grouped: camera colours (only when there are cameras), then crossings and feeds, then aircraft.
pub fn legend_markup(has_cameras: bool) -> String {
    let mut groups: Vec<String> = Vec::new();
    if has_cameras {
        groups.push("<span foreground='#f2bf33'>●</span> traffic  <span foreground='#66bff2'>●</span> weather  <span foreground='#73d98c'>●</span> scenic  <span foreground='#8c99f2'>●</span> harbour  <span foreground='#d98cd9'>●</span> city".into());
    }
    groups.push("◆ border wait   <span foreground='#5999fa'>▲</span> police  <span foreground='#ed544d'>▲</span> fire  <span foreground='#b880f2'>▲</span> both".into());
    groups.push("✈ aircraft by altitude: low <span foreground='#ff9e33'>●</span><span foreground='#fad94d'>●</span><span foreground='#8ceb73'>●</span><span foreground='#66d9f2'>●</span><span foreground='#b3a6ff'>●</span> high".into());
    groups.join("   │   ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEVEL: &str = r#"{"metadata":{"id":"9063020","name":"Buffalo"},"data":[{"t":"2026-11-28 23:24","v":"571.883","s":"0.007","f":"0,0,0,0","q":"p"}]}"#;
    const TEMP: &str = r#"{"metadata":{"id":"9063020"},"data":[{"t":"2026-11-28 23:24","v":"46.8","f":"0,0,0"}]}"#;
    const WIND: &str = r#"{"metadata":{"id":"9063020"},"data":[{"t":"2026-11-28 23:24","s":"19.63","d":"226.0","dr":"SW","g":"27.02","f":"0,0"}]}"#;

    #[test]
    fn the_lake_line_from_real_shaped_replies_and_a_gust_is_shown_only_when_it_matters() {
        // Merged from `the_lake_line_from_real_shaped_replies` and `a_gust_is_shown_only_when_it_matters`; each runs in its own closure.
        (|| {
        let l = parse_lake(LEVEL, TEMP, WIND);
        assert_eq!(l.level_ft, Some(571.883));
        assert_eq!(lake_line(&l), "571.88 ft · water 47°F · wind SW 20 kt G27");
        assert_eq!(lake_line(&parse_lake("{}", "bad", "")), "no reading", "missing pieces never show made-up numbers");
    })();
        (|| {
        let l = parse_lake(LEVEL, TEMP, r#"{"data":[{"s":"10.0","dr":"N","g":"12.0"}]}"#);
        assert!(lake_line(&l).ends_with("wind N 10 kt"));
    })();
    }

    const METAR: &str = r#"[{"icaoId":"KBUF","temp":7.8,"wdir":230,"wspd":15,"wgst":25,"visib":"10+","fltCat":"MVFR","rawOb":"METAR KBUF 290354Z 23015G25KT 10SM OVC022 08/03 A2977"},{"icaoId":"KIAG","temp":8.0,"wdir":240,"wspd":12,"visib":10,"fltCat":"VFR","rawOb":"x"},{"nope":1}]"#;

    #[test]
    fn metars_parse_and_format() {
        let m = parse_metars(METAR);
        assert_eq!(m.len(), 2, "entries without an id are skipped");
        assert_eq!(metar_line(&m[0]), "BUF MVFR 46°F 230°/15G25 vis 10+ mi");
        assert_eq!(metar_line(&m[1]), "IAG VFR 46°F 240°/12 vis 10 mi");
        assert!(parse_metars("nonsense").is_empty());
    }

    const FAA: &str = "<AIRPORT_STATUS_INFORMATION><Update_Time>x</Update_Time><Delay_type><Name>Ground Delay Programs</Name><Ground_Delay_List><Ground_Delay><ARPT>LAS</ARPT><Reason>other</Reason></Ground_Delay><Ground_Delay><ARPT>BUF</ARPT><Reason>weather</Reason></Ground_Delay></Ground_Delay_List></Delay_type><Delay_type><Name>Airport Closures</Name><Airport_Closure_List><Airport><ARPT>ZZZ</ARPT></Airport></Airport_Closure_List></Delay_type></AIRPORT_STATUS_INFORMATION>";

    #[test]
    fn faa_delays_are_found_per_airport() {
        assert_eq!(faa_delays_for(FAA, "BUF"), vec!["Ground Delay Programs"]);
        assert!(faa_delays_for(FAA, "IAG").is_empty());
        assert_eq!(faa_total_airports(FAA), 3);
        assert!(faa_delays_for("not xml", "BUF").is_empty());
        // Free text with characters that break a strict XML parser must not hide the delay.
        let messy = "<Delay_type><Name>Airport Closures</Name><Airport><ARPT>BUF</ARPT><Reason>!BUF RWY 5 & 23 <CLSD</Reason></Airport></Delay_type>";
        assert_eq!(faa_delays_for(messy, "BUF"), vec!["Airport Closures"]);
    }

    const USGS: &str = r#"{"value":{"timeSeries":[
      {"sourceInfo":{"siteName":"Buffalo Creek at Gardenville NY"},"variable":{"variableName":"Discharge, cubic feet per second"},"values":[{"value":[{"value":"120"},{"value":"1250"}]}]},
      {"sourceInfo":{"siteName":"Buffalo Creek at Gardenville NY"},"variable":{"variableName":"Gage height, ft"},"values":[{"value":[{"value":"3.14"}]}]},
      {"sourceInfo":{"siteName":"Cazenovia Creek at Ebenezer NY"},"variable":{"variableName":"Discharge, cubic feet per second"},"values":[{"value":[{"value":"-999999"}]}]}]}}"#;

    #[test]
    fn river_gauges_join_discharge_and_height_per_site_and_earthquakes() {
        // Merged from `river_gauges_join_discharge_and_height_per_site` and `earthquakes`; each runs in its own closure.
        (|| {
        let g = parse_gauges(USGS);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0], Gauge { site: "Buffalo Creek at Gardenville NY".into(), discharge_cfs: Some(1250.0), height_ft: Some(3.14) });
        assert_eq!(gauge_line(&g[0]), "Buffalo Creek 1,250 cfs 3.1 ft");
        assert_eq!(river_name("CAYUGA CREEK NEAR LANCASTER NY"), "Cayuga Creek");
        assert!(parse_gauges("{}").is_empty());
    })();
        (|| {
        let q = parse_quakes(r#"{"features":[{"properties":{"mag":2.1,"place":"5 km N of Attica, NY","time":1795000000000}}]}"#);
        assert_eq!(quake_line(&q, 1795000000000 + 3 * 3_600_000), "M2.1 5 km N of Attica, NY (3 h ago)");
        assert_eq!(quake_line(&[], 0), "no earthquakes nearby");
        assert_eq!(q[0].pos, None, "no geometry, no position");
        // USGS gives [longitude, latitude, depth].
        let q = parse_quakes(r#"{"features":[{"properties":{"mag":2.7,"place":"Attica","time":1},"geometry":{"coordinates":[-78.28,42.86,5.0]}}]}"#);
        assert_eq!(q[0].pos, Some(LatLon { lat: 42.86, lon: -78.28 }));
    })();
    }

    #[test]
    fn grouping_and_day_length_at_buffalo_is_right_at_the_solstices() {
        // Merged from `grouping` and `day_length_at_buffalo_is_right_at_the_solstices`; each runs in its own closure.
        (|| {
        assert_eq!(group(1250), "1,250");
        assert_eq!(group(999), "999");
        assert_eq!(group(1234567), "1,234,567");
    })();
        (|| {
        let (r, s) = sun_times(2026, 6, 21, -4.0).unwrap();
        assert!((s - r - 15.3 * 60.0).abs() < 12.0, "June day is about 15 h 20 m, got {} min", s - r);
        let (r, s) = sun_times(2026, 12, 21, -5.0).unwrap();
        assert!((s - r - 9.0 * 60.0).abs() < 12.0, "December day is about 9 h, got {} min", s - r);
        // Sunrise is in the morning and sunset in the evening (local clock).
        assert!((300.0..500.0).contains(&r) && (900.0..1100.0).contains(&s));
    })();
    }

    #[test]
    fn eastern_daylight_time_follows_the_us_rule_and_the_sun_line_has_both_times_and_the_moon() {
        // Merged from `eastern_daylight_time_follows_the_us_rule` and `the_sun_line_has_both_times_and_the_moon`; each runs in its own closure.
        (|| {
        let t = |y, mo, d, h| chrono::Utc.with_ymd_and_hms(y, mo, d, h, 0, 0).unwrap();
        use chrono::TimeZone;
        assert!(!is_eastern_dst(t(2026, 1, 15, 12)));
        assert!(!is_eastern_dst(t(2026, 3, 8, 6)), "just before 2 am on the second Sunday of March 2026");
        assert!(is_eastern_dst(t(2026, 3, 8, 8)), "just after");
        assert!(is_eastern_dst(t(2026, 7, 1, 12)));
        assert!(is_eastern_dst(t(2026, 11, 1, 5)), "still daylight time before 2 am on the first Sunday of November");
        assert!(!is_eastern_dst(t(2026, 11, 1, 7)));
        assert!(!is_eastern_dst(t(2026, 11, 29, 12)));
    })();
        (|| {
        // 2026-11-29 12:00 UTC: a winter day at Buffalo.
        let l = sun_line(1_795_953_600);
        assert!(l.starts_with("Sunrise 7:") && l.contains(" am · Sunset 4:") && l.contains(" pm · "), "{l}");
        let moon_ok = ["new moon", "waxing crescent", "first quarter", "waxing gibbous", "full moon", "waning gibbous", "last quarter", "waning crescent"].iter().any(|n| l.ends_with(n));
        assert!(moon_ok, "{l}");
    })();
    }

    #[test]
    fn altitude_colours_run_from_warm_low_to_cool_high_and_the_conditions_panel_groups_colours_and_dates_the_readings() {
        // Merged from `altitude_colours_run_from_warm_low_to_cool_high` and `the_conditions_panel_groups_colours_and_dates_the_readings`; each runs in its own closure.
        (|| {
        assert_eq!(altitude_rgb(Some(500)).0, 1.0, "low is orange");
        assert!(altitude_rgb(Some(35_000)).2 > altitude_rgb(Some(500)).2, "high is bluer than low");
        assert_eq!(altitude_rgb(None), (0.85, 0.85, 0.85));
        let steps = [500, 5_000, 15_000, 25_000, 35_000].map(|f| altitude_rgb(Some(f)));
        assert!(steps.windows(2).all(|w| w[0] != w[1]), "five distinct bands");
    })();
        (|| {
        let p = Panel { lines: vec![("LAKE ERIE".into(), "571.82 ft · water 47°F".into()), ("AIRPORT".into(), "BUF MVFR 46°F 230°/15G25 vis 10+ mi".into()), ("AIRPORT".into(), "DKK VFR 42°F".into()), ("QUAKE".into(), "no earthquakes nearby".into())] };
        let m = conditions_markup(&p, "Sunrise 7:16 am · Sunset 4:37 pm · full moon", Some(130.0));
        assert!(m.contains("<b>LAKE ERIE</b>") && m.contains("571.82 ft"));
        assert_eq!(m.matches("<b>AIRPORT</b>").count(), 1, "one heading for the airport group: {m}");
        assert!(m.contains(&format!("<span foreground='{}'><b>MVFR</b>", category_hex("MVFR"))) && m.contains(&format!("<span foreground='{}'><b>VFR</b>", category_hex("VFR"))));
        assert!(m.contains("SUN AND MOON") && m.contains("full moon") && m.contains("2 min ago"));
        assert!(conditions_markup(&Panel::default(), "x", None).contains("Loading"), "an empty panel says loading");
    })();
    }

    #[test]
    fn clock_formats_and_moon_phase_matches_a_known_full_moon() {
        // Merged from `clock_formats` and `moon_phase_matches_a_known_full_moon`; each runs in its own closure.
        (|| {
        assert_eq!(clock(0.0), "12:00 am");
        assert_eq!(clock(7.0 * 60.0 + 16.0), "7:16 am");
        assert_eq!(clock(16.0 * 60.0 + 37.0), "4:37 pm");
        assert_eq!(clock(12.0 * 60.0), "12:00 pm");
    })();
        (|| {
        // Full moon on 2026-03-03 11:38 UTC (1772537880).
        let f = moon_age_fraction(1_772_537_880);
        assert!((f - 0.5).abs() < 0.03, "{f}");
        assert_eq!(moon_name(f), "full moon");
        assert_eq!(moon_name(0.0), "new moon");
        assert_eq!(moon_name(0.26), "first quarter");
    })();
    }

    /// Live: `cargo test -p mde-video live_layers -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_layers() {
        let p = fetch_all(chrono::Utc::now().timestamp());
        for (k, v) in &p.lines {
            println!("{k:<11} {v}");
        }
        assert!(p.lines.iter().any(|(k, _)| k == "LAKE ERIE"), "the Buffalo lake station answered");
        assert!(p.lines.iter().any(|(k, _)| k == "AIRPORT"));
    }

    #[test]
    fn the_legend_leaves_out_camera_colours_when_there_are_no_cameras() {
        let none = legend_markup(false);
        let some = legend_markup(true);
        assert!(!none.contains("traffic") && none.contains("border wait") && none.contains("aircraft"));
        assert!(some.contains("traffic") && some.contains("border wait") && some.contains("aircraft"));
        assert!(some.len() > none.len());
    }
}
