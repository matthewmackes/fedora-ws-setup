//! Music as a hosted LeanbackApp. Radio, Podcasts and Music paint artwork shelves, not a text menu.

use leanback::action::Action;
use leanback::app::{AppId, LeanbackApp, RailEntry};
use leanback::screen::{Effect, Legend, Route, Screen, Shelf};
use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};

struct RadioList {
    stations: Vec<(String, String, String)>,
    index: usize,
}

static RADIO: Mutex<RadioList> = Mutex::new(RadioList { stations: Vec::new(), index: 0 });

fn publish_radio(shelves: &[Shelf]) {
    let stations: Vec<_> = shelves
        .first()
        .map(|s| {
            s.cards
                .iter()
                .filter_map(|c| {
                    let url = c.play.clone().filter(|u| u.contains("://"))?;
                    Some((c.title.clone(), c.subtitle.clone(), url))
                })
                .collect()
        })
        .unwrap_or_default();
    if let Ok(mut g) = RADIO.lock() {
        if !stations.is_empty() {
            g.index = g.index.min(stations.len() - 1);
            g.stations = stations;
        }
    }
}

/// Next or previous station from the list Radio already loaded. Wraps, same as Channel Up on the Radio screen.
pub fn step_radio(delta: i32) -> Option<(String, String, String)> {
    let Ok(mut g) = RADIO.lock() else { return None };
    if g.stations.is_empty() {
        return None;
    }
    let n = g.stations.len();
    let j = (g.index as i32 + delta).rem_euclid(n as i32) as usize;
    g.index = j;
    Some(g.stations[j].clone())
}

const MUSIC_ROOT: &str = "music.root";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Music,
    Radio,
}

struct HostedMusic {
    kind: Kind,
    route: Route,
    row: Cell<usize>,
    col: Cell<usize>,
    shelves: Arc<Mutex<Vec<Shelf>>>,
    started: Cell<bool>,
    /// Stream URL of the station that was last asked to play.
    tuned: RefCell<Option<String>>,
    /// A number key waiting for OK (stations are 1–9).
    digit: Cell<Option<u8>>,
}

impl HostedMusic {
    fn new(kind: Kind, route: Route) -> Self {
        Self {
            kind,
            route,
            row: Cell::new(0),
            col: Cell::new(0),
            shelves: Arc::new(Mutex::new(Vec::new())),
            started: Cell::new(false),
            tuned: RefCell::new(None),
            digit: Cell::new(None),
        }
    }

    fn ensure_loaded(&self) {
        if self.started.replace(true) {
            return;
        }
        let kind = self.kind;
        let shelves = self.shelves.clone();
        std::thread::spawn(move || {
            let loaded = match kind {
                Kind::Radio => {
                    let mut shelf = nm::leanback::radio_shelf();
                    // The music channels from Live TV join the server's stations, as sound only.
                    for st in crate::live_music::stations() {
                        shelf.cards.push(leanback::screen::ShelfCard {
                            title: st.name,
                            subtitle: format!("{} \u{b7} music channel", st.source),
                            art_url: st.logo,
                            play: Some(format!("{}{}", crate::live_music::SCHEME, st.id)), ..Default::default()
                        });
                    }
                    vec![shelf]
                }
                Kind::Music => nm::leanback::music_home_shelves(),
            };
            if kind == Kind::Radio {
                publish_radio(&loaded);
            }
            if let Ok(mut g) = shelves.lock() {
                *g = loaded;
            }
            tracing::info!("music shelves loaded");
        });
    }

    fn shelf_count(&self) -> usize {
        self.shelves.lock().map(|s| s.len()).unwrap_or(0)
    }

    fn card_count(&self, row: usize) -> usize {
        self.shelves.lock().ok().and_then(|s| s.get(row).map(|r| r.cards.len())).unwrap_or(0)
    }

    fn focused_play(&self) -> Option<String> {
        self.focused_card().and_then(|(_, _, play)| play)
    }

    fn focused_art(&self) -> Option<String> {
        let shelves = self.shelves.lock().ok()?;
        shelves.get(self.row.get())?.cards.get(self.col.get())?.art_url.clone()
    }

    fn focused_card(&self) -> Option<(String, String, Option<String>)> {
        let shelves = self.shelves.lock().ok()?;
        let row = shelves.get(self.row.get())?;
        let card = row.cards.get(self.col.get())?;
        Some((card.title.clone(), card.subtitle.clone(), card.play.clone()))
    }

