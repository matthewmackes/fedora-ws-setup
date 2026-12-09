//! Movies and TV from the household's Jellyfin: connect with the login the TV already holds, build the shelves, and turn an item into a
//! stream. Everything here blocks on the network: callers run it on a worker thread.

use leanback::screen::{Shelf, ShelfCard};
use leanback::status::{status_for, CardStatus};
use nv::backend::{JellyfinVideo, PlayOpts, VideoBackend};
use nv::model::{Item, ItemKind, ItemQuery};
use std::sync::{Arc, Mutex};

static BACKEND: Mutex<Option<Arc<JellyfinVideo>>> = Mutex::new(None);

/// What a card carries so OK can play it.
pub const PLAY_PREFIX: &str = "jf:";

/// The connected server (kept for the next call). The saved sign-in is used; no password is asked for here.
pub fn backend() -> Result<Arc<JellyfinVideo>, String> {
    if let Some(b) = BACKEND.lock().ok().and_then(|g| g.clone()) {
        return Ok(b);
    }
    let candidates = nv::places::load_manual();
    let c = candidates.iter().find(|c| c.kind == mde_media_core::model::BackendKind::Jellyfin).ok_or_else(|| "No video server is set up. Add one in Settings.".to_string())?;
    match nv::auth::connect(c, None, &nv::auth::SessionStore::new()) {
        Ok(nv::auth::Connect::Ready(be)) => {
            let be = Arc::new(be);
            if let Ok(mut g) = BACKEND.lock() {
                *g = Some(be.clone());
            }
            Ok(be)
        }
        Ok(nv::auth::Connect::NeedPassword) => Err("The video server needs you to sign in (Settings, Accounts and Servers).".into()),
        Err(e) => Err(format!("Cannot reach the video server: {e:#}")),
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn art(be: &JellyfinVideo, item: &Item) -> Option<String> {
    // An episode is shown by its show's poster, never by a frame from the episode itself.
    if item.kind == ItemKind::Episode {
        if let Some(show) = item.series_id.as_deref() {
            return be.image_url(show, "Primary", 0, 450);
        }
    }
    be.image_url(&item.id, "Primary", 0, 450)
}

/// A line under the title: year and length for a movie, "S2 E4 · Show" for an episode.
pub fn subtitle(item: &Item) -> String {
    match item.kind {
        ItemKind::Episode => {
            let se = match (item.season_number, item.episode_number) {
                (Some(s), Some(e)) => format!("S{s} E{e}"),
                (None, Some(e)) => format!("E{e}"),
                _ => String::new(),
            };
            [se, item.series_name.clone().unwrap_or_default()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" \u{b7} ")
        }
        ItemKind::Series => {
            let seasons = item.child_count.map(|n| format!("{n} season{}", if n == 1 { "" } else { "s" }));
            // The unwatched count is the badge on the poster, not text here.
            seasons.unwrap_or_default()
        }
        _ => {
            let year = item.year.map(|y| y.to_string()).unwrap_or_default();
            let len = item.runtime_secs.filter(|s| *s > 0).map(|s| format!("{} min", s / 60)).unwrap_or_default();
            [year, len].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" \u{b7} ")
        }
    }
}

/// The status colour for TV (movies carry none: the owner chose to leave them plain).
fn status(item: &Item, show: bool) -> CardStatus {
    if !show {
        return CardStatus::None;
    }
    let age = (item.added > 0).then(|| (now() - item.added) / 86_400);
    status_for(age, item.resume_secs, item.runtime_secs.unwrap_or(0), item.played)
}

/// One line of facts for a poster card: year, the first genres, the community rating, the studio. Pure.
pub fn facts(item: &Item) -> String {
    let mut bits: Vec<String> = Vec::new();
    if let Some(y) = item.year.filter(|y| *y > 0) {
        bits.push(y.to_string());
    }
    if !item.genres.is_empty() {
        bits.push(item.genres.iter().take(2).cloned().collect::<Vec<_>>().join(", "));
    }
    if let Some(r) = item.community_rating.filter(|r| *r > 0.0) {
        bits.push(format!("\u{2605}\u{a0}{r:.1}"));
    }
    if let Some(s) = item.studios.first().filter(|s| !s.is_empty()) {
        bits.push(s.clone());
    }
    bits.join("  \u{b7}  ")
}

fn card(be: &JellyfinVideo, item: &Item, show_status: bool) -> ShelfCard {
    ShelfCard {
        title: if item.kind == ItemKind::Episode { item.title.clone() } else { item.title.clone() },
        subtitle: subtitle(item),
        art_url: art(be, item),
        play: Some(if item.kind == ItemKind::Series { format!("show:{}", show_spec("Jellyfin", &item.id)) } else { format!("{PLAY_PREFIX}{}", item.id) }),
        status: status(item, show_status),
        badge: (item.kind == ItemKind::Series).then_some(item.unplayed).flatten().filter(|n| *n > 0).map(|n| n.to_string()),
        facts: facts(item),
        blurb: item.overview.trim().to_string(),
    }
}

fn shelf(title: &str, be: &JellyfinVideo, items: &[Item], show_status: bool) -> Option<Shelf> {
    let cards: Vec<ShelfCard> = items.iter().map(|i| card(be, i, show_status)).collect();
    (!cards.is_empty()).then(|| Shelf { title: title.to_string(), cards, focus: None })
}

/// What was added to the server lately, films and shows together (newest first within each): the Home feed's "new on your server".
pub fn recent_cards(limit: u32) -> Vec<ShelfCard> {
    let Ok(be) = backend() else { return Vec::new() };
    let mut out = Vec::new();
    for kind in ["movies", "tvshows"] {
        if let Some(l) = library_of(&be, kind) {
            out.extend(be.latest(&l, limit as _).unwrap_or_default().iter().map(|i| card(&be, i, false)));
        }
    }
    out
}

/// The newest items with when each was added (unix seconds), for the "added in the last 24 hours" frame. Read only.
pub fn recent_cards_dated(limit: u32) -> Vec<(ShelfCard, i64)> {
    let Ok(be) = backend() else { return Vec::new() };
    let mut out = Vec::new();
    for kind in ["movies", "tvshows"] {
        if let Some(l) = library_of(&be, kind) {
            out.extend(be.latest(&l, limit as _).unwrap_or_default().iter().map(|i| (card(&be, i, false), i.added)));
        }
    }
    out
}

/// What was being watched, newest first (films and episodes). Read only.
pub fn resume_cards(limit: usize) -> Vec<ShelfCard> {
    let Ok(be) = backend() else { return Vec::new() };
    be.resume(limit as _).unwrap_or_default().iter().filter(|i| matches!(i.kind, ItemKind::Movie | ItemKind::Episode)).map(|i| card(&be, i, true)).collect()
}

fn library_of(be: &JellyfinVideo, kind: &str) -> Option<String> {
    be.libraries().ok()?.into_iter().find(|l| l.collection_type == kind).map(|l| l.id)
}

/// Everything the single-movie page shows about one film.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Movie {
    pub id: String,
    pub title: String,
    pub year: Option<i32>,
    pub runtime_min: Option<u64>,
    pub rating: Option<String>,
    pub community: Option<f32>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub overview: String,
    pub directors: Vec<String>,
    pub writers: Vec<String>,
    /// "Actor as Role" lines, the billed cast first.
    pub cast: Vec<String>,
    pub art: Option<String>,
    pub resume_secs: u64,
    pub played: bool,
    pub continuing: bool,
    pub added: i64,
    /// "" for a film on your server, else the service it streams from ("Pluto", "Internet Archive").
    pub source: String,
    /// What OK plays: Jellyfin id, or (service, id) for a streamed title.
    pub play: PlaySpec,
    /// The same film on a service, when it is also on your server: (service, id).
    pub also: Vec<(String, String)>,
    /// What the file is: "4K", "HDR10", "H.265", "Dolby Atmos"... (only what the server reports).
    #[serde(default)]
    pub badges: Vec<String>,
    /// The Jellyfin collection this film belongs to, when it has company: its id, its name, this film's place and how many there are.
    #[serde(default)]
    pub collection: Option<FilmCollection>,
    /// Radarr's word for a film that is not on the server yet ("Downloading 42%", "Wanted, searching", "Not released yet").
    #[serde(default)]
    pub pending: Option<String>,
}

/// A film's place in a collection (a trilogy, a franchise).
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct FilmCollection {
    pub id: String,
    pub name: String,
    /// 1-based.
    pub part: usize,
    pub of: usize,
}

