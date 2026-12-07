//! Video as a hosted LeanbackApp (screens from `nv::lb`).

use leanback::action::Action;
use leanback::app::{AppId, LeanbackApp, RailEntry};
use leanback::screen::{Effect, Legend, Route, Screen};
use nv::lb::home::{BrowseScreen, HomeInputs, HomeScreen, Source, Tile};
use nv::lb::playback::{Context, PlaybackScreen};
use nv::lb::search::SearchScreen;
use nv::lb::yt_screen::{self, RowKind, TileRow, YouTubeScreen};
use nv::ytfeed::Entry;
use std::cell::Cell;
use std::collections::HashSet;

/// Distinct from the host's [`Route::Home`] so the GTK host can tell them apart.
const VIDEO_ROOT: &str = "video.root";

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn yt_thumb(video_id: &str) -> Option<String> {
    (!video_id.is_empty()).then(|| format!("https://i.ytimg.com/vi/{video_id}/mqdefault.jpg"))
}

/// Build YouTube TV rows from the on-disk subscriptions feed (same path as neighbourhood-video).
fn youtube_rows_from_disk() -> Vec<TileRow> {
    let now = now_unix();
    let entries: Vec<Entry> = nv::ytfeed::load_cache(&nv::ytfeed::cache_path()).map(|c| c.entries).unwrap_or_default();
    if entries.is_empty() {
        return Vec::new();
    }
    let acct = nv::ytaccount::load(&nv::ytaccount::path());
    let watched: HashSet<String> = acct.watched.iter().cloned().collect();
    let progress = nv::ytresume::Store::load(&nv::ytresume::path()).in_progress();
    let later = nv::ytlater::Later::load(&nv::ytlater::path());
    let live_ids: HashSet<String> = entries.iter().filter(|e| e.live).map(|e| e.video_id.clone()).collect();
    yt_screen::plan(&entries, &watched, &progress, later.items())
        .into_iter()
        .map(|row| {
            let kind = row.kind;
            TileRow {
                kind,
                title: row.title,
                channel_id: row.channel_id,
                tiles: row
                    .videos
                    .iter()
                    .map(|v| {
                        let live = kind == RowKind::Live || live_ids.contains(&v.video_id);
                        Tile {
                            backend_id: nv::youtube::BACKEND_ID.into(),
                            id: nv::youtube::item_id(&v.video_id),
                            title: v.title.clone(),
                            subtitle: Some(if v.published > 0 {
                                format!("{} \u{b7} {}", v.channel, yt_screen::time_ago(v.published, now))
                            } else {
                                v.channel.clone()
                            }),
                            source: Source::YouTube,
                            art_url: yt_thumb(&v.video_id),
                            fanart_url: None,
                            summary: String::new(),
                            progress: v.progress,
                            live,
                            brands: vec![],
                            played: v.watched,
                            is_new: yt_screen::is_new(v.published, now) && !v.watched && kind != RowKind::Live,
                        }
                    })
                    .collect(),
            }
        })
        .collect()
}

fn youtube_new_tiles(limit: usize) -> Vec<Tile> {
    youtube_rows_from_disk()
        .into_iter()
        .find(|r| r.kind == RowKind::New)
        .map(|r| r.tiles.into_iter().take(limit).collect())
        .unwrap_or_default()
}

fn pluto_live_tiles(limit: usize) -> Vec<Tile> {
    let disk = nv::plutocache::DiskCache::default_location();
    let Some(cached) = disk.load(nv::plutocache::Kind::Channels, now_unix()) else {
        return Vec::new();
    };
    nv::pluto::parse_channels(&cached.body)
        .into_iter()
        .filter(|c| c.stitched)
        .take(limit)
        .map(|c| Tile {
            backend_id: nv::pluto::BACKEND_ID.into(),
            id: nv::pluto::item_id(&c.id),
            title: if c.number > 0 {
                format!("{} · {}", c.number, c.name)
            } else {
                c.name.clone()
            },
            subtitle: Some(c.summary.clone()).filter(|s| !s.is_empty()),
            source: Source::Pluto,
            art_url: c.logo_url.clone(),
            fanart_url: None,
            summary: String::new(),
            progress: None,
            live: true,
            brands: vec![],
            played: false,
            is_new: false,
        })
        .collect()
}