    fn tune_at(&mut self, index: usize) -> Vec<Effect> {
        if self.kind != Kind::Radio {
            return vec![];
        }
        let n = self.card_count(0);
        if n == 0 {
            return vec![Effect::Toast("Stations are still loading".into())];
        }
        self.row.set(0);
        self.col.set(index.min(n - 1));
        if let Ok(mut g) = RADIO.lock() {
            g.index = self.col.get().min(g.stations.len().saturating_sub(1));
        }
        self.digit.set(None);
        let Some((title, subtitle, play)) = self.focused_card() else {
            return vec![];
        };
        match play {
            Some(url) if url.contains("://") => {
                *self.tuned.borrow_mut() = Some(url.clone());
                vec![
                    Effect::Toast(format!("Tuning {title}\u{2026}")),
                    Effect::Custom(format!("radio\u{1e}{title}\u{1e}{subtitle}\u{1e}{url}")),
                ]
            }
            _ => vec![Effect::Toast(format!("{title} has no stream"))],
        }
    }

    /// Channel Up/Down on Radio tunes the next or previous station and starts it. The list wraps.
    fn tune_step(&mut self, delta: i32) -> Vec<Effect> {
        let n = self.card_count(0);
        if n == 0 {
            return vec![Effect::Toast("Stations are still loading".into())];
        }
        let next = (self.col.get() as i32 + delta).rem_euclid(n as i32) as usize;
        self.tune_at(next)
    }
}

impl Screen for HostedMusic {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        self.ensure_loaded();
        let rows = self.shelf_count();
        match action {
            Action::Up => {
                self.row.set(self.row.get().saturating_sub(1));
                let n = self.card_count(self.row.get());
                if n > 0 {
                    self.col.set(self.col.get().min(n - 1));
                }
                vec![]
            }
            Action::Down => {
                if rows > 0 {
                    self.row.set((self.row.get() + 1).min(rows - 1));
                    let n = self.card_count(self.row.get());
                    if n > 0 {
                        self.col.set(self.col.get().min(n - 1));
                    }
                }
                vec![]
            }
            Action::Left if self.kind == Kind::Radio => self.tune_step(-1),
            Action::Left => {
                self.col.set(self.col.get().saturating_sub(1));
                vec![]
            }
            Action::Right if self.kind == Kind::Radio => self.tune_step(1),
            Action::Right => {
                let n = self.card_count(self.row.get());
                if n > 0 {
                    self.col.set((self.col.get() + 1).min(n - 1));
                }
                vec![]
            }
            // Red: keep this station on your Airsonic server (the ones that came from it already are there).
            Action::Red if self.kind == Kind::Radio => {
                let station = RADIO.lock().ok().and_then(|g| g.stations.get(self.col.get()).cloned());
                match station {
                    Some((_, sub, _)) if sub.contains("On this server") => vec![Effect::Toast("Already on your server".into())],
                    Some((title, _, url)) if url.contains("://") => vec![Effect::Toast(format!("Saving {title} to your server\u{2026}")), Effect::Custom(format!("savestation\u{1e}{title}\u{1e}{url}"))],
                    _ => vec![],
                }
            }
            Action::ChannelUp | Action::Next if self.kind == Kind::Radio => self.tune_step(1),
            Action::ChannelDown | Action::Previous if self.kind == Kind::Radio => self.tune_step(-1),
            Action::Digit(d) if self.kind == Kind::Radio => {
                self.digit.set(Some(d));
                vec![Effect::Toast(format!("Station {d}. Press OK."))]
            }
            Action::Ok | Action::Play | Action::PlayPause if self.kind == Kind::Radio => {
                if let Some(d) = self.digit.take() {
                    if d == 0 {
                        return vec![Effect::Toast("Stations start at 1".into())];
                    }
                    return self.tune_at(d as usize - 1);
                }
                let same = self.focused_play().as_ref() == self.tuned.borrow().as_ref() && self.tuned.borrow().is_some();
                if same && matches!(action, Action::Ok | Action::PlayPause) {
                    vec![Effect::TogglePause]
                } else {
                    self.tune_at(self.col.get())
                }
            }
            Action::Ok | Action::Play | Action::PlayPause => {
                let Some(play) = self.focused_play() else {
                    return vec![Effect::Toast("Loading\u{2026}".into())];
                };
                if play.contains("://") {
                    vec![Effect::Custom(format!("play:music:{play}"))]
                } else if play.starts_with(nm::leanback::ALBUM_PREFIX) || play.starts_with(nm::leanback::ARTIST_PREFIX) || play.starts_with(nm::leanback::PLAYLIST_PREFIX) {
                    // An album, an artist's songs or a playlist opens its page first: what it is, the songs in order, and Play.
                    let (title, subtitle, _) = self.focused_card().unwrap_or_default();
                    let art = self.focused_art().unwrap_or_default();
                    vec![Effect::Open(AppId::Music, Route::Other(format!("{}{play}\u{1f}{title}\u{1f}{subtitle}\u{1f}{art}", super::album_screen::ROUTE_PREFIX)))]
                } else if play == nm::leanback::RESUME_QUEUE {
                    // An album or an artist: the window fetches the songs and plays them one after another.
                    let title = self.focused_card().map(|(t, _, _)| t).unwrap_or_default();
                    vec![Effect::Toast(format!("Loading {title}\u{2026}")), Effect::Custom(format!("musiclist\u{1e}{play}\u{1e}{title}"))]
                } else {
                    vec![Effect::Toast("Nothing to play on that card".into())]
                }
            }
            _ => vec![],
        }
    }

    fn focused(&self) -> Option<u32> {
        Some(self.row.get() as u32)
    }

    fn legend(&self) -> Legend {
        if self.kind == Kind::Radio {
            Legend { green: Some("Tune".into()), red: Some("Save station".into()), ..Default::default() }
        } else {
            Legend { green: Some("Play".into()), ..Default::default() }
        }
    }

    fn shelves(&self) -> Option<Vec<Shelf>> {
        self.ensure_loaded();
        let mut shelves = self.shelves.lock().ok()?.clone();
        if shelves.is_empty() {
            let what = match self.kind {
                Kind::Radio => "stations",
                Kind::Music => "albums",
            };
            let empty = leanback::emptystate::describe(leanback::emptystate::Why::Loading, what, None);
            return Some(vec![Shelf {
                title: empty.title,
                cards: vec![leanback::screen::ShelfCard {
                    title: empty.hint.unwrap_or_default(),
                    subtitle: String::new(),
                    art_url: None,
                    play: None, ..Default::default()
                }],
                focus: Some(0),
            }]);
        }
        let row = self.row.get().min(shelves.len().saturating_sub(1));
        let col = self.col.get();
        for (i, shelf) in shelves.iter_mut().enumerate() {
            shelf.focus = (i == row).then_some(col.min(shelf.cards.len().saturating_sub(1)));
        }
        Some(shelves)
    }

    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        None
    }
}