/// Where a film plays from.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub enum PlaySpec {
    #[default]
    Local,
    Service(String, String),
}

pub fn movie_from(be: &JellyfinVideo, item: &Item, continuing: bool) -> Movie {
    let of = |kind: &str| item.people.iter().filter(|p| p.kind.eq_ignore_ascii_case(kind)).map(|p| p.name.clone()).collect::<Vec<_>>();
    Movie {
        id: item.id.clone(),
        title: item.title.clone(),
        year: item.year,
        runtime_min: item.runtime_secs.filter(|s| *s > 0).map(|s| s / 60),
        rating: item.rating.clone().filter(|r| !r.is_empty()),
        community: item.community_rating.filter(|r| *r > 0.0),
        genres: item.genres.clone(),
        studios: item.studios.clone(),
        overview: item.overview.clone(),
        directors: of("Director"),
        writers: of("Writer"),
        cast: item.people.iter().filter(|p| p.kind.eq_ignore_ascii_case("Actor")).take(10).map(|p| if p.role.is_empty() { p.name.clone() } else { format!("{} as {}", p.name, p.role) }).collect(),
        art: art(be, item),
        resume_secs: if item.played { 0 } else { item.resume_secs },
        played: item.played,
        continuing,
        added: item.added,
        source: String::new(),
        play: PlaySpec::Local,
        also: Vec::new(),
        badges: item.media.brands().iter().map(|b| b.label.to_string()).collect(),
        collection: None,
        pending: None,
    }
}

/// A streamed film as a page of the single-movie pager.
pub fn movie_from_vod(t: &nv::vod::VodTitle) -> Movie {
    Movie {
        id: t.id.clone(),
        title: t.title.clone(),
        year: t.year,
        runtime_min: (t.runtime_min > 0).then_some(t.runtime_min),
        rating: t.rating.clone(),
        genres: t.genre.clone().into_iter().collect(),
        overview: t.overview.clone(),
        art: t.art.clone(),
        source: t.source.clone(),
        play: PlaySpec::Service(t.source.clone(), t.id.clone()),
        ..Default::default()
    }
}

/// Add the streaming films to the list. A film that is also on your server stays one entry (yours) with "Also on Pluto"; the rest are added after it.
pub fn merge_vod(movies: &mut Vec<Movie>, vod: &[nv::vod::VodTitle]) -> usize {
    let mut by_title: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
    for (i, m) in movies.iter().enumerate() {
        by_title.entry(normalize(&m.title).0).or_default().push(i);
    }
    let mut added = 0;
    for t in vod.iter().filter(|t| t.kind == nv::vod::Kind::Movie) {
        let (key, in_title) = normalize(&t.title);
        let year = t.year.or(in_title);
        let own = by_title.get(&key).and_then(|idx| {
            idx.iter().copied().find(|i| match (year, movies[*i].year) {
                (Some(y), Some(my)) => (y - my).abs() <= 1,
                (None, _) => idx.len() == 1,
                _ => false,
            })
        });
        match own {
            Some(i) if movies[i].source.is_empty() => {
                if !movies[i].also.iter().any(|(s, _)| *s == t.source) {
                    movies[i].also.push((t.source.clone(), t.id.clone()));
                }
            }
            // Already added from another service: one entry per film.
            Some(_) => {}
            None => {
                movies.push(movie_from_vod(t));
                by_title.entry(key).or_default().push(movies.len() - 1);
                added += 1;
            }
        }
    }
    added
}

/// The films for the single-movie page, filled in page by page: the ones in progress first, then the rest A to Z.
#[derive(Debug, Default)]
pub struct MovieList {
    pub movies: Vec<Movie>,
    /// How many films the server has (known after the first page), so "3 of 2045" is right while the rest are still arriving.
    pub total: usize,
    pub done: bool,
    pub error: Option<String>,
}

/// Films fetched per request.
pub const PAGE: u64 = 200;

/// Fill `list` from the server (blocking; run it on a worker thread). Each page is added as it arrives so the page can be used at once.
fn fetch_movies(list: &Mutex<MovieList>) {
    let fail = |why: String| {
        if let Ok(mut g) = list.lock() {
            g.error = Some(why);
            g.done = true;
        }
    };
    let be = match backend() {
        Ok(b) => b,
        Err(e) => return fail(e),
    };
    let lib = library_of(&be, "movies");
    for item in be.resume(30).unwrap_or_default().into_iter().filter(|i| i.kind == ItemKind::Movie) {
        // The resume list does not carry every detail: ask for the whole item.
        let full = be.item(&item.id).unwrap_or(item);
        if let Ok(mut g) = list.lock() {
            if !g.movies.iter().any(|m| m.id == full.id) {
                g.movies.push(movie_from(&be, &full, true));
            }
        }
    }
    let mut start = 0u64;
    loop {
        let q = ItemQuery { parent_id: lib.clone(), kinds: vec![ItemKind::Movie], sort_by: Some("SortName".into()), start, limit: PAGE, ..Default::default() };
        let page = match be.items(&q) {
            Ok(p) => p,
            Err(e) => {
                // Keep what is already there; only say so when there is nothing to show.
                if list.lock().map(|g| g.movies.is_empty()).unwrap_or(true) {
                    return fail(format!("Cannot read the movies: {e:#}"));
                }
                break;
            }
        };
        let got = page.items.len() as u64;
        if let Ok(mut g) = list.lock() {
            let resuming = g.movies.len();
            g.total = (page.total as usize).max(resuming);
            for item in page.items {
                if !g.movies.iter().any(|m| m.id == item.id) {
                    g.movies.push(movie_from(&be, &item, false));
                }
            }
        }
        start += got;
        if got == 0 || start >= page.total {
            break;
        }
    }
    if let Ok(mut g) = list.lock() {
        let vod = vod_titles();
        if !vod.is_empty() {
            merge_vod(&mut g.movies, &vod);
        }
        g.done = true;
        if g.movies.is_empty() {
            g.error = Some("No movies on the server yet.".into());
        }
        g.total = g.movies.len();
    }
}

fn movies_cache_path() -> std::path::PathBuf {
    dirs::cache_dir().unwrap_or_else(|| std::path::PathBuf::from(".")).join("neighbourhood-video").join("movies-list.json")
}

fn last_movie_path() -> std::path::PathBuf {
    dirs::state_dir().or_else(dirs::data_local_dir).unwrap_or_else(|| std::path::PathBuf::from(".")).join("neighbourhood-video").join("movies-last.txt")
}

/// The film the Movies page was last on (its Jellyfin id or streaming id).
pub fn last_movie() -> Option<String> {
    std::fs::read_to_string(last_movie_path()).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

pub fn remember_movie(id: &str) {
    let path = last_movie_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, id);
}

/// Put the films Radarr is after at the end of the list (once, whatever the list already holds).
pub fn append_wanted(movies: &mut Vec<Movie>) {
    movies.retain(|m| m.pending.is_none());
    let config = mde_media_core::arr::Config::load(&mde_media_core::arr::config_path());
    if config.radarr.is_none() {
        return;
    }
    let have: std::collections::HashSet<String> = movies.iter().map(|m| normalize(&m.title).0).collect();
    for w in mde_media_core::arr::Client::new(config).wanted_films() {
        if have.contains(&normalize(&w.title).0) {
            continue;
        }
        movies.push(Movie {
            id: format!("radarr:{}:{}", w.title, w.year.unwrap_or(0)),
            title: w.title,
            year: w.year.map(|y| y as i32),
            overview: w.overview,
            art: w.poster,
            pending: Some(w.state),
            source: "Radarr".into(),
            ..Default::default()
        });
    }
}

/// Jellyfin's collections: which films belong to one with company, and where they stand in it (release order).
fn collections_of(be: &JellyfinVideo) -> std::collections::HashMap<String, FilmCollection> {
    let mut out = std::collections::HashMap::new();
    let lib = library_of(be, "boxsets");
    let q = ItemQuery { parent_id: lib, kinds: vec![ItemKind::Collection], sort_by: Some("SortName".into()), limit: 200, ..Default::default() };
    let Ok(sets) = be.items(&q) else { return out };
    for set in sets.items.into_iter().filter(|i| i.kind == ItemKind::Collection) {
        let q = ItemQuery { parent_id: Some(set.id.clone()), kinds: vec![ItemKind::Movie], sort_by: Some("PremiereDate".into()), limit: 100, ..Default::default() };
        let Ok(members) = be.items(&q) else { continue };
        let of = members.items.len();
        if of < 2 {
            continue;
        }
        for (i, m) in members.items.iter().enumerate() {
            out.entry(m.id.clone()).or_insert(FilmCollection { id: set.id.clone(), name: set.title.clone(), part: i + 1, of });
        }
    }
    out
}

