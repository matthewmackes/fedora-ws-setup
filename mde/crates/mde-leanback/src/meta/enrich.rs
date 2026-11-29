//! W849: fill guide gaps from the web without ever overwriting provider data, and without ever
//! blocking or panicking on lookup failure.

use crate::guide_model::PanelMeta;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::guide::{enrich, GuideProgramme};

use super::cache::{DiskCache, Lookup as CacheLookup};
use super::http::Http;
use super::resolver::{Kind, Meta, Query, Resolver};

/// Anything that can turn a title/year/kind into metadata.
pub trait Lookup {
    fn lookup(&self, q: &Query) -> Option<Meta>;
}

/// Resolver plus disk cache: hits and recent misses never touch the network; transport errors are
/// not cached (so they retry next time) and yield `None`.
pub struct CachedResolver<H: Http> {
    resolver: Resolver<H>,
    cache: Option<DiskCache>,
}

impl<H: Http> CachedResolver<H> {
    pub fn new(resolver: Resolver<H>, cache: Option<DiskCache>) -> Self {
        Self { resolver, cache }
    }
}

impl<H: Http> Lookup for CachedResolver<H> {
    fn lookup(&self, q: &Query) -> Option<Meta> {
        if let Some(c) = &self.cache {
            match c.get_meta(q) {
                CacheLookup::Hit(m) => return Some(*m),
                CacheLookup::Miss => return None,
                CacheLookup::Absent => {}
            }
        }
        match self.resolver.resolve(q) {
            Ok(found) => {
                if let Some(c) = &self.cache {
                    c.put_meta(q, found.as_ref());
                }
                found
            }
            Err(e) => {
                tracing::debug!("metadata lookup failed for {:?}: {e:?}", q.title);
                None
            }
        }
    }
}

/// Programmes of at least this length are treated as films (guides carry no explicit kind).
const FILM_MIN_SECS: i64 = 100 * 60;

/// Split a trailing "(YYYY)" off a title: `"Heat (1995)"` becomes `("Heat", Some(1995))`.
pub fn split_year(title: &str) -> (String, Option<u16>) {
    let t = title.trim();
    if let Some(open) = t.rfind('(') {
        if let Some(inner) = t[open + 1..].strip_suffix(')') {
            if inner.len() == 4 {
                if let Ok(y) = inner.parse::<u16>() {
                    if (1880..=2100).contains(&y) {
                        return (t[..open].trim().to_string(), Some(y));
                    }
                }
            }
        }
    }
    (t.to_string(), None)
}

pub fn query_for(p: &GuideProgramme) -> Query {
    let (title, year) = split_year(&p.title);
    let kind = if p.end - p.start >= FILM_MIN_SECS { Kind::Film } else { Kind::Show };
    Query::new(&title, year, kind)
}

fn needs_enrichment(p: &GuideProgramme) -> bool {
    p.description.as_deref().map(str::trim).unwrap_or("").is_empty() || p.poster_url.is_none()
}

/// Fill description/poster gaps from `lookup`. Provider data always wins (via `guide::enrich`);
/// a failing or panicking lookup leaves the programme unchanged. One lookup per distinct query.
pub fn enrich_programmes<L: Lookup>(lookup: &L, programmes: Vec<GuideProgramme>) -> Vec<GuideProgramme> {
    let mut seen: HashMap<Query, Option<Meta>> = HashMap::new();
    programmes
        .into_iter()
        .map(|p| {
            if !needs_enrichment(&p) {
                return p;
            }
            let q = query_for(&p);
            let meta = seen.entry(q.clone()).or_insert_with(|| catch_unwind(AssertUnwindSafe(|| lookup.lookup(&q))).unwrap_or(None)).clone();
            match meta {
                Some(m) => enrich(p, m.description, m.poster_url),
                None => p,
            }
        })
        .collect()
}

/// What the focus panel shows beyond the programme itself: genre, rating and fanart from the web.
/// (The programme has no fields for these; the panel takes them as [`PanelMeta`].)
pub fn panel_meta(m: &Meta) -> PanelMeta {
    PanelMeta {
        rating: m.rating.map(|r| format!("{r:.1}/10")),
        genre: (!m.genres.is_empty()).then(|| m.genres.iter().take(3).cloned().collect::<Vec<_>>().join(", ")),
        cast: Vec::new(),
        fanart_url: m.fanart_url.clone(),
    }
}

