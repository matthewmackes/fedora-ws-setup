//! The Discover banner on the Movies page: this year's English-language films that are out on digital or physical release, from
//! TMDB (a free v3 API key, `tmdb_api_key` in `~/.config/mde/arr.json`). Pure URL builders and parsers, plus a small cached fetch.
//! Blocking: call off the UI thread. The key travels in the query string, so errors never carry the URL.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

/// The list is kept this long before TMDB is asked again.
pub const CACHE_SECS: u64 = 6 * 3600;
/// TMDB returns 20 films a page.
pub const PER_PAGE: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NewFilm {
    pub tmdb: String,
    pub title: String,
    pub year: Option<u32>,
    pub poster: Option<String>,
    pub overview: String,
    pub rating: f32,
    /// `YYYY-MM-DD`.
    pub release: String,
}

/// What the detail panel adds: runtime, genres and the first cast names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FilmDetail {
    pub runtime_min: u32,
    pub genres: Vec<String>,
    pub cast: Vec<String>,
    pub tagline: String,
}

/// One page of TMDB's discover list: English original language, digital (4) or physical (5) release from 1 Jan to `today`, most popular first.
pub fn discover_url(key: &str, year: &str, today: &str, page: usize) -> String {
    format!(
        "https://api.themoviedb.org/3/discover/movie?api_key={key}&language=en-US&region=US&with_original_language=en&with_release_type=4%7C5\
         &release_date.gte={year}-01-01&release_date.lte={today}&sort_by=popularity.desc&include_adult=false&page={page}"
    )
}

pub fn detail_url(key: &str, tmdb: &str) -> String {
    format!("https://api.themoviedb.org/3/movie/{tmdb}?api_key={key}&language=en-US&append_to_response=credits")
}

pub fn poster_url(path: &str) -> String {
    format!("https://image.tmdb.org/t/p/w342{path}")
}

pub fn parse_discover(json: &str) -> Vec<NewFilm> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v["results"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|m| m["original_language"].as_str().is_none_or(|l| l == "en"))
                .filter_map(|m| {
                    let release = m["release_date"].as_str().unwrap_or("").to_string();
                    Some(NewFilm {
                        tmdb: m["id"].as_u64()?.to_string(),
                        title: m["title"].as_str()?.to_string(),
                        year: release.get(..4).and_then(|y| y.parse().ok()),
                        poster: m["poster_path"].as_str().map(poster_url),
                        overview: m["overview"].as_str().unwrap_or("").to_string(),
                        rating: m["vote_average"].as_f64().unwrap_or(0.0) as f32,
                        release,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_detail(json: &str) -> FilmDetail {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    FilmDetail {
        runtime_min: v["runtime"].as_u64().unwrap_or(0) as u32,
        genres: v["genres"].as_array().map(|g| g.iter().filter_map(|x| x["name"].as_str().map(str::to_string)).collect()).unwrap_or_default(),
        cast: v["credits"]["cast"]
            .as_array()
            .map(|c| c.iter().take(6).filter_map(|x| x["name"].as_str().map(|n| match x["character"].as_str().filter(|c| !c.is_empty()) { Some(r) => format!("{n} as {r}"), None => n.to_string() })).collect())
            .unwrap_or_default(),
        tagline: v["tagline"].as_str().unwrap_or("").to_string(),
    }
}

fn get(url: &str) -> Result<String> {
    match ureq::get(url).set("User-Agent", "MDE-Leanback/2026").timeout(Duration::from_secs(10)).call() {
        Ok(r) => Ok(r.into_string()?),
        Err(ureq::Error::Status(c, _)) => bail!("TMDB answered HTTP {c}"),
        Err(e) => bail!("TMDB not reachable ({})", e.kind()),
    }
}

fn cache_path(year: &str) -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join(format!("mde/tmdb/new-{year}.json"))
}

fn read_cache(year: &str, max_age: Option<u64>) -> Option<Vec<NewFilm>> {
    let p = cache_path(year);
    if let Some(limit) = max_age {
        let age = std::fs::metadata(&p).ok()?.modified().ok()?.elapsed().ok()?.as_secs();
        if age > limit {
            return None;
        }
    }
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// Up to `max` films, newest cache first: a copy under six hours old is used as is; otherwise TMDB is asked, and if that fails any
/// older copy is returned (`Ok` with the stale list) so the banner keeps scrolling offline. No cache and no network is an error.
pub fn new_films(key: &str, year: &str, today: &str, max: usize) -> Result<Vec<NewFilm>> {
    if let Some(list) = read_cache(year, Some(CACHE_SECS)) {
        return Ok(list.into_iter().take(max).collect());
    }
    let mut all: Vec<NewFilm> = Vec::new();
    let pages = max.div_ceil(PER_PAGE).max(1);
    let mut failure = None;
    for page in 1..=pages {
        match get(&discover_url(key, year, today, page)) {
            Ok(t) => {
                let got = parse_discover(&t);
                let done = got.len() < PER_PAGE;
                all.extend(got);
                if done {
                    break;
                }
            }
            Err(e) => {
                failure = Some(e);
                break;
            }
        }
    }
    if all.is_empty() {
        if let Some(stale) = read_cache(year, None) {
            return Ok(stale.into_iter().take(max).collect());
        }
        return Err(failure.unwrap_or_else(|| anyhow::anyhow!("TMDB had no films for {year}")));
    }
    let _ = std::fs::create_dir_all(cache_path(year).parent().unwrap_or(std::path::Path::new(".")));
    let _ = std::fs::write(cache_path(year), serde_json::to_vec(&all).unwrap_or_default());
    Ok(all.into_iter().take(max).collect())
}

pub fn film_detail(key: &str, tmdb: &str) -> Result<FilmDetail> {
    Ok(parse_detail(&get(&detail_url(key, tmdb))?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_url_asks_for_english_digital_or_physical_releases_this_year_by_popularity() {
        let u = discover_url("K", "2026", "2026-12-07", 2);
        for part in ["with_original_language=en", "with_release_type=4%7C5", "release_date.gte=2026-01-01", "release_date.lte=2026-12-07", "sort_by=popularity.desc", "page=2"] {
            assert!(u.contains(part), "{part}");
        }
    }

    #[test]
    fn films_parse_with_year_poster_and_rating_and_non_english_is_dropped() {
        let j = r#"{"results":[{"id":7,"title":"Seven","original_language":"en","release_date":"2026-03-04","poster_path":"/a.jpg","vote_average":7.5,"overview":"o"},
            {"id":8,"title":"Huit","original_language":"fr","release_date":"2026-03-05"},{"title":"no id"}]}"#;
        let f = parse_discover(j);
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].tmdb.as_str(), f[0].year, f[0].poster.as_deref()), ("7", Some(2026), Some("https://image.tmdb.org/t/p/w342/a.jpg")));
        assert!(parse_discover("nope").is_empty());
    }

    #[test]
    fn detail_gives_runtime_genres_and_cast_with_roles() {
        let d = parse_detail(r#"{"runtime":101,"tagline":"t","genres":[{"name":"Drama"}],"credits":{"cast":[{"name":"A","character":"B"},{"name":"C","character":""}]}}"#);
        assert_eq!((d.runtime_min, d.genres, d.cast), (101, vec!["Drama".to_string()], vec!["A as B".to_string(), "C".to_string()]));
    }
}