fn home_inputs() -> HomeInputs {
    HomeInputs {
        resume: Vec::new(),
        live_now: pluto_live_tiles(12),
        youtube_new: youtube_new_tiles(20),
        bookmarks: Vec::new(),
        recent: Vec::new(),
    }
}

/// Kick a background refresh when the feed is missing or stale (no cookies; public RSS).
fn maybe_refresh_youtube_feed() {
    let path = nv::ytfeed::cache_path();
    let now = now_unix();
    let stale = nv::ytfeed::load_cache(&path).map(|c| !nv::ytfeed::is_fresh(&c, now)).unwrap_or(true);
    if !stale {
        return;
    }
    std::thread::spawn(move || {
        let _ = nv::ytfeed::refresh_cache(&nv::ytaccount::path(), &path, now_unix());
    });
}

struct HostedVideoHome(HomeScreen);

impl Screen for HostedVideoHome {
    fn route(&self) -> Route {
        Route::Other(VIDEO_ROOT.into())
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        self.0.handle(action, now_ms)
    }

    fn focused(&self) -> Option<u32> {
        Screen::focused(&self.0)
    }

    fn legend(&self) -> Legend {
        self.0.legend()
    }

    fn captures_back(&self) -> bool {
        self.0.captures_back()
    }

    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        let labels: Vec<String> = self.0.menu().iter().map(|m| m.label().to_string()).collect();
        let focus = self.0.graph().focused().map(|id| id as usize);
        let focus = focus.filter(|&i| i < labels.len());
        let mut lines = labels;
        // Surface Estuary shelf counts so Home does not look empty when shelves are filled.
        let shelves: Vec<String> = self
            .0
            .rows()
            .iter()
            .map(|r| format!("{} ({})", r.key.title(), r.tiles.len()))
            .collect();
        if !shelves.is_empty() {
            lines.push("—".into());
            lines.extend(shelves);
        }
        Some((lines, focus))
    }
}

struct HostedBrowse(BrowseScreen);
impl Screen for HostedBrowse {
    fn route(&self) -> Route {
        self.0.route()
    }
    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        self.0.handle(action, now_ms)
    }
    fn focused(&self) -> Option<u32> {
        Screen::focused(&self.0)
    }
    fn legend(&self) -> Legend {
        self.0.legend()
    }
    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        let tiles = self.0.tiles();
        if tiles.is_empty() {
            let hint = match self.0.route() {
                Route::Movies => "No movies listed yet. Check Accounts & Servers in Settings, then reopen Movies.",
                Route::Shows => "No TV shows listed yet. Check Accounts & Servers in Settings, then reopen TV.",
                Route::Bookmarks => "No bookmarks yet. Yellow on a YouTube card saves one here.",
                _ => "Nothing to browse here yet.",
            };
            return Some((vec![hint.into()], Some(0)));
        }
        let focus = self.0.focused().map(|f| f as usize);
        let lines: Vec<String> = tiles
            .iter()
            .map(|t| match &t.subtitle {
                Some(s) => format!("{} — {s}", t.title),
                None => t.title.clone(),
            })
            .collect();
        Some((lines, focus))
    }
}

struct HostedPlayback(PlaybackScreen);
impl Screen for HostedPlayback {
    fn route(&self) -> Route {
        Route::Playback
    }
    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        // Back leaves the player but does not stop what is playing: it carries on in the mini player. (The Stop key stops it.)
        if action == Action::Back && !self.0.captures_back() {
            return vec![Effect::Pop];
        }
        let mut fx = self.0.handle(action, now_ms);
        if action == Action::Stop {
            fx.insert(0, Effect::Custom("stop:media".into()));
        }
        fx
    }
    fn focused(&self) -> Option<u32> {
        Screen::focused(&self.0)
    }
    fn legend(&self) -> Legend {
        self.0.legend()
    }
    fn captures_back(&self) -> bool {
        true
    }
    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        let kind = match self.0.context() {
            Context::Live => "Live / Pluto",
            Context::Episode => "Episode",
            Context::Bookmark => "Bookmark",
            Context::Feed => "YouTube / feed",
            Context::Film => "Film",
        };
        let state = if self.0.is_playing() { "Playing" } else { "Paused" };
        Some((vec![format!("{state} · {kind}"), "OK pause · Back leave (plays on) · Stop stops · Ch± live".into()], Some(0)))
    }
}

