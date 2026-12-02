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
mod podcasts;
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
