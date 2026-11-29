//! What the WNY Now top HUD says (W978): the clock and date, the weather icon and wind arrow, the sun
//! arc, the alert pill and the layer-health icons. Pure and tested; `ui/wnynow/hud.rs` only draws it.
//!
//! Spec 6.1: icons replace labels in the HUD (the name shows on focus or in the key card), so most of this
//! is choosing the right Lucide icon and the right state for it.

use super::theme::{self, Rgb};
use super::weather::{Alert, Conditions, Severity};
use chrono::{Datelike, NaiveDateTime, Timelike};

// ---- weather ---------------------------------------------------------------------------------

/// The Lucide icon for an NWS conditions phrase ("Mostly Cloudy", "Light Snow", "Thunderstorm").
/// `night` picks the moon variants for clear and partly cloudy skies.
pub fn weather_icon(summary: &str, night: bool) -> &'static str {
    let s = summary.to_lowercase();
    let has = |w: &str| s.contains(w);
    if has("thunder") || has("t-storm") {
        "cloud-lightning"
    } else if has("heavy snow") || has("blizzard") || has("blowing snow") {
        "snowflake"
    } else if has("snow") || has("flurr") || has("sleet") || has("wintry") || has("freezing") {
        "cloud-snow"
    } else if has("drizzle") || has("light rain") || has("mist") && has("rain") {
        "cloud-drizzle"
    } else if has("rain") || has("shower") {
        "cloud-rain"
    } else if has("fog") || has("mist") || has("haze") || has("smoke") {
        "cloud-fog"
    } else if has("windy") || has("breezy") || has("gust") {
        "wind"
    } else if has("partly") || has("mostly sunny") || has("mostly clear") || has("few clouds") || has("scattered") {
        if night { "cloud-moon" } else { "cloud-sun" }
    } else if has("overcast") || has("cloudy") {
        "cloud"
    } else if has("clear") || has("sunny") || has("fair") {
        if night { "moon" } else { "sun" }
    } else {
        "cloud"
    }
}

/// The rotation, in degrees clockwise, for Lucide's `navigation-2` (it points up) so it shows the direction the
/// wind blows TOWARD: a wind from the west (270) points east (90).
pub fn wind_arrow_deg(from_deg: f64) -> f64 {
    (from_deg + 180.0).rem_euclid(360.0)
}

/// "48" and "°F" for the big temperature readout (the unit is drawn smaller and dimmer), or `None` when unknown.
pub fn temperature(c: &Conditions) -> Option<(String, &'static str)> {
    c.temp_f.map(|t| (format!("{}", t.round() as i64), "°F"))
}

/// "9" and "mph", with the cardinal point it blows from ("W"), or `None` when there is no reading.
pub fn wind(c: &Conditions) -> Option<(String, &'static str, &'static str)> {
    let mph = c.wind_mph?;
    let from = c.wind_from_deg.map(cardinal).unwrap_or("");
    Some((format!("{}", mph.round() as i64), "mph", from))
}

/// The 16-point compass name for a bearing.
pub fn cardinal(deg: f64) -> &'static str {
    const P: [&str; 16] = ["N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW", "NW", "NNW"];
    P[((deg.rem_euclid(360.0) / 22.5).round() as usize) % 16]
}

// ---- clock and sun ---------------------------------------------------------------------------

/// "12:45" in 24 hours, the way the console shows it.
pub fn clock_text(t: &NaiveDateTime) -> String {
    format!("{:02}:{:02}", t.hour(), t.minute())
}

/// "SUN 29 NOV".
pub fn date_text(t: &NaiveDateTime) -> String {
    const DAYS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];
    const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];
    format!("{} {} {}", DAYS[t.weekday().num_days_from_monday() as usize], t.day(), MONTHS[t.month0() as usize])
}

