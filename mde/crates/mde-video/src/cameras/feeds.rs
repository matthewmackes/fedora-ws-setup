//! "Corresponding police and fire" (Q11): which scanner feeds cover a camera's location.

use super::geo::{miles_between, LatLon};
use super::model::{AudioFeed, Camera, FeedSource, Service};

/// A feed that covers a point, with how far its centre is.
#[derive(Debug, Clone, PartialEq)]
pub struct Cover<'a> {
    pub feed: &'a AudioFeed,
    pub miles: f64,
}

/// Feeds of one `service` that cover `at`, nearest centre first. A feed covers a point when the
/// point is inside its coverage radius. Ties go to the more reliable source (direct, then
/// Broadcastify, then OpenMHz clips) and then the name, so the order never flickers.
pub fn covering<'a>(feeds: &'a [AudioFeed], at: LatLon, service: Service) -> Vec<Cover<'a>> {
    let mut v: Vec<Cover<'a>> = feeds
        .iter()
        .filter(|f| f.service == service || f.service == Service::Combined)
        .filter_map(|f| {
            let d = miles_between(f.pos()?, at);
            (d <= f.coverage_miles).then_some(Cover { feed: f, miles: d })
        })
        .collect();
    v.sort_by(|a, b| a.miles.partial_cmp(&b.miles).unwrap_or(std::cmp::Ordering::Equal).then_with(|| rank(a.feed.source).cmp(&rank(b.feed.source))).then_with(|| a.feed.name.cmp(&b.feed.name)));
    v
}

fn rank(s: FeedSource) -> u8 {
    match s {
        FeedSource::Direct => 0,
        FeedSource::Broadcastify => 1,
        FeedSource::OpenMhz => 2,
    }
}

/// The police and fire feeds for a camera: (police, fire), each nearest first.
pub fn for_camera<'a>(feeds: &'a [AudioFeed], cam: &Camera) -> (Vec<Cover<'a>>, Vec<Cover<'a>>) {
    match cam.pos() {
        Some(p) => (covering(feeds, p, Service::Police), covering(feeds, p, Service::Fire)),
        None => (vec![], vec![]),
    }
}

const CATALOGUE: &str = include_str!("../../data/cameras/feeds.json");

/// The bundled catalogue of scanner feeds (Broadcastify, linked out only). Entries with a bad
/// position or a non-numeric id are dropped at load time.
pub fn catalogue() -> Vec<AudioFeed> {
    #[derive(serde::Deserialize)]
    struct File {
        feeds: Vec<AudioFeed>,
    }
    let f: File = serde_json::from_str(CATALOGUE).expect("bundled feeds.json is valid");
    f.feeds.into_iter().filter(|a| a.pos().is_some() && a.id.strip_prefix("bcfy:").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))).collect()
}

