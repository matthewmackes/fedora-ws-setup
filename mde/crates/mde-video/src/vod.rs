//! On-demand catalogues: Pluto's movies and series, and the Internet Archive's feature films. A title is what the Movies and TV pages
//! need to show and, later, to play; nothing here knows about the screen.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

pub const PLUTO: &str = "Pluto";
pub const ARCHIVE: &str = "Internet Archive";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Movie,
    Series,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VodTitle {
    pub source: String,
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub year: Option<i32>,
    pub overview: String,
    pub runtime_min: u64,
    pub rating: Option<String>,
    pub genre: Option<String>,
    pub art: Option<String>,
    /// Pluto: the stitcher path of the HLS playlist. Internet Archive: empty (the file is found when it is played).
    pub stream: String,
}

/// The release year inside a Pluto slug like `the-matrix-1999-1-1` (the last four-digit 18xx-20xx group between dashes).
pub fn year_from_slug(slug: &str) -> Option<i32> {
    slug.split('-').filter_map(|p| (p.len() == 4).then(|| p.parse::<i32>().ok()).flatten()).filter(|y| (1880..2100).contains(y)).last()
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").trim().to_string()
}

/// The titles in Pluto's `vod/categories` reply, movies and series, each once.
pub fn parse_pluto(json: &str) -> Vec<VodTitle> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for cat in v["categories"].as_array().into_iter().flatten() {
        for it in cat["items"].as_array().into_iter().flatten() {
            let kind = match it["type"].as_str() {
                Some("movie") => Kind::Movie,
                Some("series") => Kind::Series,
                _ => continue,
            };
            let id = text(it, "_id");
            let title = text(it, "name");
            if id.is_empty() || title.is_empty() || !seen.insert(id.clone()) {
                continue;
            }
            let stream = it["stitched"]["paths"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|p| p["type"].as_str() == Some("hls"))
                .and_then(|p| p["path"].as_str())
                .unwrap_or("")
                .to_string();
            // A movie without a playable path cannot be offered.
            if kind == Kind::Movie && stream.is_empty() {
                continue;
            }
            let poster = it["covers"].as_array().into_iter().flatten().find(|c| c["aspectRatio"].as_str() == Some("347:500")).or_else(|| it["covers"].get(0)).and_then(|c| c["url"].as_str()).map(str::to_string);
            let ms = it["originalContentDuration"].as_u64().or_else(|| it["duration"].as_u64()).unwrap_or(0);
            let overview = if text(it, "summary").is_empty() { text(it, "description") } else { text(it, "summary") };
            out.push(VodTitle {
                source: PLUTO.into(),
                id,
                kind,
                title,
                year: year_from_slug(&text(it, "slug")),
                overview,
                runtime_min: ms / 60_000,
                rating: it["rating"].as_str().filter(|r| !r.is_empty()).map(str::to_string),
                genre: it["genre"].as_str().filter(|g| !g.is_empty()).map(str::to_string),
                art: poster,
                stream,
            });
        }
    }
    out
}

/// One episode of a Pluto series.
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeTitle {
    pub id: String,
    pub title: String,
    pub season: u32,
    pub number: u32,
    pub overview: String,
    pub runtime_min: u64,
    pub art: Option<String>,
    pub stream: String,
}

/// The episodes in a Pluto `series/<id>/seasons` reply, in season then episode order.
pub fn parse_pluto_seasons(json: &str) -> Vec<EpisodeTitle> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let mut out = Vec::new();
    for season in v["seasons"].as_array().into_iter().flatten() {
        for e in season["episodes"].as_array().into_iter().flatten() {
            let id = text(e, "_id");
            let stream = e["stitched"]["paths"].as_array().into_iter().flatten().find(|p| p["type"].as_str() == Some("hls")).and_then(|p| p["path"].as_str()).unwrap_or("").to_string();
            if id.is_empty() || stream.is_empty() {
                continue;
            }
            let art = e["covers"].as_array().into_iter().flatten().find(|c| c["aspectRatio"].as_str() == Some("16:9")).or_else(|| e["covers"].get(0)).and_then(|c| c["url"].as_str()).map(str::to_string);
            out.push(EpisodeTitle {
                id,
                title: text(e, "name"),
                season: e["season"].as_u64().unwrap_or(0) as u32,
                number: e["number"].as_u64().unwrap_or(0) as u32,
                overview: if text(e, "description").is_empty() { text(e, "summary") } else { text(e, "description") },
                runtime_min: e["originalContentDuration"].as_u64().or_else(|| e["duration"].as_u64()).unwrap_or(0) / 60_000,
                art,
                stream,
            });
        }
    }
    out.sort_by_key(|e| (e.season, e.number));
    out
}

