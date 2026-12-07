//! The complete episode list of a show (EPIC-SERIES): TVmaze is free and needs no key. Jellyfin 10.10 no longer invents "missing"
//! episodes, so the series page asks TVmaze for every episode that exists or is announced, then marks which ones the server has.
//! Lookups go by the ids Jellyfin already stores (TVDB, IMDb). Pure parsers plus a small cached fetch; blocking, call off the UI thread.

use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Episode {
    pub season: u32,
    pub number: u32,
    pub title: String,
    /// `YYYY-MM-DD`, empty when not announced.
    pub air_date: String,
    pub runtime_min: u32,
    /// Plain text (TVmaze sends HTML).
    pub overview: String,
    pub image: Option<String>,
    /// A special (season 0 or a non-regular episode) rather than a regular one.
    pub special: bool,
}

/// Remove tags and decode the few entities TVmaze uses.
pub fn strip_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn lookup_url(tvdb: Option<&str>, imdb: Option<&str>) -> Option<String> {
    match (tvdb.filter(|s| !s.is_empty()), imdb.filter(|s| !s.is_empty())) {
        (Some(t), _) => Some(format!("https://api.tvmaze.com/lookup/shows?thetvdb={t}")),
        (None, Some(i)) => Some(format!("https://api.tvmaze.com/lookup/shows?imdb={i}")),
        _ => None,
    }
}

pub fn episodes_url(show_id: u64) -> String {
    format!("https://api.tvmaze.com/shows/{show_id}/episodes?specials=1")
}

/// What TVmaze says about the show itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShowInfo {
    /// `Running`, `Ended`, `To Be Determined`, ...
    pub status: String,
    pub premiered: String,
    pub ended: String,
    pub network: String,
}

pub fn parse_show(json: &str) -> ShowInfo {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    ShowInfo { status: s("status"), premiered: s("premiered"), ended: s("ended"), network: v["network"]["name"].as_str().or(v["webChannel"]["name"].as_str()).unwrap_or("").to_string() }
}

pub fn parse_show_id(json: &str) -> Option<u64> {
    serde_json::from_str::<Value>(json).ok()?["id"].as_u64()
}

pub fn parse_episodes(json: &str) -> Vec<Episode> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let mut out: Vec<Episode> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let season = e["season"].as_u64()? as u32;
            // Specials carry no number on TVmaze; they are numbered in the order they come.
            let number = e["number"].as_u64().unwrap_or(0) as u32;
            Some(Episode {
                season,
                number,
                title: e["name"].as_str().unwrap_or("").to_string(),
                air_date: e["airdate"].as_str().unwrap_or("").to_string(),
                runtime_min: e["runtime"].as_u64().or(e["averageRuntime"].as_u64()).unwrap_or(0) as u32,
                overview: strip_html(e["summary"].as_str().unwrap_or("")),
                image: e["image"]["medium"].as_str().map(|u| u.replace("http://", "https://")),
                special: season == 0 || e["type"].as_str().is_some_and(|t| t != "regular"),
            })
        })
        .collect();
    // Number unnumbered specials 1.. within season 0.
    let mut n = 0;
    for e in out.iter_mut().filter(|e| e.number == 0 && e.season == 0) {
        n += 1;
        e.number = n;
    }
    out.sort_by_key(|e| (e.season, e.number));
    out
}

fn cache_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("mde/tvmaze")
}

fn get(url: &str) -> Result<String> {
    let r = ureq::get(url).set("User-Agent", "MDE-Leanback/2026").timeout(Duration::from_secs(10)).call().map_err(|e| match e {
        ureq::Error::Status(c, _) => anyhow::anyhow!("TVmaze answered HTTP {c}"),
        other => anyhow::anyhow!("could not reach TVmaze ({})", other.kind()),
    })?;
    r.into_string().context("reading TVmaze's reply")
}

