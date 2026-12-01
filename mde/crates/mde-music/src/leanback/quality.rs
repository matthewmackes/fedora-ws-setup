//! Quality badges for tracks (W1029): the format and the resolution the server reports, so a FLAC at 96 kHz and an MP3 at
//! 128 kbps do not look alike in a list. Only what is known is shown; nothing is inferred (a lossless file with no
//! sample rate reported is just "FLAC").

use crate::model::Track;

fn lossless(format: &str) -> bool {
    matches!(format, "flac" | "alac" | "wav" | "wave" | "aiff" | "aif" | "ape" | "wv" | "dsf" | "dff" | "pcm")
}

/// "FLAC 96 kHz", "FLAC", "MP3 320", "OPUS", or `None` when the format is not reported.
pub fn badge(t: &Track) -> Option<String> {
    let raw = t.format.as_deref().or(t.content_type.as_deref())?;
    let fmt = raw.trim().trim_start_matches("audio/").trim_start_matches("x-").to_ascii_lowercase();
    if fmt.is_empty() {
        return None;
    }
    let name = match fmt.as_str() {
        "mpeg" => "MP3".to_string(),
        "mp4" | "m4a" | "aac" => "AAC".to_string(),
        other => other.to_ascii_uppercase(),
    };
    let extra = if lossless(&fmt) {
        t.sample_rate.filter(|r| *r >= 8_000).map(|r| if r % 1000 == 0 { format!(" {} kHz", r / 1000) } else { format!(" {:.1} kHz", r as f64 / 1000.0) })
    } else {
        t.bit_rate.filter(|b| *b > 0).map(|b| format!(" {b}"))
    };
    Some(format!("{name}{}", extra.unwrap_or_default()))
}

/// The format badges for a track (shared look, see `::leanback::brand`): the format (FLAC, MP3, AAC, DSD...) and, when the
/// sample rate says it is above CD quality, a Hi-Res mark. Empty when the server does not report a format.
pub fn brands(t: &Track) -> Vec<::leanback::brand::Brand> {
    use ::leanback::brand::{brand_for, Brand, Family};
    let mut out: Vec<Brand> = t.format.as_deref().into_iter().chain(t.content_type.as_deref()).filter_map(brand_for).take(1).collect();
    if hi_res(t) && out.first().is_some_and(|b| matches!(b.family, Family::Lossless | Family::HiRes)) {
        out.push(Brand { label: "Hi-Res", family: Family::HiRes });
    }
    out
}

/// The numbers that go with the badge: "96 kHz" for lossless, "320 kbps" for lossy; `None` when the server reports neither.
pub fn detail(t: &Track) -> Option<String> {
    let fmt = t.format.as_deref().or(t.content_type.as_deref())?.trim().trim_start_matches("audio/").trim_start_matches("x-").to_ascii_lowercase();
    if lossless(&fmt) {
        t.sample_rate.filter(|r| *r >= 8_000).map(|r| if r % 1000 == 0 { format!("{} kHz", r / 1000) } else { format!("{:.1} kHz", r as f64 / 1000.0) })
    } else {
        t.bit_rate.filter(|b| *b > 0).map(|b| format!("{b} kbps"))
    }
}

/// Tracks at more than CD quality (44.1 kHz): the "hi-res" marker, only when the sample rate is known.
pub fn hi_res(t: &Track) -> bool {
    t.sample_rate.is_some_and(|r| r > 48_000)
}

