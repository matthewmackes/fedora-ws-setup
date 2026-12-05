//! Data behind the full-screen Radio station card: what is playing (split from the stream's own "Artist - Title" text), the
//! tracks that played before it on this station (kept on disk, newest first), and a little about the track and artist
//! (artwork, album and year from the iTunes Search API; a short biography from Wikipedia). Every lookup is best-effort: a
//! failed or empty answer leaves the card with what it already has. Nothing here draws; the window paints it.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// How many past tracks are kept per station, and how many stations are remembered.
pub const KEEP_PER_STATION: usize = 30;
pub const KEEP_STATIONS: usize = 200;

/// Split a station's stream title into (artist, title). Streams send `Artist - Title`; some send only a title, a quoted
/// `StreamTitle='...'` form, or the station's own name between songs (that is not a track, so it gives `None`).
pub fn parse_stream_title(raw: &str, station: &str) -> Option<(String, String)> {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix("StreamTitle=") {
        s = rest.trim().trim_end_matches(';').trim_matches('\'').trim_matches('"').trim();
    }
    let norm = |x: &str| x.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    if s.is_empty() || norm(s) == norm(station) {
        return None;
    }
    // Streams often add their own name as a segment ("Classic Vinyl on example.com - Song by Artist"): that is not the song.
    let is_branding = |part: &str| {
        let n = norm(part);
        let st = norm(station);
        let on_site = part.rsplit_once(" on ").is_some_and(|(_, site)| site.contains('.') && !site.contains(' '));
        part.len() <= 60 && ((!st.is_empty() && n.contains(&st) && n.len() <= st.len() + 30) || on_site)
    };
    let parts: Vec<&str> = s.split(" - ").map(str::trim).filter(|p| !p.is_empty()).collect();
    let kept: Vec<&str> = parts.iter().copied().filter(|p| !is_branding(p)).collect();
    match kept.as_slice() {
        [] => None,
        [one] => match one.rsplit_once(" by ") {
            Some((title, artist)) if !title.trim().is_empty() && !artist.trim().is_empty() => Some((artist.trim().to_string(), title.trim().to_string())),
            _ => Some((String::new(), one.to_string())),
        },
        [artist, rest @ ..] => Some((artist.to_string(), rest.join(" - "))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Played {
    pub artist: String,
    pub title: String,
    /// Unix seconds when it started.
    pub at: i64,
}

/// Past tracks per station (keyed by the station's name), newest first.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct History {
    #[serde(skip)]
    path: Option<PathBuf>,
    stations: HashMap<String, Vec<Played>>,
    /// Station names in the order they were last heard, newest first (bounds the file).
    order: Vec<String>,
}

impl History {
    pub fn default_path() -> PathBuf {
        dirs::state_dir().or_else(dirs::data_local_dir).unwrap_or_else(|| PathBuf::from(".")).join("mde").join("radio-history.json")
    }

    /// Read the file at `path` (a missing or damaged file is an empty history); later `save` writes back to it.
    pub fn load(path: &Path) -> Self {
        let mut h: History = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        h.path = Some(path.to_path_buf());
        h
    }

    /// Note that `artist` / `title` started on `station`. False when it is the track already on top (a stream repeats its tag).
    pub fn record(&mut self, station: &str, artist: &str, title: &str, at: i64) -> bool {
        let list = self.stations.entry(station.to_string()).or_default();
        if list.first().is_some_and(|p| p.artist == artist && p.title == title) {
            return false;
        }
        list.insert(0, Played { artist: artist.into(), title: title.into(), at });
        list.truncate(KEEP_PER_STATION);
        self.order.retain(|s| s != station);
        self.order.insert(0, station.to_string());
        while self.order.len() > KEEP_STATIONS {
            if let Some(old) = self.order.pop() {
                self.stations.remove(&old);
            }
        }
        true
    }

    /// The last `n` tracks on `station`, newest first, leaving out the one playing now (`current`).
    pub fn recent(&self, station: &str, current: Option<(&str, &str)>, n: usize) -> Vec<Played> {
        self.stations
            .get(station)
            .map(|l| l.iter().filter(|p| current.is_none_or(|(a, t)| !(p.artist == a && p.title == t))).take(n).cloned().collect())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string(self) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }
}

/// What the lookups found about a track and its artist.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackInfo {
    pub art_url: Option<String>,
    pub album: String,
    pub year: String,
    pub genre: String,
    pub bio: String,
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// The 100-pixel artwork the iTunes API returns, asked for at 600 pixels instead.
pub fn bigger_art(url: &str) -> String {
    url.replace("100x100bb", "600x600bb").replace("100x100", "600x600")
}

/// The best iTunes result for the artist and title: the first whose artist matches (a loose match on letters only).
pub fn parse_itunes(json: &serde_json::Value, artist: &str) -> Option<TrackInfo> {
    let want = norm(artist);
    json.get("results")?.as_array()?.iter().find_map(|r| {
        let found = norm(r.get("artistName")?.as_str()?);
        if !want.is_empty() && !(found.contains(&want) || want.contains(&found)) {
            return None;
        }
        let text = |k: &str| r.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        Some(TrackInfo {
            art_url: r.get("artworkUrl100").and_then(|v| v.as_str()).map(bigger_art),
            album: text("collectionName"),
            year: text("releaseDate").chars().take(4).collect(),
            genre: text("primaryGenreName"),
            bio: String::new(),
        })
    })
}

/// Stems that mark a page as being about a musician or group (matched inside words: "trumpet" covers "trumpeter").
const MUSIC_STEMS: [&str; 24] = [
    "music", "singer", "vocal", "band", "compos", "rapper", "duo", "dj ", "ensemble", "orchestra", "songwrit", "pianist", "guitar", "trumpet", "saxophon", "drummer",
    "bassist", "violin", "cellist", "conductor", "recording artist", "jazz", "rock group", "hip hop",
];

/// A short biography from a Wikipedia summary, only when the page is about a musician (a name like "Prince" can land on
/// something else). Cut at a sentence end near 300 characters.
pub fn parse_wiki(json: &serde_json::Value) -> Option<String> {
    if json.get("type")?.as_str()? != "standard" {
        return None;
    }
    let blurb = format!("{} {} ", json.get("description").and_then(|v| v.as_str()).unwrap_or(""), json.get("extract")?.as_str()?.chars().take(220).collect::<String>()).to_lowercase();
    if !MUSIC_STEMS.iter().any(|w| blurb.contains(w)) {
        return None;
    }
    let extract = json.get("extract")?.as_str()?.trim();
    if extract.len() <= 300 {
        return Some(extract.to_string());
    }
    let cut: String = extract.chars().take(300).collect();
    Some(match cut.rfind(". ") {
        Some(i) if i > 120 => cut[..=i].to_string(),
        _ => format!("{}\u{2026}", cut.trim_end()),
    })
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(6)).user_agent("MDELeanback/2026 (set-top radio card)").build()
}

fn encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// Ask the network about a track. Blocking; call it from a worker thread. Never fails: missing parts stay empty.
pub fn lookup_track(artist: &str, title: &str) -> TrackInfo {
    let http = agent();
    let term = if artist.is_empty() { title.to_string() } else { format!("{artist} {title}") };
    let mut info = http
        .get(&format!("https://itunes.apple.com/search?media=music&entity=song&limit=5&term={}", encode(&term)))
        .call()
        .ok()
        .and_then(|r| r.into_json::<serde_json::Value>().ok())
        .and_then(|j| parse_itunes(&j, artist))
        .unwrap_or_default();
    if !artist.is_empty() {
        let page = artist.trim().replace(' ', "_");
        let url = format!("https://en.wikipedia.org/api/rest_v1/page/summary/{}", url::form_urlencoded::byte_serialize(page.as_bytes()).collect::<String>().replace('+', "%20"));
        if let Some(bio) = http.get(&url).call().ok().and_then(|r| r.into_json::<serde_json::Value>().ok()).and_then(|j| parse_wiki(&j)) {
            info.bio = bio;
        }
    }
    info
}

struct Cache {
    done: HashMap<String, TrackInfo>,
    asked: HashSet<String>,
}

fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Cache { done: HashMap::new(), asked: HashSet::new() }))
}