/// The show and every episode of it, from the ids given. Cached for 12 hours; a failed fetch falls back to any cached copy.
pub fn show_episodes(tvdb: Option<&str>, imdb: Option<&str>) -> Result<(ShowInfo, Vec<Episode>)> {
    let Some(lookup) = lookup_url(tvdb, imdb) else { bail!("no TVDB or IMDb id to look the show up by") };
    let key: String = lookup.rsplit('=').next().unwrap_or("x").chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let path = cache_dir().join(format!("{key}.json"));
    let read = |p: &PathBuf| -> Option<(ShowInfo, Vec<Episode>)> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
        Some((parse_show(&v["show"].to_string()), parse_episodes(&v["episodes"].to_string())))
    };
    let fresh = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < Duration::from_secs(12 * 3600));
    if fresh {
        if let Some(hit) = read(&path) {
            return Ok(hit);
        }
    }
    let fetched = (|| -> Result<(String, String)> {
        let show = get(&lookup)?;
        let id = parse_show_id(&show).context("TVmaze does not know that show")?;
        Ok((show, get(&episodes_url(id))?))
    })();
    match fetched {
        Ok((show, eps)) => {
            let _ = std::fs::create_dir_all(cache_dir());
            let _ = std::fs::write(&path, format!("{{\"show\":{show},\"episodes\":{eps}}}"));
            Ok((parse_show(&show), parse_episodes(&eps)))
        }
        Err(e) => read(&path).ok_or(e),
    }
}


// -------------------------------------------------------------------------------------------------------- new shows ---

/// A series that premieres in a given year, with what the TV page's Hero needs (and the TVDB id Sonarr adds it by).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NewShow {
    pub tvdb: String,
    pub tvmaze: u64,
    pub title: String,
    /// `YYYY-MM-DD`.
    pub premiered: String,
    pub network: String,
    /// Plain text.
    pub summary: String,
    pub image: Option<String>,
}