struct HostedYouTube {
    screen: YouTubeScreen,
    /// More menu: 0 Watch later, 1 Mark watched, 2 Go to channel. `None` while the cards have focus.
    menu: Cell<Option<usize>>,
}

impl HostedYouTube {
    fn new(rows: Vec<TileRow>) -> Self {
        Self { screen: YouTubeScreen::new(rows), menu: Cell::new(None) }
    }

    fn card_effect(&mut self, which: usize) -> Vec<Effect> {
        let key = self.screen.focused_tile().map(|t| t.key());
        self.menu.set(None);
        match which {
            0 => key.map(|k| vec![Effect::Custom(format!("ytlater:{k}"))]).unwrap_or_default(),
            1 => key.map(|k| vec![Effect::Custom(format!("ytwatched:{k}"))]).unwrap_or_default(),
            _ => {
                self.screen.handle(Action::Menu, 0);
                vec![Effect::Toast("That channel's row".into())]
            }
        }
    }
}

impl Screen for HostedYouTube {
    fn route(&self) -> Route {
        Route::YouTubeGuide
    }
    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        if let Some(i) = self.menu.get() {
            return match action {
                Action::Up => {
                    self.menu.set(Some(i.saturating_sub(1)));
                    vec![]
                }
                Action::Down => {
                    self.menu.set(Some((i + 1).min(2)));
                    vec![]
                }
                Action::Back => {
                    self.menu.set(None);
                    vec![]
                }
                Action::Ok | Action::Play => self.card_effect(i),
                _ => vec![],
            };
        }
        if matches!(action, Action::Menu | Action::Info) {
            self.menu.set(Some(0));
            return vec![];
        }
        self.screen.handle(action, now_ms)
    }
    fn focused(&self) -> Option<u32> {
        Screen::focused(&self.screen)
    }
    fn legend(&self) -> Legend {
        if self.menu.get().is_some() {
            Legend {
                red: Some("Watch later".into()),
                green: Some("Mark watched".into()),
                yellow: Some("Go to channel".into()),
                blue: None,
            }
        } else {
            let mut legend = self.screen.legend();
            if legend.blue.is_none() {
                legend.blue = Some("Menu".into());
            }
            legend
        }
    }
    fn captures_back(&self) -> bool {
        self.menu.get().is_some()
    }
    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        if let Some(i) = self.menu.get() {
            return Some((
                vec!["Watch later".into(), "Mark watched or unwatched".into(), "Go to channel".into()],
                Some(i),
            ));
        }
        let rows = self.screen.rows();
        if rows.is_empty() {
            let empty = leanback::emptystate::describe(leanback::emptystate::Why::NothingYet, "subscriptions", None);
            return Some((vec![empty.title, empty.hint.unwrap_or_default()], Some(0)));
        }
        None
    }

    fn shelves(&self) -> Option<Vec<leanback::screen::Shelf>> {
        if self.menu.get().is_some() {
            return None;
        }
        let rows = self.screen.rows();
        if rows.is_empty() {
            return None;
        }
        let focus = self.screen.focused_tile().map(|t| t.id.clone());
        let mut out = Vec::new();
        for row in rows {
            let mut focus_i = None;
            let cards = row
                .tiles
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    if focus.as_ref() == Some(&t.id) {
                        focus_i = Some(i);
                    }
                    leanback::screen::ShelfCard {
                        title: t.title.clone(),
                        subtitle: t.subtitle.clone().unwrap_or_default(),
                        art_url: t.art_url.clone(),
                        play: None, ..Default::default()
                    }
                })
                .collect();
            out.push(leanback::screen::Shelf { title: row.title.clone(), cards, focus: focus_i });
        }
        Some(out)
    }
}

