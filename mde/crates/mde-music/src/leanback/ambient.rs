//! Ambient mode (W1049): when nothing is playing and the remote has been quiet, the screen shows a calm scene chosen by the weather
//! and the time of day, with a large clock and a one-line weather summary, instead of a blank or a fanart screensaver. Any key wakes it.
//! These are the pure choices; the drawing is in `view.rs`.

use stage::{SceneId, Sky};

/// The scene that suits the sky: stars on a clear night, falling particles in precipitation, slow aurora in fog, waves under cloud,
/// the soft weather wash on a clear day.
pub fn scene_for(sky: Sky, night: bool) -> SceneId {
    match (sky, night) {
        (Sky::Rain | Sky::Snow | Sky::Storm, _) => SceneId::Particles,
        (Sky::Fog, _) => SceneId::Aurora,
        (Sky::Clear, true) => SceneId::Starfield,
        (Sky::Clear, false) => SceneId::Wash,
        (Sky::Cloudy, true) => SceneId::Aurora,
        (Sky::Cloudy, false) => SceneId::Waves,
    }
}

/// "5:07 PM": twelve-hour, no leading zero on the hour.
pub fn clock_text(hour: u32, minute: u32) -> String {
    let h12 = match hour % 12 {
        0 => 12,
        h => h,
    };
    format!("{h12}:{minute:02} {}", if hour % 24 < 12 { "AM" } else { "PM" })
}

pub fn sky_word(sky: Sky) -> &'static str {
    match sky {
        Sky::Clear => "clear",
        Sky::Cloudy => "cloudy",
        Sky::Rain => "rain",
        Sky::Snow => "snow",
        Sky::Storm => "storms",
        Sky::Fog => "fog",
    }
}

/// "41\u{b0}F and cloudy in Buffalo", or just "Cloudy in Buffalo" without a temperature.
pub fn weather_line(sky: Sky, temp_f: Option<f64>) -> String {
    match temp_f {
        Some(t) => format!("{t:.0}\u{b0}F and {} in Buffalo", sky_word(sky)),
        None => {
            let w = sky_word(sky);
            format!("{}{} in Buffalo", w[..1].to_uppercase(), &w[1..])
        }
    }
}

/// The Home screen's first line (W1003): what is playing, so Home starts with Now Playing ahead of the shelves; `None` when nothing is.
pub fn home_now_line(title: &str, artist: &str, playing: bool, format: Option<&str>) -> Option<String> {
    if title.trim().is_empty() {
        return None;
    }
    let state = if playing { "Now playing" } else { "Paused" };
    let by = if artist.trim().is_empty() { String::new() } else { format!(" \u{2014} {artist}") };
    let fmt = format.map(|f| format!(" \u{b7} {f}")).unwrap_or_default();
    Some(format!("{state}: {title}{by}{fmt}  (yellow key: open)"))
}

/// Between 8 pm and 6 am counts as night (the same rule the stage uses).
pub fn is_night(hour: u32) -> bool {
    !(6..20).contains(&hour)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scene_follows_the_sky_and_the_time_of_day() {
        assert_eq!(scene_for(Sky::Clear, true), SceneId::Starfield);
        assert_eq!(scene_for(Sky::Clear, false), SceneId::Wash);
        assert_eq!(scene_for(Sky::Snow, true), SceneId::Particles);
        assert_eq!(scene_for(Sky::Rain, false), SceneId::Particles);
        assert_eq!(scene_for(Sky::Fog, false), SceneId::Aurora);
        assert_eq!(scene_for(Sky::Cloudy, false), SceneId::Waves);
        // Every combination has a scene.
        for sky in [Sky::Clear, Sky::Cloudy, Sky::Rain, Sky::Snow, Sky::Storm, Sky::Fog] {
            for night in [false, true] {
                assert!(SceneId::ALL.contains(&scene_for(sky, night)));
            }
        }
    }

    #[test]
    fn the_clock_reads_in_twelve_hours_with_am_and_pm() {
        assert_eq!(clock_text(0, 5), "12:05 AM");
        assert_eq!(clock_text(9, 30), "9:30 AM");
        assert_eq!(clock_text(12, 0), "12:00 PM");
        assert_eq!(clock_text(17, 7), "5:07 PM");
        assert_eq!(clock_text(23, 59), "11:59 PM");
    }

    #[test]
    fn the_weather_line_says_the_temperature_and_sky_or_just_the_sky() {
        assert_eq!(weather_line(Sky::Cloudy, Some(41.4)), "41\u{b0}F and cloudy in Buffalo");
        assert_eq!(weather_line(Sky::Snow, None), "Snow in Buffalo");
        assert_eq!(weather_line(Sky::Storm, Some(-3.0)), "-3\u{b0}F and storms in Buffalo");
        assert!(is_night(21) && is_night(3) && !is_night(12) && is_night(6) == false);
    }

    #[test]
    fn home_starts_with_what_is_playing_or_nothing() {
        assert_eq!(home_now_line("", "x", true, None), None);
        assert_eq!(home_now_line("Song", "Band", true, Some("FLAC")).as_deref(), Some("Now playing: Song \u{2014} Band \u{b7} FLAC  (yellow key: open)"));
        assert!(home_now_line("Song", "", false, None).unwrap().starts_with("Paused: Song  "));
    }
}
