//! Audio and subtitle defaults (W1164): the viewer says once which language they listen in and when they want
//! subtitles, and every film and episode follows it. Pure choice logic over the track lists a file offers.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubMode {
    #[default]
    Off,
    /// Only when the chosen audio is not in the preferred language (foreign-language films).
    Foreign,
    Always,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Defaults {
    /// ISO 639-2/B or -1 code, lowercase (`eng`, `en`). Compared by its first two letters, so `eng` matches `en`.
    pub audio_lang: String,
    pub sub_lang: String,
    pub sub_mode: SubMode,
}

impl Default for Defaults {
    fn default() -> Self {
        Defaults { audio_lang: "en".into(), sub_lang: "en".into(), sub_mode: SubMode::Foreign }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub index: u32,
    pub lang: String,
    /// The file marks it as the default track.
    pub default: bool,
    /// A commentary or description track, never picked automatically.
    pub commentary: bool,
    /// Forced subtitles (only foreign dialogue), used when the viewer wants subtitles only when needed.
    pub forced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub audio: Option<u32>,
    pub subtitle: Option<u32>,
}

fn same_lang(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
    !a.is_empty() && a.get(..2) == b.get(..2)
}

/// Pick the tracks to start with.
pub fn choose(d: &Defaults, audio: &[Track], subs: &[Track]) -> Choice {
    let usable = |t: &&Track| !t.commentary;
    let audio_pick = audio
        .iter()
        .filter(usable)
        .find(|t| same_lang(&t.lang, &d.audio_lang))
        .or_else(|| audio.iter().filter(usable).find(|t| t.default))
        .or_else(|| audio.iter().find(usable))
        .or_else(|| audio.first());
    let audio_is_preferred = audio_pick.is_some_and(|t| same_lang(&t.lang, &d.audio_lang));

    let want_subs = match d.sub_mode {
        SubMode::Off => false,
        SubMode::Always => true,
        SubMode::Foreign => !audio_is_preferred,
    };
    let sub_pick = if want_subs {
        let in_lang = |t: &&Track| same_lang(&t.lang, &d.sub_lang);
        // Full subtitles first; forced-only ones are a fallback when nothing else matches.
        subs.iter().filter(in_lang).find(|t| !t.forced).or_else(|| subs.iter().find(in_lang))
    } else if d.sub_mode == SubMode::Foreign {
        // The audio is already the preferred language: still show forced subtitles (foreign phrases).
        subs.iter().find(|t| t.forced && same_lang(&t.lang, &d.sub_lang))
    } else {
        None
    };
    Choice { audio: audio_pick.map(|t| t.index), subtitle: sub_pick.map(|t| t.index) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(index: u32, lang: &str) -> Track {
        Track { index, lang: lang.into(), default: false, commentary: false, forced: false }
    }

    #[test]
    fn the_preferred_language_wins_over_the_files_default_and_codes_compare_by_two_letters() {
        let mut ja = a(0, "jpn");
        ja.default = true;
        let en = a(1, "eng");
        let c = choose(&Defaults::default(), &[ja, en], &[]);
        assert_eq!(c.audio, Some(1), "English chosen although Japanese is the file's default");
    }

    #[test]
    fn commentary_tracks_are_never_picked_automatically() {
        let mut com = a(0, "eng");
        com.commentary = true;
        let main = a(1, "eng");
        assert_eq!(choose(&Defaults::default(), &[com.clone(), main], &[]).audio, Some(1));
        assert_eq!(choose(&Defaults::default(), &[com], &[]).audio, Some(0), "only a commentary exists: better than silence");
    }

    #[test]
    fn with_no_match_it_falls_back_to_the_files_default_then_the_first() {
        let mut fr = a(0, "fra");
        let de = a(1, "deu");
        assert_eq!(choose(&Defaults::default(), &[fr.clone(), de.clone()], &[]).audio, Some(0));
        fr.default = false;
        let mut de2 = de;
        de2.default = true;
        assert_eq!(choose(&Defaults::default(), &[fr, de2], &[]).audio, Some(1));
        assert_eq!(choose(&Defaults::default(), &[], &[]), Choice { audio: None, subtitle: None });
    }

    #[test]
    fn foreign_mode_turns_subtitles_on_only_when_the_audio_is_not_the_preferred_language() {
        let subs = [a(10, "eng")];
        let foreign = choose(&Defaults::default(), &[a(0, "jpn")], &subs);
        assert_eq!(foreign.subtitle, Some(10));
        let english = choose(&Defaults::default(), &[a(0, "eng")], &subs);
        assert_eq!(english.subtitle, None);
    }

    #[test]
    fn always_and_off_do_what_they_say_and_forced_subs_help_in_foreign_mode() {
        let subs = [a(10, "eng")];
        let always = Defaults { sub_mode: SubMode::Always, ..Defaults::default() };
        assert_eq!(choose(&always, &[a(0, "eng")], &subs).subtitle, Some(10));
        let off = Defaults { sub_mode: SubMode::Off, ..Defaults::default() };
        assert_eq!(choose(&off, &[a(0, "jpn")], &subs).subtitle, None);
        let mut forced = a(11, "eng");
        forced.forced = true;
        let c = choose(&Defaults::default(), &[a(0, "eng")], &[forced.clone()]);
        assert_eq!(c.subtitle, Some(11), "English audio with forced English subtitles for foreign phrases");
        // Full subtitles beat forced ones when both exist and subtitles are wanted.
        let both = choose(&always, &[a(0, "eng")], &[forced, a(12, "eng")]);
        assert_eq!(both.subtitle, Some(12));
    }
}