struct HostedSearch(SearchScreen, Option<String>);
impl HostedSearch {
    /// Shows and films Sonarr/Radarr can fetch that the library does not have (only where this TV is set up for them).
    fn request_tiles(q: &str) -> Vec<Tile> {
        let config = mde_media_core::arr::Config::load(&mde_media_core::arr::config_path());
        if q.trim().len() < 2 || (config.sonarr.is_none() && config.radarr.is_none()) {
            return Vec::new();
        }
        mde_media_core::arr::Client::new(config)
            .lookup(q.trim(), 4)
            .into_iter()
            .map(|c| Tile {
                backend_id: "arr".into(),
                id: format!("{}:{}", if c.movie { "movie" } else { "show" }, c.id),
                title: c.title,
                subtitle: Some(format!("Request {}{}", if c.movie { "film" } else { "show" }, c.year.map(|y| format!(" \u{b7} {y}")).unwrap_or_default())),
                source: Source::Request,
                art_url: c.poster,
                fanart_url: None,
                summary: c.overview,
                progress: None,
                live: false,
                brands: vec![],
                played: false,
                is_new: false,
            })
            .collect()
    }

    /// OK on a request tile: ask Radarr or Sonarr (they search at once; the result lands in the library when it downloads).
    fn request(what: &str) -> String {
        let client = mde_media_core::arr::Client::new(mde_media_core::arr::Config::load(&mde_media_core::arr::config_path()));
        let res = match what.split_once(':') {
            Some(("movie", id)) => client.request_movie(id),
            Some(("show", id)) => client.queue_show(id),
            _ => return "Nothing to request".into(),
        };
        res.unwrap_or_else(|e| format!("Request failed: {e:#}"))
    }

    fn search_local(q: &str) -> Vec<Tile> {
        let needle = q.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let Some(cache) = nv::ytfeed::load_cache(&nv::ytfeed::cache_path()) else {
            return Vec::new();
        };
        cache
            .entries
            .into_iter()
            .filter(|e| e.title.to_lowercase().contains(&needle) || e.channel.to_lowercase().contains(&needle))
            .take(24)
            .map(|e| Tile {
                backend_id: nv::youtube::BACKEND_ID.into(),
                id: nv::youtube::item_id(&e.video_id),
                title: e.title,
                subtitle: Some(e.channel),
                source: Source::YouTube,
                art_url: (!e.video_id.is_empty()).then(|| format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", e.video_id)),
                fanart_url: None,
                summary: String::new(),
                progress: None,
                live: e.live,
                brands: vec![],
                played: false,
                is_new: false,
            })
            .collect()
    }
}
impl Screen for HostedSearch {
    fn route(&self) -> Route {
        Route::Search
    }
    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        let fx = self.0.handle(action, now_ms);
        let mut out = Vec::new();
        for e in fx {
            if let Effect::Custom(s) = &e {
                if let Some(q) = s.strip_prefix("search:") {
                    let mut tiles = Self::search_local(q);
                    tiles.extend(Self::request_tiles(q));
                    let n = tiles.len();
                    self.0.set_results(tiles);
                    out.push(Effect::Toast(if n == 0 { format!("No titles match \u{201C}{q}\u{201D}") } else { format!("{n} found") }));
                    continue;
                }
                if s.starts_with("changed:") {
                    continue;
                }
                if let Some(rest) = s.strip_prefix("open:arr|") {
                    // First OK shows what it is; the same OK again asks Sonarr/Radarr, so a stray press adds nothing.
                    if self.1.as_deref() == Some(rest) {
                        self.1 = None;
                        out.push(Effect::Toast(Self::request(rest)));
                    } else {
                        let what = if rest.starts_with("movie:") { "film" } else { "show" };
                        let blurb = self.0.groups().iter().flat_map(|g| g.tiles.iter()).find(|t| t.backend_id == "arr" && rest == t.id).map(|t| format!("{}: {}", t.title, t.summary.chars().take(120).collect::<String>())).unwrap_or_default();
                        self.1 = Some(rest.to_string());
                        out.push(Effect::Toast(format!("{blurb}  \u{2014} press OK again to request this {what}")));
                    }
                    continue;
                }
            }
            out.push(e);
        }
        out
    }
    fn focused(&self) -> Option<u32> {
        Screen::focused(&self.0)
    }
    fn legend(&self) -> Legend {
        self.0.legend()
    }
    fn captures_back(&self) -> bool {
        self.0.phase() == nv::lb::search::Phase::Results
    }
    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        if self.0.phase() != nv::lb::search::Phase::Typing {
            return None;
        }
        let kb = self.0.keyboard();
        let focus = Screen::focused(kb);
        let mut lines = vec![format!("Search: {}", if kb.text().is_empty() { "\u{2026}" } else { kb.text() })];
        let cols = kb.columns().max(1);
        for (i, cell) in kb.cells().iter().enumerate() {
            if i % cols == 0 {
                lines.push(String::new());
            }
            let mark = if focus == Some(i as u32) { "[" } else { " " };
            let end = if focus == Some(i as u32) { "]" } else { " " };
            let last = lines.last_mut().unwrap();
            last.push_str(&format!("{mark}{}{end}", cell.label(kb.is_shifted())));
        }
        let idx = focus.map(|f| lines.len().saturating_sub(1).min(1 + f as usize / cols)).unwrap_or(0);
        let last = lines.len().saturating_sub(1);
        Some((lines, Some(idx.min(last))))
    }
    fn shelves(&self) -> Option<Vec<leanback::screen::Shelf>> {
        if self.0.phase() != nv::lb::search::Phase::Results {
            return None;
        }
        if self.0.groups().is_empty() {
            let empty = leanback::emptystate::describe(leanback::emptystate::Why::NoMatches, "titles", Some(self.0.query()));
            return Some(vec![leanback::screen::Shelf {
                title: empty.title,
                cards: vec![leanback::screen::ShelfCard { title: empty.hint.unwrap_or_default(), subtitle: String::new(), art_url: None, play: None, ..Default::default() }],
                focus: Some(0),
            }]);
        }
        let focus_id = self.0.graph().focused();
        Some(
            self.0
                .groups()
                .iter()
                .enumerate()
                .map(|(r, g)| {
                    let cards = g
                        .tiles
                        .iter()
                        .enumerate()
                        .map(|(c, t)| leanback::screen::ShelfCard {
                            title: t.title.clone(),
                            subtitle: t.subtitle.clone().unwrap_or_default(),
                            art_url: t.art_url.clone(),
                            play: None, ..Default::default()
                        })
                        .collect();
                    let focus = focus_id.and_then(|id| {
                        let id = id as usize;
                        (id / 100 == r).then_some(id % 100)
                    });
                    leanback::screen::Shelf { title: format!("{:?}", g.source), cards, focus }
                })
                .collect(),
        )
    }
}