/// Fill `list` from the server (blocking; run it on a worker thread). The last list is shown at once from disk while the server is asked again.
pub fn load_movies(list: &Mutex<MovieList>) {
    let cached: Option<Vec<Movie>> = std::fs::read_to_string(movies_cache_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(|v: &Vec<Movie>| !v.is_empty());
    let Some(cached) = cached else {
        fetch_movies(list);
        finish_movies(list);
        return;
    };
    if let Ok(mut g) = list.lock() {
        g.total = cached.len();
        g.movies = cached;
        g.done = true;
    }
    let fresh = Mutex::new(MovieList::default());
    fetch_movies(&fresh);
    let f = fresh.into_inner().unwrap_or_default();
    if f.error.is_none() && !f.movies.is_empty() {
        if let Ok(mut g) = list.lock() {
            g.total = f.movies.len();
            g.movies = f.movies;
        }
        finish_movies(list);
    }
}

/// Collections and Radarr's films go on last, and the list is saved for the next visit.
fn finish_movies(list: &Mutex<MovieList>) {
    let mut movies = list.lock().map(|g| g.movies.clone()).unwrap_or_default();
    if movies.is_empty() {
        return;
    }
    if let Ok(be) = backend() {
        let sets = collections_of(&be);
        for m in movies.iter_mut().filter(|m| m.source.is_empty()) {
            m.collection = sets.get(&m.id).cloned();
        }
    }
    if let Ok(text) = serde_json::to_string(&movies) {
        let path = movies_cache_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, text);
    }
    append_wanted(&mut movies);
    if let Ok(mut g) = list.lock() {
        g.total = movies.len();
        g.movies = movies;
        g.done = true;
    }
}

/// The trailer stored on the server for this film, ready to play (`None` when it has none, so the caller can fall back to YouTube).
pub fn local_trailer(film_id: &str) -> Option<Ready> {
    let be = backend().ok()?;
    let t = be.local_trailers(film_id).ok()?.into_iter().next()?;
    ready(&t.id).ok()
}

/// Movies: what you were watching, what was added lately, and everything A to Z.
pub fn movie_shelves() -> Result<Vec<Shelf>, String> {
    let be = backend()?;
    let lib = library_of(&be, "movies");
    let mut shelves = Vec::new();
    let resume: Vec<Item> = be.resume(30).unwrap_or_default().into_iter().filter(|i| i.kind == ItemKind::Movie).collect();
    shelves.extend(shelf("Continue watching", &be, &resume, false));
    if let Some(l) = &lib {
        shelves.extend(shelf("Recently added", &be, &be.latest(l, 24).unwrap_or_default(), false));
    }
    let q = ItemQuery { parent_id: lib, kinds: vec![ItemKind::Movie], sort_by: Some("SortName".into()), limit: 120, ..Default::default() };
    shelves.extend(shelf("All movies", &be, &be.items(&q).map(|p| p.items).unwrap_or_default(), false));
    if shelves.is_empty() {
        return Err("No movies on the server yet.".into());
    }
    Ok(shelves)
}

/// Made-up shows for looking at the layout (see `MDE_TV_SAMPLE`).
fn sample_shelves() -> Vec<Shelf> {
    let card = |t: &str, sub: &str, facts: &str, blurb: &str, badge: Option<&str>| ShelfCard { title: t.into(), subtitle: sub.into(), facts: facts.into(), blurb: blurb.into(), badge: badge.map(str::to_string), play: Some("show:x".into()), ..Default::default() };
    let long = "A washed-up detective returns to the small town he left behind to look into a decades-old disappearance, and finds that nobody there is quite who they claimed to be. Old friends, older secrets.";
    let mk = |title: &str| Shelf { title: title.into(), cards: vec![
        card("The Long Harbour", "4 seasons", "2019  \u{b7}  Drama, Crime  \u{b7}  \u{2605} 8.1  \u{b7}  HBO", long, Some("3")),
        card("Quiet Orbit", "2 seasons", "2022  \u{b7}  Sci-Fi  \u{b7}  \u{2605} 7.6", "Four engineers on a failing station.", None),
        card("Brass & Bone", "1 season", "2024  \u{b7}  Comedy, Fantasy  \u{b7}  Netflix", long, Some("8")),
        card("Nine Lives of Tom Finch", "6 seasons", "2014  \u{b7}  Mystery, Drama  \u{b7}  \u{2605} 8.9  \u{b7}  BBC", long, None),
        card("Last Light", "3 seasons", "2020  \u{b7}  Thriller", long, None),
    ], focus: None };
    vec![mk("New episodes"), mk("Shows \u{b7} A"), mk("Shows \u{b7} B")]
}

/// TV: what is new, then Continue watching (part-watched episodes, by the owner's choice), then the shows themselves.
pub fn tv_shelves() -> Result<Vec<Shelf>, String> {
    // Development only: `MDE_TV_SAMPLE=1` fills the page with made-up shows (no server), so the layout can be photographed.
    if std::env::var_os("MDE_TV_SAMPLE").is_some() {
        return Ok(sample_shelves());
    }
    let be = backend()?;
    let lib = library_of(&be, "tvshows");
    let mut shelves = Vec::new();
    if let Some(l) = &lib {
        shelves.extend(shelf("New episodes", &be, &be.latest(l, 24).unwrap_or_default(), true));
    }
    let resume: Vec<Item> = be.resume(30).unwrap_or_default().into_iter().filter(|i| i.kind == ItemKind::Episode).collect();
    shelves.extend(shelf("Continue watching", &be, &resume, true));
    let q = ItemQuery { parent_id: lib, kinds: vec![ItemKind::Series], sort_by: Some("SortName".into()), limit: 3000, ..Default::default() };
    // One shelf per first letter, so Down is the letter jump through a library of thousands.
    for (letter, items) in group_by_letter(be.items(&q).map(|p| p.items).unwrap_or_default()) {
        shelves.extend(shelf(&format!("Shows \u{b7} {letter}"), &be, &items, false));
    }
    shelves.extend(streaming_shelves());
    if shelves.is_empty() {
        return Err("No TV shows on the server yet.".into());
    }
    Ok(shelves)
}

/// What to play for an item id: the stream address, a title line, where to resume, the item's summary and its picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Ready {
    pub item_id: String,
    pub url: String,
    pub title: String,
    pub subtitle: String,
    pub overview: String,
    pub art: Option<String>,
    pub resume_secs: u64,
    pub runtime_secs: u64,
    pub play_session_id: String,
    pub media_source_id: String,
    /// "Jellyfin", "Pluto", "Internet Archive"...
    pub source_name: String,
    /// Only Jellyfin is told how far along it is.
    pub reports: bool,
    /// A Jellyfin episode's show and place, `<series id>|<season>|<episode>`: what plays after it (Q16).
    pub series: Option<String>,
}

impl Ready {
    /// The `JFPLAY:` message that carries this to the UI thread.
    pub fn to_message(&self) -> String {
        format!(
            "JFPLAY:{}",
            serde_json::json!({"item_id": self.item_id, "url": self.url, "title": self.title, "subtitle": self.subtitle, "overview": self.overview, "art": self.art,
                "resume": self.resume_secs, "runtime": self.runtime_secs, "session": self.play_session_id, "source": self.media_source_id, "source_name": self.source_name,
                "reports": self.reports, "series": self.series})
        )
    }
}

/// The episode after `(season, number)` that is on the server (a missing one has no item, so it is skipped), as its item id.
/// Regular episodes go on to regular episodes; specials never follow a regular one.
pub fn next_after(series_id: &str, season: u32, number: u32) -> Result<Option<String>, String> {
    if let Some(show) = series_id.strip_prefix(PLUTO_SERIES) {
        let mut eps: Vec<(u32, u32, String)> = PLUTO_POS.lock().map_err(|_| "busy".to_string())?.iter().filter(|(_, s, _, _)| s == show).map(|(e, _, s, n)| (*s, *n, e.clone())).collect();
        eps.sort();
        return Ok(pick_next(&eps.iter().map(|(s, n, e)| (*s, *n, e.as_str())).collect::<Vec<_>>(), season, number).map(str::to_string));
    }
    let be = backend()?;
    let mut eps: Vec<Item> = be.episodes(series_id, None).map_err(|e| format!("{e:#}"))?;
    eps.sort_by_key(|e| (e.season_number.unwrap_or(0), e.episode_number.unwrap_or(0)));
    Ok(pick_next(&eps.iter().map(|e| (e.season_number.unwrap_or(0), e.episode_number.unwrap_or(0), e.id.as_str())).collect::<Vec<_>>(), season, number).map(str::to_string))
}

