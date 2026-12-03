//! MPRIS2 (W761) and the HTTP control API on port 3848 (W762). They run on other threads, so
//! anything that must touch GTK goes through a command queue drained by the UI thread.

use super::{App, Now};
use gtk4::glib;
use mde_media_core::control::ControlTarget;
use mde_media_core::mpris::{LoopStatus, MprisMeta, MprisPlayer};
use nv::player::{PlayState, Player};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Next,
    Previous,
    Raise,
    Quit,
    Stop,
    /// Absolute seek (seconds). Drained on the UI thread so YouTube's split pipeline seeks safely.
    SeekTo(u64),
}

#[derive(Default)]
pub struct Commands(Mutex<VecDeque<Command>>);

impl Commands {
    pub fn push(&self, c: Command) {
        self.0.lock().push_back(c);
    }
    pub fn pop(&self) -> Option<Command> {
        self.0.lock().pop_front()
    }
}

struct Remote {
    player: Arc<Player>,
    now: Arc<Mutex<Now>>,
    cmds: Arc<Commands>,
}

impl MprisPlayer for Remote {
    fn bus_suffix(&self) -> &str {
        "NeighbourhoodVideo"
    }
    fn identity(&self) -> &str {
        "Neighbourhood Video"
    }
    fn desktop_entry(&self) -> &str {
        "neighbourhood-video"
    }
    fn mime_types(&self) -> Vec<String> {
        vec!["video/mp4".into(), "video/x-matroska".into(), "video/webm".into()]
    }
    fn play(&self) {
        let _ = self.player.play();
    }
    fn pause(&self) {
        let _ = self.player.pause();
    }
    fn toggle(&self) {
        let _ = if self.player.state() == PlayState::Playing { self.player.pause() } else { self.player.play() };
    }
    fn stop(&self) {
        self.cmds.push(Command::Stop);
    }
    fn next(&self) {
        self.cmds.push(Command::Next);
    }
    fn previous(&self) {
        self.cmds.push(Command::Previous);
    }
    fn seek_to_secs(&self, secs: u64) {
        self.cmds.push(Command::SeekTo(secs));
    }
    fn position_us(&self) -> i64 {
        (self.player.position_secs() * 1e6) as i64
    }
    fn open_uri(&self, _uri: &str) {}
    fn raise(&self) {
        self.cmds.push(Command::Raise);
    }
    fn quit(&self) {
        self.cmds.push(Command::Quit);
    }
    fn is_playing(&self) -> bool {
        self.player.state() == PlayState::Playing
    }
    fn has_current(&self) -> bool {
        !self.now.lock().item_id.is_empty()
    }
    fn metadata(&self) -> Option<MprisMeta> {
        let n = self.now.lock();
        if n.item_id.is_empty() {
            return None;
        }
        Some(MprisMeta {
            track_id: format!("/org/mde/NeighbourhoodVideo/{}", n.item_id.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>()),
            title: n.title.clone(),
            artists: if n.subtitle.is_empty() { vec![] } else { vec![n.subtitle.clone()] },
            album: None,
            length_us: n.duration_secs.map(|d| (d * 1e6) as i64),
            art_url: n.art_file.as_ref().map(|p| format!("file://{p}")),
        })
    }
    fn volume(&self) -> f64 {
        self.player.volume().min(1.0)
    }
    fn set_volume(&self, volume: f64) {
        self.player.set_volume(volume);
    }
    fn loop_status(&self) -> LoopStatus {
        LoopStatus::None
    }
}

impl ControlTarget for Remote {
    fn app_name(&self) -> &str {
        "Neighbourhood Video"
    }
    fn status_json(&self) -> serde_json::Value {
        let n = self.now.lock().clone();
        serde_json::json!({
            "playing": self.player.state() == PlayState::Playing,
            "position": self.player.position_secs(),
            "duration": self.player.duration_secs(),
            "volume": self.player.volume(),
            "caption_buffers": self.player.caption_buffers(),
            "item": if n.item_id.is_empty() { serde_json::Value::Null } else { serde_json::json!({"id": n.item_id, "title": n.title, "subtitle": n.subtitle}) },
        })
    }
    fn play(&self) {
        let _ = self.player.play();
    }
    fn pause(&self) {
        let _ = self.player.pause();
    }
    fn toggle(&self) -> bool {
        let playing = self.player.state() == PlayState::Playing;
        let _ = if playing { self.player.pause() } else { self.player.play() };
        !playing
    }
    fn next(&self) {
        self.cmds.push(Command::Next);
    }
    fn previous(&self) {
        self.cmds.push(Command::Previous);
    }
    fn seek_secs(&self, secs: u64) {
        self.cmds.push(Command::SeekTo(secs));
    }
    fn set_volume(&self, volume: f64) {
        self.player.set_volume(volume);
    }
}

/// Start MPRIS + the control API, and the UI-thread pump for their commands.
pub fn start(app: &Rc<App>) {
    let remote = Arc::new(Remote { player: app.player.clone(), now: app.now.clone(), cmds: app.cmds.clone() });
    mde_media_core::mpris::spawn(remote.clone());
    let port = app.settings.borrow().control_port;
    // Loopback only unless NV_CONTROL_BIND opts into the LAN. A token is required off-loopback.
    let token = std::env::var("NV_CONTROL_TOKEN").ok().filter(|t| !t.is_empty());
    mde_media_core::control::spawn(remote, port, "NV_CONTROL_BIND", token);

    let app = app.clone();
    glib::timeout_add_local(Duration::from_millis(200), move || {
        while let Some(c) = app.cmds.pop() {
            super::player_page::handle_command(&app, c);
        }
        glib::ControlFlow::Continue
    });
}
