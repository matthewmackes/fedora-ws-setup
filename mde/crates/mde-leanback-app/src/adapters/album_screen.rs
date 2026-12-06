//! The page for an album, an artist's songs, a playlist or the saved queue: big art, what it is and how long, and the songs in the order
//! they will play, with the place you are at marked. Nothing plays until you ask: OK plays from the song you are on, Green plays it
//! from the start, Blue shuffles it. (Music-app hero-page pattern: art anchors the screen, one clear Play and Shuffle, the track list
//! under it, and no song starting out of the blue.)

use leanback::action::Action;
use leanback::screen::{Card, CardSection, Effect, Legend, Route, Screen};
use nm::leanback::QueuedSong;
use std::cell::Cell;
use std::sync::{Arc, Mutex};

pub const ROUTE_PREFIX: &str = "music:list:";
/// Songs shown at once in the list.
const WINDOW: usize = 9;

#[derive(Default)]
struct Loaded {
    songs: Vec<QueuedSong>,
    error: Option<String>,
    done: bool,
}

pub struct AlbumScreen {
    route: Route,
    spec: String,
    title: String,
    subtitle: String,
    art: Option<String>,
    /// What follows the route prefix: lets the mini player come back to this page.
    key: String,
    cursor: Cell<usize>,
    started: Cell<bool>,
    data: Arc<Mutex<Loaded>>,
}

impl AlbumScreen {
    /// `key` is what follows [`ROUTE_PREFIX`]: `<spec>\u{1f}<title>\u{1f}<subtitle>\u{1f}<art url>`.
    pub fn new(route: Route, key: &str) -> Self {
        let mut it = key.split('\u{1f}');
        let spec = it.next().unwrap_or("").to_string();
        let title = it.next().unwrap_or("").to_string();
        let subtitle = it.next().unwrap_or("").to_string();
        let art = it.next().filter(|a| !a.is_empty()).map(str::to_string);
        Self { route, spec, title, subtitle, art, key: key.to_string(), cursor: Cell::new(0), started: Cell::new(false), data: Arc::new(Mutex::new(Loaded::default())) }
    }

    fn ensure_loaded(&self) {
        if self.started.replace(true) {
            return;
        }
        let (spec, data) = (self.spec.clone(), self.data.clone());
        std::thread::spawn(move || {
            let r = nm::leanback::songs_for(&spec);
            if let Ok(mut g) = data.lock() {
                match r {
                    Ok(list) if list.is_empty() => g.error = Some("Nothing in here".into()),
                    Ok(list) => g.songs = list,
                    Err(e) => g.error = Some(e),
                }
                g.done = true;
            }
        });
    }

    fn count(&self) -> usize {
        self.data.lock().map(|g| g.songs.len()).unwrap_or(0)
    }

    fn effect(&self, start: usize, shuffle: bool) -> Vec<Effect> {
        vec![Effect::Toast(format!("{} {}\u{2026}", if shuffle { "Shuffling" } else { "Playing" }, self.title)), Effect::Custom(format!("musiclist\u{1e}{}\u{1e}{}\u{1e}{start}\u{1e}{}\u{1e}{}", self.spec, self.title, if shuffle { "shuffle" } else { "" }, self.key))]
    }
}