pub fn pick_next<'a>(sorted: &[(u32, u32, &'a str)], season: u32, number: u32) -> Option<&'a str> {
    sorted.iter().find(|(s, n, _)| (*s, *n) > (season, number) && (*s != 0 || season == 0)).map(|(_, _, id)| *id)
}

/// A show plays its next unwatched episode (or the one in progress); anything else plays itself.
fn playable(be: &JellyfinVideo, item: Item) -> Result<Item, String> {
    if item.kind != ItemKind::Series {
        return Ok(item);
    }
    let eps = be.episodes(&item.id, None).map_err(|e| format!("{e:#}"))?;
    eps.iter().find(|e| e.resume_secs > 0 && !e.played).or_else(|| eps.iter().find(|e| !e.played)).or_else(|| eps.first()).cloned().ok_or_else(|| "That show has no episodes".to_string())
}

/// The episode that follows `(season, number)`, ready to play: on the server, or on Pluto for a Pluto show. `None` when it was the last.
pub fn next_ready(series_id: &str, season: u32, number: u32) -> Result<Option<Ready>, String> {
    match next_after(series_id, season, number)? {
        Some(id) if series_id.starts_with(PLUTO_SERIES) => vod_ready(nv::vod::PLUTO, &id).map(Some),
        Some(id) => ready(&id).map(Some),
        None => Ok(None),
    }
}

/// What the player column shows besides the synopsis: facts under the title, and credits under the synopsis.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    /// "Comedy  \u{b7}  \u{2605} 6.4  \u{b7}  PG-13  \u{b7}  A24".
    pub line: String,
    /// "1080p  \u{b7}  H.264  \u{b7}  AAC 5.1".
    pub tech: String,
    pub credits: Vec<String>,
}

static FACTS: Mutex<Option<std::collections::HashMap<String, Option<Facts>>>> = Mutex::new(None);

pub fn facts_of(item: &Item) -> Facts {
    let mut line: Vec<String> = Vec::new();
    if !item.genres.is_empty() {
        line.push(item.genres.iter().take(3).cloned().collect::<Vec<_>>().join(", "));
    }
    if let Some(r) = item.community_rating {
        line.push(format!("\u{2605} {r:.1}"));
    }
    if let Some(r) = &item.rating {
        line.push(r.clone());
    }
    if let Some(s) = item.studios.first() {
        line.push(s.clone());
    }
    let m = &item.media;
    let mut tech: Vec<String> = Vec::new();
    if let Some(h) = m.height {
        tech.push(if h >= 2000 { "4K".into() } else if h >= 1000 { "1080p".into() } else if h >= 700 { "720p".into() } else { format!("{h}p") });
    }
    if let Some(h) = &m.hdr {
        tech.push(h.to_uppercase());
    }
    if let Some(c) = &m.video_codec {
        tech.push(match c.as_str() { "h264" => "H.264".into(), "hevc" => "HEVC".into(), o => o.to_uppercase() });
    }
    if let Some(a) = &m.audio_codec {
        tech.push(match m.channels { Some(6) => format!("{} 5.1", a.to_uppercase()), Some(8) => format!("{} 7.1", a.to_uppercase()), _ => a.to_uppercase() });
    }
    let named = |kind: &str| item.people.iter().filter(|p| p.kind == kind).map(|p| p.name.clone()).collect::<Vec<_>>();
    let mut credits = Vec::new();
    let d = named("Director");
    if !d.is_empty() {
        credits.push(format!("Directed by {}", d.join(", ")));
    }
    let w = named("Writer");
    if !w.is_empty() {
        credits.push(format!("Written by {}", w.into_iter().take(3).collect::<Vec<_>>().join(", ")));
    }
    let c: Vec<String> = item.people.iter().filter(|p| p.kind == "Actor").take(5).map(|p| p.name.clone()).collect();
    if !c.is_empty() {
        credits.push(format!("Starring {}", c.join(", ")));
    }
    Facts { line: line.join("  \u{b7}  "), tech: tech.join("  \u{b7}  "), credits }
}

/// The facts of an item for the player column: from the cache, or `None` while they are fetched in the background (asked once).
pub fn facts_cached(id: &str) -> Option<Facts> {
    let mut g = FACTS.lock().ok()?;
    let map = g.get_or_insert_with(Default::default);
    if let Some(v) = map.get(id) {
        return v.clone();
    }
    map.insert(id.to_string(), None);
    let id = id.to_string();
    std::thread::spawn(move || {
        if let Some(f) = backend().ok().and_then(|be| be.item(&id).ok()).map(|it| facts_of(&it)) {
            if let Ok(mut g) = FACTS.lock() {
                g.get_or_insert_with(Default::default).insert(id, Some(f));
            }
        }
    });
    None
}

pub fn ready(id: &str) -> Result<Ready, String> {
    let be = backend()?;
    let item = playable(&be, be.item(id).map_err(|e| format!("{e:#}"))?)?;
    let caps = nv::profile::Capabilities::from_factories(&["avdec_h264", "avdec_aac", "avdec_mp3", "avdec_ac3", "avdec_eac3", "avdec_mpeg4", "avdec_hevc", "avdec_opus", "avdec_vp9"]);
    let profile = nv::profile::device_profile(&caps, 0);
    let plan = be.playback_info(&item.id, &profile, &PlayOpts::default()).map_err(|e| format!("{e:#}"))?;
    Ok(Ready {
        item_id: item.id.clone(),
        url: plan.url,
        title: item.title.clone(),
        subtitle: subtitle(&item),
        overview: item.overview.clone(),
        art: art(&be, &item),
        resume_secs: if item.played { 0 } else { item.resume_secs },
        runtime_secs: item.runtime_secs.unwrap_or(0),
        play_session_id: plan.play_session_id,
        media_source_id: plan.media_source_id,
        source_name: "Jellyfin".into(),
        reports: true,
        series: match (item.kind, item.series_id.as_deref(), item.season_number, item.episode_number) {
            (ItemKind::Episode, Some(sid), Some(s), Some(e)) => Some(format!("{sid}|{s}|{e}")),
            _ => None,
        },
    })
}

/// Where each Pluto episode was left, kept in `~/.local/state/mde/vod-progress.json`: id -> (seconds, watched).
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Progress(std::collections::BTreeMap<String, (u64, bool)>);

pub fn progress_path() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state/mde/vod-progress.json")
}

impl Progress {
    pub fn load(path: &std::path::Path) -> Self {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    pub fn save(&self, path: &std::path::Path) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(t) = serde_json::to_string(self) {
            let _ = std::fs::write(path, t);
        }
    }
    /// Past 90 % of the length (or no length known and past the end) counts as watched and clears the resume point.
    pub fn record(&mut self, id: &str, pos: u64, runtime: u64) {
        let done = runtime > 0 && pos * 10 >= runtime * 9;
        self.0.insert(id.to_string(), (if done { 0 } else { pos }, done || self.0.get(id).is_some_and(|x| x.1)));
    }
    /// (resume seconds, watched) for an episode.
    pub fn get(&self, id: &str) -> (u64, bool) {
        self.0.get(id).copied().unwrap_or((0, false))
    }
    pub fn set_watched(&mut self, id: &str, watched: bool) {
        self.0.insert(id.to_string(), (0, watched));
    }
}

/// What kind of report: the film started, it is part-way, or the viewer left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    Start,
    Progress { paused: bool },
    Stop,
}

