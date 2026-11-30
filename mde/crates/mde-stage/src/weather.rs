//! The weather as a tint (Q29, Q30): the sky decides the palette, the time of day darkens it, the temperature shifts its
//! colour temperature. Music leads; this only colours what the scene draws.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sky {
    Clear,
    Cloudy,
    Rain,
    Snow,
    Storm,
    Fog,
}

impl Sky {
    /// From the NWS-style summary text ("Heavy Snow", "Thunderstorm", "Mostly Cloudy"). Unknown text is `Cloudy`.
    pub fn from_summary(summary: &str) -> Sky {
        let s = summary.to_ascii_lowercase();
        if s.contains("thunder") || s.contains("storm") {
            Sky::Storm
        } else if s.contains("snow") || s.contains("flurr") || s.contains("sleet") || s.contains("blizzard") {
            Sky::Snow
        } else if s.contains("rain") || s.contains("shower") || s.contains("drizzle") {
            Sky::Rain
        } else if s.contains("fog") || s.contains("mist") || s.contains("haze") {
            Sky::Fog
        } else if s.contains("clear") || s.contains("sunny") || s.contains("fair") {
            Sky::Clear
        } else {
            Sky::Cloudy
        }
    }
}

pub type Rgb = [f32; 3];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub top: Rgb,
    pub bottom: Rgb,
    pub accent: Rgb,
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn scale(c: Rgb, k: f32) -> Rgb {
    [c[0] * k, c[1] * k, c[2] * k]
}

/// The palette for a sky, darkened at night and warmed or cooled by the temperature (°F, when known).
pub fn palette(sky: Sky, night: bool, temp_f: Option<f64>) -> Palette {
    let (top, bottom, accent): (Rgb, Rgb, Rgb) = match sky {
        Sky::Clear => ([0.10, 0.30, 0.55], [0.35, 0.60, 0.80], [0.95, 0.80, 0.35]),
        Sky::Cloudy => ([0.18, 0.22, 0.30], [0.38, 0.42, 0.50], [0.65, 0.72, 0.82]),
        Sky::Rain => ([0.08, 0.14, 0.24], [0.20, 0.30, 0.42], [0.35, 0.65, 0.85]),
        Sky::Snow => ([0.45, 0.52, 0.62], [0.80, 0.85, 0.92], [0.92, 0.96, 1.00]),
        Sky::Storm => ([0.06, 0.06, 0.14], [0.22, 0.16, 0.30], [0.80, 0.70, 1.00]),
        Sky::Fog => ([0.30, 0.33, 0.36], [0.52, 0.54, 0.56], [0.80, 0.82, 0.84]),
    };
    // Colour temperature: below 32 F cools toward blue, above 80 F warms toward orange, by at most 25 %.
    let shift = temp_f.map(|t| ((t - 56.0) / 40.0).clamp(-1.0, 1.0) as f32).unwrap_or(0.0);
    let tint = |c: Rgb| if shift >= 0.0 { mix(c, [1.0, 0.6, 0.3], shift * 0.25) } else { mix(c, [0.4, 0.6, 1.0], -shift * 0.25) };
    let dim = if night { 0.45 } else { 1.0 };
    Palette { top: scale(tint(top), dim), bottom: scale(tint(bottom), dim), accent: tint(accent) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_text_maps_to_a_sky_and_unknown_text_is_cloudy() {
        assert_eq!((Sky::from_summary("Heavy Snow"), Sky::from_summary("Thunderstorms Likely"), Sky::from_summary("Light Rain"), Sky::from_summary("Patchy Fog")), (Sky::Snow, Sky::Storm, Sky::Rain, Sky::Fog));
        assert_eq!((Sky::from_summary("Mostly Clear"), Sky::from_summary("Sunny"), Sky::from_summary("Mostly Cloudy"), Sky::from_summary("???")), (Sky::Clear, Sky::Clear, Sky::Cloudy, Sky::Cloudy));
        assert_eq!(Sky::from_summary("Rain and Snow"), Sky::Snow, "snow outranks rain");
    }

    #[test]
    fn night_darkens_the_sky_but_not_the_accent_and_temperature_shifts_the_colour() {
        let day = palette(Sky::Clear, false, None);
        let night = palette(Sky::Clear, true, None);
        assert!(night.top[2] < day.top[2] && night.bottom[1] < day.bottom[1]);
        assert_eq!(night.accent, day.accent, "the accent stays readable at night");
        let hot = palette(Sky::Clear, false, Some(95.0));
        let cold = palette(Sky::Clear, false, Some(10.0));
        assert!(hot.top[0] > day.top[0] && cold.top[2] > day.top[2], "warm adds red, cold adds blue");
        assert!(palette(Sky::Clear, false, Some(56.0)) == day, "56 F is neutral");
        for sky in [Sky::Clear, Sky::Cloudy, Sky::Rain, Sky::Snow, Sky::Storm, Sky::Fog] {
            let p = palette(sky, false, Some(50.0));
            assert!(p.top.iter().chain(p.bottom.iter()).chain(p.accent.iter()).all(|c| (0.0..=1.0).contains(c)), "{sky:?}");
        }
    }
}
