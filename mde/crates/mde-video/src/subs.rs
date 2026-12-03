//! W750/W756: choose default audio and subtitle tracks from the user's preferences.

use crate::model::{AudioTrack, SubTrack};
use crate::settings::SubtitleMode;

/// Normalise ISO-639-1/2 (and common bibliographic variants) to one comparable key.
pub fn lang_key(l: &str) -> String {
    let l = l.trim().to_lowercase();
    let k = match l.as_str() {
        "en" | "eng" => "eng",
        "fr" | "fra" | "fre" => "fra",
        "de" | "deu" | "ger" => "deu",
        "es" | "spa" => "spa",
        "it" | "ita" => "ita",
        "ja" | "jpn" => "jpn",
        "zh" | "zho" | "chi" => "zho",
        "pt" | "por" => "por",
        "ru" | "rus" => "rus",
        "ko" | "kor" => "kor",
        "nl" | "nld" | "dut" => "nld",
        "sv" | "swe" => "swe",
        other => return other.to_string(),
    };
    k.to_string()
}

pub fn lang_matches(a: Option<&str>, b: &str) -> bool {
    a.is_some_and(|a| !b.is_empty() && lang_key(a) == lang_key(b))
}

/// Pick the audio stream index. Order: audio-description if asked, then preferred language
/// (default-flagged first), then the file's default, then the first track.
pub fn pick_audio(tracks: &[AudioTrack], pref_lang: &str, prefer_description: bool) -> Option<i32> {
    if tracks.is_empty() {
        return None;
    }
    if prefer_description {
        if let Some(t) = tracks.iter().find(|t| t.description && (pref_lang.is_empty() || lang_matches(t.language.as_deref(), pref_lang))) {
            return Some(t.index);
        }
    }
    // Plain tracks beat description tracks unless description was requested.
    let plain = || tracks.iter().filter(|t| !t.description);
    plain()
        .filter(|t| lang_matches(t.language.as_deref(), pref_lang))
        .max_by_key(|t| t.default)
        .or_else(|| plain().find(|t| t.default))
        .or_else(|| plain().next())
        .or_else(|| tracks.first())
        .map(|t| t.index)
}

/// YouTube captions (W1223): turn on the preferred language when any track matches — uploaded beats auto.
pub fn pick_youtube_caption(tracks: &[SubTrack], pref_lang: &str) -> Option<i32> {
    if pref_lang.is_empty() || tracks.is_empty() {
        return None;
    }
    let in_lang = |t: &&SubTrack| lang_matches(t.language.as_deref(), pref_lang);
    tracks
        .iter()
        .filter(in_lang)
        .filter(|t| t.is_text && t.external_url.is_some())
        .max_by_key(|t| (!t.forced, t.default)) // prefer full uploaded over forced/auto-ish
        .or_else(|| tracks.iter().filter(in_lang).find(|t| t.is_text))
        .or_else(|| tracks.iter().filter(in_lang).next())
        .map(|t| t.index)
}