/// Tell the server how far along playback is (it keeps the resume point and the watched mark). Blocks on the network.
pub fn report(r: &Ready, position_secs: u64, what: Report) {
    if !r.reports {
        // Pluto has no account here: its place is kept on this box (A5).
        if r.source_name == nv::vod::PLUTO && position_secs >= 5 {
            let mut book = Progress::load(&progress_path());
            book.record(&r.item_id, position_secs, r.runtime_secs);
            book.save(&progress_path());
        }
        return;
    }
    let Ok(be) = backend() else { return };
    let s = nv::backend::PlaySession { item_id: r.item_id.clone(), media_source_id: r.media_source_id.clone(), play_session_id: r.play_session_id.clone(), method: nv::model::PlayMethod::DirectPlay };
    let res = match what {
        Report::Start => be.report_start(&s, position_secs),
        Report::Progress { paused } => be.report_progress(&s, position_secs, paused),
        Report::Stop => be.report_stop(&s, position_secs),
    };
    if let Err(e) = res {
        tracing::warn!("could not report {what:?} to the video server: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn film_facts_name_genre_rating_picture_sound_and_credits() {
        let mut it = Item::default();
        it.genres = vec!["Comedy".into(), "Drama".into(), "Music".into(), "Extra".into()];
        it.community_rating = Some(6.44);
        it.rating = Some("PG-13".into());
        it.studios = vec!["A24".into()];
        it.media.height = Some(1080);
        it.media.video_codec = Some("h264".into());
        it.media.audio_codec = Some("eac3".into());
        it.media.channels = Some(6);
        it.people = vec![
            nv::model::Person { id: "1".into(), name: "Eric Abrams".into(), role: String::new(), kind: "Director".into() },
            nv::model::Person { id: "2".into(), name: "Jordan Jensen".into(), role: String::new(), kind: "Actor".into() },
        ];
        let f = facts_of(&it);
        assert_eq!(f.line, "Comedy, Drama, Music  \u{b7}  \u{2605} 6.4  \u{b7}  PG-13  \u{b7}  A24");
        assert_eq!(f.tech, "1080p  \u{b7}  H.264  \u{b7}  EAC3 5.1");
        assert_eq!(f.credits, ["Directed by Eric Abrams", "Starring Jordan Jensen"]);
        assert_eq!(facts_of(&Item::default()), Facts::default());
    }


    /// Read-only look at the real server with this machine's saved sign-in: `cargo test -p mde-leanback-app live_movies -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_movies_read_only() {
        let Ok(be) = backend() else {
            eprintln!("skipped: no saved Jellyfin sign-in on this machine");
            return;
        };
        let list = Mutex::new(MovieList::default());
        fetch_movies(&list);
        let sets = collections_of(&be);
        let g = list.lock().unwrap();
        let local: Vec<&Movie> = g.movies.iter().filter(|m| m.source.is_empty()).collect();
        eprintln!("films on the server: {} (continuing {}), with format badges: {}, in a collection: {} ({} collections)", local.len(), local.iter().filter(|m| m.continuing).count(), local.iter().filter(|m| !m.badges.is_empty()).count(), local.iter().filter(|m| sets.contains_key(&m.id)).count(), sets.values().map(|c| &c.id).collect::<std::collections::HashSet<_>>().len());
        if let Some(m) = local.iter().find(|m| !m.badges.is_empty()) {
            eprintln!("sample badges: {} -> {:?}", m.title, m.badges);
        }
        let with_trailer = local.iter().take(40).filter(|m| be.local_trailers(&m.id).map(|t| !t.is_empty()).unwrap_or(false)).count();
        eprintln!("of the first 40 films, with a stored trailer: {with_trailer}");
    }

    use super::*;

    #[test]
    fn shows_group_by_first_letter_with_symbols_and_digits_under_hash() {
        let it = |t: &str| Item { title: t.into(), ..Default::default() };
        let g = group_by_letter(vec![it("Zed"), it("alpha"), it("24"), it("Apple"), it("\"Quoted\"")]);
        let names: Vec<_> = g.iter().map(|(l, v)| (l.as_str(), v.len())).collect();
        assert_eq!(names, [("#", 1), ("A", 2), ("Q", 1), ("Z", 1)]);
    }

    #[test]
    fn pluto_progress_keeps_the_place_and_marks_watched_past_ninety_percent() {
        let dir = std::env::temp_dir().join(format!("mde-prog-{}", std::process::id()));
        let path = dir.join("p.json");
        let mut b = Progress::load(&path);
        b.record("e1", 600, 3000);
        b.record("e2", 2800, 3000);
        b.save(&path);
        let b = Progress::load(&path);
        assert_eq!(b.get("e1"), (600, false));
        assert_eq!(b.get("e2"), (0, true));
        assert_eq!(b.get("nope"), (0, false));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pluto_series_are_grouped_by_genre_biggest_first_a_to_z_and_capped() {
        let vt = |id: &str, title: &str, genre: Option<&str>| nv::vod::VodTitle { source: "Pluto".into(), id: id.into(), kind: nv::vod::Kind::Series, title: title.into(), year: None, overview: String::new(), runtime_min: 0, rating: None, genre: genre.map(str::to_string), art: None, stream: String::new() };
        let shelves = group_by_genre(vec![vt("1", "Zed", Some("Comedy")), vt("2", "Alpha", Some("Comedy")), vt("3", "Beta", Some("Drama")), vt("4", "Gamma", None), vt("5", "Delta", Some("Comedy"))], 2, 2);
        assert_eq!(shelves.len(), 2, "capped at two shelves");
        assert_eq!(shelves[0].title, "Free on Pluto \u{b7} Comedy");
        assert_eq!(shelves[0].cards.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Alpha", "Delta"], "A to Z, capped at two");
        assert_eq!(shelves[1].title, "Free on Pluto \u{b7} Drama", "ties go alphabetically");
    }

    #[test]
    fn a_show_tile_says_how_many_seasons() {
        let s = |c, u| subtitle(&Item { kind: ItemKind::Series, child_count: c, unplayed: u, ..Default::default() });
        assert_eq!(s(Some(1), None), "1 season");
        assert_eq!(s(Some(4), Some(5)), "4 seasons", "the count is the poster badge");
        assert_eq!(s(Some(4), Some(0)), "4 seasons");
    }

    #[test]
    fn the_next_episode_skips_the_gaps_and_never_jumps_from_a_regular_episode_into_the_specials() {
        let eps = [(0, 1, "sp"), (1, 1, "a"), (1, 2, "b"), (1, 4, "d"), (2, 1, "e")];
        assert_eq!(pick_next(&eps, 1, 2), Some("d"), "episode 3 is not on the server");
        assert_eq!(pick_next(&eps, 1, 4), Some("e"), "on to the next season");
        assert_eq!(pick_next(&eps, 2, 1), None, "the last one on the server");
        assert_eq!(pick_next(&eps, 0, 1), Some("a"), "a special leads back to the regular run");
    }

    #[test]
    fn a_movie_reads_year_and_length_and_an_episode_reads_season_episode_and_show() {
        let movie = Item { kind: ItemKind::Movie, year: Some(1999), runtime_secs: Some(8160), ..Default::default() };
        assert_eq!(subtitle(&movie), "1999 \u{b7} 136 min");
        assert_eq!(subtitle(&Item { kind: ItemKind::Movie, ..Default::default() }), "");
        let ep = Item { kind: ItemKind::Episode, season_number: Some(2), episode_number: Some(4), series_name: Some("Show".into()), ..Default::default() };
        assert_eq!(subtitle(&ep), "S2 E4 \u{b7} Show");
        assert_eq!(subtitle(&Item { kind: ItemKind::Series, child_count: Some(3), ..Default::default() }), "3 seasons");
    }

    #[test]
    fn tv_gets_status_colours_and_movies_stay_plain() {
        let item = Item { resume_secs: 600, runtime_secs: Some(3000), added: now() - 86_400 * 30, ..Default::default() };
        assert_eq!(status(&item, false), CardStatus::None, "movies carry no status");
        assert!(matches!(status(&item, true), CardStatus::InProgress(_)));
        let done = Item { played: true, ..item.clone() };
        assert_eq!(status(&done, true), CardStatus::Watched);
    }
}

// ----------------------------------------------------------------------------------------- local copies ---

/// One film on the household's server, as far as "do you already have this?" needs.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LocalFilm {
    pub id: String,
    pub title: String,
    pub year: Option<i32>,
    pub runtime_min: u64,
    /// Picture height in pixels, when the server says.
    pub height: Option<u32>,
}

impl LocalFilm {
    /// "1080p", "4K", "720p" or "SD".
    pub fn quality(&self) -> &'static str {
        match self.height {
            Some(h) if h >= 2000 => "4K",
            Some(h) if h >= 1000 => "1080p",
            Some(h) if h >= 700 => "720p",
            Some(_) => "SD",
            None => "",
        }
    }

    /// "Your copy: 1080p, 1 h 52 min, no ads".
    pub fn label(&self) -> String {
        let len = if self.runtime_min >= 60 { format!("{} h {:02} min", self.runtime_min / 60, self.runtime_min % 60) } else { format!("{} min", self.runtime_min) };
        [Some("Your copy".to_string()), (!self.quality().is_empty()).then(|| self.quality().to_string()), (self.runtime_min > 0).then_some(len), Some("no ads".into())]
            .into_iter()
            .flatten()
            .enumerate()
            .fold(String::new(), |acc, (i, p)| if i == 0 { p } else if i == 1 { format!("{acc}: {p}") } else { format!("{acc}, {p}") })
    }
}