/// Fetch Pluto's catalogue with a signed-in session (blocking).
pub fn pluto_titles(session: &crate::pluto::Session) -> Result<Vec<VodTitle>> {
    let json = session.vod_catalog_json()?;
    let list = parse_pluto(&json);
    if list.is_empty() {
        bail!("Pluto's on-demand list was empty");
    }
    Ok(list)
}

fn http(url: &str) -> Result<String> {
    let r = ureq::get(url).set("User-Agent", "NeighbourhoodVideo/2026 (on-demand)").timeout(Duration::from_secs(30)).call().with_context(|| format!("GET {url}"))?;
    Ok(r.into_string()?)
}

fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}

/// Strip the markup the archive allows in descriptions, and collapse the white space.
pub fn strip_markup(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&nbsp;", " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The films in an `advancedsearch` reply.
pub fn parse_archive_search(json: &str) -> Vec<VodTitle> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    v["response"]["docs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let id = d["identifier"].as_str()?.to_string();
            let title = plain(&d["title"]);
            if title.trim().is_empty() {
                return None;
            }
            let year = d["year"].as_str().and_then(|y| y.get(..4)).and_then(|y| y.parse::<i32>().ok()).or_else(|| d["year"].as_i64().map(|y| y as i32));
            Some(VodTitle {
                source: ARCHIVE.into(),
                art: Some(format!("https://archive.org/services/img/{id}")),
                id,
                kind: Kind::Movie,
                title: title.trim().to_string(),
                year,
                overview: strip_markup(&plain(&d["description"])),
                runtime_min: 0,
                rating: None,
                genre: None,
                stream: String::new(),
            })
        })
        .collect()
}

/// The archive's most-watched feature films (blocking).
pub fn archive_titles(limit: usize) -> Result<Vec<VodTitle>> {
    let url = format!(
        "https://archive.org/advancedsearch.php?q=collection%3Afeature_films+AND+mediatype%3Amovies&fl%5B%5D=identifier&fl%5B%5D=title&fl%5B%5D=year&fl%5B%5D=description&sort%5B%5D=downloads+desc&rows={limit}&output=json"
    );
    let list = parse_archive_search(&http(&url)?);
    if list.is_empty() {
        bail!("the Internet Archive list was empty");
    }
    Ok(list)
}

/// The file to play from an archive `metadata` reply: the h.264 derivative when there is one, else any mp4, else the biggest video.
pub fn archive_pick_file(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let files = v["files"].as_array()?;
    let size = |f: &Value| f["size"].as_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let name = |f: &Value| f["name"].as_str().unwrap_or("").to_string();
    let by = |pred: &dyn Fn(&Value) -> bool| files.iter().filter(|f| pred(f)).max_by_key(|f| size(f)).map(name);
    by(&|f| f["format"].as_str() == Some("h.264")).or_else(|| by(&|f| name(f).to_lowercase().ends_with(".mp4"))).or_else(|| by(&|f| matches!(f["format"].as_str(), Some("MPEG4") | Some("512Kb MPEG4") | Some("Ogg Video"))))
}