/// Like [`enrich_programmes`], and also returns genre/rating/fanart per programme id for the focus
/// panel. Every programme is looked up (at most once per distinct query), because a programme whose
/// description and poster are complete can still lack a genre or fanart. Provider data still wins.
pub fn enrich_with_panel_meta<L: Lookup>(lookup: &L, programmes: Vec<GuideProgramme>) -> (Vec<GuideProgramme>, HashMap<String, PanelMeta>) {
    let mut seen: HashMap<Query, Option<Meta>> = HashMap::new();
    let mut extras = HashMap::new();
    let out = programmes
        .into_iter()
        .map(|p| {
            let q = query_for(&p);
            let meta = seen.entry(q.clone()).or_insert_with(|| catch_unwind(AssertUnwindSafe(|| lookup.lookup(&q))).unwrap_or(None)).clone();
            match meta {
                Some(m) => {
                    extras.insert(p.id.clone(), panel_meta(&m));
                    if needs_enrichment(&p) { enrich(p, m.description, m.poster_url) } else { p }
                }
                None => p,
            }
        })
        .collect();
    (out, extras)
}

#[cfg(test)]
mod tests {
    use super::super::cache::DiskCache;
    use super::super::fixtures::*;
    use super::super::http::HttpError;
    use super::super::resolver::*;
    use super::super::testutil::*;
    use super::*;
    use crate::guide::{Badges, Provenance};
    use std::cell::Cell;

    fn prog(title: &str, mins: i64) -> GuideProgramme {
        GuideProgramme { id: title.into(), title: title.into(), start: 0, end: mins * 60, description: None, description_from: Provenance::Provider, poster_url: None, poster_from: Provenance::Provider, badges: Badges::default(), watched: false }
    }

    #[test]
    fn query_derivation() {
        assert_eq!(split_year("Heat (1995)"), ("Heat".into(), Some(1995)));
        assert_eq!(split_year("Ally (Part 2)"), ("Ally (Part 2)".into(), None));
        let q = query_for(&prog("Heat (1995)", 170));
        assert_eq!((q.title.as_str(), q.year, q.kind), ("Heat", Some(1995), Kind::Film));
        assert_eq!(query_for(&prog("Columbo", 50)).kind, Kind::Show);
    }

    struct Fixed(Option<Meta>, Cell<u32>);
    impl Lookup for Fixed {
        fn lookup(&self, _: &Query) -> Option<Meta> {
            self.1.set(self.1.get() + 1);
            self.0.clone()
        }
    }
    struct Panics;
    impl Lookup for Panics {
        fn lookup(&self, _: &Query) -> Option<Meta> {
            panic!("boom")
        }
    }
    fn some_meta() -> Meta {
        Meta { title: "T".into(), year: None, description: Some("Web plot".into()), poster_url: Some("https://w/p.jpg".into()), fanart_url: None, genres: vec![], rating: None, source: Source::Tvmaze }
    }

    #[test]
    fn panel_meta_carries_genre_rating_and_fanart_and_ext_and_fills_gaps_and_marks_web_and_provider_data_wins_an() {
        // Merged from `panel_meta_carries_genre_rating_and_fanart_and_extras_are_returned_even_when_the_provider_data_is_complete` and `fills_gaps_and_marks_web_and_provider_data_wins_and_skips_lookup`; each runs in its own closure.
        (|| {
        // Merged from `panel_meta_carries_genre_rating_and_fanart` and `extras_are_returned_even_when_the_provider_data_is_complete`; each runs in its own closure.
        (|| {
        let mut m = some_meta();
        m.genres = vec!["Drama".into(), "Crime".into(), "Mystery".into(), "Extra".into()];
        m.rating = Some(8.04);
        m.fanart_url = Some("https://w/f.jpg".into());
        let pm = panel_meta(&m);
        assert_eq!(pm.genre.as_deref(), Some("Drama, Crime, Mystery"), "at most three genres");
        assert_eq!(pm.rating.as_deref(), Some("8.0/10"));
        assert_eq!(pm.fanart_url.as_deref(), Some("https://w/f.jpg"));
        assert_eq!(panel_meta(&some_meta()), PanelMeta::default(), "nothing to show when the web had nothing");
    })();
        (|| {
        let mut m = some_meta();
        m.genres = vec!["Drama".into()];
        let l = Fixed(Some(m), Cell::new(0));
        let mut p = prog("Columbo", 50);
        p.description = Some("Provider plot".into());
        p.poster_url = Some("provider.png".into());
        let (out, extras) = enrich_with_panel_meta(&l, vec![p, prog("Columbo", 50)]);
        assert_eq!(out[0].description.as_deref(), Some("Provider plot"), "provider wins");
        assert_eq!(extras.len(), 1, "keyed by programme id; both share an id here");
        assert_eq!(extras["Columbo"].genre.as_deref(), Some("Drama"));
        assert_eq!(l.1.get(), 1, "one lookup per distinct query");
    })();
    })();
        (|| {
        // Merged from `fills_gaps_and_marks_web` and `provider_data_wins_and_skips_lookup`; each runs in its own closure.
        (|| {
        let l = Fixed(Some(some_meta()), Cell::new(0));
        let out = enrich_programmes(&l, vec![prog("A", 30)]);
        assert_eq!(out[0].description.as_deref(), Some("Web plot"));
        assert_eq!((out[0].description_from, out[0].poster_from), (Provenance::Web, Provenance::Web));
    })();
        (|| {
        let mut p = prog("A", 30);
        p.description = Some("Pluto text".into());
        p.poster_url = Some("pluto.png".into());
        let l = Fixed(Some(some_meta()), Cell::new(0));
        let out = enrich_programmes(&l, vec![p.clone()]);
        assert_eq!(out[0], p);
        assert_eq!(l.1.get(), 0, "nothing to fill, no lookup");
        let mut half = prog("B", 30);
        half.poster_url = Some("pluto.png".into());
        let out = enrich_programmes(&l, vec![half]);
        assert_eq!(out[0].poster_url.as_deref(), Some("pluto.png"));
        assert_eq!(out[0].description.as_deref(), Some("Web plot"));
        assert_eq!(out[0].poster_from, Provenance::Provider);
    })();
    })();
    }