/// A title reduced to what identifies it: lower case, "&" as "and", no punctuation, no leading article, and any "(1999)" split off.
pub fn normalize(title: &str) -> (String, Option<i32>) {
    let mut t = title.trim().to_string();
    let mut year = None;
    if let (Some(open), true) = (t.rfind('('), t.ends_with(')')) {
        if let Ok(y) = t[open + 1..t.len() - 1].trim().parse::<i32>() {
            if (1880..2100).contains(&y) {
                year = Some(y);
                t.truncate(open);
            }
        }
    }
    let t = t.to_lowercase().replace('&', " and ");
    let words: Vec<String> = t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
    let skip = usize::from(words.len() > 1 && matches!(words[0].as_str(), "the" | "a" | "an"));
    (words[skip..].join(" "), year)
}

#[derive(Debug, Default)]
pub struct LocalIndex {
    films: Vec<LocalFilm>,
    by_title: std::collections::HashMap<String, Vec<usize>>,
}

impl LocalIndex {
    pub fn new(films: Vec<LocalFilm>) -> Self {
        let mut by_title: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
        for (i, f) in films.iter().enumerate() {
            by_title.entry(normalize(&f.title).0).or_default().push(i);
        }
        Self { films, by_title }
    }

    pub fn len(&self) -> usize {
        self.films.len()
    }

    pub fn is_empty(&self) -> bool {
        self.films.is_empty()
    }

    /// The local copy of a film, matched by title and year (within a year, as release years differ between sources). With no year to
    /// go by, a title alone matches only when exactly one film on the server has it (so a remake is never mistaken for the original).
    pub fn find(&self, title: &str, year: Option<i32>) -> Option<&LocalFilm> {
        let (key, in_title) = normalize(title);
        let year = year.or(in_title);
        let idx = self.by_title.get(&key)?;
        match year {
            Some(y) => idx.iter().map(|i| &self.films[*i]).find(|f| f.year.is_some_and(|fy| (fy - y).abs() <= 1)),
            None if idx.len() == 1 => Some(&self.films[idx[0]]),
            None => None,
        }
    }
}

static LOCAL: std::sync::RwLock<Option<Arc<LocalIndex>>> = std::sync::RwLock::new(None);

fn index_path() -> std::path::PathBuf {
    dirs::cache_dir().unwrap_or_else(|| std::path::PathBuf::from(".")).join("neighbourhood-video").join("local-films.json")
}

/// The films already on this server, for "you have this" checks. `None` until it has been loaded (from disk at start, then refreshed).
pub fn local_films() -> Option<Arc<LocalIndex>> {
    LOCAL.read().ok().and_then(|g| g.clone())
}

/// The local copy of a film (by title, and year when known), if the library has been indexed.
pub fn local_copy(title: &str, year: Option<i32>) -> Option<LocalFilm> {
    local_films()?.find(title, year).cloned()
}

fn film_of(item: &Item) -> LocalFilm {
    LocalFilm { id: item.id.clone(), title: item.title.clone(), year: item.year, runtime_min: item.runtime_secs.unwrap_or(0) / 60, height: item.media.height }
}

fn install(films: Vec<LocalFilm>) {
    if let Ok(mut g) = LOCAL.write() {
        *g = Some(Arc::new(LocalIndex::new(films)));
    }
}

/// Load the saved index, then (when it is more than a day old, or missing) rebuild it from the server in the background.
pub fn start_local_index() {
    let path = index_path();
    if let Some(films) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Vec<LocalFilm>>(&t).ok()) {
        install(films);
    }
    let fresh = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() < 24 * 3600);
    if fresh {
        return;
    }
    std::thread::Builder::new()
        .name("local-films".into())
        .spawn(move || {
            let Ok(be) = backend() else { return };
            let lib = library_of(&be, "movies");
            let mut films: Vec<LocalFilm> = Vec::new();
            let mut start = 0u64;
            loop {
                let q = ItemQuery { parent_id: lib.clone(), kinds: vec![ItemKind::Movie], sort_by: Some("SortName".into()), start, limit: PAGE, ..Default::default() };
                let Ok(page) = be.items(&q) else { return };
                let got = page.items.len() as u64;
                films.extend(page.items.iter().map(film_of));
                start += got;
                if got == 0 || start >= page.total {
                    break;
                }
            }
            if let Ok(text) = serde_json::to_string(&films) {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let tmp = path.with_extension("json.tmp");
                if std::fs::write(&tmp, text).is_ok() {
                    let _ = std::fs::rename(&tmp, &path);
                }
            }
            install(films);
        })
        .ok();
}

#[cfg(test)]
mod local_tests {
    use super::*;

    #[test]
    fn a_posters_facts_line_has_year_genres_rating_and_studio_and_skips_what_is_missing() {
        let item = Item { year: Some(2024), genres: vec!["Drama".into(), "Crime".into(), "Thriller".into()], community_rating: Some(8.14), studios: vec!["HBO".into()], ..Default::default() };
        assert_eq!(facts(&item), "2024  \u{b7}  Drama, Crime  \u{b7}  \u{2605}\u{a0}8.1  \u{b7}  HBO");
        assert_eq!(facts(&Item { year: Some(2019), ..Default::default() }), "2019");
        assert_eq!(facts(&Item::default()), "");
    }

    fn film(id: &str, title: &str, year: Option<i32>, h: Option<u32>) -> LocalFilm {
        LocalFilm { id: id.into(), title: title.into(), year, runtime_min: 112, height: h }
    }

    #[test]
    fn titles_are_compared_without_case_punctuation_articles_or_a_year_in_brackets() {
        assert_eq!(normalize("The Dark Knight"), ("dark knight".to_string(), None));
        assert_eq!(normalize("WarGames"), ("wargames".to_string(), None));
        assert_eq!(normalize("Mission: Impossible II (2000)"), ("mission impossible ii".to_string(), Some(2000)));
        assert_eq!(normalize("Fast & Furious"), ("fast and furious".to_string(), None));
        assert_eq!(normalize("A"), ("a".to_string(), None), "a title that is only an article stays");
        assert_eq!(normalize("Ocean's Eleven (not a year)").1, None);
    }

    #[test]
    fn a_stream_matches_the_copy_you_own_by_title_and_year_and_a_remake_is_not_mistaken_for_it() {
        let idx = LocalIndex::new(vec![film("1", "Total Recall", Some(1990), Some(1080)), film("2", "Total Recall", Some(2012), Some(720)), film("3", "WarGames", Some(1983), Some(1080))]);
        assert_eq!(idx.find("Total Recall (1990)", None).map(|f| f.id.as_str()), Some("1"));
        assert_eq!(idx.find("total recall", Some(2012)).map(|f| f.id.as_str()), Some("2"));
        assert_eq!(idx.find("Total Recall", Some(1991)).map(|f| f.id.as_str()), Some("1"), "a year out is still the same film");
        assert_eq!(idx.find("Total Recall", None), None, "two films by that name and no year: do not guess");
        assert_eq!(idx.find("Total Recall", Some(2001)), None);
        assert_eq!(idx.find("The WarGames", None).map(|f| f.id.as_str()), Some("3"), "a leading article is ignored");
        assert_eq!(idx.find("WarGames 2", None), None, "a different title");
        assert_eq!(idx.find("WARGAMES", None).map(|f| f.id.as_str()), Some("3"), "one film by that name: no year needed");
        assert_eq!(idx.find("Nothing Like It", None), None);
    }

    #[test]
    fn the_copy_is_labelled_with_what_it_is() {
        assert_eq!(film("1", "X", None, Some(1080)).label(), "Your copy: 1080p, 1 h 52 min, no ads");
        assert_eq!(film("1", "X", None, Some(2160)).quality(), "4K");
        assert_eq!(film("1", "X", None, Some(480)).quality(), "SD");
        assert_eq!(LocalFilm { runtime_min: 0, ..film("1", "X", None, None) }.label(), "Your copy: no ads");
    }
}

// -------------------------------------------------------------------------------------- on-demand catalogues ---

static VOD: std::sync::RwLock<Vec<nv::vod::VodTitle>> = std::sync::RwLock::new(Vec::new());
static PLUTO_SESSION: Mutex<Option<nv::pluto::Session>> = Mutex::new(None);

fn vod_path() -> std::path::PathBuf {
    dirs::cache_dir().unwrap_or_else(|| std::path::PathBuf::from(".")).join("neighbourhood-video").join("vod-titles.json")
}

