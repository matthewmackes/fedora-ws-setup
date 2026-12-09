//! Podcasts on the set-top: a row of shows (the server's own, then yours, then what is trending), and for a show a full-screen
//! card per episode: artwork, notes, chapters, where you left off, and keys for skip, speed and the sleep timer. Episodes load in
//! the background, so a slow feed never freezes the screen.

use crate::podcasts as pod;
use leanback::action::Action;
use leanback::screen::{Card, CardSection, Effect, Legend, Route, Screen, Shelf, ShelfCard};
use nm::podcasts::{library, web::Chapter, Episode, Show};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Data {
    shows: Vec<Show>,
    shows_loaded: bool,
    shows_note: Option<String>,
    show: Option<Show>,
    episodes: Vec<Episode>,
    loading: bool,
    error: Option<String>,
    /// A newer request makes an older answer arrive to nothing.
    generation: u64,
    chapters: HashMap<String, Vec<Chapter>>,
    chapters_asked: HashSet<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Shows,
    Episodes,
}

pub struct HostedPodcasts {
    route: Route,
    data: Arc<Mutex<Data>>,
    mode: Cell<Mode>,
    col: Cell<usize>,
    idx: Cell<usize>,
    started: Cell<bool>,
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}\u{2026}", s.chars().take(n).collect::<String>().trim_end())
    }
}