/// "3:41" / "1:02:03".
pub fn length_text(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs % 3600 / 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// "48 min" / "1 h 12 min".
pub fn total_text(secs: u64) -> String {
    let m = secs.div_ceil(60);
    if m >= 60 {
        format!("{} h {:02} min", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}

/// What the list shows: a window of rows that keeps the cursor in view, and the counts above and below it.
pub fn window(n: usize, cursor: usize) -> (usize, usize) {
    if n <= WINDOW {
        return (0, n);
    }
    let start = cursor.saturating_sub(WINDOW / 2).min(n - WINDOW);
    (start, start + WINDOW)
}

pub fn card_for(kind: &str, title: &str, subtitle: &str, art: Option<&str>, songs: &[QueuedSong], cursor: usize, artist_list: bool) -> Card {
    let total: u64 = songs.iter().map(|s| s.duration_secs).sum();
    let year = songs.iter().find_map(|s| s.year).filter(|y| *y > 0);
    let mut facts = Vec::new();
    if let (Some(y), false) = (year, artist_list) {
        facts.push(y.to_string());
    }
    facts.push(format!("{} songs", songs.len()));
    if total > 0 {
        facts.push(total_text(total));
    }
    let (from, to) = window(songs.len(), cursor);
    let mut rows: Vec<(String, bool)> = Vec::new();
    if from > 0 {
        rows.push((format!("\u{25B2}  {from} more above"), false));
    }
    for (i, s) in songs.iter().enumerate().take(to).skip(from) {
        let num = if artist_list { format!("{:>2}", i + 1) } else { format!("{:>2}", s.number.map(|n| n as usize).unwrap_or(i + 1)) };
        let len = if s.duration_secs > 0 { format!("   {}", length_text(s.duration_secs)) } else { String::new() };
        let from_album = if artist_list && !s.album.is_empty() { format!("  \u{b7}  {}", s.album) } else { String::new() };
        let mark = if i == cursor { "\u{25B6} " } else { "   " };
        rows.push((format!("{mark}{num}   {}{from_album}{len}", s.title), i == cursor));
    }
    if to < songs.len() {
        rows.push((format!("\u{25BC}  {} more below", songs.len() - to), false));
    }
    let current = songs.get(cursor);
    Card {
        kicker: format!("{kind}  \u{b7}  SONG {} OF {}", cursor + 1, songs.len()),
        title: title.to_string(),
        subtitle: subtitle.to_string(),
        facts,
        art_url: art.map(str::to_string),
        art_label: title.chars().next().map(|c| c.to_string()).unwrap_or_default(),
        body: current.map(|s| format!("Play starts at \u{201C}{}\u{201D} and carries on in this order.", s.title)).unwrap_or_default(),
        sections: vec![CardSection { title: "SONGS".into(), rows }],
        keys: vec!["OK  Play from this song".into(), "Green  Play from the top".into(), "Blue  Shuffle".into(), "\u{25B2} \u{25BC}  Choose".into(), "Back  Music".into()],
        ..Default::default()
    }
}

impl Screen for AlbumScreen {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        self.ensure_loaded();
        let n = self.count();
        match action {
            Action::Up => self.cursor.set(self.cursor.get().saturating_sub(1)),
            Action::Down if n > 0 => self.cursor.set((self.cursor.get() + 1).min(n - 1)),
            Action::PageUp => self.cursor.set(self.cursor.get().saturating_sub(WINDOW)),
            Action::PageDown if n > 0 => self.cursor.set((self.cursor.get() + WINDOW).min(n - 1)),
            Action::Ok if n > 0 => return self.effect(self.cursor.get(), false),
            Action::Green | Action::Play | Action::PlayPause if n > 0 => return self.effect(0, false),
            Action::Blue if n > 0 => return self.effect(0, true),
            // Red: keep this list as a playlist on your Airsonic server (an existing playlist is already one).
            Action::Red if n > 0 && !self.spec.starts_with("playlist:") => return vec![Effect::Toast(format!("Saving {} as a playlist\u{2026}", self.title)), Effect::Custom(format!("saveplaylist\u{1e}{}\u{1e}{}", self.spec, self.title))],
            _ => {}
        }
        vec![]
    }

    fn focused(&self) -> Option<u32> {
        Some(self.cursor.get() as u32)
    }

    fn legend(&self) -> Legend {
        Legend { green: Some("Play".into()), blue: Some("Shuffle".into()), red: (!self.spec.starts_with("playlist:")).then(|| "Save as playlist".into()), ..Default::default() }
    }

    fn card(&self) -> Option<Card> {
        self.ensure_loaded();
        let g = self.data.lock().ok()?;
        let kind = if self.spec.starts_with(nm::leanback::ALBUM_PREFIX) {
            "ALBUM"
        } else if self.spec.starts_with(nm::leanback::PLAYLIST_PREFIX) {
            "PLAYLIST"
        } else if self.spec.starts_with(nm::leanback::ARTIST_PREFIX) {
            "ARTIST"
        } else {
            "QUEUE"
        };
        if g.songs.is_empty() {
            let status = g.error.clone().unwrap_or_else(|| "Loading the songs\u{2026}".into());
            return Some(Card { kicker: kind.into(), title: self.title.clone(), subtitle: self.subtitle.clone(), art_url: self.art.clone(), status, keys: vec!["Back  Music".into()], ..Default::default() });
        }
        let i = self.cursor.get().min(g.songs.len() - 1);
        Some(card_for(kind, &self.title, &self.subtitle, self.art.as_deref(), &g.songs, i, kind == "ARTIST"))
    }

    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(n: u32, title: &str, secs: u64) -> QueuedSong {
        QueuedSong { id: format!("s{n}"), title: title.into(), artist: "Band".into(), album: "Album".into(), uri: "http://x".into(), art: None, start_secs: 0, duration_secs: secs, number: Some(n), year: Some(1976) }
    }

    #[test]
    fn the_list_keeps_the_cursor_in_view_and_counts_what_is_hidden() {
        assert_eq!(window(5, 3), (0, 5));
        assert_eq!(window(30, 0), (0, 9));
        assert_eq!(window(30, 15), (11, 20));
        assert_eq!(window(30, 29), (21, 30));
    }

    #[test]
    fn lengths_read_as_minutes_and_seconds() {
        assert_eq!((length_text(221), length_text(3723), total_text(2880), total_text(4300)), ("3:41".to_string(), "1:02:03".to_string(), "48 min".to_string(), "1 h 12 min".to_string()));
    }

    #[test]
    fn the_page_says_what_it_is_how_long_and_where_play_will_start() {
        let songs: Vec<QueuedSong> = (1..=12).map(|n| song(n, &format!("Song {n}"), 240)).collect();
        let c = card_for("ALBUM", "Hotel California", "Eagles", Some("http://art"), &songs, 2, false);
        assert_eq!(c.kicker, "ALBUM  \u{b7}  SONG 3 OF 12");
        assert_eq!(c.facts, ["1976", "12 songs", "48 min"]);
        assert!(c.body.contains("Song 3"), "play starts at the song you are on: {}", c.body);
        let rows = &c.sections[0].rows;
        assert_eq!(rows.iter().filter(|(_, hi)| *hi).count(), 1);
        assert!(rows.iter().any(|(t, hi)| *hi && t.contains("Song 3") && t.contains("4:00")));
        assert!(rows.last().unwrap().0.contains("more below"));
        assert!(!rows[0].0.contains("above"), "at the top there is nothing above");
        assert_eq!(c.keys[0], "OK  Play from this song");
    }

    #[test]
    fn an_artists_page_numbers_the_songs_in_play_order_and_names_each_album() {
        let songs = vec![song(7, "One", 100), song(2, "Two", 100)];
        let c = card_for("ARTIST", "Band", "", None, &songs, 0, true);
        assert_eq!(c.facts, ["2 songs", "4 min"], "no single year for an artist");
        assert!(c.sections[0].rows[0].0.contains(" 1 ") && c.sections[0].rows[0].0.contains("Album"));
    }

    #[test]
    fn ok_plays_from_the_cursor_green_from_the_top_and_blue_shuffles() {
        let mut s = AlbumScreen::new(Route::Other("x".into()), "album:1\u{1f}Hotel\u{1f}Eagles\u{1f}");
        s.data.lock().unwrap().songs = (1..=5).map(|n| song(n, "S", 60)).collect();
        s.started.set(true);
        s.handle(Action::Down, 0);
        s.handle(Action::Down, 0);
        let fx = |v: Vec<Effect>| v.into_iter().find_map(|e| if let Effect::Custom(c) = e { Some(c) } else { None }).unwrap();
        assert_eq!(fx(s.handle(Action::Ok, 0)), "musiclist\u{1e}album:1\u{1e}Hotel\u{1e}2\u{1e}\u{1e}album:1\u{1f}Hotel\u{1f}Eagles\u{1f}");
        assert_eq!(fx(s.handle(Action::Green, 0)), "musiclist\u{1e}album:1\u{1e}Hotel\u{1e}0\u{1e}\u{1e}album:1\u{1f}Hotel\u{1f}Eagles\u{1f}");
        assert_eq!(fx(s.handle(Action::Blue, 0)), "musiclist\u{1e}album:1\u{1e}Hotel\u{1e}0\u{1e}shuffle\u{1e}album:1\u{1f}Hotel\u{1f}Eagles\u{1f}");
        for _ in 0..9 {
            s.handle(Action::Down, 0);
        }
        assert_eq!(s.cursor.get(), 4, "stops at the last song");
    }
}