/// One page of `/shows?page=N`: the English-language series that premiere in `year` and have a TVDB id (Sonarr's key). Newest
/// premiere first. Pure.
pub fn parse_shows_page(json: &str, year: &str) -> Vec<NewShow> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let mut out: Vec<NewShow> = v
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|x| x["premiered"].as_str().is_some_and(|d| d.starts_with(year)))
                .filter(|x| x["language"].as_str() == Some("English"))
                .filter_map(|x| {
                    let tvdb = x["externals"]["thetvdb"].as_u64().filter(|n| *n > 0)?;
                    Some(NewShow {
                        tvdb: tvdb.to_string(),
                        tvmaze: x["id"].as_u64()?,
                        title: x["name"].as_str()?.to_string(),
                        premiered: x["premiered"].as_str()?.to_string(),
                        network: x["network"]["name"].as_str().or(x["webChannel"]["name"].as_str()).unwrap_or("").to_string(),
                        summary: strip_html(x["summary"].as_str().unwrap_or("")),
                        image: x["image"]["original"].as_str().or(x["image"]["medium"].as_str()).map(|u| u.replacen("http://", "https://", 1)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| b.premiered.cmp(&a.premiered).then(a.title.cmp(&b.title)));
    out
}

/// `Ok(None)` for a page past the end (TVmaze answers 404 there).
fn get_page(n: u32) -> Result<Option<String>> {
    match ureq::get(&format!("https://api.tvmaze.com/shows?page={n}")).set("User-Agent", "MDE-Leanback/2026").timeout(Duration::from_secs(15)).call() {
        Ok(r) => Ok(Some(r.into_string().context("reading TVmaze's reply")?)),
        Err(ureq::Error::Status(404, _)) => Ok(None),
        Err(ureq::Error::Status(c, _)) => bail!("TVmaze answered HTTP {c}"),
        Err(e) => bail!("could not reach TVmaze ({})", e.kind()),
    }
}

/// The last page that exists: double until past the end, then bisect.
fn last_page() -> Result<u32> {
    let (mut lo, mut hi) = (0u32, 1u32);
    while get_page(hi)?.is_some() {
        lo = hi;
        hi *= 2;
        if hi > 4096 {
            bail!("TVmaze's list is longer than expected");
        }
    }
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if get_page(mid)?.is_some() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(lo)
}

/// How many pages back from the newest to read (250 shows a page; new shows have the newest ids, announced ones a bit older).
const NEW_SHOW_PAGES: u32 = 8;

/// Series premiering in `year`, newest first, at most `max`. Read from the end of TVmaze's list (newest ids first). Kept for a day
/// (`new-shows-<year>.json`); a failed fetch falls back to the last copy however old. Blocking: call off the UI thread.
pub fn new_shows(year: &str, max: usize) -> Result<Vec<NewShow>> {
    let path = cache_dir().join(format!("new-shows-{year}.json"));
    let read = |p: &PathBuf| -> Option<Vec<NewShow>> { serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok() };
    let fresh = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < Duration::from_secs(24 * 3600));
    if fresh {
        if let Some(hit) = read(&path) {
            return Ok(hit.into_iter().take(max).collect());
        }
    }
    let fetched = (|| -> Result<Vec<NewShow>> {
        let last = last_page()?;
        let mut all: Vec<NewShow> = Vec::new();
        for n in (last.saturating_sub(NEW_SHOW_PAGES - 1)..=last).rev() {
            if let Some(page) = get_page(n)? {
                all.extend(parse_shows_page(&page, year));
            }
        }
        all.sort_by(|a, b| b.premiered.cmp(&a.premiered).then(a.title.cmp(&b.title)));
        all.dedup_by(|a, b| a.tvdb == b.tvdb);
        Ok(all)
    })();
    match fetched {
        Ok(all) => {
            let _ = std::fs::create_dir_all(cache_dir());
            if let Ok(j) = serde_json::to_string(&all) {
                let _ = std::fs::write(&path, j);
            }
            Ok(all.into_iter().take(max).collect())
        }
        Err(e) => read(&path).map(|v| v.into_iter().take(max).collect()).ok_or(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_is_stripped_and_entities_decoded() {
        assert_eq!(strip_html("<p>A <b>teacher</b> &amp; his student.</p>"), "A teacher & his student.");
        assert_eq!(strip_html(""), "");
    }

    #[test]
    fn lookups_prefer_tvdb_and_episodes_parse_sort_and_flag_specials() {
        assert_eq!(lookup_url(Some("81189"), Some("tt1")).unwrap(), "https://api.tvmaze.com/lookup/shows?thetvdb=81189");
        assert_eq!(lookup_url(None, Some("tt1")).unwrap(), "https://api.tvmaze.com/lookup/shows?imdb=tt1");
        assert!(lookup_url(Some(""), None).is_none());
        assert_eq!(parse_show_id(r#"{"id":169,"name":"x"}"#), Some(169));
        assert_eq!(parse_show_id("null"), None);
        let show = parse_show(r#"{"status":"Ended","premiered":"2008-01-20","ended":"2013-09-29","network":{"name":"AMC"}}"#);
        assert_eq!((show.status.as_str(), show.network.as_str(), show.ended.as_str()), ("Ended", "AMC", "2013-09-29"));
        assert_eq!(parse_show(r#"{"webChannel":{"name":"Netflix"}}"#).network, "Netflix");
        let eps = parse_episodes(
            r#"[{"season":2,"number":1,"name":"B","airdate":"2009-03-08","runtime":60,"summary":"<p>Two.</p>","type":"regular","image":{"medium":"http://x/y.jpg"}},
                {"season":1,"number":2,"name":"A2","airdate":"","type":"regular"},
                {"season":1,"number":1,"name":"A1","airdate":"2008-01-20","averageRuntime":58,"type":"regular"},
                {"season":1,"number":null,"name":"Recap","type":"significant_special"}]"#,
        );
        assert_eq!(eps.iter().map(|e| (e.season, e.number)).collect::<Vec<_>>(), [(1, 0), (1, 1), (1, 2), (2, 1)]);
        assert_eq!(eps[3].overview, "Two.");
        assert_eq!(eps[3].image.as_deref(), Some("https://x/y.jpg"));
        assert_eq!(eps[1].runtime_min, 58);
        assert!(eps[0].special && !eps[1].special);
    }

    #[test]
    fn new_shows_are_this_years_english_series_with_a_tvdb_id_newest_first() {
        let page = r#"[
          {"id":1,"name":"Old","premiered":"2019-05-01","language":"English","externals":{"thetvdb":11}},
          {"id":2,"name":"Spring","premiered":"2026-03-04","language":"English","externals":{"thetvdb":22},"network":{"name":"HBO"},"summary":"<p>A <b>new</b> show.</p>","image":{"original":"http://x/p.jpg"}},
          {"id":3,"name":"Autumn","premiered":"2026-10-01","language":"English","externals":{"thetvdb":33},"webChannel":{"name":"Netflix"}},
          {"id":4,"name":"Foreign","premiered":"2026-02-01","language":"Korean","externals":{"thetvdb":44}},
          {"id":5,"name":"No id","premiered":"2026-02-02","language":"English","externals":{"thetvdb":null}},
          {"id":6,"name":"No date","premiered":null,"language":"English","externals":{"thetvdb":66}}]"#;
        let shows = parse_shows_page(page, "2026");
        assert_eq!(shows.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Autumn", "Spring"], "newest premiere first; other years, languages and shows Sonarr cannot add are left out");
        assert_eq!((shows[1].tvdb.as_str(), shows[1].network.as_str(), shows[1].summary.as_str()), ("22", "HBO", "A new show."));
        assert_eq!(shows[1].image.as_deref(), Some("https://x/p.jpg"));
        assert_eq!(shows[0].network, "Netflix");
        assert!(parse_shows_page("not json", "2026").is_empty());
    }
}
