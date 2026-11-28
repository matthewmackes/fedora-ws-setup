//! MPRIS2 for Neighbourhood Music. The D-Bus plumbing lives in `mde-media-core`;
//! this adapts Music's [`Player`] to it.

use crate::model::{RepeatMode, Track};
use crate::player::Player;
use mde_media_core::mpris::{LoopStatus, MprisMeta, MprisPlayer};
use std::sync::Arc;

pub use mde_media_core::mpris::{note_changed, note_seek_us};

struct MusicMpris(Player);

fn meta(t: &Track) -> MprisMeta {
    MprisMeta {
        track_id: format!("/org/mde/NeighbourhoodMusic/{}", t.id),
        title: t.title.clone(),
        artists: vec![t.artist.clone()],
        album: Some(t.album.clone()),
        length_us: t.duration_secs.map(|d| (d as i64) * 1_000_000),
        art_url: t.cover_url.clone(),
    }
}

impl MprisPlayer for MusicMpris {
    fn bus_suffix(&self) -> &str {
        "NeighbourhoodMusic"
    }
    fn identity(&self) -> &str {
        "Neighbourhood Music"
    }
    fn desktop_entry(&self) -> &str {
        "neighbourhood-music"
    }
    fn mime_types(&self) -> Vec<String> {
        vec!["audio/mpeg".into(), "audio/flac".into(), "audio/ogg".into()]
    }
    fn play(&self) {
        let _ = self.0.play();
    }
    fn pause(&self) {
        let _ = self.0.pause();
    }
    fn toggle(&self) {
        let _ = self.0.toggle();
    }
    fn stop(&self) {
        let _ = self.0.stop();
    }
    fn next(&self) {
        crate::player::request_skip(crate::player::SkipRequest::Next);
    }
    fn previous(&self) {
        crate::player::request_skip(crate::player::SkipRequest::Previous);
    }
    fn seek_to_secs(&self, secs: u64) {
        let _ = self.0.seek_secs(secs);
    }
    fn position_us(&self) -> i64 {
        (self.0.position_secs() as i64) * 1_000_000
    }
    fn open_uri(&self, uri: &str) {
        let _ = self.0.play_uri(uri);
    }
    fn raise(&self) {
        crate::player::request_window(crate::player::WindowRequest::Raise);
    }
    fn quit(&self) {
        crate::player::request_window(crate::player::WindowRequest::Quit);
    }
    fn is_playing(&self) -> bool {
        self.0.is_playing()
    }
    fn has_current(&self) -> bool {
        self.0.current().is_some()
    }
    fn metadata(&self) -> Option<MprisMeta> {
        self.0.current().as_ref().map(meta)
    }
    fn volume(&self) -> f64 {
        self.0.volume()
    }
    fn set_volume(&self, volume: f64) {
        self.0.set_volume(volume);
    }
    fn shuffle(&self) -> bool {
        self.0.shuffle()
    }
    fn loop_status(&self) -> LoopStatus {
        match self.0.repeat() {
            RepeatMode::Off => LoopStatus::None,
            RepeatMode::All => LoopStatus::Playlist,
            RepeatMode::One => LoopStatus::Track,
        }
    }
}

pub fn spawn(player: Player) {
    mde_media_core::mpris::spawn(Arc::new(MusicMpris(player)));
}