/// How far through the daylight we are, 0.0 at sunrise to 1.0 at sunset (for the sun arc); `None` after dark.
/// `minute` and the sun times are minutes after local midnight.
pub fn sun_arc(minute: f64, sun: Option<(f64, f64)>) -> Option<f64> {
    let (rise, set) = sun?;
    (minute >= rise && minute <= set && set > rise).then(|| (minute - rise) / (set - rise))
}

/// The sun's position along the arc, as (x, y) in 0..1 across a semicircle (x runs sunrise to sunset, y is
/// height: 0 on the horizon, 1 at noon). For drawing the little gauge.
pub fn sun_arc_point(fraction: f64) -> (f64, f64) {
    let f = fraction.clamp(0.0, 1.0);
    (f, (f * std::f64::consts::PI).sin())
}

// ---- alerts ----------------------------------------------------------------------------------

/// The Lucide icon for a hazard (spec Q52): snow and winter weather `snowflake`, wind `wind`, floods `waves`,
/// thunder `cloud-lightning`, marine `sailboat`, tornado `tornado`, Amber `user-round-search`, civil
/// emergencies `siren`, anything else `triangle-alert`.
pub fn hazard_icon(event: &str) -> &'static str {
    let e = event.to_lowercase();
    let has = |w: &str| e.contains(w);
    if has("tornado") {
        "tornado"
    } else if has("amber") || has("child abduction") || has("missing") {
        "user-round-search"
    } else if has("civil") || has("emergency") && !has("flood") || has("evacuat") || has("shelter") {
        "siren"
    } else if has("small craft") || has("marine") || has("hazardous seas") || has("gale") || has("storm warning") && has("lake") {
        "sailboat"
    } else if has("thunder") {
        "cloud-lightning"
    } else if has("flood") || has("lakeshore") || has("seiche") {
        "waves"
    } else if has("snow") || has("winter") || has("blizzard") || has("ice") || has("freez") || has("cold") || has("chill") || has("squall") {
        "snowflake"
    } else if has("wind") {
        "wind"
    } else {
        "triangle-alert"
    }
}

/// The alert pill: how many alerts are active and the worst one's icon, colour and name.
#[derive(Debug, Clone, PartialEq)]
pub struct Pill {
    pub count: usize,
    pub worst: Option<Worst>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Worst {
    pub event: String,
    pub icon: &'static str,
    pub colour: Rgb,
    pub severity: Severity,
}

pub fn alert_pill(alerts: &[Alert]) -> Pill {
    let worst = alerts.iter().max_by(|a, b| a.severity.cmp(&b.severity).then_with(|| b.event.cmp(&a.event))).map(|a| Worst {
        event: a.event.clone(),
        icon: hazard_icon(&a.event),
        colour: theme::alert_colour(&a.event, a.severity),
        severity: a.severity,
    });
    Pill { count: alerts.len(), worst }
}

// ---- layer health ----------------------------------------------------------------------------

/// How a data layer is doing, shown as its icon tinted by state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Live,
    Stale,
    Down,
}

/// The layers in the HUD, in order, each with its Lucide icon and what it is called when focused.
pub const LAYERS: [(&str, &str, &str); 6] = [
    ("radar", "radar", "Radar"),
    ("aircraft", "plane", "Aircraft"),
    ("weather", "cloud", "Weather"),
    ("border", "landmark", "Border waits"),
    ("news", "newspaper", "News and alerts"),
    ("feeds", "radio", "Scanner feeds"),
];

/// A layer's health from its age: live until `stale_after` seconds, stale until `down_after`, then down.
/// `None` (it has never answered) is down.
pub fn age_health(age_secs: Option<f64>, stale_after: f64, down_after: f64) -> Health {
    match age_secs {
        None => Health::Down,
        Some(a) if a < stale_after => Health::Live,
        Some(a) if a < down_after => Health::Stale,
        Some(_) => Health::Down,
    }
}

/// A layer's health in a scenario's lists of stale and down layers.
pub fn health_in(layer: &str, stale: &[&str], down: &[&str]) -> Health {
    if down.contains(&layer) {
        Health::Down
    } else if stale.contains(&layer) {
        Health::Stale
    } else {
        Health::Live
    }
}