/// Days since an episode was published (an RSS date or an ISO one), or `None` when it cannot be read.
fn published_age_days(published: &str) -> Option<i64> {
    let t = chrono::DateTime::parse_from_rfc2822(published.trim()).or_else(|_| chrono::DateTime::parse_from_rfc3339(published.trim())).ok()?;
    Some((chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_days())
}

fn initials(name: &str) -> String {
    let mut it = name.split_whitespace().filter_map(|w| w.chars().find(|c| c.is_alphanumeric()));
    let a = it.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    let b = it.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    format!("{a}{b}")
}

/// An episode's chapters from the shared metadata store, fetched once (S108): a chapter list never changes, so it is kept for good;
/// an episode with none is looked at again after a few hours.
fn shared_chapters(ep: &Episode) -> Vec<Chapter> {
    use mde_media_core::metastore::Store;
    let now = chrono::Utc::now().timestamp();
    let fetch = || {
        let list = nm::podcasts::web::chapters(ep);
        Ok((!list.is_empty()).then(|| serde_json::json!(list.iter().map(|c| serde_json::json!([c.start, c.title])).collect::<Vec<_>>()).to_string()))
    };
    let stored = Store::open(&Store::default_path()).and_then(|s| s.get_or_fetch("chapters", &ep.id, now, None, fetch));
    match stored {
        Ok(Some(json)) => serde_json::from_str::<Vec<(u64, String)>>(&json).unwrap_or_default().into_iter().map(|(start, title)| Chapter { start, title }).collect(),
        Ok(None) => Vec::new(),
        // The store could not be used: ask the feed directly, as before.
        Err(_) => nm::podcasts::web::chapters(ep),
    }
}

impl HostedPodcasts {
    pub fn new(route: Route) -> Self {
        Self { route, data: Arc::new(Mutex::new(Data::default())), mode: Cell::new(Mode::Shows), col: Cell::new(0), idx: Cell::new(0), started: Cell::new(false) }
    }

    /// Load the show list once, in the background: the server's podcasts, your saved shows, then what is trending.
    fn ensure_shows(&self) {
        if self.started.replace(true) {
            return;
        }
        let data = self.data.clone();
        std::thread::spawn(move || {
            let (server, note) = match nm::leanback::podcasts::server_shows() {
                Ok(list) => (list, None),
                Err(why) => {
                    tracing::warn!("podcasts: {why}");
                    (Vec::new(), Some(why))
                }
            };
            let shows = nm::leanback::podcasts::shows(server);
            if let Ok(mut d) = data.lock() {
                d.shows = shows;
                d.shows_loaded = true;
                d.shows_note = note;
            }
        });
    }

    fn open_show(&self, index: usize) -> Vec<Effect> {
        let show = {
            let Ok(d) = self.data.lock() else { return vec![] };
            let Some(s) = d.shows.get(index).cloned() else { return vec![Effect::Toast("Shows are still loading".into())] };
            s
        };
        let generation = {
            let Ok(mut d) = self.data.lock() else { return vec![] };
            d.generation += 1;
            d.show = Some(show.clone());
            d.episodes.clear();
            d.loading = true;
            d.error = None;
            d.generation
        };
        self.mode.set(Mode::Episodes);
        self.idx.set(0);
        let data = self.data.clone();
        std::thread::spawn(move || {
            let result = nm::podcasts::episodes_for_feed(&show);
            let Ok(mut d) = data.lock() else { return };
            if d.generation != generation {
                return;
            }
            d.loading = false;
            match result {
                Ok(list) if list.is_empty() => d.error = Some("This show has no episodes yet.".into()),
                Ok(list) => d.episodes = list,
                Err(e) => d.error = Some(format!("{e:#}")),
            }
        });
        vec![]
    }

    fn current(&self) -> Option<(Show, Episode, usize, usize)> {
        let d = self.data.lock().ok()?;
        let show = d.show.clone()?;
        let i = self.idx.get().min(d.episodes.len().checked_sub(1)?);
        Some((show, d.episodes.get(i)?.clone(), i, d.episodes.len()))
    }

    fn play_or_toggle(&self) -> Vec<Effect> {
        let Some((show, ep, _, _)) = self.current() else { return vec![Effect::Toast("Nothing to play".into())] };
        let track = ep.to_track(&show);
        if pod::status().is_some_and(|s| s.track_id == track.id) {
            return vec![Effect::TogglePause];
        }
        library::remember(&track, &show);
        pod::set_art(ep.artwork.clone().or_else(|| show.artwork.clone()));
        let url = library::playable_url(&ep);
        vec![Effect::Custom(format!("podcast\u{1e}{}\u{1e}{}\u{1e}{}\u{1e}{}", track.id, ep.title.replace('\u{1e}', " "), show.title.replace('\u{1e}', " "), url))]
    }

    /// Chapters for the episode on the card, fetched once in the background (a feed's chapter file, or times in the notes).
    fn chapters_for(&self, ep: &Episode) -> Vec<Chapter> {
        let Ok(mut d) = self.data.lock() else { return vec![] };
        if let Some(list) = d.chapters.get(&ep.id) {
            return list.clone();
        }
        if d.chapters_asked.insert(ep.id.clone()) {
            let (data, ep) = (self.data.clone(), ep.clone());
            std::thread::spawn(move || {
                let list = shared_chapters(&ep);
                if let Ok(mut d) = data.lock() {
                    d.chapters.insert(ep.id.clone(), list);
                }
            });
        }
        vec![]
    }

    fn step_episode(&self, delta: isize) {
        let n = self.data.lock().map(|d| d.episodes.len()).unwrap_or(0);
        if n > 0 {
            self.idx.set((self.idx.get() as isize + delta).clamp(0, n as isize - 1) as usize);
        }
    }

    /// Up/Down on the card: the previous or next chapter of the episode that is playing, or a plain skip when it has none.
    fn skip(&self, forward: bool) -> Vec<Effect> {
        let Some((show, ep, _, _)) = self.current() else { return vec![] };
        let Some(st) = pod::status().filter(|s| s.track_id == ep.to_track(&show).id) else { return vec![] };
        let chapters = self.chapters_for(&ep);
        let target = if forward {
            chapters.iter().find(|c| c.start > st.pos + 1).map(|c| c.start)
        } else {
            chapters.iter().rev().find(|c| c.start + 3 < st.pos).map(|c| c.start).or(if chapters.is_empty() { None } else { Some(0) })
        };
        match target {
            Some(t) => vec![Effect::Custom(format!("pc:seekto\u{1e}{t}"))],
            None => vec![Effect::Custom(format!("pc:seek\u{1e}{}", if forward { 30 } else { -15 }))],
        }
    }
}

impl Screen for HostedPodcasts {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        self.ensure_shows();
        if self.mode.get() == Mode::Shows {
            let n = self.data.lock().map(|d| d.shows.len()).unwrap_or(0);
            return match action {
                Action::Left => {
                    self.col.set(self.col.get().saturating_sub(1));
                    vec![]
                }
                Action::Right if n > 0 => {
                    self.col.set((self.col.get() + 1).min(n - 1));
                    vec![]
                }
                Action::Ok | Action::Play | Action::PlayPause => self.open_show(self.col.get()),
                // Red: have your Airsonic server subscribe to this show (shows already on it are left alone).
                Action::Red => {
                    let show = self.data.lock().ok().and_then(|d| d.shows.get(self.col.get()).cloned());
                    match show {
                        Some(s) if s.source.to_lowercase().contains("server") => vec![Effect::Toast("Already on your server".into())],
                        Some(s) if s.feed_url.starts_with("http") => vec![Effect::Toast(format!("Subscribing your server to {}\u{2026}", s.title)), Effect::Custom(format!("subscribepodcast\u{1e}{}\u{1e}{}", s.feed_url, s.title))],
                        _ => vec![],
                    }
                }
                _ => vec![],
            };
        }
        match action {
            Action::Left | Action::Previous | Action::ChannelDown => {
                self.step_episode(-1);
                vec![]
            }
            Action::Right | Action::Next | Action::ChannelUp => {
                self.step_episode(1);
                vec![]
            }
            Action::Ok | Action::Play | Action::PlayPause => self.play_or_toggle(),
            Action::Up => self.skip(false),
            Action::Down => self.skip(true),
            Action::SeekBack => vec![Effect::Custom("pc:seek\u{1e}-15".into())],
            Action::SeekForward => vec![Effect::Custom("pc:seek\u{1e}30".into())],
            Action::Red => {
                if let Some((show, ep, _, _)) = self.current() {
                    let id = ep.to_track(&show).id;
                    let now = !library::is_played(&id);
                    library::set_played(&id, now);
                    return vec![Effect::Toast(if now { "Marked as played".into() } else { "Marked as not played".into() })];
                }
                vec![]
            }
            Action::Yellow => vec![Effect::Custom("pc:speed".into())],
            Action::Blue => vec![Effect::Custom("pc:sleep".into())],
            Action::Back => {
                self.mode.set(Mode::Shows);
                vec![]
            }
            _ => vec![],
        }
    }

    fn focused(&self) -> Option<u32> {
        Some(self.col.get() as u32)
    }

    fn legend(&self) -> Legend {
        if self.mode.get() == Mode::Episodes {
            Legend { red: Some("Played".into()), green: Some("Play".into()), yellow: Some("Speed".into()), blue: Some("Sleep".into()) }
        } else {
            Legend { green: Some("Open".into()), ..Default::default() }
        }
    }

    fn captures_back(&self) -> bool {
        self.mode.get() == Mode::Episodes
    }

    fn shelves(&self) -> Option<Vec<Shelf>> {
        if self.mode.get() == Mode::Episodes {
            return None;
        }
        self.ensure_shows();
        let d = self.data.lock().ok()?;
        if !d.shows_loaded {
            let e = leanback::emptystate::describe(leanback::emptystate::Why::Loading, "podcasts", None);
            return Some(vec![Shelf { title: "Shows".into(), cards: vec![ShelfCard { title: e.hint.unwrap_or(e.title), subtitle: String::new(), art_url: None, play: None, ..Default::default() }], focus: Some(0) }]);
        }
        let mut cards: Vec<ShelfCard> = d
            .shows
            .iter()
            .map(|s| ShelfCard {
                title: s.title.clone(),
                subtitle: if s.author.trim().is_empty() { s.source.clone() } else { s.author.clone() },
                art_url: s.artwork.clone(),
                play: Some(format!("show:{}", s.id)), ..Default::default()
            })
            .collect();
        if cards.is_empty() {
            cards.push(ShelfCard { title: "No podcasts found".into(), subtitle: d.shows_note.clone().unwrap_or_default(), art_url: None, play: None, ..Default::default() });
        }
        let focus = self.col.get().min(cards.len() - 1);
        Some(vec![Shelf { title: format!("Shows  \u{b7}  {}", d.shows.len()), cards, focus: Some(focus) }])
    }

    fn card(&self) -> Option<Card> {
        if self.mode.get() != Mode::Episodes {
            return None;
        }
        let (loading, error, show) = {
            let d = self.data.lock().ok()?;
            (d.loading, d.error.clone(), d.show.clone())
        };
        let show_title = show.as_ref().map(|s| s.title.clone()).unwrap_or_default();
        if loading {
            return Some(Card { kicker: "PODCAST".into(), title: show_title.clone(), art_url: show.as_ref().and_then(|s| s.artwork.clone()), art_label: initials(&show_title), status: "Loading episodes\u{2026}".into(), keys: vec!["Back  shows".into()], ..Default::default() });
        }
        let Some((show, ep, i, n)) = self.current() else {
            return Some(Card {
                kicker: "PODCAST".into(),
                title: show_title.clone(),
                art_label: initials(&show_title),
                status: error.unwrap_or_else(|| "No episodes".into()),
                keys: vec!["Back  shows".into()],
                ..Default::default()
            });
        };
        let track_id = ep.to_track(&show).id;
        let live = pod::status().filter(|s| s.track_id == track_id);
        let saved = nm::podcasts::progress_for(&track_id).filter(|p| *p >= 5);
        let dur = live.as_ref().map(|s| s.dur).filter(|d| *d > 0).or(ep.duration_secs).unwrap_or(0);
        let played = library::is_played(&track_id);

        let position = live.as_ref().map(|s| s.pos).or(saved).unwrap_or(0);
        let mark = leanback::status::status_for(ep.published.as_deref().and_then(published_age_days), position, dur, played);
        let mut facts = Vec::new();
        if let Some(date) = ep.published.as_deref().and_then(nm::podcasts::short_date) {
            facts.push(date);
        }
        if let Some(secs) = ep.duration_secs {
            facts.push(nm::podcasts::format_duration(secs));
        }
        let mut badges = Vec::new();
        if played {
            badges.push("Played".to_string());
        }
        let speed = live.as_ref().map(|s| s.rate).unwrap_or(1.0);
        if (speed - 1.0).abs() > 0.01 {
            badges.push(nm::leanback::podcasts::speed_label(speed));
        }
        if let Some(s) = pod::status() {
            if let Some(left) = s.sleep_left_min {
                badges.push(format!("Sleep {left} min"));
            }
        }
        let (progress, status) = match &live {
            Some(s) => (Some((nm::leanback::podcasts::fraction(s.pos, dur), format!("{} / {}", nm::leanback::clock(s.pos), nm::leanback::clock(dur)))), if s.playing { "Playing".to_string() } else { "Paused".to_string() }),
            None => match saved {
                Some(p) if !played && dur > 0 => (Some((nm::leanback::podcasts::fraction(p, dur), format!("{} / {}", nm::leanback::clock(p), nm::leanback::clock(dur)))), format!("OK resumes at {}", nm::leanback::clock(p))),
                _ => (None, "OK to play".to_string()),
            },
        };

        let mut sections = Vec::new();
        let chapters = self.chapters_for(&ep);
        if !chapters.is_empty() {
            let pos = live.as_ref().map(|s| s.pos).unwrap_or(0);
            let current = chapters.iter().rposition(|c| c.start <= pos);
            // A window of the list around the current chapter keeps it short on a long episode.
            let from = current.unwrap_or(0).saturating_sub(1);
            let rows = chapters.iter().enumerate().skip(from).take(6).map(|(k, c)| (format!("{}   {}", nm::leanback::clock(c.start), clip(&c.title, 70)), live.is_some() && current == Some(k))).collect();
            sections.push(CardSection { title: format!("CHAPTERS  \u{b7}  {}", chapters.len()), rows });
        }
        let upcoming: Vec<(String, bool)> = {
            let d = self.data.lock().ok()?;
            d.episodes.iter().skip(i + 1).take(3).map(|e| (clip(&e.title, 70), false)).collect()
        };
        if !upcoming.is_empty() {
            sections.push(CardSection { title: "EARLIER EPISODES".into(), rows: upcoming });
        }
        let (prev, next) = {
            let d = self.data.lock().ok()?;
            (if i > 0 { d.episodes.get(i - 1).map(|e| clip(&e.title, 34)).unwrap_or_default() } else { String::new() }, d.episodes.get(i + 1).map(|e| clip(&e.title, 34)).unwrap_or_default())
        };
        Some(Card {
            kicker: format!("EPISODE  {} OF {n}", i + 1),
            title: ep.title.clone(),
            subtitle: show.title.clone(),
            facts,
            badges,
            art_url: ep.artwork.clone().or_else(|| show.artwork.clone()),
            art_label: initials(&show.title),
            progress,
            status,
            body: clip(&ep.notes(), 700),
            sections,
            keys: vec![
                "OK  play / pause".into(),
                "\u{25C0} \u{25B6}  episodes".into(),
                "\u{25B2} \u{25BC}  chapter / skip".into(),
                "Red  played".into(),
                "Yellow  speed".into(),
                "Blue  sleep".into(),
                "Back  shows".into(),
            ],
            prev,
            next,
            mark,
            portrait: false,
            banner: None,
        })
    }
}