/// A feed that is only clips (OpenMHz) has no continuous stream: the UI says "recent calls".
pub fn is_continuous(f: &AudioFeed) -> bool {
    f.source != FeedSource::OpenMhz && f.stream_url.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::model::{CameraKind, Media, SourceClass};

    fn feed(id: &str, service: Service, source: FeedSource, lat: f64, lon: f64, radius: f64) -> AudioFeed {
        AudioFeed { id: id.into(), name: id.into(), service, source, lat, lon, coverage_miles: radius, stream_url: Some("https://x/s".into()) }
    }

    fn cam(lat: f64, lon: f64) -> Camera {
        Camera { id: "c".into(), name: "c".into(), kind: CameraKind::Traffic, source: "s".into(), class: SourceClass::Official, lat, lon, state: "NY".into(), county: None, media: Media::Still { url: "https://x/a.jpg".into(), every_secs: 10 } }
    }

    fn sample() -> Vec<AudioFeed> {
        vec![
            feed("buffalo-police", Service::Police, FeedSource::Broadcastify, 42.8864, -78.8784, 8.0),
            feed("erie-county-sheriff", Service::Police, FeedSource::Direct, 42.88, -78.87, 40.0),
            feed("niagara-falls-police", Service::Police, FeedSource::OpenMhz, 43.0962, -79.0377, 6.0),
            feed("buffalo-fire", Service::Fire, FeedSource::Broadcastify, 42.8864, -78.8784, 8.0),
            feed("lockport-fire", Service::Fire, FeedSource::Broadcastify, 43.1706, -78.6903, 6.0),
        ]
    }

    #[test]
    fn a_combined_feed_covers_both_police_and_fire_and_the_bundled_catalogue_is_valid_and_covers_downtown_buffalo() {
        // Merged from `a_combined_feed_covers_both_police_and_fire` and `the_bundled_catalogue_is_valid_and_covers_downtown_buffalo`; each runs in its own closure.
        (|| {
        let f = vec![feed("both", Service::Combined, FeedSource::Broadcastify, 42.89, -78.88, 5.0)];
        let (police, fire) = for_camera(&f, &cam(42.89, -78.88));
        assert_eq!((police.len(), fire.len()), (1, 1));
    })();
        (|| {
        let c = catalogue();
        assert!(c.len() >= 20, "{}", c.len());
        let mut ids: Vec<&str> = c.iter().map(|f| f.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), c.len(), "no duplicate feed ids");
        assert!(c.iter().all(|f| f.source == FeedSource::Broadcastify && f.stream_url.is_none()), "link-out only: no stream URLs are bundled");
        assert!(c.iter().all(|f| f.coverage_miles > 0.0 && f.coverage_miles <= 30.0));
        let downtown = cam(42.8864, -78.8784);
        let (police, fire) = for_camera(&c, &downtown);
        assert!(police.iter().any(|p| p.feed.name.contains("Buffalo")), "a Buffalo police feed covers downtown");
        assert!(fire.iter().any(|p| p.feed.name.contains("Buffalo")), "and a Buffalo fire feed");
    })();
    }

    #[test]
    fn only_feeds_whose_area_contains_the_camera_count_and_a_camera_far_from_a_city_gets_the_county_feed_only() {
        // Merged from `only_feeds_whose_area_contains_the_camera_count` and `a_camera_far_from_a_city_gets_the_county_feed_only`; each runs in its own closure.
        (|| {
        let f = sample();
        // A downtown Buffalo camera: Buffalo PD and the county sheriff, not Niagara Falls PD.
        let (police, fire) = for_camera(&f, &cam(42.89, -78.88));
        let names: Vec<&str> = police.iter().map(|c| c.feed.id.as_str()).collect();
        assert_eq!(names, vec!["buffalo-police", "erie-county-sheriff"], "nearest centre first: the city feed is about half a mile away, the sheriff's centre a little further");
        assert_eq!(fire.len(), 1);
        assert_eq!(fire[0].feed.id, "buffalo-fire");
    })();
        (|| {
        let f = sample();
        let (police, fire) = for_camera(&f, &cam(42.60, -78.60));
        assert_eq!(police.iter().map(|c| c.feed.id.as_str()).collect::<Vec<_>>(), vec!["erie-county-sheriff"]);
        assert!(fire.is_empty(), "no fire feed covers it: the UI says so instead of guessing");
    })();
    }

    #[test]
    fn ties_prefer_the_more_reliable_source_then_the_name_and_clip_only_feeds_are_not_continuous() {
        // Merged from `ties_prefer_the_more_reliable_source_then_the_name` and `clip_only_feeds_are_not_continuous`; each runs in its own closure.
        (|| {
        let f = vec![feed("b-clips", Service::Police, FeedSource::OpenMhz, 42.9, -78.9, 10.0), feed("a-stream", Service::Police, FeedSource::Broadcastify, 42.9, -78.9, 10.0), feed("direct", Service::Police, FeedSource::Direct, 42.9, -78.9, 10.0)];
        let c = covering(&f, LatLon::new(42.9, -78.9).unwrap(), Service::Police);
        assert_eq!(c.iter().map(|x| x.feed.id.as_str()).collect::<Vec<_>>(), vec!["direct", "a-stream", "b-clips"]);
    })();
        (|| {
        let mut clips = feed("c", Service::Fire, FeedSource::OpenMhz, 42.9, -78.9, 5.0);
        assert!(!is_continuous(&clips));
        clips.source = FeedSource::Broadcastify;
        assert!(is_continuous(&clips));
        clips.stream_url = None;
        assert!(!is_continuous(&clips), "no URL, no stream");
    })();
    }

    #[test]
    fn bad_positions_never_match() {
        let mut f = sample();
        f[0].lat = 999.0;
        let (police, _) = for_camera(&f, &cam(42.89, -78.88));
        assert!(police.iter().all(|c| c.feed.id != "buffalo-police"));
    }
}
