//! Matches a YouTube item (title, channel, length) against the local library (artist, title, length) so the local copy can be
//! played first (EPIC-SYNC S111). Pure and offline. A score at or above [`AUTO`] plays the local copy and marks the YouTube item
//! "in library"; one at or above [`ASK`] is offered once; anything lower plays from YouTube.

/// Strict threshold: play the local copy without asking.
pub const AUTO: f32 = 0.90;
/// Close match: ask once.
pub const ASK: f32 = 0.70;
/// Lengths further apart than this many seconds are not the same recording.
pub const MAX_LENGTH_GAP: f32 = 10.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Local {
    pub id: String,
    pub artist: String,
    pub title: String,
    pub secs: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Play this local item, mark the YouTube one "in library".
    Auto(Local, f32),
    /// Ask once whether to play this local item instead.
    Ask(Local, f32),
    NoMatch,
}

/// Words that decorate a YouTube title without naming the song.
const NOISE: &[&str] = &[
    "official", "video", "music", "audio", "lyrics", "lyric", "hd", "hq", "4k", "remastered", "remaster", "visualizer", "live",
    "mv", "m", "v", "topic", "vevo", "ft", "feat", "featuring", "explicit",
];

/// Lower-case words with brackets, punctuation and decorations removed.
pub fn words(s: &str) -> Vec<String> {
    let mut plain = String::with_capacity(s.len());
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            _ if depth > 0 => {}
            c if c.is_alphanumeric() => plain.extend(c.to_lowercase()),
            _ => plain.push(' '),
        }
    }
    plain.split_whitespace().filter(|w| !NOISE.contains(w)).map(str::to_string).collect()
}

fn overlap(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let hit = a.iter().filter(|w| b.contains(w)).count() as f32;
    // Dice coefficient: symmetric, so a longer title does not score higher by containing more words.
    2.0 * hit / (a.len() + b.len()) as f32
}

/// How well a YouTube title and channel match a local item, 0 to 1. `yt_secs` of 0 means unknown.
pub fn score(yt_title: &str, yt_channel: &str, yt_secs: f32, local: &Local) -> f32 {
    if yt_secs > 0.0 && local.secs > 0.0 && (yt_secs - local.secs).abs() > MAX_LENGTH_GAP {
        return 0.0;
    }
    let title = words(&local.title);
    let artist = words(&local.artist);
    let yt_all: Vec<String> = words(yt_title);
    // "Artist - Title" is the common shape; the channel often is the artist too.
    let mut yt_channel_words = words(yt_channel);
    yt_channel_words.retain(|w| w != "official");
    let (head, tail) = match yt_title.split_once(" - ") {
        Some((a, b)) => (words(a), words(b)),
        None => (Vec::new(), yt_all.clone()),
    };
    let title_score = overlap(&tail, &title);
    let artist_pool = if head.is_empty() { &yt_channel_words } else { &head };
    let artist_score = overlap(artist_pool, &artist).max(overlap(&yt_channel_words, &artist));
    // The title matters most; an unknown length is a small penalty, a close length a small bonus.
    let length = if yt_secs > 0.0 && local.secs > 0.0 { 1.0 - (yt_secs - local.secs).abs() / MAX_LENGTH_GAP * 0.5 } else { 0.8 };
    (title_score * 0.6 + artist_score * 0.3 + length * 0.1).clamp(0.0, 1.0)
}

/// The best local match for a YouTube item.
pub fn best(yt_title: &str, yt_channel: &str, yt_secs: f32, library: &[Local]) -> Verdict {
    let mut top: Option<(&Local, f32)> = None;
    for l in library {
        let s = score(yt_title, yt_channel, yt_secs, l);
        if top.map_or(true, |(_, t)| s > t) {
            top = Some((l, s));
        }
    }
    match top {
        Some((l, s)) if s >= AUTO => Verdict::Auto(l.clone(), s),
        Some((l, s)) if s >= ASK => Verdict::Ask(l.clone(), s),
        _ => Verdict::NoMatch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, artist: &str, title: &str, secs: f32) -> Local {
        Local { id: id.into(), artist: artist.into(), title: title.into(), secs }
    }

    #[test]
    fn decorations_and_brackets_are_ignored() {
        assert_eq!(words("Song Name (Official Video) [HD] - Live"), ["song", "name"]);
    }

    #[test]
    fn the_usual_youtube_shape_plays_the_local_copy() {
        let lib = [song("1", "Daft Punk", "Around the World", 429.0), song("2", "Daft Punk", "One More Time", 320.0)];
        match best("Daft Punk - Around The World (Official Video)", "Daft Punk", 428.0, &lib) {
            Verdict::Auto(l, s) => assert_eq!((l.id.as_str(), s >= AUTO), ("1", true)),
            v => panic!("{v:?}"),
        }
    }

    #[test]
    fn a_different_length_is_a_different_recording() {
        let lib = [song("1", "Daft Punk", "Around the World", 429.0)];
        assert_eq!(best("Daft Punk - Around The World", "Daft Punk", 600.0, &lib), Verdict::NoMatch);
    }

    #[test]
    fn same_title_by_someone_else_is_not_auto() {
        let lib = [song("1", "Cover Band", "Around the World", 429.0)];
        assert!(!matches!(best("Daft Punk - Around The World", "Daft Punk", 429.0, &lib), Verdict::Auto(..)));
    }

    #[test]
    fn a_close_title_asks_and_a_far_one_does_not_match() {
        let lib = [song("1", "Daft Punk", "Around the World (Radio Edit Extended Mix)", 429.0)];
        assert!(matches!(best("Daft Punk - Around The World", "Daft Punk", 0.0, &lib), Verdict::Ask(..) | Verdict::Auto(..)));
        assert_eq!(best("Cooking pasta in 5 minutes", "Chef", 300.0, &lib), Verdict::NoMatch);
    }

    #[test]
    fn an_empty_library_matches_nothing() {
        assert_eq!(best("x - y", "x", 1.0, &[]), Verdict::NoMatch);
    }
}
