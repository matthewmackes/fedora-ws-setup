//! The series page (EPIC-SERIES): the show is the hero; Down raises one vertical list of every episode, those the server lacks greyed
//! (Q3, Q13). The model and the keys live in `leanback::series`; this file loads the data off the UI thread and acts on the events.
//!
//! Data: Jellyfin (the show, which episodes it has, watched state) + TVmaze (every episode that exists or is announced; Jellyfin 10.10
//! no longer lists missing ones) + Sonarr (what is wanted or downloading, when this box has it set up). Pluto shows have no gaps.

use crate::jf::{self, Episode, PlaySpec};
use leanback::action::Action;
use leanback::screen::{Effect, Legend, Route, Screen};
use leanback::series::{EpRow, EpState, SeriesEvent, SeriesInfo, SeriesModel, SeriesPage};
use mde_media_core::arr::{self, EpisodeState};
use mde_media_core::tvmaze;
use nv::backend::VideoBackend;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The route prefix of a show page: `tv:show:<spec>\u{1f}<show title>`.
pub const ROUTE_PREFIX: &str = "tv:show:";

struct Shared {
    model: SeriesModel,
    /// What to play for each row of `model.rows`, same order (`None` = not on the server).
    plays: Vec<Option<PlaySpec>>,
    series_id: String,
    tvdb: Option<String>,
    message: Option<(String, Instant)>,
}

pub struct SeriesScreen {
    route: Route,
    spec: String,
    started: Cell<bool>,
    /// When a Play was sent: the page reloads once it is on top again (after the video), so watched marks are current.
    played_at: Cell<Option<Instant>>,
    shared: Arc<Mutex<Shared>>,
}

/// Join what the server has with what exists. Pure (tested): the episode lists, Sonarr's chips and today's date in, rows out.
pub fn merge(have: &[Episode], maze: &[tvmaze::Episode], states: &HashMap<(u32, u32), (u64, EpisodeState)>, today: &str) -> (Vec<EpRow>, Vec<Option<PlaySpec>>) {
    let mut out: Vec<(EpRow, Option<PlaySpec>)> = Vec::new();
    let mine: HashMap<(u32, u32), &Episode> = have.iter().map(|e| ((e.season, e.number), e)).collect();
    let sonarr_id = |k: &(u32, u32)| states.get(k).map(|s| s.0);
    for m in maze {
        let key = (m.season, m.number);
        let row = match mine.get(&key) {
            Some(e) => EpRow {
                season: m.season,
                number: m.number,
                title: if e.title.is_empty() { m.title.clone() } else { e.title.clone() },
                overview: if e.overview.trim().is_empty() { m.overview.clone() } else { e.overview.clone() },
                runtime_min: if e.runtime_min > 0 { e.runtime_min as u32 } else { m.runtime_min },
                air_date: m.air_date.clone(),
                thumb: None,
                state: EpState::Present { played: e.played, resume_secs: e.resume_secs },
                item_id: Some(e.id.clone()),
                sonarr_id: sonarr_id(&key),
            },
            None => {
                let state = if m.air_date.is_empty() {
                    EpState::Upcoming("Not scheduled yet".into())
                } else if m.air_date.as_str() > today {
                    EpState::Upcoming(format!("Airs {}", m.air_date))
                } else {
                    EpState::Missing(states.get(&key).map(|s| s.1.chip()).unwrap_or_else(|| "Not in library".into()))
                };
                EpRow { season: m.season, number: m.number, title: m.title.clone(), overview: m.overview.clone(), runtime_min: m.runtime_min, air_date: m.air_date.clone(), thumb: None, state, item_id: None, sonarr_id: sonarr_id(&key) }
            }
        };
        out.push((row, mine.get(&key).map(|e| e.play.clone())));
    }
    // Anything the server has that TVmaze does not know (odd numbering) still shows.
    let known: std::collections::HashSet<(u32, u32)> = maze.iter().map(|m| (m.season, m.number)).collect();
    for e in have.iter().filter(|e| !known.contains(&(e.season, e.number))) {
        out.push((
            EpRow { season: e.season, number: e.number, title: e.title.clone(), overview: e.overview.clone(), runtime_min: e.runtime_min as u32, air_date: String::new(), thumb: None, state: EpState::Present { played: e.played, resume_secs: e.resume_secs }, item_id: Some(e.id.clone()), sonarr_id: None },
            Some(e.play.clone()),
        ));
    }
    out.sort_by_key(|(r, _)| (r.season, r.number));
    out.into_iter().unzip()
}

