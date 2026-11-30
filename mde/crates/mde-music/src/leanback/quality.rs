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

/// Tracks at more than CD quality (44.1 kHz): the "hi-res" marker, only when the sample rate is known.
pub fn hi_res(t: &Track) -> bool {
    t.sample_rate.is_some_and(|r| r > 48_000)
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
}
