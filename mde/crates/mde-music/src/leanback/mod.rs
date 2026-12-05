//! Lean Back for Music (W870-W873, track E): headless screen models plus a GTK view.
//!
//! Everything here is built on the shared `mde-leanback` crate (crate name `leanback`): its
//! `Action`, `Screen`, `Navigator`, focus graph, idle, OSD, seek and volume types. This module only
//! adds what is Music-specific: the tiles, the Now Playing model, synced lyrics and the spectrum.
//! Rule R5: the models need no display; `view` is the thin GTK layer.
//!
//! Note: inside this crate the toolkit is always spelled `::leanback` to avoid a clash with this
//! module's own name.

use ::leanback::access;
mod alerting;
mod ambient;
mod radar_view;
mod channels;
mod foryou;
pub mod core;
pub mod eq_panel;
pub mod home;
pub mod keys;
pub mod launcher;
pub mod list;
pub mod lyric_wrap;
pub mod lyrics;
pub mod now_playing;
pub mod options;
mod local;
mod news;
mod outputs;
mod overhead;
mod personal;
pub(crate) mod quality;
mod queue_edit;
mod rates;
mod sleep;
mod suggest;
pub mod text_panel;
mod vol_cap;
pub mod signal_path;
pub mod podcasts;
mod radio;
mod servers;
pub mod spectrum;
pub mod view;
mod weather;

use ::leanback::screen::Screen;
use std::cell::RefCell;
use std::rc::Rc;

/// One album, artist, playlist or genre tile on Music home, or one row in a list.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tile {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub art_url: Option<String>,
    /// Source badge text (Q32), e.g. "LIB" or "YT".
    pub badge: Option<String>,
}

impl Tile {
    /// The shared tile (W1128). The kind is not known here (albums, artists, playlists share this struct), so it is
    /// `Other` until the Music screens say more.
    pub fn into_shared(&self) -> ::leanback::tile::Tile {
        ::leanback::tile::Tile {
            id: self.id.clone(),
            title: self.title.clone(),
            subtitle: self.subtitle.clone(),
            art_url: self.art_url.clone(),
            badge: self.badge.clone(),
            ..Default::default()
        }
    }
}

/// Lets the navigator own a screen while the controller keeps a handle to feed it data.
pub struct Shared<T: Screen>(pub Rc<RefCell<T>>);

impl<T: Screen> Screen for Shared<T> {
    fn route(&self) -> ::leanback::Route {
        self.0.borrow().route()
    }
    fn handle(&mut self, action: ::leanback::Action, now_ms: u64) -> Vec<::leanback::Effect> {
        self.0.borrow_mut().handle(action, now_ms)
    }
    fn legend(&self) -> ::leanback::Legend {
        self.0.borrow().legend()
    }
    fn focused(&self) -> Option<u32> {
        self.0.borrow().focused()
    }
    fn captures_back(&self) -> bool {
        self.0.borrow().captures_back()
    }
}

/// `m:ss` (or `h:mm:ss`) for times on screen.
pub fn clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn card_from_album(a: &crate::model::Album) -> ::leanback::screen::ShelfCard {
    ::leanback::screen::ShelfCard {
        title: a.name.clone(),
        subtitle: a.artist.clone(),
        art_url: a.cover_url.clone(),
        play: None, ..Default::default()
    }
}

/// Shelves for the Music rail entry: library art when a server is saved, plus radio and podcasts.
pub fn music_home_shelves() -> Vec<::leanback::screen::Shelf> {
    let mut shelves = Vec::new();
    if let Ok(servers) = crate::places::list_servers() {
        if let Some(server) = crate::places::startup_server(servers, None) {
            if let Ok(be) = crate::backend::connect(&server) {
                if let Ok(albums) = be.albums() {
                    let cards: Vec<_> = albums.iter().take(18).map(card_from_album).collect();
                    if !cards.is_empty() {
                        shelves.push(::leanback::screen::Shelf { title: "Albums".into(), cards, focus: None });
                    }
                }
                if let Ok(artists) = be.artists() {
                    let cards: Vec<_> = artists
                        .into_iter()
                        .take(12)
                        .map(|a| ::leanback::screen::ShelfCard {
                            title: a.name,
                            subtitle: a.album_count.map(|n| format!("{n} albums")).unwrap_or_default(),
                            art_url: a.cover_url,
                            play: None, ..Default::default()
                        })
                        .collect();
                    if !cards.is_empty() {
                        shelves.push(::leanback::screen::Shelf { title: "Artists".into(), cards, focus: None });
                    }
                }
            }
        }
    }
    let mut radio = radio_shelf();
    radio.focus = None;
    if !radio.cards.is_empty() {
        radio.cards.truncate(12);
        shelves.push(radio);
    }
    let mut shows = podcast_shelf();
    shows.focus = None;
    if !shows.cards.is_empty() {
        shows.cards.truncate(12);
        shelves.push(shows);
    }
    shelves
}

