//! Mood and tempo of the music. Tags come first (what the library already says about the genre), analysis second
//! (tempo, energy, brightness measured from the audio), a neutral default last (Q26). Moods follow Q71.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mood {
    /// Calm, ambient, classical.
    Calm,
    /// Upbeat, dance, pop.
    Upbeat,
    /// Jazz, acoustic, vocal.
    Warm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tempo {
    Slow,
    Medium,
    Fast,
}

/// Where a mood came from, so the app can say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    Tags,
    Analysis,
    Default,
}

pub fn tempo_of(bpm: Option<f32>) -> Tempo {
    match bpm {
        Some(b) if b < 90.0 => Tempo::Slow,
        Some(b) if b >= 125.0 => Tempo::Fast,
        _ => Tempo::Medium,
    }
}

/// The mood a list of genre tags suggests, if any tag is recognised.
pub fn from_tags<S: AsRef<str>>(tags: &[S]) -> Option<Mood> {
    const CALM: [&str; 9] = ["classical", "ambient", "chill", "new age", "soundtrack", "piano", "meditation", "drone", "lounge"];
    const UPBEAT: [&str; 10] = ["dance", "pop", "disco", "electronic", "house", "techno", "edm", "funk", "hip hop", "rock"];
    const WARM: [&str; 9] = ["jazz", "acoustic", "vocal", "folk", "blues", "soul", "singer", "country", "bossa"];
    for t in tags {
        let t = t.as_ref().to_ascii_lowercase();
        if CALM.iter().any(|k| t.contains(k)) {
            return Some(Mood::Calm);
        }
        if WARM.iter().any(|k| t.contains(k)) {
            return Some(Mood::Warm);
        }
        if UPBEAT.iter().any(|k| t.contains(k)) {
            return Some(Mood::Upbeat);
        }
    }
    None
}

/// The mood the audio itself suggests: slow and quiet is calm, fast and loud is upbeat, bright and mid-tempo is warm.
/// `energy` and `brightness` are 0.0-1.0.
pub fn from_analysis(bpm: Option<f32>, energy: f32, brightness: f32) -> Mood {
    match (tempo_of(bpm), energy) {
        (Tempo::Slow, e) if e < 0.45 => Mood::Calm,
        (Tempo::Fast, e) if e >= 0.45 => Mood::Upbeat,
        (_, e) if e >= 0.7 => Mood::Upbeat,
        (_, e) if e < 0.25 => Mood::Calm,
        _ if brightness >= 0.5 => Mood::Warm,
        (Tempo::Medium, _) => Mood::Warm,
        (Tempo::Slow, _) => Mood::Calm,
        (Tempo::Fast, _) => Mood::Upbeat,
    }
}

/// Tags first, then analysis (when there is any), then a neutral default.
pub fn decide<S: AsRef<str>>(tags: &[S], bpm: Option<f32>, energy: Option<f32>, brightness: Option<f32>) -> (Mood, Basis) {
    if let Some(m) = from_tags(tags) {
        return (m, Basis::Tags);
    }
    match energy {
        Some(e) => (from_analysis(bpm, e, brightness.unwrap_or(0.5)), Basis::Analysis),
        None => (Mood::Warm, Basis::Default),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_bands_follow_the_bpm_and_unknown_is_medium() {
        assert_eq!((tempo_of(Some(60.0)), tempo_of(Some(89.9)), tempo_of(Some(90.0)), tempo_of(Some(124.9)), tempo_of(Some(125.0)), tempo_of(None)), (Tempo::Slow, Tempo::Slow, Tempo::Medium, Tempo::Medium, Tempo::Fast, Tempo::Medium));
    }

    #[test]
    fn tags_decide_first_by_the_first_recognised_genre_case_blind_and_unknown_tags_say_nothing() {
        assert_eq!(from_tags(&["Classical"]), Some(Mood::Calm));
        assert_eq!(from_tags(&["Smooth Jazz"]), Some(Mood::Warm));
        assert_eq!(from_tags(&["Dance Pop"]), Some(Mood::Upbeat));
        assert_eq!(from_tags(&["Polka", "Ambient Techno"]), Some(Mood::Calm), "calm and warm outrank upbeat inside one tag");
        assert_eq!(from_tags(&["Polka"]), None);
        assert_eq!(from_tags::<&str>(&[]), None);
    }

    #[test]
    fn analysis_reads_slow_and_quiet_as_calm_fast_and_loud_as_upbeat_and_the_middle_as_warm() {
        assert_eq!(from_analysis(Some(70.0), 0.2, 0.3), Mood::Calm);
        assert_eq!(from_analysis(Some(140.0), 0.8, 0.5), Mood::Upbeat);
        assert_eq!(from_analysis(Some(110.0), 0.5, 0.6), Mood::Warm);
        assert_eq!(from_analysis(None, 0.9, 0.2), Mood::Upbeat, "very loud is upbeat even with no tempo");
        assert_eq!(from_analysis(None, 0.1, 0.9), Mood::Calm, "very quiet is calm");
    }

    #[test]
    fn tags_beat_analysis_and_with_neither_the_default_is_warm() {
        assert_eq!(decide(&["classical"], Some(150.0), Some(0.9), None), (Mood::Calm, Basis::Tags));
        assert_eq!(decide::<&str>(&[], Some(150.0), Some(0.9), Some(0.5)), (Mood::Upbeat, Basis::Analysis));
        assert_eq!(decide::<&str>(&[], None, None, None), (Mood::Warm, Basis::Default));
    }
}
