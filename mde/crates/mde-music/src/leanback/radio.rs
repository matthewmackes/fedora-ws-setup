//! Radio in Lean Back (W1006): one list of stations, in the order a listener expects: your favourites, then your server's
//! own stations, then the most-voted internet stations. Each station is a tile; OK plays the whole list from that
//! station, so Channel Up/Down (and Next/Previous) tune the next and previous station, and a number jumps to that channel.

use super::Tile;
use crate::model::Track;
use crate::radio::{self, Query, Station};

/// How many internet stations to add after your own.
pub const ONLINE_LIMIT: u32 = 60;

/// Merge the lists in order, each station once (by its track id), keeping only stations that can actually be opened.
pub fn merge(favourites: Vec<Station>, server: Vec<Station>, online: Vec<Station>) -> Vec<Station> {
    let mut seen = std::collections::HashSet::new();
    favourites.into_iter().chain(server).chain(online).filter(|s| s.stream_url.contains("://") && seen.insert(s.track_id())).collect()
}

/// The station list for the Radio section. Network calls (the server's stations, radio-browser) fail quietly to what is available.
pub fn stations(server: Vec<Station>) -> Vec<Station> {
    let online = radio::search(&Query { limit: ONLINE_LIMIT, ..Default::default() }).unwrap_or_default();
    let mut all = merge(radio::load_favorites(), server, online);
    add_logos(&mut all);
    all
}

/// How many stations without a logo are looked up in the directory per refresh (each is one network call).
const LOGO_LOOKUPS: usize = 12;

/// A server's own station list carries no logo, so look the first few up in the radio directory (radio-browser) by name and use the
/// station's own listed logo (owner's choice, W1006). A failed lookup leaves the plain tile.
fn add_logos(list: &mut [Station]) {
    let mut looked_up = 0;
    for st in list.iter_mut() {
        if st.to_track().cover_url.is_some() || looked_up >= LOGO_LOOKUPS {
            continue;
        }
        looked_up += 1;
        let found = radio::search(&Query { name: st.name.clone(), limit: 8, ..Default::default() }).unwrap_or_default();
        if let Some(logo) = pick_logo(&st.name, &found) {
            st.favicon = Some(logo);
        }
    }
}

/// The logo of the directory entry whose name is the station's name (ignoring case and spacing) and whose logo can be drawn.
fn pick_logo(name: &str, found: &[Station]) -> Option<String> {
    let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let want = norm(name);
    found.iter().filter(|f| norm(&f.name) == want).find_map(|f| radio::raster_cover(f.favicon.as_deref()))
}

/// A tile for a station: its name, what it is (country, codec, bitrate, tags) and its logo.
pub fn tile(s: &Station) -> Tile {
    let t = s.to_track();
    Tile { id: t.id, title: s.name.clone(), subtitle: s.subtitle(), art_url: t.cover_url, badge: Some("RADIO".into()) }
}

/// The tracks the player queues for these stations (same order).
pub fn tracks(list: &[Station]) -> Vec<Track> {
    list.iter().map(Station::to_track).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(uuid: &str, name: &str, url: &str) -> Station {
        Station { uuid: uuid.into(), name: name.into(), stream_url: url.into(), country: "US".into(), codec: "MP3".into(), bitrate: 128, ..Default::default() }
    }

    #[test]
    fn a_logo_is_taken_only_from_the_entry_with_the_same_name_and_only_if_it_can_be_drawn() {
        let mk = |name: &str, fav: Option<&str>| Station { name: name.into(), favicon: fav.map(Into::into), ..Default::default() };
        let found = vec![mk("Other Station", Some("https://x/other.png")), mk("WBFO  ", Some("https://x/w.svg")), mk("wbfo", Some("https://x/wbfo.png"))];
        assert_eq!(pick_logo("WBFO", &found).as_deref(), Some("https://x/wbfo.png"), "the SVG one is skipped, the other WBFO is used");
        assert_eq!(pick_logo("Nothing", &found), None);
        assert_eq!(pick_logo("Other Station", &found).as_deref(), Some("https://x/other.png"));
        assert_eq!(pick_logo("X", &[]), None);
    }

    #[test]
    fn favourites_come_first_then_the_servers_then_the_web_each_station_once_and_unopenable_ones_are_dropped() {
        let fav = vec![st("f1", "Fav One", "http://a/f1"), st("shared", "Shared", "http://a/shared")];
        let server = vec![st("server:s1", "Server One", "http://b/s1")];
        let online = vec![st("shared", "Shared (web copy)", "http://c/shared"), st("w1", "Web One", "http://c/w1"), st("bad", "No stream", "")];
        let m = merge(fav, server, online);
        let names: Vec<&str> = m.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Fav One", "Shared", "Server One", "Web One"], "{names:?}");
    }

    #[test]
    fn a_tile_says_what_the_station_is_and_its_id_is_the_tracks_so_ok_can_find_it() {
        let s = st("abc", "Jazz FM", "http://x/stream");
        let t = tile(&s);
        assert_eq!((t.id.as_str(), t.title.as_str()), ("rb:abc", "Jazz FM"));
        assert!(t.subtitle.contains("MP3 128 kbps") && t.subtitle.contains("US"), "{}", t.subtitle);
        assert_eq!(t.badge.as_deref(), Some("RADIO"));
        let list = vec![s.clone(), st("server:q", "Local", "http://y/z")];
        let ts = tracks(&list);
        assert_eq!(ts.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["rb:abc", "srv:q"]);
        assert_eq!(ts[0].stream_url, "http://x/stream");
    }
}
