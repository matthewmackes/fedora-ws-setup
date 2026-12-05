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
    // An episode is shown by its show's picture when it has none of its own.
    let id = if item.has_primary { &item.id } else { item.series_id.as_deref().unwrap_or(&item.id) };
    be.image_url(id, "Primary", 0, 420)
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
        ItemKind::Series => item.child_count.map(|n| format!("{n} seasons")).unwrap_or_default(),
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

fn card(be: &JellyfinVideo, item: &Item, show_status: bool) -> ShelfCard {
    ShelfCard {
        title: if item.kind == ItemKind::Episode { item.title.clone() } else { item.title.clone() },
        subtitle: subtitle(item),
        art_url: art(be, item),
        play: Some(format!("{PLAY_PREFIX}{}", item.id)),
        status: status(item, show_status),
    }
}

fn shelf(title: &str, be: &JellyfinVideo, items: &[Item], show_status: bool) -> Option<Shelf> {
    let cards: Vec<ShelfCard> = items.iter().map(|i| card(be, i, show_status)).collect();
    (!cards.is_empty()).then(|| Shelf { title: title.to_string(), cards, focus: None })
}

fn library_of(be: &JellyfinVideo, kind: &str) -> Option<String> {
    be.libraries().ok()?.into_iter().find(|l| l.collection_type == kind).map(|l| l.id)
}

/// Everything the single-movie page shows about one film.
#[derive(Debug, Clone, PartialEq, Default)]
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
    }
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
pub fn load_movies(list: &Mutex<MovieList>) {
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
        g.done = true;
        if g.movies.is_empty() {
            g.error = Some("No movies on the server yet.".into());
        }
        g.total = g.movies.len();
    }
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

/// TV: what is next to watch, what you were part-way through, the shows themselves.
pub fn tv_shelves() -> Result<Vec<Shelf>, String> {
    let be = backend()?;
    let lib = library_of(&be, "tvshows");
    let mut shelves = Vec::new();
    shelves.extend(shelf("Next up", &be, &be.next_up(20).unwrap_or_default(), true));
    let resume: Vec<Item> = be.resume(30).unwrap_or_default().into_iter().filter(|i| i.kind == ItemKind::Episode).collect();
    shelves.extend(shelf("Continue watching", &be, &resume, true));
    if let Some(l) = &lib {
        shelves.extend(shelf("Recently added", &be, &be.latest(l, 24).unwrap_or_default(), true));
    }
    let q = ItemQuery { parent_id: lib, kinds: vec![ItemKind::Series], sort_by: Some("SortName".into()), limit: 120, ..Default::default() };
    shelves.extend(shelf("All shows", &be, &be.items(&q).map(|p| p.items).unwrap_or_default(), false));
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
}

/// A show plays its next unwatched episode (or the one in progress); anything else plays itself.
fn playable(be: &JellyfinVideo, item: Item) -> Result<Item, String> {
    if item.kind != ItemKind::Series {
        return Ok(item);
    }
    let eps = be.episodes(&item.id, None).map_err(|e| format!("{e:#}"))?;
    eps.iter().find(|e| e.resume_secs > 0 && !e.played).or_else(|| eps.iter().find(|e| !e.played)).or_else(|| eps.first()).cloned().ok_or_else(|| "That show has no episodes".to_string())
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
    })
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
    use super::*;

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