pub fn radio_shelf() -> ::leanback::screen::Shelf {
    let (stations, note) = match radio::server_stations() {
        Ok(list) if list.is_empty() => (Vec::new(), Some("No stations on server".to_string())),
        Ok(list) => (radio::stations(list), None),
        Err(why) => {
            tracing::warn!("radio: {why}");
            (Vec::new(), Some(if why.contains("no Airsonic") { "Add an Airsonic server".to_string() } else { "Server unreachable".to_string() }))
        }
    };
    // Every station the server lists, in its order (no cap).
    let mut cards: Vec<::leanback::screen::ShelfCard> = stations
        .iter()
        .map(|s| {
            let t = s.to_track();
            ::leanback::screen::ShelfCard { title: s.name.clone(), subtitle: s.subtitle(), art_url: radio::art_for(s), play: Some(s.stream_url.clone()), ..Default::default() }
        })
        .collect();
    if let Some(msg) = note {
        cards.push(::leanback::screen::ShelfCard { title: msg, subtitle: String::new(), art_url: None, play: None, ..Default::default() });
    }
    ::leanback::screen::Shelf { title: "Stations".into(), cards, focus: Some(0) }
}

pub fn podcast_shelf() -> ::leanback::screen::Shelf {
    let shows = podcasts::shows(podcasts::server_shows().unwrap_or_default());
    let cards = shows
        .iter()
        .take(24)
        .map(|s| ::leanback::screen::ShelfCard {
            title: s.title.clone(),
            subtitle: if s.author.trim().is_empty() { s.source.clone() } else { s.author.clone() },
            art_url: s.artwork.clone(),
            play: Some(format!("show:{}", s.id)), ..Default::default()
        })
        .collect();
    ::leanback::screen::Shelf { title: "Shows".into(), cards, focus: Some(0) }
}

pub fn podcast_shows() -> Vec<crate::podcasts::Show> {
    podcasts::shows(podcasts::server_shows().unwrap_or_default())
}

pub fn episode_shelf(show: &crate::podcasts::Show) -> ::leanback::screen::Shelf {
    let cards = crate::podcasts::episodes_for_feed(show)
        .unwrap_or_default()
        .into_iter()
        .take(40)
        .map(|e| {
            let subtitle = e.subtitle_meta();
            ::leanback::screen::ShelfCard {
                title: e.title,
                subtitle,
                art_url: e.artwork.or_else(|| show.artwork.clone()),
                play: Some(e.stream_url), ..Default::default()
            }
        })
        .collect();
    ::leanback::screen::Shelf { title: show.title.clone(), cards, focus: Some(0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_music_tile_converts_to_the_shared_tile() {
        let t = Tile { id: "al1".into(), title: "Kind of Blue".into(), subtitle: "Miles Davis".into(), art_url: Some("u".into()), badge: Some("LIB".into()) };
        let s = t.into_shared();
        assert_eq!((s.id.as_str(), s.title.as_str(), s.subtitle.as_str()), ("al1", "Kind of Blue", "Miles Davis"));
        assert_eq!((s.art_url.as_deref(), s.badge.as_deref()), (Some("u"), Some("LIB")));
        assert_eq!(s.kind, ::leanback::tile::TileKind::Other);
        assert!(!s.live && s.progress.is_none() && !s.on_this_box);
    }

    #[test]
    fn clock_formats() {
        assert_eq!(clock(5), "0:05");
        assert_eq!(clock(125), "2:05");
        assert_eq!(clock(3725), "1:02:05");
    }
}