/// The on-demand titles loaded so far.
pub fn vod_titles() -> Vec<nv::vod::VodTitle> {
    VOD.read().map(|g| g.clone()).unwrap_or_default()
}

fn pluto_session() -> Result<nv::pluto::Session, String> {
    let now = now();
    if let Some(s) = PLUTO_SESSION.lock().ok().and_then(|g| g.clone()).filter(|s| s.is_fresh(now)) {
        return Ok(s);
    }
    let s = nv::pluto::start_session_retry(now).map_err(|e| format!("{e:#}"))?;
    if let Ok(mut g) = PLUTO_SESSION.lock() {
        *g = Some(s.clone());
    }
    Ok(s)
}

/// Load the saved catalogues, then (when they are more than a day old, or missing) rebuild them from the services in the background.
pub fn start_vod_catalogs() {
    let path = vod_path();
    if let Some(list) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Vec<nv::vod::VodTitle>>(&t).ok()) {
        if let Ok(mut g) = VOD.write() {
            *g = list;
        }
    }
    let fresh = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() < 24 * 3600);
    if fresh {
        return;
    }
    std::thread::Builder::new()
        .name("vod-catalogs".into())
        .spawn(move || {
            let mut all: Vec<nv::vod::VodTitle> = Vec::new();
            match pluto_session().and_then(|s| nv::vod::pluto_titles(&s).map_err(|e| format!("{e:#}"))) {
                Ok(list) => all.extend(list),
                Err(e) => tracing::warn!("Pluto on demand: {e}"),
            }
            match nv::vod::archive_titles(600) {
                Ok(list) => all.extend(list),
                Err(e) => tracing::warn!("Internet Archive: {e:#}"),
            }
            if all.is_empty() {
                return;
            }
            if let Ok(text) = serde_json::to_string(&all) {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let tmp = path.with_extension("json.tmp");
                if std::fs::write(&tmp, text).is_ok() {
                    let _ = std::fs::rename(&tmp, &path);
                }
            }
            if let Ok(mut g) = VOD.write() {
                *g = all;
            }
        })
        .ok();
}

/// What to play for a streamed title: the stream address and a page's worth of detail.
pub fn vod_ready(source: &str, id: &str) -> Result<Ready, String> {
    let t = vod_titles().into_iter().chain(EPISODES.lock().map(|g| g.clone()).unwrap_or_default()).find(|t| t.source == source && t.id == id).ok_or_else(|| "That title is no longer listed".to_string())?;
    let url = match source {
        nv::vod::PLUTO => pluto_session()?.vod_stream_url(&t.stream),
        nv::vod::ARCHIVE => nv::vod::archive_stream_url(&t.id).map_err(|e| format!("{e:#}"))?,
        other => return Err(format!("Cannot play from {other}")),
    };
    let subtitle = [t.year.map(|y| y.to_string()), (t.runtime_min > 0).then(|| format!("{} min", t.runtime_min)), t.rating.clone(), Some(t.source.clone())].into_iter().flatten().collect::<Vec<_>>().join(" \u{b7} ");
    Ok(Ready {
        item_id: t.id.clone(),
        url,
        title: t.title.clone(),
        subtitle,
        overview: t.overview.clone(),
        art: t.art.clone(),
        resume_secs: if t.source == nv::vod::PLUTO { Progress::load(&progress_path()).get(&t.id).0 } else { 0 },
        runtime_secs: t.runtime_min * 60,
        play_session_id: String::new(),
        media_source_id: String::new(),
        source_name: t.source.clone(),
        reports: false,
        series: (source == nv::vod::PLUTO)
            .then(|| PLUTO_POS.lock().ok().and_then(|g| g.iter().find(|(e, ..)| *e == t.id).map(|(_, show, s, n)| format!("{PLUTO_SERIES}{show}|{s}|{n}"))))
            .flatten(),
    })
}