fn browse_tiles_for(route: &Route) -> Vec<Tile> {
    match route {
        // Until Jellyfin browse is wired in-process, surface YouTube-new / Live as something to open.
        Route::Movies => youtube_new_tiles(40),
        Route::Shows => pluto_live_tiles(40),
        Route::Bookmarks => Vec::new(),
        _ => Vec::new(),
    }
}

pub struct VideoApp {
    allow_external: bool,
}

impl VideoApp {
    pub fn new(allow_external: bool) -> Self {
        Self { allow_external }
    }
}

impl LeanbackApp for VideoApp {
    fn id(&self) -> AppId {
        AppId::Video
    }

    fn root_screen(&mut self) -> Box<dyn Screen> {
        maybe_refresh_youtube_feed();
        Box::new(HostedVideoHome(HomeScreen::new(&home_inputs(), self.allow_external)))
    }

    fn open(&mut self, route: &Route) -> Option<Box<dyn Screen>> {
        Some(match route {
            // Movies and TV are the household's Jellyfin library, as posters.
            // Movies is one film at a time, large, with everything the server knows; Left and Right move between them.
            Route::Movies => Box::new(super::movie_screen::MovieScreen::new()),
            Route::Shows => Box::new(super::jf_screen::JfScreen::new(super::jf_screen::What::Tv)),
            Route::Home => self.root_screen(),
            // A show: its episodes, one at a time.
            Route::Other(s) if s.starts_with(super::episode_screen::ROUTE_PREFIX) => {
                Box::new(super::series_screen::SeriesScreen::new(route.clone(), &s[super::episode_screen::ROUTE_PREFIX.len()..]))
            }
            Route::Bookmarks => {
                Box::new(HostedBrowse(BrowseScreen::new(route.clone(), browse_tiles_for(route), 5)))
            }
            Route::LiveGuide => crate::live::open_live_guide(),
            // YouTube is a channel guide: the subscriptions are the channels and their posts are the programming.
            Route::YouTubeGuide => crate::yt_guide::open(),
            Route::Search => Box::new(HostedSearch(SearchScreen::new(Box::new(|_q| Vec::new()), self.allow_external), None)),
            Route::Playback => Box::new(HostedPlayback(PlaybackScreen::new(Context::Live))),
            Route::Other(s) if s.starts_with("youtube:watch:") => {
                Box::new(HostedPlayback(PlaybackScreen::new(Context::Feed)))
            }
            Route::Other(s) if s == VIDEO_ROOT => self.root_screen(),
            // Unknown route: refuse (the host says so) instead of opening another copy of the hub.
            _ => return None,
        })
    }