/// "2019–2024 · Continuing · 4 seasons · TV-14 · Drama, Mystery".
pub fn meta_line(year: Option<i32>, show: &tvmaze::ShowInfo, seasons: usize, rating: Option<&str>, genres: &[String]) -> String {
    let start = year.map(|y| y.to_string()).or_else(|| show.premiered.get(..4).map(str::to_string));
    let years = match (start, show.ended.get(..4)) {
        (Some(s), Some(e)) if e != s => Some(format!("{s}\u{2013}{e}")),
        (Some(s), None) if show.status == "Running" => Some(format!("{s}\u{2013}")),
        (Some(s), _) => Some(s),
        _ => None,
    };
    let status = match show.status.as_str() {
        "Running" => Some("Continuing".to_string()),
        "Ended" => Some("Ended".to_string()),
        _ => None,
    };
    [years, status, (seasons > 0).then(|| format!("{seasons} season{}", if seasons == 1 { "" } else { "s" })), rating.map(str::to_string), (!genres.is_empty()).then(|| genres.iter().take(2).cloned().collect::<Vec<_>>().join(", "))]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("  \u{b7}  ")
}

struct Loaded {
    info: SeriesInfo,
    rows: Vec<EpRow>,
    plays: Vec<Option<PlaySpec>>,
    series_id: String,
}

fn load_inner(spec: &str, title: &str) -> Result<Loaded, String> {
    let (source, id) = spec.split_once(':').ok_or_else(|| format!("not a show: {spec}"))?;
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let have = jf::show_episodes(spec)?;
    let seasons = |rows: &[EpRow]| rows.iter().map(|r| r.season).filter(|s| *s != 0).collect::<std::collections::BTreeSet<_>>().len();
    if source == "Jellyfin" {
        let be = jf::backend()?;
        let item = be.item(id).map_err(|e| format!("{e:#}"))?;
        let tvdb = item.provider_ids.get("Tvdb").cloned();
        let imdb = item.provider_ids.get("Imdb").cloned();
        let (show, maze) = tvmaze::show_episodes(tvdb.as_deref(), imdb.as_deref()).unwrap_or_default();
        let states = match (&tvdb, arr::Config::load(&arr::config_path())) {
            (Some(t), c) if c.sonarr.is_some() => arr::Client::new(c).show_states(t, &today).unwrap_or_default(),
            _ => HashMap::new(),
        };
        let (rows, plays) = merge(&have, &maze, &states, &today);
        let cast: Vec<String> = item.people.iter().filter(|p| p.kind == "Actor").take(3).map(|p| p.name.clone()).collect();
        let network = item.studios.first().cloned().unwrap_or_else(|| show.network.clone());
        let info = SeriesInfo {
            title: item.title.clone(),
            backdrop: if item.backdrop_count > 0 { be.image_url(id, "Backdrop", 0, 1080) } else { be.image_url(id, "Primary", 0, 1080) },
            logo: if item.has_logo { be.image_url(id, "Logo", 0, 220) } else { None },
            overview: item.overview.clone(),
            meta: meta_line(item.year, &show, seasons(&rows), item.rating.as_deref(), &item.genres),
            credits: [Some(network).filter(|n| !n.is_empty()), Some(cast.join(", ")).filter(|c| !c.is_empty())].into_iter().flatten().collect::<Vec<_>>().join("  \u{b7}  "),
            tvdb,
        };
        Ok(Loaded { info, rows, plays, series_id: id.to_string() })
    } else {
        // Pluto: the catalogue's own picture and blurb; every episode listed is playable.
        let t = jf::vod_titles().into_iter().find(|t| t.source == source && t.id == id);
        let (rows, plays) = merge(&have, &[], &HashMap::new(), &today);
        let info = SeriesInfo {
            title: t.as_ref().map(|t| t.title.clone()).unwrap_or_else(|| title.to_string()),
            backdrop: t.as_ref().and_then(|t| t.art.clone()),
            overview: t.as_ref().map(|t| t.overview.clone()).unwrap_or_default(),
            meta: [Some(source.to_string()), t.as_ref().and_then(|t| t.genre.clone()), Some(format!("{} season{}", seasons(&rows), if seasons(&rows) == 1 { "" } else { "s" }))].into_iter().flatten().collect::<Vec<_>>().join("  \u{b7}  "),
            ..Default::default()
        };
        Ok(Loaded { info, rows, plays, series_id: id.to_string() })
    }
}

