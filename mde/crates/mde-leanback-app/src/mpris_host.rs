//! Session-bus MPRIS for the unified Leanback host (Round 3 Q12).
//! Identity is always **MDE Leanback**; playback mirrors [`crate::media::HostMedia`].

use leanback::identity;
use mde_media_core::mpris::{self, LoopStatus, MprisMeta, MprisPlayer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Default)]
pub struct ChipState {
    pub title: String,
    pub subtitle: String,
    pub playing: bool,
    pub has_current: bool,
}

#[derive(Debug, Clone)]
pub enum Cmd {
    Play,
    Pause,
    Toggle,
    Stop,
    OpenUri(String),
}

#[derive(Clone)]
pub struct HostMprisHandle {
    state: Arc<Mutex<ChipState>>,
    cmds: Arc<Mutex<Vec<Cmd>>>,
    started: Arc<AtomicBool>,
}

impl HostMprisHandle {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(ChipState::default())),
            cmds: Arc::new(Mutex::new(Vec::new())),
            started: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn publish(&self, title: &str, subtitle: &str, playing: bool, has_current: bool) {
        if let Ok(mut s) = self.state.lock() {
            s.title = title.to_string();
            s.subtitle = subtitle.to_string();
            s.playing = playing;
            s.has_current = has_current;
        }
        mpris::note_changed();
    }

    pub fn clear(&self) {
        self.publish("", "", false, false);
    }

    pub fn take_cmds(&self) -> Vec<Cmd> {
        self.cmds.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
    }

    /// Start the D-Bus name once (safe to call from the GTK thread).
    pub fn ensure_spawned(&self) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let player = Arc::new(LeanbackMpris {
            state: self.state.clone(),
            cmds: self.cmds.clone(),
        });
        mpris::spawn(player);
    }
}

impl Default for HostMprisHandle {
    fn default() -> Self {
        Self::new()
    }
}

struct LeanbackMpris {
    state: Arc<Mutex<ChipState>>,
    cmds: Arc<Mutex<Vec<Cmd>>>,
}

impl LeanbackMpris {
    fn push(&self, c: Cmd) {
        if let Ok(mut q) = self.cmds.lock() {
            q.push(c);
        }
    }
}

impl MprisPlayer for LeanbackMpris {
    fn bus_suffix(&self) -> &str {
        "MDELeanback"
    }
    fn identity(&self) -> &str {
        identity::NAME
    }
    fn desktop_entry(&self) -> &str {
        "mde-leanback"
    }
    fn mime_types(&self) -> Vec<String> {
        vec![
            "video/mp4".into(),
            "application/vnd.apple.mpegurl".into(),
            "audio/mpeg".into(),
            "audio/flac".into(),
        ]
    }
    fn play(&self) {
        self.push(Cmd::Play);
    }
    fn pause(&self) {
        self.push(Cmd::Pause);
    }
    fn toggle(&self) {
        self.push(Cmd::Toggle);
    }
    fn stop(&self) {
        self.push(Cmd::Stop);
    }
    fn next(&self) {}
    fn previous(&self) {}
    fn seek_to_secs(&self, _secs: u64) {}
    fn position_us(&self) -> i64 {
        0
    }
    fn open_uri(&self, uri: &str) {
        self.push(Cmd::OpenUri(uri.to_string()));
    }
    fn raise(&self) {}
    fn quit(&self) {}
    fn is_playing(&self) -> bool {
        self.state.lock().map(|s| s.playing).unwrap_or(false)
    }
    fn has_current(&self) -> bool {
        self.state.lock().map(|s| s.has_current).unwrap_or(false)
    }
    fn metadata(&self) -> Option<MprisMeta> {
        let s = self.state.lock().ok()?;
        if !s.has_current {
            return None;
        }
        Some(MprisMeta {
            track_id: "/org/mde/MDELeanback/current".into(),
            title: if s.title.is_empty() { identity::NAME.into() } else { s.title.clone() },
            artists: if s.subtitle.is_empty() { Vec::new() } else { vec![s.subtitle.clone()] },
            album: None,
            length_us: None,
            art_url: None,
        })
    }
    fn volume(&self) -> f64 {
        1.0
    }
    fn set_volume(&self, _volume: f64) {}
    fn shuffle(&self) -> bool {
        false
    }
    fn loop_status(&self) -> LoopStatus {
        LoopStatus::None
    }
    fn can_go_next(&self) -> bool {
        false
    }
    fn can_go_previous(&self) -> bool {
        false
    }
}
