//! Radio in Lean Back: a mirror of the station list on the user's Airsonic (Subsonic) server — the same stations, in the
//! server's order, nothing added from the web or the local favourites. Each station is a tile; OK plays the whole list from
//! that station, so Channel Up/Down (and Next/Previous) tune the next and previous station, and a number jumps to that channel.

use super::Tile;
use crate::model::Track;
use crate::radio::{self, Query, Station};

/// The server's own list, in its order, each station once (by its track id), keeping only stations that can be opened.
pub fn mirror(server: Vec<Station>) -> Vec<Station> {
    let mut seen = std::collections::HashSet::new();
    server.into_iter().filter(|s| s.stream_url.contains("://") && seen.insert(s.track_id())).collect()
}

/// The stations on the user's music server right now (Airsonic `getInternetRadioStations`). An error says why the list is
/// missing (no server saved, cannot connect, server refused) instead of looking like an empty list.
pub fn server_stations() -> Result<Vec<Station>, String> {
    let servers = crate::places::list_servers().map_err(|e| format!("{e:#}"))?;
    // Stations live on the Airsonic/Subsonic server (a Jellyfin "video" place has none), so only those are considered.
    let servers: Vec<_> = servers.into_iter().filter(|s| matches!(s.kind, crate::model::BackendKind::Subsonic)).collect();
    let server = crate::places::startup_server(servers, None).ok_or_else(|| "no Airsonic server is set up".to_string())?;
    let be = crate::backend::connect(&server).map_err(|e| format!("{e:#}"))?;
    let list = be.radio_stations().map_err(|e| format!("{e:#}"))?;
    Ok(list.iter().filter_map(Station::from_server).collect())
}

/// The station list for the Radio section: the server's list, mirrored. Pictures are found by the platform's station-art
/// resolver (`mde_media_core::stationart`) in the background; they never change which stations are listed or hold the list up.
pub fn stations(server: Vec<Station>) -> Vec<Station> {
    let all = mirror(server);
    register_art(&all);
    all
}

/// Radio-browser as the directory for the resolver's second source: entries whose name matches, with their logo and page.
fn directory(name: &str) -> Vec<mde_media_core::stationart::DirEntry> {
    radio::search(&Query { name: name.to_string(), limit: 10, ..Default::default() })
        .unwrap_or_default()
        .into_iter()
        .map(|s| mde_media_core::stationart::DirEntry { name: s.name, favicon: s.favicon, homepage: s.homepage })
        .collect()
}

/// Hand the stations to the artwork resolver. Those already shown with a logo are left alone.
pub fn register_art(list: &[Station]) {
    use mde_media_core::stationart::{self, Hints};
    stationart::set_directory(directory);
    let hints: Vec<Hints> =
        list.iter().filter(|s| own_logo(s).is_none()).map(|s| Hints { name: s.name.clone(), homepage: s.homepage.clone(), stream_url: s.stream_url.clone() }).collect();
    stationart::register(&hints);
}

/// The picture for a station: the one it came with, else what the resolver has found so far.
pub fn art_for(s: &Station) -> Option<String> {
    own_logo(s).or_else(|| mde_media_core::stationart::lookup(&s.name))
}

/// The logo the station itself was listed with. The guessed `favicon.ico` that `Station::to_track` falls back to is not one.
fn own_logo(s: &Station) -> Option<String> {
    radio::raster_cover(s.favicon.as_deref()).filter(|u| !mde_media_core::stationart::is_placeholder(u))
}

/// A tile for a station: its name, what it is (country, codec, bitrate, tags) and its logo.
pub fn tile(s: &Station) -> Tile {
    let t = s.to_track();
    Tile { id: t.id, title: s.name.clone(), subtitle: s.subtitle(), art_url: art_for(s), badge: Some("RADIO".into()) }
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
    fn the_list_mirrors_the_server_in_its_order_each_station_once_and_drops_unopenable_ones() {
        let server = vec![st("server:2", "Zed FM", "http://b/z"), st("server:1", "Alpha", "http://b/a"), st("server:2", "Zed FM again", "http://b/z"), st("server:3", "No stream", "")];
        let names: Vec<String> = mirror(server).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Zed FM", "Alpha"], "server order kept, no web or favourites added: {names:?}");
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