fn load(spec: &str, title: &str, shared: &Arc<Mutex<Shared>>) {
    let r = load_inner(spec, title);
    if let Ok(mut g) = shared.lock() {
        match r {
            Ok(l) => {
                g.model.info = l.info;
                g.tvdb = g.model.info.tvdb.clone();
                g.model.replace_rows(l.rows);
                g.plays = l.plays;
                g.series_id = l.series_id;
            }
            Err(e) => {
                g.model.error = Some(e);
                g.model.loaded = true;
            }
        }
    }
}

impl SeriesScreen {
    /// `route_key` is what follows the route prefix: `<spec>\u{1f}<show title>`.
    pub fn new(route: Route, route_key: &str) -> Self {
        let (spec, title) = route_key.split_once('\u{1f}').unwrap_or((route_key, ""));
        let model = SeriesModel::new(SeriesInfo { title: title.to_string(), ..Default::default() });
        Self { route, spec: spec.to_string(), started: Cell::new(false), played_at: Cell::new(None), shared: Arc::new(Mutex::new(Shared { model, plays: Vec::new(), series_id: String::new(), tvdb: None, message: None })) }
    }

    fn title(&self) -> String {
        self.shared.lock().map(|g| g.model.info.title.clone()).unwrap_or_default()
    }

    fn ensure_loaded(&self) {
        if self.started.replace(true) {
            return;
        }
        let (spec, title, shared) = (self.spec.clone(), self.title(), self.shared.clone());
        std::thread::spawn(move || load(&spec, &title, &shared));
    }

    /// Run something that writes (a server call), say how it went, then reload the page so the rows show it.
    fn background(&self, work: impl FnOnce() -> Result<String, String> + Send + 'static) {
        let (spec, title, shared) = (self.spec.clone(), self.title(), self.shared.clone());
        std::thread::spawn(move || {
            let msg = work().unwrap_or_else(|e| e);
            if let Ok(mut g) = shared.lock() {
                g.message = Some((msg, Instant::now()));
            }
            load(&spec, &title, &shared);
        });
    }

    fn play_effects(plays: &[Option<PlaySpec>], rows: &[EpRow], i: usize) -> Vec<Effect> {
        let (Some(Some(play)), Some(row)) = (plays.get(i), rows.get(i)) else { return vec![Effect::Toast("That one is not on your server".into())] };
        let title = if row.title.is_empty() { format!("S{} E{}", row.season, row.number) } else { row.title.clone() };
        let key = match play {
            PlaySpec::Local => format!("jfplay\u{1e}{}\u{1e}{title}", row.item_id.clone().unwrap_or_default()),
            PlaySpec::Service(source, id) => format!("vodplay\u{1e}{source}\u{1e}{id}\u{1e}{title}"),
        };
        vec![Effect::Toast(format!("Loading {title}\u{2026}")), Effect::Custom(key)]
    }
}