/// What is known about a track right now, without waiting: the answer when a lookup has finished, else `None` while one runs
/// in the background (it is started on the first ask). Ask again later.
pub fn info_for(artist: &str, title: &str) -> Option<TrackInfo> {
    let key = format!("{}\u{1f}{}", norm(artist), norm(title));
    {
        let Ok(mut c) = cache().lock() else { return None };
        if let Some(found) = c.done.get(&key) {
            return Some(found.clone());
        }
        if !c.asked.insert(key.clone()) {
            return None;
        }
    }
    let (artist, title) = (artist.to_string(), title.to_string());
    std::thread::spawn(move || {
        let info = lookup_track(&artist, &title);
        if let Ok(mut c) = cache().lock() {
            if c.done.len() > 500 {
                c.done.clear();
            }
            c.done.insert(key, info);
        }
    });
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_stream_title_splits_into_artist_and_title_and_the_station_name_is_not_a_track() {
        assert_eq!(parse_stream_title("Miles Davis - So What", "WBFO"), Some(("Miles Davis".into(), "So What".into())));
        assert_eq!(parse_stream_title("StreamTitle='Nina Simone - Feeling Good';", "x"), Some(("Nina Simone".into(), "Feeling Good".into())));
        assert_eq!(parse_stream_title("Just A Title", "x"), Some((String::new(), "Just A Title".into())));
        assert_eq!(parse_stream_title("  wbfo   jazz ", "WBFO Jazz"), None, "the station's own name between songs");
        assert_eq!(parse_stream_title("   ", "x"), None);
        assert_eq!(parse_stream_title("AC - DC - Thunderstruck", "x"), Some(("AC".into(), "DC - Thunderstruck".into())), "split at the first separator");
        assert_eq!(
            parse_stream_title("Classic Vinyl on walmradio.com - Prayer for Peace by Perry Como", "Classic Vinyl"),
            Some(("Perry Como".into(), "Prayer for Peace".into())),
            "the station's own branding is dropped and 'Song by Artist' is understood"
        );
        assert_eq!(parse_stream_title("Some Song by Some Band - Example FM", "Example FM"), Some(("Some Band".into(), "Some Song".into())));
        assert_eq!(parse_stream_title("Example FM on example.com", "Example FM"), None, "branding alone is not a track");
    }

    #[test]
    fn history_keeps_newest_first_skips_a_repeated_tag_hides_the_current_track_and_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("mde-radiocard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("h.json");
        let mut h = History::load(&path);
        assert!(h.record("WBFO", "A", "one", 100));
        assert!(!h.record("WBFO", "A", "one", 101), "the same tag again is not a new play");
        assert!(h.record("WBFO", "B", "two", 200));
        assert!(h.record("Other", "C", "three", 300));
        assert!(h.record("WBFO", "D", "four", 400));
        let r = h.recent("WBFO", Some(("D", "four")), 5);
        assert_eq!(r.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["two", "one"]);
        h.save();
        let again = History::load(&path);
        assert_eq!(again.recent("WBFO", None, 1)[0].title, "four");
        assert!(again.recent("nowhere", None, 5).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_is_bounded_per_station_and_in_stations() {
        let mut h = History::default();
        for i in 0..(KEEP_PER_STATION + 10) {
            h.record("S", "a", &format!("t{i}"), i as i64);
        }
        assert_eq!(h.recent("S", None, 1000).len(), KEEP_PER_STATION);
        for i in 0..(KEEP_STATIONS + 5) {
            h.record(&format!("st{i}"), "a", "t", 0);
        }
        assert!(h.stations.len() <= KEEP_STATIONS);
        assert!(h.recent("S", None, 1).is_empty(), "the oldest-heard station was dropped");
    }

    #[test]
    fn itunes_answers_are_matched_on_the_artist_and_artwork_is_asked_for_large() {
        let j = json!({"results": [
            {"artistName": "Someone Else", "artworkUrl100": "https://x/other/100x100bb.jpg"},
            {"artistName": "Miles Davis", "collectionName": "Kind of Blue", "releaseDate": "1959-08-17T07:00:00Z", "primaryGenreName": "Jazz", "artworkUrl100": "https://x/a/100x100bb.jpg"}
        ]});
        let i = parse_itunes(&j, "miles davis").unwrap();
        assert_eq!((i.album.as_str(), i.year.as_str(), i.genre.as_str()), ("Kind of Blue", "1959", "Jazz"));
        assert_eq!(i.art_url.as_deref(), Some("https://x/a/600x600bb.jpg"));
        assert!(parse_itunes(&j, "Nobody").is_none(), "no result for a different artist");
        assert!(parse_itunes(&json!({}), "x").is_none());
    }

    #[test]
    fn a_biography_is_used_only_for_a_musician_page_and_is_cut_at_a_sentence() {
        let ok = json!({"type": "standard", "description": "American jazz trumpeter", "extract": "Miles Davis was a trumpeter."});
        assert_eq!(parse_wiki(&ok).as_deref(), Some("Miles Davis was a trumpeter."));
        assert!(parse_wiki(&json!({"type": "disambiguation", "extract": "Prince may refer to a band"})).is_none());
        assert!(parse_wiki(&json!({"type": "standard", "description": "Ruler of a principality", "extract": "A prince is a male ruler."})).is_none());
        let long = format!("A singer. {} End of first. {}", "word ".repeat(40), "tail ".repeat(60));
        let cut = parse_wiki(&json!({"type": "standard", "description": "singer", "extract": long})).unwrap();
        assert!(cut.len() <= 305 && (cut.ends_with('.') || cut.ends_with('\u{2026}')), "{cut}");
    }
}