/// Pick a subtitle index, or `None` for off.
/// `audio_lang` is the language of the chosen audio track.
pub fn pick_subtitle(tracks: &[SubTrack], mode: SubtitleMode, pref_lang: &str, audio_lang: Option<&str>) -> Option<i32> {
    let forced_in_audio_lang = || tracks.iter().find(|t| t.forced && audio_lang.map_or(true, |al| lang_matches(t.language.as_deref(), al)));
    match mode {
        SubtitleMode::Off => None,
        SubtitleMode::Forced => forced_in_audio_lang().map(|t| t.index),
        SubtitleMode::Always => {
            // Skip subtitles when the audio is already in the preferred language.
            if audio_lang.is_some_and(|al| lang_matches(Some(al), pref_lang)) {
                return forced_in_audio_lang().map(|t| t.index);
            }
            let in_lang = |t: &&SubTrack| lang_matches(t.language.as_deref(), pref_lang);
            tracks
                .iter()
                .filter(in_lang)
                .filter(|t| !t.forced)
                .max_by_key(|t| (t.is_text, t.default)) // full text subs beat image subs
                .or_else(|| tracks.iter().filter(in_lang).next())
                .map(|t| t.index)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(index: i32, lang: &str, default: bool, desc: bool) -> AudioTrack {
        AudioTrack { index, language: Some(lang.into()), default, description: desc, ..Default::default() }
    }
    fn s(index: i32, lang: &str, forced: bool, text: bool) -> SubTrack {
        SubTrack { index, language: Some(lang.into()), forced, is_text: text, ..Default::default() }
    }

    #[test]
    fn language_aliases_match_and_audio_prefers_language_then_default_then_first() {
        // Merged from `language_aliases_match` and `audio_prefers_language_then_default_then_first`; each runs in its own closure.
        (|| {
        assert!(lang_matches(Some("en"), "eng") && lang_matches(Some("fre"), "fra") && lang_matches(Some("GER"), "de"));
        assert!(!lang_matches(Some("eng"), "fra") && !lang_matches(None, "eng") && !lang_matches(Some("eng"), ""));
    })();
        (|| {
        let t = [a(1, "jpn", true, false), a(2, "eng", false, false), a(3, "eng", true, false)];
        assert_eq!(pick_audio(&t, "eng", false), Some(3), "default-flagged within the language");
        assert_eq!(pick_audio(&t, "fra", false), Some(1), "no match: the file's default");
        assert_eq!(pick_audio(&[a(7, "jpn", false, false)], "fra", false), Some(7));
        assert_eq!(pick_audio(&[], "eng", false), None);
    })();
    }

    #[test]
    fn audio_description_only_when_asked_and_subtitle_modes() {
        // Merged from `audio_description_only_when_asked` and `subtitle_modes`; each runs in its own closure.
        (|| {
        let t = [a(1, "eng", true, false), a(2, "eng", false, true)];
        assert_eq!(pick_audio(&t, "eng", false), Some(1));
        assert_eq!(pick_audio(&t, "eng", true), Some(2));
        assert_eq!(pick_audio(&[a(5, "eng", true, true)], "eng", false), Some(5), "only an AD track exists: use it");
    })();
        (|| {
        let t = [s(10, "eng", false, true), s(11, "eng", true, true), s(12, "fra", false, true), s(13, "eng", false, false)];
        assert_eq!(pick_subtitle(&t, SubtitleMode::Off, "eng", Some("jpn")), None);
        assert_eq!(pick_subtitle(&t, SubtitleMode::Forced, "eng", Some("eng")), Some(11));
        assert_eq!(pick_subtitle(&t, SubtitleMode::Forced, "eng", Some("jpn")), None, "no forced track in Japanese");
        // Always: foreign audio gets full subtitles in the preferred language, text over image.
        assert_eq!(pick_subtitle(&t, SubtitleMode::Always, "eng", Some("jpn")), Some(10));
        // Always, but audio already English: only forced.
        assert_eq!(pick_subtitle(&t, SubtitleMode::Always, "eng", Some("eng")), Some(11));
        assert_eq!(pick_subtitle(&[s(1, "eng", false, true)], SubtitleMode::Always, "eng", Some("eng")), None);
        assert_eq!(pick_subtitle(&[], SubtitleMode::Always, "eng", None), None);
    })();
    }

    #[test]
    fn always_falls_back_to_image_subs_then_to_forced() {
        let only_image = [s(1, "eng", false, false)];
        assert_eq!(pick_subtitle(&only_image, SubtitleMode::Always, "eng", Some("jpn")), Some(1));
        let only_forced = [s(2, "eng", true, true)];
        assert_eq!(pick_subtitle(&only_forced, SubtitleMode::Always, "eng", Some("jpn")), Some(2));
    }

    #[test]
    fn youtube_captions_prefer_uploaded_in_owner_language() {
        let mut uploaded = s(1, "eng", false, true);
        uploaded.default = true;
        uploaded.external_url = Some("https://example/en.vtt".into());
        let mut auto = s(2, "eng", false, true);
        auto.external_url = Some("https://example/en.a.vtt".into());
        let fra = SubTrack { index: 3, language: Some("fra".into()), is_text: true, external_url: Some("https://example/fr.vtt".into()), ..Default::default() };
        assert_eq!(pick_youtube_caption(&[auto.clone(), uploaded.clone(), fra], "eng"), Some(1));
        assert_eq!(pick_youtube_caption(&[auto.clone()], "eng"), Some(2));
        assert_eq!(pick_youtube_caption(&[auto], "deu"), None);
        assert_eq!(pick_youtube_caption(&[], "eng"), None);
    }
}