impl Screen for SeriesScreen {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        self.ensure_loaded();
        let (ev, rows, plays, series_id, tvdb) = {
            let Ok(mut g) = self.shared.lock() else { return vec![] };
            let ev = g.model.handle(action);
            (ev, g.model.rows.clone(), g.plays.clone(), g.series_id.clone(), g.tvdb.clone())
        };
        let local = self.spec.starts_with("Jellyfin:");
        match ev {
            SeriesEvent::None | SeriesEvent::Moved | SeriesEvent::Back => vec![],
            SeriesEvent::Play(i) => {
                self.played_at.set(Some(Instant::now()));
                Self::play_effects(&plays, &rows, i)
            }
            SeriesEvent::PlayFromStart => {
                self.played_at.set(Some(Instant::now()));
                let first = rows.iter().position(|r| r.present() && r.season != 0).or_else(|| rows.iter().position(|r| r.present()));
                match first {
                    Some(i) => Self::play_effects(&plays, &rows, i),
                    None => vec![Effect::Toast("Nothing on your server to play".into())],
                }
            }
            SeriesEvent::Info(i) => {
                let r = &rows[i];
                let what = match &r.state {
                    EpState::Present { .. } => r.overview.chars().take(160).collect::<String>(),
                    EpState::Missing(chip) | EpState::Upcoming(chip) => chip.clone(),
                };
                vec![Effect::Toast(format!("{}  {what}", r.title).trim().to_string())]
            }
            SeriesEvent::MarkSeriesWatched if local => {
                self.background(move || jf::backend()?.set_watched(&series_id, true).map(|_| "Marked the whole show watched".to_string()).map_err(|e| format!("Could not mark watched: {e:#}")));
                vec![Effect::Toast("Marking watched\u{2026}".into())]
            }
            SeriesEvent::ToggleWatched(i) if local => {
                let (id, played) = (rows[i].item_id.clone().unwrap_or_default(), matches!(rows[i].state, EpState::Present { played: true, .. }));
                self.background(move || jf::backend()?.set_watched(&id, !played).map(|_| if played { "Marked unwatched".to_string() } else { "Marked watched".to_string() }).map_err(|e| format!("Could not change it: {e:#}")));
                vec![]
            }
            SeriesEvent::MarkSeasonWatched(season) if local => {
                let ids: Vec<String> = rows.iter().filter(|r| r.season == season && matches!(r.state, EpState::Present { played: false, .. })).filter_map(|r| r.item_id.clone()).collect();
                if ids.is_empty() {
                    return vec![Effect::Toast("Nothing to mark in this season".into())];
                }
                self.background(move || {
                    let be = jf::backend()?;
                    for id in &ids {
                        be.set_watched(id, true).map_err(|e| format!("Could not mark watched: {e:#}"))?;
                    }
                    Ok(format!("Marked {} episodes watched", ids.len()))
                });
                vec![Effect::Toast("Marking the season watched\u{2026}".into())]
            }
            // Streaming shows have no account: the marks live on this box.
            SeriesEvent::MarkSeriesWatched | SeriesEvent::ToggleWatched(_) | SeriesEvent::MarkSeasonWatched(_) => {
                let mut book = jf::Progress::load(&jf::progress_path());
                let msg = match ev {
                    SeriesEvent::ToggleWatched(i) => {
                        let id = rows[i].item_id.clone().unwrap_or_default();
                        let was = book.get(&id).1 || matches!(rows[i].state, EpState::Present { played: true, .. });
                        book.set_watched(&id, !was);
                        if was { "Marked unwatched" } else { "Marked watched" }.to_string()
                    }
                    SeriesEvent::MarkSeasonWatched(season) => {
                        for r in rows.iter().filter(|r| r.season == season) {
                            if let Some(id) = &r.item_id {
                                book.set_watched(id, true);
                            }
                        }
                        "Marked the season watched".to_string()
                    }
                    _ => {
                        for id in rows.iter().filter_map(|r| r.item_id.clone()) {
                            book.set_watched(&id, true);
                        }
                        "Marked the whole show watched".to_string()
                    }
                };
                book.save(&jf::progress_path());
                self.started.set(false);
                vec![Effect::Toast(msg)]
            }
            SeriesEvent::QueueUpdate => {
                let Some(tvdb) = tvdb else { return vec![Effect::Toast("This show has no TVDB id, so Sonarr cannot find it".into())] };
                let config = arr::Config::load(&arr::config_path());
                if config.sonarr.is_none() {
                    return vec![Effect::Toast("Sonarr is not set up on this TV (Settings > Back End Stack)".into())];
                }
                self.background(move || arr::Client::new(config).queue_show(&tvdb).map_err(|e| format!("Sonarr: {e:#}")));
                vec![Effect::Toast("Asking Sonarr\u{2026}".into())]
            }
            SeriesEvent::SearchSeason(ids) => {
                if ids.is_empty() {
                    return vec![Effect::Toast("Nothing missing in this season".into())];
                }
                let n = ids.len();
                let config = arr::Config::load(&arr::config_path());
                self.background(move || arr::Client::new(config).search_episodes(&ids).map(|_| format!("Sonarr is searching for {n} episode{}", if n == 1 { "" } else { "s" })).map_err(|e| format!("Sonarr: {e:#}")));
                vec![Effect::Toast("Asking Sonarr\u{2026}".into())]
            }
            SeriesEvent::SearchEpisode(i) => {
                if let leanback::series::EpState::Upcoming(when) = &rows[i].state {
                    return vec![Effect::Toast(format!("Not out yet ({when}): nothing to search for"))];
                }
                let config = arr::Config::load(&arr::config_path());
                if config.sonarr.is_none() {
                    return vec![Effect::Toast("Sonarr is not set up on this TV".into())];
                }
                let Some(id) = rows[i].sonarr_id else { return vec![Effect::Toast("Sonarr does not have this show yet: choose Update from Sonarr on the show's page first".into())] };
                self.background(move || arr::Client::new(config).search_episode(id).map(|_| "Sonarr is searching for that episode".to_string()).map_err(|e| format!("Sonarr: {e:#}")));
                vec![Effect::Toast("Asking Sonarr\u{2026}".into())]
            }
        }
    }

    fn legend(&self) -> Legend {
        Legend::default()
    }

    fn captures_back(&self) -> bool {
        self.shared.lock().map(|g| g.model.mode() == leanback::series::Mode::List).unwrap_or(false)
    }

    fn series_page(&self) -> Option<SeriesPage> {
        // Back on this page after a video: load again so the watched marks and "next to watch" are current.
        if self.played_at.get().is_some_and(|t| t.elapsed() > Duration::from_secs(8)) {
            self.played_at.set(None);
            self.started.set(false);
        }
        self.ensure_loaded();
        let g = self.shared.lock().ok()?;
        let mut page = g.model.page();
        if let Some((m, at)) = &g.message {
            if at.elapsed() < Duration::from_secs(6) {
                page.status = m.clone();
            }
        }
        Some(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn have(season: u32, number: u32, played: bool) -> Episode {
        Episode { id: format!("j{season}{number}"), title: format!("Mine {number}"), season, number, overview: String::new(), runtime_min: 44, resume_secs: 0, played, art: Some("jf-art".into()), play: PlaySpec::Local }
    }
    fn maze(season: u32, number: u32, air: &str) -> tvmaze::Episode {
        tvmaze::Episode { season, number, title: format!("Maze {number}"), air_date: air.into(), runtime_min: 60, overview: "From TVmaze.".into(), image: Some("maze-art".into()), special: false }
    }

    #[test]
    fn every_episode_that_exists_is_listed_and_the_ones_the_server_lacks_are_greyed_with_why() {
        let mut states = HashMap::new();
        states.insert((1, 3), (33u64, EpisodeState::Downloading(42)));
        states.insert((1, 4), (44u64, EpisodeState::Wanted));
        let list = [maze(1, 1, "2020-01-01"), maze(1, 2, "2020-01-08"), maze(1, 3, "2020-01-15"), maze(1, 4, "2020-01-22"), maze(1, 5, "2020-01-29"), maze(2, 1, "2027-03-01"), maze(2, 2, "")];
        let (rows, plays) = merge(&[have(1, 1, true), have(1, 2, false)], &list, &states, "2026-12-06");
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[0].state, EpState::Present { played: true, resume_secs: 0 });
        assert_eq!((rows[0].title.as_str(), rows[0].thumb.as_deref(), rows[0].overview.as_str()), ("Mine 1", None, "From TVmaze."), "the server's title wins (no frame shots); its blank synopsis is filled in");
        assert_eq!(rows[2].state, EpState::Missing("Downloading 42%".into()));
        assert_eq!(rows[3].state, EpState::Missing("Wanted".into()));
        assert_eq!(rows[4].state, EpState::Missing("Not in library".into()), "Sonarr does not know it");
        assert_eq!(rows[5].state, EpState::Upcoming("Airs 2027-03-01".into()));
        assert_eq!(rows[6].state, EpState::Upcoming("Not scheduled yet".into()));
        assert_eq!((rows[2].sonarr_id, rows[4].sonarr_id), (Some(33), None));
        assert!(plays[0].is_some() && plays[2].is_none() && plays[5].is_none(), "only what the server has can play");
    }

    #[test]
    fn episodes_the_server_has_but_tvmaze_does_not_know_are_kept_and_no_tvmaze_means_just_what_is_there() {
        let (rows, _) = merge(&[have(1, 1, false), have(9, 9, false)], &[maze(1, 1, "2020-01-01")], &HashMap::new(), "2026-12-06");
        assert_eq!(rows.iter().map(|r| (r.season, r.number)).collect::<Vec<_>>(), [(1, 1), (9, 9)]);
        assert!(rows.iter().all(|r| r.present()));
        let (only, plays) = merge(&[have(1, 2, false), have(1, 1, false)], &[], &HashMap::new(), "2026-12-06");
        assert_eq!(only.iter().map(|r| r.number).collect::<Vec<_>>(), [1, 2], "sorted");
        assert_eq!(plays.len(), 2);
    }

    #[test]
    fn the_meta_line_reads_years_status_seasons_rating_and_genres() {
        let ended = tvmaze::ShowInfo { status: "Ended".into(), premiered: "2008-01-20".into(), ended: "2013-09-29".into(), network: "AMC".into() };
        assert_eq!(meta_line(Some(2008), &ended, 5, Some("TV-MA"), &["Drama".into(), "Crime".into(), "Thriller".into()]), "2008\u{2013}2013  \u{b7}  Ended  \u{b7}  5 seasons  \u{b7}  TV-MA  \u{b7}  Drama, Crime");
        let running = tvmaze::ShowInfo { status: "Running".into(), premiered: "2019-05-01".into(), ..Default::default() };
        assert_eq!(meta_line(None, &running, 1, None, &[]), "2019\u{2013}  \u{b7}  Continuing  \u{b7}  1 season");
        assert_eq!(meta_line(None, &tvmaze::ShowInfo::default(), 0, None, &[]), "");
    }

    #[test]
    fn ok_on_a_present_row_plays_it_and_a_missing_one_never_does() {
        let rows = vec![EpRow { season: 1, number: 1, title: "Pilot".into(), overview: String::new(), runtime_min: 40, air_date: String::new(), thumb: None, state: EpState::Present { played: false, resume_secs: 0 }, item_id: Some("j11".into()), sonarr_id: None }];
        let fx = SeriesScreen::play_effects(&[Some(PlaySpec::Local)], &rows, 0);
        assert!(matches!(&fx[1], Effect::Custom(k) if k == "jfplay\u{1e}j11\u{1e}Pilot"));
        let fx = SeriesScreen::play_effects(&[None], &rows, 0);
        assert!(matches!(&fx[0], Effect::Toast(t) if t.contains("not on your server")));
    }
}