    fn rail_entries(&self) -> Vec<RailEntry> {
        // Round 3 Q5–7 / W1141: Video sources on the Home rail (Photos dropped). Estuary Video home
        // remains reachable via Movies (library hub).
        let ok = self.allow_external;
        vec![
            RailEntry {
                id: "search".into(),
                label: "Search".into(),
                app: AppId::Video,
                route: Route::Search,
                allowed_when_restricted: true,
            },
            RailEntry {
                id: "movies".into(),
                label: "Movies".into(),
                app: AppId::Video,
                route: Route::Movies,
                allowed_when_restricted: true,
            },
            RailEntry {
                id: "tv".into(),
                label: "TV".into(),
                app: AppId::Video,
                route: Route::Shows,
                allowed_when_restricted: true,
            },
            RailEntry {
                id: "live".into(),
                label: "Live TV".into(),
                app: AppId::Video,
                route: Route::LiveGuide,
                allowed_when_restricted: ok,
            },
            RailEntry {
                id: "youtube".into(),
                label: "YouTube".into(),
                app: AppId::Video,
                route: Route::YouTubeGuide,
                allowed_when_restricted: ok,
            },
        ]
    }
}

fn video_id_of_key(key: &str) -> Option<String> {
    let id = key.split('|').nth(1).unwrap_or(key);
    let id = id.strip_prefix("yt:").unwrap_or(id);
    (!id.is_empty()).then(|| id.to_string())
}

/// Red on a YouTube card. Local list only; YouTube is not told.
pub fn toggle_watch_later(key: &str) -> String {
    let Some(vid) = video_id_of_key(key) else {
        return "That is not a video".into();
    };
    let entry = nv::ytfeed::load_cache(&nv::ytfeed::cache_path()).and_then(|c| c.entries.into_iter().find(|e| e.video_id == vid));
    let saved = match entry {
        Some(e) => nv::ytlater::Saved {
            video_id: vid,
            title: e.title,
            channel: e.channel,
            channel_id: e.channel_id,
            at: now_unix(),
            published: e.published,
        },
        None => nv::ytlater::Saved { video_id: vid, title: String::new(), channel: String::new(), channel_id: String::new(), at: now_unix(), published: 0 },
    };
    let path = nv::ytlater::path();
    let mut later = nv::ytlater::Later::load(&path);
    let on = later.toggle(saved);
    let _ = later.save(&path);
    if on { "Added to Watch later" } else { "Removed from Watch later" }.into()
}

/// Yellow on a YouTube card. A local mark; YouTube is not told.
pub fn toggle_watched(key: &str) -> String {
    let Some(vid) = video_id_of_key(key) else {
        return "That is not a video".into();
    };
    let path = nv::ytaccount::path();
    let mut acct = nv::ytaccount::load(&path);
    let now_watched = !acct.watched.iter().any(|w| w == &vid);
    if acct.set_watched(&vid, now_watched) {
        let _ = nv::ytaccount::save(&path, &acct);
    }
    if now_watched {
        let lpath = nv::ytlater::path();
        let mut later = nv::ytlater::Later::load(&lpath);
        if later.remove(&vid) {
            let _ = later.save(&lpath);
        }
    }
    if now_watched { "Marked watched" } else { "Marked unwatched" }.into()
}