/// The address to play an archive item from (blocking).
pub fn archive_stream_url(id: &str) -> Result<String> {
    let file = archive_pick_file(&http(&format!("https://archive.org/metadata/{id}"))?).with_context(|| format!("no playable file in {id}"))?;
    Ok(format!("https://archive.org/download/{id}/{}", file.split('/').map(urlencoding::encode).collect::<Vec<_>>().join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLUTO_JSON: &str = r#"{"categories":[
      {"name":"Top","items":[
        {"_id":"m1","name":"The Matrix","slug":"the-matrix-1999-1-1","type":"movie","summary":"Neo wakes.","originalContentDuration":8190000,"rating":"R","genre":"Sci-Fi",
         "covers":[{"aspectRatio":"4:3","url":"http://x/wide.jpg"},{"aspectRatio":"347:500","url":"http://x/poster.jpg"}],
         "stitched":{"paths":[{"type":"mpd","path":"/stitch/dash/episode/m1/main.mpd"},{"type":"hls","path":"/stitch/hls/episode/m1/master.m3u8"}]}},
        {"_id":"s1","name":"A Show","slug":"a-show","type":"series","description":"About a show.","covers":[]}]},
      {"name":"Again","items":[{"_id":"m1","name":"The Matrix","type":"movie","stitched":{"paths":[{"type":"hls","path":"/p"}]}},
        {"_id":"m2","name":"No Stream","type":"movie","stitched":{"paths":[]}},{"_id":"x","name":"A Clip","type":"clip"}]}]}"#;

    #[test]
    fn pluto_titles_come_with_year_poster_length_and_a_stream_path_each_once() {
        let l = parse_pluto(PLUTO_JSON);
        assert_eq!(l.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["m1", "s1"], "a repeat, a film with no stream and a clip are left out");
        let m = &l[0];
        assert_eq!((m.title.as_str(), m.year, m.runtime_min, m.rating.as_deref(), m.genre.as_deref()), ("The Matrix", Some(1999), 136, Some("R"), Some("Sci-Fi")));
        assert_eq!((m.art.as_deref(), m.stream.as_str()), (Some("http://x/poster.jpg"), "/stitch/hls/episode/m1/master.m3u8"));
        assert_eq!((l[1].kind, l[1].overview.as_str()), (Kind::Series, "About a show."));
        assert!(parse_pluto("not json").is_empty());
    }

    #[test]
    fn a_series_gives_its_episodes_in_season_and_episode_order_and_skips_ones_with_no_stream() {
        let j = r#"{"seasons":[
          {"episodes":[{"_id":"e2","name":"Two","season":1,"number":2,"description":"d2","originalContentDuration":2400000,"covers":[{"aspectRatio":"16:9","url":"http://x/2.jpg"}],"stitched":{"paths":[{"type":"hls","path":"/h/e2"}]}},
                       {"_id":"e1","name":"One","season":1,"number":1,"summary":"s1","stitched":{"paths":[{"type":"hls","path":"/h/e1"}]}},
                       {"_id":"bad","name":"No stream","season":1,"number":3,"stitched":{"paths":[]}}]},
          {"episodes":[{"_id":"e3","name":"Three","season":2,"number":1,"stitched":{"paths":[{"type":"hls","path":"/h/e3"}]}}]}]}"#;
        let l = parse_pluto_seasons(j);
        assert_eq!(l.iter().map(|e| (e.season, e.number, e.id.as_str())).collect::<Vec<_>>(), [(1, 1, "e1"), (1, 2, "e2"), (2, 1, "e3")]);
        assert_eq!((l[1].runtime_min, l[1].overview.as_str(), l[1].art.as_deref(), l[0].overview.as_str()), (40, "d2", Some("http://x/2.jpg"), "s1"));
        assert!(parse_pluto_seasons("{}").is_empty());
    }

    #[test]
    fn a_year_is_read_from_a_slug_only_when_it_is_one() {
        assert_eq!(year_from_slug("the-matrix-1999-1-1"), Some(1999));
        assert_eq!(year_from_slug("2001-a-space-odyssey-1968-1-1"), Some(1968), "the last year wins");
        assert_eq!(year_from_slug("a-show"), None);
        assert_eq!(year_from_slug("catch-22-1-1"), None);
        assert_eq!(year_from_slug("x-3000-y"), None);
    }

    #[test]
    fn archive_search_results_become_films_with_clean_descriptions() {
        let j = r#"{"response":{"docs":[{"identifier":"night_of_the_living_dead","title":"Night of the Living Dead","year":"1968","description":["<p>A classic &amp; more</p>"]},
          {"identifier":"x","title":"  "},{"identifier":"y","title":["Plan 9"],"year":1959}]}}"#;
        let l = parse_archive_search(j);
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].year, l[0].overview.as_str(), l[0].source.as_str()), (Some(1968), "A classic & more", ARCHIVE));
        assert_eq!(l[0].art.as_deref(), Some("https://archive.org/services/img/night_of_the_living_dead"));
        assert_eq!((l[1].title.as_str(), l[1].year), ("Plan 9", Some(1959)));
    }

    #[test]
    fn the_file_to_play_is_the_h264_derivative_then_any_mp4_then_the_biggest_video() {
        let j = r#"{"files":[{"name":"a.ogv","format":"Ogg Video","size":"900"},{"name":"a.mp4","format":"h.264","size":"500"},{"name":"orig.mp4","format":"MPEG4","size":"700"},{"name":"b.h264.mp4","format":"h.264","size":"300"}]}"#;
        assert_eq!(archive_pick_file(j).as_deref(), Some("a.mp4"), "the biggest h.264");
        assert_eq!(archive_pick_file(r#"{"files":[{"name":"x.mkv","format":"Matroska","size":"1"},{"name":"y.mp4","format":"MPEG4","size":"2"}]}"#).as_deref(), Some("y.mp4"));
        assert_eq!(archive_pick_file(r#"{"files":[{"name":"t.txt","format":"Text"}]}"#), None);
    }
}