    #[test]
    fn repeated_titles_are_looked_up_once_and_a_panicking_and_network_failure_degrades_and_is_not_cached_as_a_mi() {
        // Merged from `repeated_titles_are_looked_up_once_and_a_panicking_lookup_is_contained` and `network_failure_degrades_and_is_not_cached_as_a_miss_and_miss_is_cached_and_not_requeried`; each runs in its own closure.
        (|| {
        // Merged from `repeated_titles_are_looked_up_once` and `a_panicking_lookup_is_contained`; each runs in its own closure.
        (|| {
        let l = Fixed(None, Cell::new(0));
        let out = enrich_programmes(&l, vec![prog("A", 30), prog("A", 30), prog("A", 30)]);
        assert_eq!(l.1.get(), 1);
        assert!(out.iter().all(|p| p.description.is_none()), "no match keeps provider state");
    })();
        (|| {
        let out = enrich_programmes(&Panics, vec![prog("A", 30)]);
        assert_eq!(out.len(), 1);
        assert!(out[0].description.is_none());
    })();
    })();
        (|| {
        // Merged from `network_failure_degrades_and_is_not_cached_as_a_miss` and `miss_is_cached_and_not_requeried`; each runs in its own closure.
        (|| {
        let td = TempDir::new();
        let http = FakeHttp::default().route("tvmaze", Err(HttpError::Transport("down".into()))).route("wikipedia", Err(HttpError::Transport("down".into())));
        let c = CachedResolver::new(Resolver::new(http.clone()), Some(DiskCache::new(td.path().into(), Box::new(FakeClock::new(1)), u64::MAX)));
        let out = enrich_programmes(&c, vec![prog("Columbo", 50)]);
        assert!(out[0].description.is_none());
        let n = http.urls().len();
        enrich_programmes(&c, vec![prog("Columbo", 50)]);
        assert!(http.urls().len() > n, "errors are retried, not cached");
    })();
        (|| {
        let td = TempDir::new();
        let http = FakeHttp::default().route("tvmaze", Ok("[]")).route("wikipedia", Err(HttpError::Status(404)));
        let c = CachedResolver::new(Resolver::new(http.clone()), Some(DiskCache::new(td.path().into(), Box::new(FakeClock::new(1)), u64::MAX)));
        enrich_programmes(&c, vec![prog("Nothing Here", 30)]);
        let n = http.urls().len();
        assert!(n >= 1);
        enrich_programmes(&c, vec![prog("Nothing Here", 30)]);
        assert_eq!(http.urls().len(), n);
    })();
    })();
    }

    #[test]
    fn end_to_end_with_cache_hit() {
        let td = TempDir::new();
        let http = FakeHttp::default().route("tvmaze", Ok(TVMAZE_COLUMBO));
        let c = CachedResolver::new(Resolver::new(http.clone()), Some(DiskCache::new(td.path().into(), Box::new(FakeClock::new(1)), u64::MAX)));
        let out = enrich_programmes(&c, vec![prog("Columbo", 50)]);
        assert!(out[0].description.as_deref().unwrap().contains("homicide detective & a rumpled genius"));
        assert_eq!(out[0].poster_url.as_deref(), Some("https://static.tvmaze.com/uploads/images/original_untouched/1/1.jpg"));
        enrich_programmes(&c, vec![prog("Columbo", 50)]);
        assert_eq!(http.urls().len(), 1);
    }
}