pub struct MusicApp;

impl MusicApp {
    pub fn new() -> Self {
        Self
    }
}

impl Default for MusicApp {
    fn default() -> Self {
        Self::new()
    }
}

impl LeanbackApp for MusicApp {
    fn id(&self) -> AppId {
        AppId::Music
    }

    fn root_screen(&mut self) -> Box<dyn Screen> {
        Box::new(HostedMusic::new(Kind::Music, Route::Other(MUSIC_ROOT.into())))
    }

    fn open(&mut self, route: &Route) -> Option<Box<dyn Screen>> {
        if let Route::Other(k) = route {
            if let Some(key) = k.strip_prefix(super::album_screen::ROUTE_PREFIX) {
                return Some(Box::new(super::album_screen::AlbumScreen::new(route.clone(), key)));
            }
        }
        let (kind, reported) = match route {
            Route::MusicHome | Route::Home => (Kind::Music, Route::MusicHome),
            Route::Other(k) if k.contains("radio") => (Kind::Radio, route.clone()),
            Route::Other(k) if k.contains("podcast") => return Some(Box::new(super::podcasts::HostedPodcasts::new(route.clone()))),
            _ => (Kind::Music, Route::Other(MUSIC_ROOT.into())),
        };
        Some(Box::new(HostedMusic::new(kind, reported)))
    }

    fn rail_entries(&self) -> Vec<RailEntry> {
        // Round 3 Q5–7 / W1141: Music, Radio and Podcasts are first-class Home rail entries.
        vec![
            RailEntry {
                id: "music".into(),
                label: "Music".into(),
                app: AppId::Music,
                route: Route::MusicHome,
                allowed_when_restricted: true,
            },
            RailEntry {
                id: "radio".into(),
                label: "Radio".into(),
                app: AppId::Music,
                route: Route::Other("music.radio".into()),
                allowed_when_restricted: true,
            },
            RailEntry {
                id: "podcasts".into(),
                label: "Podcasts".into(),
                app: AppId::Music,
                route: Route::Other("music.podcasts".into()),
                allowed_when_restricted: true,
            },
        ]
    }
}
