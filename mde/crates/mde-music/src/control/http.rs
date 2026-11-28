//! LAN HTTP remote control API for Neighbourhood Music. Routing and sockets live in
//! `mde-media-core::control`; this adapts Music's [`Player`] to it.

use crate::model::Track;
use crate::player::Player;
use mde_media_core::control::ControlTarget;
use parking_lot::RwLock;
use std::sync::Arc;

#[derive(Clone)]
pub struct ControlState {
    pub player: Player,
    pub now: Arc<RwLock<Option<Track>>>,
}

impl ControlTarget for ControlState {
    fn app_name(&self) -> &str {
        "Neighbourhood Music"
    }
    fn status_json(&self) -> serde_json::Value {
        let track = self.now.read().clone();
        serde_json::json!({
            "playing": self.player.is_playing(),
            "position": self.player.position_secs(),
            "duration": self.player.duration_secs(),
            "volume": self.player.volume(),
            "track": track,
            "queue_len": self.player.queue().len(),
        })
    }
    fn play(&self) {
        let _ = self.player.play();
    }
    fn pause(&self) {
        let _ = self.player.pause();
    }
    fn toggle(&self) -> bool {
        self.player.toggle().unwrap_or(false)
    }
    fn next(&self) {
        crate::player::request_skip(crate::player::SkipRequest::Next);
    }
    fn previous(&self) {
        crate::player::request_skip(crate::player::SkipRequest::Previous);
    }
    fn seek_secs(&self, secs: u64) {
        let _ = self.player.seek_secs(secs);
    }
    fn set_volume(&self, volume: f64) {
        self.player.set_volume(volume);
    }
}

pub fn spawn(state: ControlState, port: u16) {
    // Default localhost. Set NM_CONTROL_BIND=0.0.0.0 to opt into LAN (still unauthenticated).
    mde_media_core::control::spawn(Arc::new(state), port, "NM_CONTROL_BIND", None);
}