/// Live check of the Pluto episode path the app takes (`PLUTO_URL_OUT=/some/file cargo test ... pluto_episode_live -- --ignored`): the first
/// episode of the first series in the saved catalogue, and the address `vod_ready` hands to the player.
#[cfg(test)]
#[test]
#[ignore = "talks to Pluto"]
fn pluto_episode_live() {
    start_vod_catalogs();
    for _ in 0..150 {
        if !vod_titles().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    let series: Vec<_> = vod_titles().into_iter().filter(|t| t.kind == nv::vod::Kind::Series && t.source == nv::vod::PLUTO).collect();
    assert!(!series.is_empty(), "no saved Pluto catalogue on this machine");
    if std::env::var_os("PLUTO_SHORT").is_some() {
        for show in series.iter().take(2000) {
            if let Ok(eps) = show_episodes(&format!("{}:{}", nv::vod::PLUTO, show.id)) {
                if eps.len() >= 2 && eps[0].runtime_min >= 1 && eps[0].runtime_min <= 12 {
                    eprintln!("SHORT {} | {} eps | first {} min | genre {:?}", show.title, eps.len(), eps[0].runtime_min, show.genre);
                }
            }
        }
        return;
    }
    let want = std::env::var("PLUTO_SHOW").ok();
    for show in series.iter().filter(|t| want.as_deref().map_or(true, |w| t.title.contains(w))).take(3) {
        let eps = show_episodes(&format!("{}:{}", nv::vod::PLUTO, show.id)).expect("episodes");
        let first = &eps[0];
        let ready = vod_ready(nv::vod::PLUTO, &first.id);
        if let Ok(r) = &ready {
            let marker = r.series.clone().unwrap_or_default();
            let mut it = marker.split('|');
            let (sid, s, n) = (it.next().unwrap_or("").to_string(), it.next().and_then(|x| x.parse().ok()).unwrap_or(0u32), it.next().and_then(|x| x.parse().ok()).unwrap_or(0u32));
            eprintln!("marker {marker} -> next: {:?}", next_ready(&sid, s, n).map(|o| o.map(|r| r.title)));
        }
        eprintln!("{} / {} -> {:?}", show.title, first.title, ready.as_ref().map(|r| (r.title.clone(), r.runtime_secs, r.resume_secs)).map_err(|e| e.clone()));
        if let (Ok(r), Some(out)) = (ready, std::env::var_os("PLUTO_URL_OUT")) {
            std::fs::write(out, r.url).unwrap();
            return;
        }
    }
}

#[cfg(test)]
mod pluto_next_tests {
    use super::*;

    #[test]
    fn the_play_message_carries_the_series_marker_so_the_next_episode_can_follow() {
        let r = Ready { item_id: "e1".into(), url: "u".into(), title: "t".into(), subtitle: String::new(), overview: String::new(), art: None, resume_secs: 0, runtime_secs: 60, play_session_id: String::new(), media_source_id: String::new(), source_name: "Pluto".into(), reports: false, series: Some("Pluto:s|1|1".into()) };
        let msg = r.to_message();
        let v: serde_json::Value = serde_json::from_str(msg.strip_prefix("JFPLAY:").unwrap()).unwrap();
        assert_eq!(v["series"], "Pluto:s|1|1");
    }

    #[test]
    fn a_pluto_episode_rolls_into_the_next_one_of_its_show_only() {
        {
            let mut g = PLUTO_POS.lock().unwrap();
            g.clear();
            g.extend([("e1".to_string(), "showA".to_string(), 1, 1), ("e2".into(), "showA".into(), 1, 2), ("x1".into(), "showB".into(), 1, 3)]);
        }
        assert_eq!(next_after("Pluto:showA", 1, 1), Ok(Some("e2".to_string())));
        assert_eq!(next_after("Pluto:showA", 1, 2), Ok(None));
    }
}

#[cfg(test)]
mod vod_tests {
    use super::*;
    use nv::vod::{Kind, VodTitle};

    fn vt(source: &str, id: &str, title: &str, year: Option<i32>) -> VodTitle {
        VodTitle { source: source.into(), id: id.into(), kind: Kind::Movie, title: title.into(), year, overview: String::new(), runtime_min: 100, rating: None, genre: None, art: None, stream: "/p".into() }
    }

    fn own(id: &str, title: &str, year: i32) -> Movie {
        Movie { id: id.into(), title: title.into(), year: Some(year), ..Default::default() }
    }

    #[test]
    fn a_streamed_film_you_own_is_one_entry_with_also_on_and_the_rest_are_added_after() {
        let mut movies = vec![own("j1", "The Matrix", 1999), own("j2", "Total Recall", 1990), own("j3", "Total Recall", 2012)];
        let vod = vec![vt("Pluto", "p1", "The Matrix", Some(1999)), vt("Internet Archive", "a1", "The Matrix", Some(1999)), vt("Pluto", "p2", "Night of the Living Dead", Some(1968)), vt("Pluto", "p3", "Total Recall", Some(2012)), vt("Pluto", "p4", "Total Recall", None)];
        let added = merge_vod(&mut movies, &vod);
        assert_eq!(added, 2, "the film you do not own, and a 'Total Recall' with no year (two of yours share the name: not guessed)");
        assert_eq!(movies.len(), 5);
        assert_eq!(movies[0].also, [("Pluto".to_string(), "p1".to_string()), ("Internet Archive".to_string(), "a1".to_string())]);
        assert_eq!(movies[2].also, [("Pluto".to_string(), "p3".to_string())], "the 2012 remake, not the 1990 film");
        assert!(movies[1].also.is_empty(), "no year and two films by that name: not guessed");
        assert_eq!((movies[3].title.as_str(), movies[3].source.as_str()), ("Night of the Living Dead", "Pluto"));
        assert_eq!(movies[3].play, PlaySpec::Service("Pluto".into(), "p2".into()));
    }

    #[test]
    fn the_same_film_on_two_services_is_listed_once() {
        let mut movies = Vec::new();
        let vod = vec![vt("Pluto", "p1", "Nosferatu", Some(1922)), vt("Internet Archive", "a1", "Nosferatu (1922)", None)];
        merge_vod(&mut movies, &vod);
        assert_eq!(movies.len(), 1);
        assert_eq!(movies[0].source, "Pluto");
    }
}

// ---------------------------------------------------------------------------------------------- episodes ---

/// One episode on the episode page.
#[derive(Debug, Clone, PartialEq)]
pub struct Episode {
    pub id: String,
    pub title: String,
    pub season: u32,
    pub number: u32,
    pub overview: String,
    pub runtime_min: u64,
    pub resume_secs: u64,
    pub played: bool,
    pub art: Option<String>,
    pub play: PlaySpec,
}

/// Pluto episodes seen so far, so playing one can find its stream path (the catalogue only lists the series).
static EPISODES: Mutex<Vec<nv::vod::VodTitle>> = Mutex::new(Vec::new());

/// Where each Pluto episode sits in its show: episode id -> (show id, season, number). Filled when a show's episodes are listed, so the
/// episode that is playing knows what follows it.
static PLUTO_POS: Mutex<Vec<(String, String, u32, u32)>> = Mutex::new(Vec::new());

/// The series marker Pluto episodes carry ("Pluto:<show>|season|number"), read back by `next_after`.
const PLUTO_SERIES: &str = "Pluto:";

/// What a show card opens: `jf:<id>` or `Pluto:<id>`.
pub fn show_spec(source: &str, id: &str) -> String {
    format!("{source}:{id}")
}

/// All the episodes of a show, in order (blocking). `spec` is `Jellyfin:<id>` or `Pluto:<id>`.
pub fn show_episodes(spec: &str) -> Result<Vec<Episode>, String> {
    let (source, id) = spec.split_once(':').ok_or_else(|| format!("not a show: {spec}"))?;
    match source {
        "Jellyfin" => {
            let be = backend()?;
            let eps = be.episodes(id, None).map_err(|e| format!("{e:#}"))?;
            if eps.is_empty() {
                return Err("That show has no episodes".into());
            }
            Ok(eps
                .iter()
                .map(|e| Episode {
                    id: e.id.clone(),
                    title: e.title.clone(),
                    season: e.season_number.unwrap_or(0),
                    number: e.episode_number.unwrap_or(0),
                    overview: e.overview.clone(),
                    runtime_min: e.runtime_secs.unwrap_or(0) / 60,
                    resume_secs: e.resume_secs,
                    played: e.played,
                    art: art(&be, e),
                    play: PlaySpec::Local,
                })
                .collect())
        }
        nv::vod::PLUTO => {
            let json = pluto_session()?.vod_series_json(id).map_err(|e| format!("{e:#}"))?;
            let list = nv::vod::parse_pluto_seasons(&json);
            if list.is_empty() {
                return Err("That show has no episodes".into());
            }
            if let Ok(mut g) = PLUTO_POS.lock() {
                g.retain(|(_, show, _, _)| show != id);
                g.extend(list.iter().map(|e| (e.id.clone(), id.to_string(), e.season, e.number)));
            }
            if let Ok(mut g) = EPISODES.lock() {
                for e in &list {
                    g.retain(|t| t.id != e.id);
                    g.push(nv::vod::VodTitle {
                        source: nv::vod::PLUTO.into(),
                        id: e.id.clone(),
                        kind: nv::vod::Kind::Movie,
                        title: e.title.clone(),
                        year: None,
                        overview: e.overview.clone(),
                        runtime_min: e.runtime_min,
                        rating: None,
                        genre: None,
                        art: e.art.clone(),
                        stream: e.stream.clone(),
                    });
                }
            }
            let book = Progress::load(&progress_path());
            Ok(list
                .into_iter()
                .map(|e| {
                    let (resume_secs, played) = book.get(&e.id);
                    Episode { id: e.id.clone(), title: e.title, season: e.season, number: e.number, overview: e.overview, runtime_min: e.runtime_min, resume_secs, played, art: e.art, play: PlaySpec::Service(nv::vod::PLUTO.into(), e.id) }
                })
                .collect())
        }
        other => Err(format!("Cannot list episodes from {other}")),
    }
}

/// Shows grouped by first letter (digits and symbols under `#`), A to Z.
pub fn group_by_letter(items: Vec<Item>) -> Vec<(String, Vec<Item>)> {
    let mut groups: std::collections::BTreeMap<String, Vec<Item>> = std::collections::BTreeMap::new();
    for i in items {
        let first = i.title.trim_start_matches(|c: char| !c.is_alphanumeric()).chars().next().map(|c| c.to_uppercase().next().unwrap_or(c));
        let key = match first {
            Some(c) if c.is_alphabetic() => c.to_string(),
            _ => "#".to_string(),
        };
        groups.entry(key).or_default().push(i);
    }
    let mut v: Vec<_> = groups.into_iter().collect();
    // "#" first, then A to Z (BTreeMap puts "#" before letters already).
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// Pluto's series as shelves by genre (the biggest genres first, A to Z inside each, capped) instead of one flat shelf of thousands.
pub fn streaming_shelves() -> Vec<Shelf> {
    group_by_genre(vod_titles().into_iter().filter(|t| t.kind == nv::vod::Kind::Series).collect(), 8, 40)
}

pub fn group_by_genre(shows: Vec<nv::vod::VodTitle>, max_shelves: usize, per_shelf: usize) -> Vec<Shelf> {
    let mut groups: std::collections::BTreeMap<String, Vec<nv::vod::VodTitle>> = std::collections::BTreeMap::new();
    for t in shows {
        groups.entry(t.genre.clone().filter(|g| !g.trim().is_empty()).unwrap_or_else(|| "More".into())).or_default().push(t);
    }
    let mut groups: Vec<(String, Vec<nv::vod::VodTitle>)> = groups.into_iter().collect();
    groups.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
    groups
        .into_iter()
        .take(max_shelves)
        .map(|(genre, mut list)| {
            list.sort_by_key(|t| t.title.to_lowercase());
            let cards = list
                .iter()
                .take(per_shelf)
                .map(|t| ShelfCard { title: t.title.clone(), subtitle: t.source.clone(), art_url: t.art.clone(), play: Some(format!("show:{}", show_spec(&t.source, &t.id))), status: CardStatus::None, badge: None, ..Default::default() })
                .collect();
            Shelf { title: format!("Free on Pluto \u{b7} {genre}"), cards, focus: None }
        })
        .collect()
}

/// The streaming shows for the TV page's shelf: Pluto's series, A to Z.
pub fn streaming_shows() -> Vec<ShelfCard> {
    let mut shows: Vec<nv::vod::VodTitle> = vod_titles().into_iter().filter(|t| t.kind == nv::vod::Kind::Series).collect();
    shows.sort_by_key(|t| t.title.to_lowercase());
    shows
        .into_iter()
        .take(240)
        .map(|t| ShelfCard { title: t.title.clone(), subtitle: format!("{} \u{b7} {}", t.source, t.genre.clone().unwrap_or_else(|| "Series".into())), art_url: t.art.clone(), play: Some(format!("show:{}", show_spec(&t.source, &t.id))), status: CardStatus::None, badge: None, ..Default::default() })
        .collect()
}
