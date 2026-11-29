//! The information band under the map: current temperature and conditions on the left, the alert state on
//! the right, so what is happening now sits together just above the map key and the chyron.

use super::weather::{Conditions, Severity};

/// Escape text for Pango markup.
pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// "48°F  Partly Cloudy · wind 8 mph  KBUF · 21 min ago", with the temperature large. Missing readings
/// are left out; with no temperature the conditions lead.
pub fn weather_markup(c: &Conditions, station: &str, age: Option<&str>) -> String {
    let mut out = String::new();
    if let Some(t) = c.temp_f {
        out.push_str(&format!("<span size='xx-large' weight='bold'>{}°F</span>  ", t.round() as i64));
    }
    let mut parts: Vec<String> = Vec::new();
    if !c.summary.is_empty() {
        parts.push(escape(&c.summary));
    }
    if let Some(w) = c.wind_mph.filter(|w| *w >= 1.0) {
        parts.push(format!("wind {} mph", w.round() as i64));
    }
    out.push_str(&parts.join("  ·  "));
    let source = match age {
        Some(a) => format!("{station} · {a}"),
        None => station.to_string(),
    };
    out.push_str(&format!("   <span alpha='60%' size='small'>{}</span>", escape(&source)));
    out
}

/// What the alert half of the band says.
#[derive(Debug, Clone, PartialEq)]
pub struct AlertBadge {
    pub text: String,
    /// `None` when there is nothing active.
    pub severity: Option<Severity>,
}

fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{}…", cut.trim_end())
    }
}

/// The worst active alert (first of equals) with a count of the others; "No active alerts" when there are none.
pub fn alert_summary(alerts: &[(Severity, String)]) -> AlertBadge {
    let Some(worst) = alerts.iter().fold(None::<&(Severity, String)>, |best, a| match best {
        Some(b) if b.0 >= a.0 => Some(b),
        _ => Some(a),
    }) else {
        return AlertBadge { text: "No active alerts".into(), severity: None };
    };
    let text = if alerts.len() == 1 { shorten(&worst.1, 70) } else { format!("{} alerts  ·  {}", alerts.len(), shorten(&worst.1, 60)) };
    AlertBadge { text, severity: Some(worst.0) }
}

/// The alert half as markup: a calm green dot when clear, otherwise a coloured, bold line (red for severe and
/// extreme, orange for moderate, amber for minor).
pub fn alert_markup(b: &AlertBadge) -> String {
    match b.severity {
        None => format!("<span foreground='#73d98c'>●</span> <span alpha='70%'>{}</span>", escape(&b.text)),
        Some(s) => {
            let colour = match s {
                Severity::Extreme | Severity::Severe => "#ff6b6b",
                Severity::Moderate => "#f5a04a",
                Severity::Minor | Severity::Unknown => "#e8c860",
            };
            format!("<span foreground='{colour}' weight='bold'>▲ {}</span>", escape(&b.text))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cond(temp: Option<f64>, wind: Option<f64>, summary: &str) -> Conditions {
        Conditions { station: "KBUF".into(), timestamp: String::new(), summary: summary.into(), temp_f: temp, wind_mph: wind, wind_from_deg: None, visibility_miles: None }
    }

    #[test]
    fn the_temperature_leads_large_and_the_rest_follows() {
        let m = weather_markup(&cond(Some(47.6), Some(8.2), "Partly Cloudy"), "KBUF", Some("21 min ago"));
        assert!(m.starts_with("<span size='xx-large' weight='bold'>48°F</span>"), "{m}");
        assert!(m.contains("Partly Cloudy  ·  wind 8 mph"), "{m}");
        assert!(m.contains("KBUF · 21 min ago"), "{m}");
    }

    #[test]
    fn missing_readings_are_left_out_and_text_is_escaped() {
        let m = weather_markup(&cond(None, Some(0.4), "Rain & <fog>"), "KBUF", None);
        assert!(!m.contains("°F") && !m.contains("wind"), "{m}");
        assert!(m.contains("Rain &amp; &lt;fog&gt;"), "{m}");
        assert!(m.contains(">KBUF<"), "{m}");
    }

    #[test]
    fn no_alerts_is_calm_and_one_alert_names_itself() {
        let none = alert_summary(&[]);
        assert_eq!((none.text.as_str(), none.severity), ("No active alerts", None));
        assert!(alert_markup(&none).contains("#73d98c"));
        let one = alert_summary(&[(Severity::Moderate, "SMALL CRAFT ADVISORY: Ripley to Dunkirk".into())]);
        assert_eq!(one.text, "SMALL CRAFT ADVISORY: Ripley to Dunkirk");
        assert!(alert_markup(&one).contains("#f5a04a"));
    }

    #[test]
    fn several_alerts_show_the_count_and_the_worst_one() {
        let b = alert_summary(&[(Severity::Minor, "WIND ADVISORY".into()), (Severity::Severe, "LAKE EFFECT SNOW WARNING".into()), (Severity::Moderate, "OTHER".into())]);
        assert_eq!(b.severity, Some(Severity::Severe));
        assert!(b.text.starts_with("3 alerts  ·  LAKE EFFECT SNOW WARNING"), "{}", b.text);
        assert!(alert_markup(&b).contains("#ff6b6b"));
    }

    #[test]
    fn a_long_alert_is_shortened_and_markup_characters_are_escaped() {
        let long = format!("{} & <more>", "X".repeat(100));
        let b = alert_summary(&[(Severity::Severe, long)]);
        assert!(b.text.ends_with('…') && b.text.chars().count() <= 70, "{}", b.text);
        assert!(!alert_markup(&AlertBadge { text: "a < b".into(), severity: Some(Severity::Minor) }).contains("a < b"));
    }
}