impl Health {
    /// The tint of the icon.
    pub fn colour(self) -> Rgb {
        theme::c(match self {
            Health::Live => theme::STATE_LIVE,
            Health::Stale => theme::STATE_STALE,
            Health::Down => theme::STATE_DOWN,
        })
    }

    /// The word for the key card (colour is never the only signal, rule R-W3).
    pub fn word(self) -> &'static str {
        match self {
            Health::Live => "live",
            Health::Stale => "stale",
            Health::Down => "down",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::scenario::{build, Scenario};
    use chrono::NaiveDate;

    fn t(h: u32, m: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, 29).unwrap().and_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn nws_phrases_pick_the_right_weather_icon_and_night_swaps_sun_for_moon() {
        for (phrase, day, night) in [
            ("Thunderstorm", "cloud-lightning", "cloud-lightning"),
            ("Heavy Snow", "snowflake", "snowflake"),
            ("Light Snow", "cloud-snow", "cloud-snow"),
            ("Snow Showers", "cloud-snow", "cloud-snow"),
            ("Light Rain", "cloud-drizzle", "cloud-drizzle"),
            ("Rain", "cloud-rain", "cloud-rain"),
            ("Showers", "cloud-rain", "cloud-rain"),
            ("Fog/Mist", "cloud-fog", "cloud-fog"),
            ("Windy", "wind", "wind"),
            ("Partly Cloudy", "cloud-sun", "cloud-moon"),
            ("Mostly Cloudy", "cloud", "cloud"),
            ("Overcast", "cloud", "cloud"),
            ("Clear", "sun", "moon"),
            ("Sunny", "sun", "moon"),
            ("Mostly Clear", "cloud-sun", "cloud-moon"),
            ("Something Odd", "cloud", "cloud"),
        ] {
            assert_eq!(weather_icon(phrase, false), day, "{phrase} by day");
            assert_eq!(weather_icon(phrase, true), night, "{phrase} by night");
        }
        for icon in ["cloud-lightning", "snowflake", "cloud-snow", "cloud-drizzle", "cloud-rain", "cloud-fog", "wind", "cloud-sun", "cloud-moon", "cloud", "sun", "moon"] {
            assert!(crate::cameras::lucide::NAMES.contains(&icon), "{icon} must be vendored");
        }
    }

    #[test]
    fn the_wind_arrow_points_where_the_wind_goes_and_the_cardinal_names_the_source() {
        assert_eq!(wind_arrow_deg(270.0), 90.0, "from the west points east");
        assert_eq!(wind_arrow_deg(0.0), 180.0);
        assert_eq!(wind_arrow_deg(180.0), 0.0);
        assert_eq!(cardinal(270.0), "W");
        assert_eq!(cardinal(240.0), "WSW");
        assert_eq!(cardinal(359.0), "N");
        assert_eq!(cardinal(11.0), "N");
        assert_eq!(cardinal(12.0), "NNE");
        let c = build(Scenario::LakeEffect).conditions;
        assert_eq!(wind(&c), Some(("26".to_string(), "mph", "WSW")));
        assert_eq!(temperature(&c), Some(("24".to_string(), "°F")));
        let none = Conditions { temp_f: None, wind_mph: None, ..c };
        assert_eq!((temperature(&none), wind(&none)), (None, None), "unknown stays unknown, never zero");
    }

    #[test]
    fn the_clock_and_date_read_the_way_a_console_does() {
        assert_eq!(clock_text(&t(7, 5)), "07:05");
        assert_eq!(clock_text(&t(23, 59)), "23:59");
        assert_eq!(date_text(&t(12, 0)), "SUN 29 NOV");
    }

    #[test]
    fn the_sun_arc_runs_sunrise_to_sunset_and_is_empty_at_night() {
        let sun = Some((430.0, 1010.0)); // 7:10 to 16:50
        assert_eq!(sun_arc(430.0, sun), Some(0.0));
        assert_eq!(sun_arc(1010.0, sun), Some(1.0));
        assert!((sun_arc(720.0, sun).unwrap() - 0.5).abs() < 0.01, "about noon is half way");
        assert_eq!(sun_arc(300.0, sun), None, "before dawn");
        assert_eq!(sun_arc(1100.0, sun), None, "after dark");
        assert_eq!(sun_arc(720.0, None), None, "no sun times");
        let (x0, y0) = sun_arc_point(0.0);
        let (xm, ym) = sun_arc_point(0.5);
        assert!((x0, y0.abs() < 1e-9) == (0.0, true) && (xm - 0.5).abs() < 1e-9 && (ym - 1.0).abs() < 1e-9, "on the horizon, then at the top");
    }

    #[test]
    fn each_hazard_has_the_icon_the_spec_names() {
        for (event, icon) in [
            ("Lake Effect Snow Warning", "snowflake"),
            ("Winter Storm Warning", "snowflake"),
            ("Wind Chill Advisory", "snowflake"),
            ("High Wind Warning", "wind"),
            ("Lakeshore Flood Warning", "waves"),
            ("Flash Flood Warning", "waves"),
            ("Severe Thunderstorm Warning", "cloud-lightning"),
            ("Small Craft Advisory", "sailboat"),
            ("Gale Warning", "sailboat"),
            ("Tornado Warning", "tornado"),
            ("Child Abduction Emergency", "user-round-search"),
            ("Civil Emergency Message", "siren"),
            ("Special Weather Statement", "triangle-alert"),
        ] {
            assert_eq!(hazard_icon(event), icon, "{event}");
            assert!(crate::cameras::lucide::NAMES.contains(&hazard_icon(event)));
        }
    }

    #[test]
    fn the_alert_pill_counts_and_shows_the_worst_alerts_icon_and_hazard_colour() {
        let storm = build(Scenario::Storm);
        let pill = alert_pill(&storm.alerts);
        assert_eq!(pill.count, 3);
        let worst = pill.worst.unwrap();
        assert_eq!(worst.severity, Severity::Severe);
        assert!(["Severe Thunderstorm Warning", "Flash Flood Warning"].contains(&worst.event.as_str()));
        assert_eq!(alert_pill(&[]), Pill { count: 0, worst: None });
        let le = alert_pill(&build(Scenario::LakeEffect).alerts);
        assert_eq!(le.worst.as_ref().unwrap().event, "Lake Effect Snow Warning");
        assert_eq!(le.worst.unwrap().colour.css(), "#008b8b");
    }

    #[test]
    fn layer_health_comes_from_age_and_from_a_scenarios_lists_and_each_state_has_a_word() {
        assert_eq!(age_health(Some(10.0), 120.0, 900.0), Health::Live);
        assert_eq!(age_health(Some(300.0), 120.0, 900.0), Health::Stale);
        assert_eq!(age_health(Some(2000.0), 120.0, 900.0), Health::Down);
        assert_eq!(age_health(None, 120.0, 900.0), Health::Down, "never answered is down");
        let s = build(Scenario::Stale);
        assert_eq!(health_in("weather", &s.stale_layers, &s.down_layers), Health::Stale);
        assert_eq!(health_in("radar", &s.stale_layers, &s.down_layers), Health::Down);
        assert_eq!(health_in("feeds", &s.stale_layers, &s.down_layers), Health::Live);
        let words: Vec<_> = [Health::Live, Health::Stale, Health::Down].iter().map(|h| h.word()).collect();
        assert_eq!(words, vec!["live", "stale", "down"]);
        assert_ne!(Health::Live.colour(), Health::Down.colour());
        // The six HUD layers are the six icons the spec names, all vendored.
        assert_eq!(LAYERS.iter().map(|l| l.1).collect::<Vec<_>>(), vec!["radar", "plane", "cloud", "landmark", "newspaper", "radio"]);
        for (_, icon, _) in LAYERS {
            assert!(crate::cameras::lucide::NAMES.contains(&icon));
        }
    }
}