/// The lines of the credits card (W1014): only what the server reported, in a fixed order; nothing is invented.
pub fn credits(t: &Track) -> Vec<(&'static str, String)> {
    let mut v: Vec<(&'static str, String)> = vec![("Artist", t.artist.clone()), ("Album", t.album.clone())];
    if let Some(c) = &t.composer {
        v.push(("Composer", c.clone()));
    }
    if let Some(y) = t.year {
        v.push(("Year", y.to_string()));
    }
    if let Some(g) = &t.genre {
        v.push(("Genre", g.clone()));
    }
    if let Some(n) = t.track_num {
        v.push(("Track", n.to_string()));
    }
    if let Some(b) = badge(t) {
        v.push(("Format", b));
    }
    v.retain(|(_, s)| !s.trim().is_empty());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(format: Option<&str>, rate: Option<u32>, kbps: Option<u32>) -> Track {
        Track { format: format.map(String::from), sample_rate: rate, bit_rate: kbps, ..Default::default() }
    }

    #[test]
    fn lossless_shows_its_sample_rate_lossy_its_bit_rate_and_unknown_shows_nothing() {
        assert_eq!(badge(&t(Some("flac"), Some(96_000), Some(3239))).as_deref(), Some("FLAC 96 kHz"));
        assert_eq!(badge(&t(Some("flac"), Some(44_100), None)).as_deref(), Some("FLAC 44.1 kHz"));
        assert_eq!(badge(&t(Some("flac"), None, Some(900))).as_deref(), Some("FLAC"), "no sample rate reported: no number is invented");
        assert_eq!(badge(&t(Some("mp3"), Some(44_100), Some(320))).as_deref(), Some("MP3 320"));
        assert_eq!(badge(&t(Some("opus"), None, None)).as_deref(), Some("OPUS"));
        assert_eq!(badge(&t(None, Some(96_000), None)), None);
        assert_eq!(badge(&t(Some("  "), None, None)), None);
    }

    #[test]
    fn content_types_are_cleaned_and_hi_res_needs_a_known_rate_above_cd() {
        let mut x = t(None, None, Some(256));
        x.content_type = Some("audio/mpeg".into());
        assert_eq!(badge(&x).as_deref(), Some("MP3 256"));
        x.content_type = Some("audio/mp4".into());
        assert_eq!(badge(&x).as_deref(), Some("AAC 256"));
        assert!(hi_res(&t(Some("flac"), Some(96_000), None)) && hi_res(&t(Some("flac"), Some(192_000), None)));
        assert!(!hi_res(&t(Some("flac"), Some(44_100), None)) && !hi_res(&t(Some("flac"), Some(48_000), None)) && !hi_res(&t(Some("flac"), None, None)));
    }

    #[test]
    fn a_track_gets_its_format_badge_and_a_hi_res_mark_only_when_lossless_and_above_cd_and_the_numbers_come_apart() {
        let flac96 = t(Some("flac"), Some(96_000), None);
        let labels = |t: &Track| brands(t).iter().map(|b| b.label).collect::<Vec<_>>();
        assert_eq!(labels(&flac96), ["FLAC", "Hi-Res"]);
        assert_eq!(labels(&t(Some("flac"), Some(44_100), None)), ["FLAC"]);
        assert_eq!(labels(&t(Some("mp3"), Some(96_000), Some(320))), ["MP3"], "lossy is never marked hi-res");
        assert_eq!(labels(&t(Some("dsf"), None, None)), ["DSD"]);
        assert_eq!(labels(&Track { content_type: Some("audio/mp4a-latm".into()), ..Default::default() }), ["AAC"]);
        assert!(brands(&t(None, Some(96_000), None)).is_empty(), "no format reported: no badge");
        assert_eq!(detail(&flac96).as_deref(), Some("96 kHz"));
        assert_eq!(detail(&t(Some("mp3"), None, Some(320))).as_deref(), Some("320 kbps"));
        assert_eq!(detail(&t(Some("flac"), None, Some(900))), None, "no sample rate reported: no number is invented");
    }

    #[test]
    fn credits_list_only_what_the_server_reported_in_a_fixed_order() {
        let bare = Track { artist: "A".into(), album: "B".into(), ..Default::default() };
        assert_eq!(credits(&bare), vec![("Artist", "A".to_string()), ("Album", "B".to_string())]);
        let full = Track { artist: "A".into(), album: "B".into(), composer: Some("C".into()), year: Some(1973), genre: Some("Rock".into()), track_num: Some(3), format: Some("flac".into()), sample_rate: Some(96_000), ..Default::default() };
        let keys: Vec<&str> = credits(&full).iter().map(|c| c.0).collect();
        assert_eq!(keys, ["Artist", "Album", "Composer", "Year", "Genre", "Track", "Format"]);
        assert_eq!(credits(&full)[3].1, "1973");
        assert_eq!(credits(&Track::default()).len(), 0, "empty fields are dropped");
    }
}
