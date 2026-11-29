//! W846: resolve a programme to web metadata. TVmaze first (shows), then Wikipedia.
//!
//! Matching is deliberately strict (never show a wrong poster): the normalised title must be equal
//! and, when the year is known, it must agree. Anything weaker is "no match" and the caller keeps
//! the provider's own art. A title that matches two different TVmaze shows with no year to choose
//! between them is treated as ambiguous and also yields no match.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::http::{Http, HttpError};

const MAX_JSON: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    Show,
    Film,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Show => "show",
            Kind::Film => "film",
        }
    }
}

/// Everything a lookup is allowed to know (R8): title, year, kind. Nothing else can be put in a
/// request because the URL builders take only this type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Query {
    pub title: String,
    pub year: Option<u16>,
    pub kind: Kind,
}

impl Query {
    pub fn new(title: &str, year: Option<u16>, kind: Kind) -> Self {
        Self { title: title.trim().to_string(), year, kind }
    }
    /// Stable cache key over normalised title + year + kind.
    pub fn key_text(&self) -> String {
        format!("{}|{}|{}", normalise(&self.title), self.year.map(|y| y.to_string()).unwrap_or_default(), self.kind.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    Tvmaze,
    Wikipedia,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub title: String,
    pub year: Option<u16>,
    pub description: Option<String>,
    pub poster_url: Option<String>,
    pub fanart_url: Option<String>,
    pub genres: Vec<String>,
    pub rating: Option<f32>,
    pub source: Source,
}

/// Lowercase alphanumerics separated by single spaces; "&" is "and"; a leading "the" is dropped.
pub fn normalise(s: &str) -> String {
    let s = s.to_lowercase().replace('&', " and ");
    let mut out = String::new();
    for w in s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out.strip_prefix("the ").map(str::to_string).unwrap_or(out)
}

pub fn percent_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

pub fn tvmaze_search_url(q: &Query) -> String {
    format!("https://api.tvmaze.com/search/shows?q={}", percent_encode(&q.title))
}

pub fn wikipedia_summary_url(page_title: &str) -> String {
    format!("https://en.wikipedia.org/api/rest_v1/page/summary/{}", percent_encode(&page_title.replace(' ', "_")))
}

/// Wikipedia page titles to try, most specific first.
pub fn wikipedia_candidates(q: &Query) -> Vec<String> {
    let t = &q.title;
    let mut v = Vec::new();
    match (q.kind, q.year) {
        (Kind::Film, Some(y)) => {
            v.push(format!("{t} ({y} film)"));
            v.push(format!("{t} (film)"));
        }
        (Kind::Film, None) => v.push(format!("{t} (film)")),
        (Kind::Show, Some(y)) => {
            v.push(format!("{t} ({y} TV series)"));
            v.push(format!("{t} (TV series)"));
        }
        (Kind::Show, None) => v.push(format!("{t} (TV series)")),
    }
    v.push(t.clone());
    v
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    Shape(&'static str),
    Json(String),
}

fn parse_json(body: &[u8]) -> Result<Value, ParseError> {
    serde_json::from_slice(body).map_err(|e| ParseError::Json(e.to_string()))
}

fn year_of(date: &Value) -> Option<u16> {
    date.as_str()?.get(..4)?.parse().ok()
}

/// Strip tags and decode the handful of entities TVmaze/Wikipedia emit.
pub fn strip_html(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&#x27;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parse and judge a TVmaze `/search/shows` response. `Ok(None)` means no confident match.
pub fn parse_tvmaze(body: &[u8], q: &Query) -> Result<Option<Meta>, ParseError> {
    let v = parse_json(body)?;
    let arr = v.as_array().ok_or(ParseError::Shape("tvmaze: expected an array"))?;
    let want = normalise(&q.title);
    let mut matches: Vec<(f64, Meta, Option<u16>)> = Vec::new();
    for item in arr {
        let show = item.get("show").ok_or(ParseError::Shape("tvmaze: item without show"))?;
        let name = show.get("name").and_then(Value::as_str).ok_or(ParseError::Shape("tvmaze: show without name"))?;
        if normalise(name) != want {
            continue;
        }
        let premiered = year_of(&show["premiered"]);
        let ended = year_of(&show["ended"]);
        if let (Some(y), Some(p)) = (q.year, premiered) {
            // The year may be the premiere or any year the show ran; a running show has no end.
            if y < p || ended.is_some_and(|e| y > e) {
                continue;
            }
        } else if q.year.is_some() && premiered.is_none() {
            continue; // cannot confirm the year
        }
        let image = &show["image"];
        let poster = image.get("original").or_else(|| image.get("medium")).and_then(Value::as_str).map(|s| s.replace("http://", "https://"));
        let meta = Meta {
            title: name.to_string(),
            year: premiered,
            description: show.get("summary").and_then(Value::as_str).map(strip_html).filter(|s| !s.is_empty()),
            poster_url: poster.clone(),
            fanart_url: None,
            genres: show.get("genres").and_then(Value::as_array).map(|g| g.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            rating: show.pointer("/rating/average").and_then(Value::as_f64).map(|r| r as f32),
            source: Source::Tvmaze,
        };
        matches.push((item.get("score").and_then(Value::as_f64).unwrap_or(0.0), meta, premiered));
    }
    if matches.is_empty() {
        return Ok(None);
    }
    if q.year.is_none() {
        // Without a year, two different shows with the same name are an unresolvable ambiguity.
        let first = matches[0].2;
        if matches.iter().any(|m| m.2 != first) {
            return Ok(None);
        }
    }
    matches.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let best = matches.remove(0).1;
    // A match with nothing to show is no use to the caller.
    if best.poster_url.is_none() && best.description.is_none() {
        return Ok(None);
    }
    Ok(Some(best))
}

/// Parse and judge a Wikipedia REST summary. `Ok(None)` means the page is not a confident match.
pub fn parse_wikipedia(body: &[u8], q: &Query) -> Result<Option<Meta>, ParseError> {
    let v = parse_json(body)?;
    let obj = v.as_object().ok_or(ParseError::Shape("wikipedia: expected an object"))?;
    let ty = obj.get("type").and_then(Value::as_str).ok_or(ParseError::Shape("wikipedia: no type"))?;
    if ty != "standard" {
        return Ok(None); // disambiguation, no-extract, etc.
    }
    let title = obj.get("title").and_then(Value::as_str).ok_or(ParseError::Shape("wikipedia: no title"))?;
    let bare = title.split(" (").next().unwrap_or(title);
    if normalise(bare) != normalise(&q.title) {
        return Ok(None);
    }
    let extract = obj.get("extract").and_then(Value::as_str).unwrap_or("");
    let short = obj.get("description").and_then(Value::as_str).unwrap_or("");
    let first_sentence: String = extract.chars().take(240).collect();
    let hay = format!("{short} {first_sentence}").to_lowercase();
    let kind_ok = match q.kind {
        Kind::Film => hay.contains("film") || hay.contains("movie"),
        Kind::Show => hay.contains("television") || hay.contains("tv series") || hay.contains("sitcom") || hay.contains("series"),
    };
    if !kind_ok {
        return Ok(None);
    }
    if let Some(y) = q.year {
        let ys = y.to_string();
        let in_title = title.contains(&ys);
        if !(hay.contains(&ys) || in_title) {
            return Ok(None);
        }
    }
    let thumb = obj.get("thumbnail").and_then(|t| t.get("source")).and_then(Value::as_str);
    let original = obj.get("originalimage").and_then(|t| t.get("source")).and_then(Value::as_str);
    let meta = Meta {
        title: bare.to_string(),
        year: q.year,
        description: Some(extract.trim().to_string()).filter(|s| !s.is_empty()),
        poster_url: thumb.or(original).map(str::to_string),
        fanart_url: original.map(str::to_string),
        genres: Vec::new(),
        rating: None,
        source: Source::Wikipedia,
    };
    if meta.poster_url.is_none() && meta.description.is_none() {
        return Ok(None);
    }
    Ok(Some(meta))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    Network(HttpError),
    Parse(ParseError),
}

pub struct Resolver<H: Http> {
    http: H,
}

impl<H: Http> Resolver<H> {
    pub fn new(http: H) -> Self {
        Self { http }
    }

    /// `Ok(Some)` confident match, `Ok(None)` definite no-match (cacheable as a miss), `Err` the
    /// lookup could not be completed (not cacheable as a miss).
    pub fn resolve(&self, q: &Query) -> Result<Option<Meta>, ResolveError> {
        if normalise(&q.title).is_empty() {
            return Ok(None);
        }
        let mut last_err = None;
        if q.kind == Kind::Show {
            match self.http.get(&tvmaze_search_url(q), MAX_JSON) {
                Ok(b) => match parse_tvmaze(&b, q) {
                    Ok(Some(m)) => return Ok(Some(m)),
                    Ok(None) => {}
                    Err(e) => last_err = Some(ResolveError::Parse(e)),
                },
                Err(e) => last_err = Some(ResolveError::Network(e)),
            }
        }
        let mut wiki_failed = false;
        for page in wikipedia_candidates(q) {
            match self.http.get(&wikipedia_summary_url(&page), MAX_JSON) {
                Ok(b) => match parse_wikipedia(&b, q) {
                    Ok(Some(m)) => return Ok(Some(m)),
                    Ok(None) => {}
                    Err(e) => {
                        wiki_failed = true;
                        last_err = Some(ResolveError::Parse(e));
                    }
                },
                Err(HttpError::Status(404)) => {}
                Err(e) => {
                    wiki_failed = true;
                    last_err = Some(ResolveError::Network(e));
                    break;
                }
            }
        }
        // Only report failure when nothing definite was learned.
        match last_err {
            Some(e) if wiki_failed || q.kind == Kind::Film => Err(e),
            _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::*;
    use super::super::testutil::FakeHttp;
    use super::*;

    fn show(t: &str, y: Option<u16>) -> Query {
        Query::new(t, y, Kind::Show)
    }
    fn film(t: &str, y: Option<u16>) -> Query {
        Query::new(t, y, Kind::Film)
    }

    #[test]
    fn normalisation_and_tvmaze_picks_the_exact_title_and_and_tvmaze_year_must_fall_inside_the_run_and_tvmaze_pa() {
        // Merged from `normalisation_and_tvmaze_picks_the_exact_title_and_cleans_the_summary` and `tvmaze_year_must_fall_inside_the_run_and_tvmaze_partial_title_is_not_a_match`; each runs in its own closure.
        (|| {
        // Merged from `normalisation` and `tvmaze_picks_the_exact_title_and_cleans_the_summary`; each runs in its own closure.
        (|| {
        assert_eq!(normalise("The  Office!"), "office");
        assert_eq!(normalise("Law & Order"), "law and order");
        assert_eq!(normalise("  "), "");
    })();
        (|| {
        let m = parse_tvmaze(TVMAZE_COLUMBO.as_bytes(), &show("Columbo", None)).unwrap().unwrap();
        assert_eq!((m.title.as_str(), m.year, m.rating), ("Columbo", Some(1971), Some(8.6)));
        assert_eq!(m.description.as_deref(), Some("Columbo is a homicide detective & a rumpled genius."));
        assert!(m.poster_url.unwrap().starts_with("https://"), "http upgraded");
        assert_eq!(m.genres, vec!["Drama", "Crime", "Mystery"]);
    })();
    })();
        (|| {
        // Merged from `tvmaze_year_must_fall_inside_the_run` and `tvmaze_partial_title_is_not_a_match`; each runs in its own closure.
        (|| {
        assert!(parse_tvmaze(TVMAZE_COLUMBO.as_bytes(), &show("Columbo", Some(1985))).unwrap().is_some());
        assert!(parse_tvmaze(TVMAZE_COLUMBO.as_bytes(), &show("Columbo", Some(1960))).unwrap().is_none(), "before premiere");
        assert!(parse_tvmaze(TVMAZE_COLUMBO.as_bytes(), &show("Columbo", Some(2010))).unwrap().is_none(), "after it ended");
    })();
        (|| {
        assert!(parse_tvmaze(TVMAZE_COLUMBO.as_bytes(), &show("Columbo Files Extra", None)).unwrap().is_none());
        assert!(parse_tvmaze(TVMAZE_COLUMBO.as_bytes(), &show("Colum", None)).unwrap().is_none());
    })();
    })();
    }

    #[test]
    fn ambiguous_title_without_year_is_rejected_with_year_and_wikipedia_film_match_and_year_check_and_wikipedia_() {
        // Merged from `ambiguous_title_without_year_is_rejected_with_year_it_resolves_and_tvmaze_strict_shape` and `wikipedia_film_match_and_year_check_and_wikipedia_disambiguation_and_wrong_topic_are_rejected`; each runs in its own closure.
        (|| {
        // Merged from `ambiguous_title_without_year_is_rejected_with_year_it_resolves` and `tvmaze_strict_shape`; each runs in its own closure.
        (|| {
        assert!(parse_tvmaze(TVMAZE_SHAMELESS.as_bytes(), &show("Shameless", None)).unwrap().is_none());
        let uk = parse_tvmaze(TVMAZE_SHAMELESS.as_bytes(), &show("Shameless", Some(2005))).unwrap().unwrap();
        assert_eq!(uk.description.as_deref(), Some("UK."));
        let both = parse_tvmaze(TVMAZE_SHAMELESS.as_bytes(), &show("Shameless", Some(2012))).unwrap().unwrap();
        assert_eq!(both.year, Some(2004), "overlap: the higher-scored show wins");
    })();
        (|| {
        assert!(parse_tvmaze(b"{}", &show("A", None)).is_err());
        assert!(parse_tvmaze(b"garbage", &show("A", None)).is_err());
        assert!(parse_tvmaze(br#"[{"score":1}]"#, &show("A", None)).is_err());
        assert_eq!(parse_tvmaze(b"[]", &show("A", None)).unwrap(), None);
        // A matching show with neither image nor summary is useless.
        let bare = br#"[{"score":1,"show":{"name":"A","premiered":"2000-01-01","image":null,"summary":null}}]"#;
        assert_eq!(parse_tvmaze(bare, &show("A", None)).unwrap(), None);
    })();
    })();
        (|| {
        // Merged from `wikipedia_film_match_and_year_check` and `wikipedia_disambiguation_and_wrong_topic_are_rejected`; each runs in its own closure.
        (|| {
        let m = parse_wikipedia(WIKI_FILM.as_bytes(), &film("The Shining", Some(1980))).unwrap().unwrap();
        assert_eq!(m.source, Source::Wikipedia);
        assert_eq!(m.title, "The Shining");
        assert_eq!(m.poster_url.as_deref(), Some("https://upload.wikimedia.org/thumb/shining.jpg"));
        assert_eq!(m.fanart_url.as_deref(), Some("https://upload.wikimedia.org/shining.jpg"));
        assert!(parse_wikipedia(WIKI_FILM.as_bytes(), &film("The Shining", Some(1997))).unwrap().is_none(), "wrong year");
        assert!(parse_wikipedia(WIKI_FILM.as_bytes(), &show("The Shining", None)).unwrap().is_none(), "wrong kind");
        assert!(parse_wikipedia(WIKI_FILM.as_bytes(), &film("Shining Time Station", None)).unwrap().is_none(), "wrong title");
    })();
        (|| {
        assert!(parse_wikipedia(WIKI_DISAMBIG.as_bytes(), &film("Crash", None)).unwrap().is_none());
        assert!(parse_wikipedia(WIKI_WRONG_THING.as_bytes(), &film("Heat", None)).unwrap().is_none());
        assert!(parse_wikipedia(b"[]", &film("Heat", None)).is_err());
    })();
    })();
    }

    #[test]
    fn show_falls_back_to_wikipedia_when_tvmaze_has_nothi_and_nothing_found_everywhere_is_a_clean_miss_but_outag() {
        // Merged from `show_falls_back_to_wikipedia_when_tvmaze_has_nothing_and_tvmaze_first_for_shows_and_stops_there` and `nothing_found_everywhere_is_a_clean_miss_but_outages_are_errors_and_requests_contain_only_title_year_and_kind`; each runs in its own closure.
        (|| {
        // Merged from `show_falls_back_to_wikipedia_when_tvmaze_has_nothing` and `tvmaze_first_for_shows_and_stops_there`; each runs in its own closure.
        (|| {
        let http = FakeHttp::default().route("api.tvmaze.com", Ok("[]")).route("(film)", Err(HttpError::Status(404))).route("The_Shining", Ok(WIKI_FILM));
        // A film query never touches TVmaze.
        let r = Resolver::new(http.clone()).resolve(&film("The Shining", Some(1980))).unwrap().unwrap();
        assert_eq!(r.source, Source::Wikipedia);
        assert!(http.urls().iter().all(|u| !u.contains("tvmaze")));
    })();
        (|| {
        let http = FakeHttp::default().route("api.tvmaze.com", Ok(TVMAZE_COLUMBO));
        let r = Resolver::new(http.clone()).resolve(&show("Columbo", Some(1971))).unwrap().unwrap();
        assert_eq!(r.source, Source::Tvmaze);
        assert_eq!(http.urls().len(), 1);
    })();
    })();
        (|| {
        // Merged from `nothing_found_everywhere_is_a_clean_miss_but_outages_are_errors` and `requests_contain_only_title_year_and_kind`; each runs in its own closure.
        (|| {
        let miss = FakeHttp::default().route("tvmaze", Ok("[]"));
        assert_eq!(Resolver::new(miss).resolve(&show("Zzzz", None)), Ok(None));
        let down = FakeHttp::default().route("tvmaze", Err(HttpError::Transport("x".into()))).route("wikipedia", Err(HttpError::Transport("x".into())));
        assert!(Resolver::new(down).resolve(&show("Zzzz", None)).is_err());
        assert_eq!(Resolver::new(FakeHttp::default()).resolve(&show("  ", None)), Ok(None), "empty title makes no request");
    })();
        (|| {
        // R8: whatever else exists, the only request inputs are the query's own fields.
        let http = FakeHttp::default().route("tvmaze", Ok("[]"));
        let r = Resolver::new(http.clone());
        let _ = r.resolve(&show("Columbo", Some(1971)));
        let _ = r.resolve(&film("Heat", Some(1995)));
        let urls = http.urls();
        assert!(urls.len() >= 3);
        for u in &urls {
            let ok = u.starts_with("https://api.tvmaze.com/search/shows?q=Columbo") && !u.contains('&') || u.starts_with("https://en.wikipedia.org/api/rest_v1/page/summary/");
            assert!(ok, "unexpected request {u}");
            let rest = u.split("summary/").nth(1).or_else(|| u.split("q=").nth(1)).unwrap();
            let decoded = rest.replace("%20", " ").replace("%28", "(").replace("%29", ")").replace('_', " ");
            let stripped: String = decoded.replace("Columbo", "").replace("Heat", "").replace("1971", "").replace("1995", "").replace("TV series", "").replace("film", "").replace(['(', ')', ' '], "");
            assert!(stripped.is_empty(), "extra data in {u}: {stripped:?}");
        }
        assert!(urls.iter().any(|u| u.contains("%281971_TV_series%29")));
        assert!(urls.iter().any(|u| u.contains("%281995_film%29")));
    })();
    })();
    }

    #[test]
    fn titles_are_percent_encoded() {
        assert_eq!(tvmaze_search_url(&show("Law & Order: SVU", None)), "https://api.tvmaze.com/search/shows?q=Law%20%26%20Order%3A%20SVU");
        assert!(wikipedia_summary_url("A/B ?").ends_with("A%2FB_%3F"));
    }

    /// Live check against the real API; run with `cargo test -p mde-leanback -- --ignored live`.
    #[test]
    #[ignore]
    fn live_tvmaze_columbo() {
        let r = Resolver::new(crate::meta::http::UreqHttp::new());
        let m = r.resolve(&show("Columbo", None)).expect("network").expect("a match");
        eprintln!("LIVE: {m:#?}");
        assert_eq!(m.title, "Columbo");
        assert!(m.poster_url.is_some());
    }
}
