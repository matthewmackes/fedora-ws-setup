//! Host media session: one arbiter, one video pipeline, one music pipeline.
//! Remote transitions call into this so speakers never double and buffering is visible.

use leanback::arbiter::{Arbiter, Cmd, Player as ArbPlayer};
use leanback::identity;
use std::cell::RefCell;
use nv::player::{PlayState, PlayerEvent};

pub struct HostMedia {
    arbiter: RefCell<Arbiter>,
    video: RefCell<Option<nv::player::Player>>,
    music: RefCell<Option<nm::player::Player>>,
    active: RefCell<Option<ArbPlayer>>,
    last_buffer_msg: RefCell<String>,
}

impl Default for HostMedia {
    fn default() -> Self {
        Self::new()
    }
}

impl HostMedia {
    pub fn new() -> Self {
        Self {
            arbiter: RefCell::new(Arbiter::new()),
            video: RefCell::new(None),
            music: RefCell::new(None),
            active: RefCell::new(None),
            last_buffer_msg: RefCell::new(String::new()),
        }
    }

    fn ensure_video(&self) -> Result<(), String> {
        if self.video.borrow().is_some() {
            return Ok(());
        }
        let p = nv::player::Player::new(None, None).map_err(|e| e.to_string())?;
        *self.video.borrow_mut() = Some(p);
        Ok(())
    }

    fn ensure_music(&self) -> Result<(), String> {
        if self.music.borrow().is_some() {
            return Ok(());
        }
        let p = nm::player::Player::new().map_err(|e| e.to_string())?;
        *self.music.borrow_mut() = Some(p);
        Ok(())
    }

    fn apply_cmds(&self, cmds: &[Cmd]) {
        for c in cmds {
            match *c {
                Cmd::Pause(ArbPlayer::Music) => {
                    if let Some(p) = self.music.borrow().as_ref() {
                        let _ = p.pause();
                    }
                }
                Cmd::Pause(ArbPlayer::Video) => {
                    if let Some(p) = self.video.borrow().as_ref() {
                        let _ = p.pause();
                    }
                }
                Cmd::Resume(ArbPlayer::Music) => {
                    if let Some(p) = self.music.borrow().as_ref() {
                        let _ = p.play();
                    }
                }
                Cmd::Resume(ArbPlayer::Video) => {
                    if let Some(p) = self.video.borrow().as_ref() {
                        let _ = p.play();
                    }
                }
                Cmd::Duck { .. } | Cmd::Unduck => {
                    // Volume ducking lands with the alert pipeline.
                }
            }
        }
    }

    /// Start or switch to a video URI (Pluto / YouTube / file). Live HLS should pass `live=true`.
    pub fn play_video(&self, uri: &str, live: bool) -> Result<String, String> {
        self.ensure_video()?;
        let cmds = self.arbiter.borrow_mut().started(ArbPlayer::Video);
        self.apply_cmds(&cmds);
        *self.active.borrow_mut() = Some(ArbPlayer::Video);
        let v = self.video.borrow();
        let p = v.as_ref().ok_or_else(|| "video player missing".to_string())?;
        p.set_live(live);
        p.set_uri(uri);
        p.play().map_err(|e| e.to_string())?;
        Ok(if live {
            "Live — buffering…".into()
        } else {
            "Playing — buffering…".into()
        })
    }

    /// Start music / radio / podcast URI.
    pub fn play_music(&self, uri: &str) -> Result<String, String> {
        self.ensure_music()?;
        let cmds = self.arbiter.borrow_mut().started(ArbPlayer::Music);
        self.apply_cmds(&cmds);
        *self.active.borrow_mut() = Some(ArbPlayer::Music);
        let m = self.music.borrow();
        let p = m.as_ref().ok_or_else(|| "music player missing".to_string())?;
        p.play_uri(uri).map_err(|e| e.to_string())?;
        Ok("Music — buffering…".into())
    }

    /// Video gained UI focus (Q11): pause music via arbiter.
    pub fn video_focused(&self) -> Option<String> {
        let cmds = self.arbiter.borrow_mut().started(ArbPlayer::Video);
        if cmds.is_empty() {
            // Still mark Video as the last focus so pause/play targets the right side.
            *self.active.borrow_mut() = Some(ArbPlayer::Video);
            return None;
        }
        self.apply_cmds(&cmds);
        *self.active.borrow_mut() = Some(ArbPlayer::Video);
        Some("Music paused".into())
    }

    /// Music gained UI focus: claim the speakers if video was playing.
    pub fn music_focused(&self) -> Option<String> {
        let cmds = self.arbiter.borrow_mut().started(ArbPlayer::Music);
        if cmds.is_empty() {
            *self.active.borrow_mut() = Some(ArbPlayer::Music);
            return None;
        }
        self.apply_cmds(&cmds);
        *self.active.borrow_mut() = Some(ArbPlayer::Music);
        Some("Video paused".into())
    }

    pub fn toggle_pause(&self) -> String {
        match *self.active.borrow() {
            Some(ArbPlayer::Video) => {
                if let Some(p) = self.video.borrow().as_ref() {
                    match p.state() {
                        PlayState::Playing => {
                            let _ = p.pause();
                            self.arbiter.borrow_mut().paused(ArbPlayer::Video);
                            "Paused".into()
                        }
                        _ => {
                            let _ = p.play();
                            let cmds = self.arbiter.borrow_mut().started(ArbPlayer::Video);
                            self.apply_cmds(&cmds);
                            "Playing".into()
                        }
                    }
                } else {
                    "No video".into()
                }
            }
            Some(ArbPlayer::Music) => {
                if let Some(p) = self.music.borrow().as_ref() {
                    if p.is_playing() {
                        let _ = p.pause();
                        self.arbiter.borrow_mut().paused(ArbPlayer::Music);
                        "Paused".into()
                    } else {
                        let _ = p.play();
                        let cmds = self.arbiter.borrow_mut().started(ArbPlayer::Music);
                        self.apply_cmds(&cmds);
                        "Playing".into()
                    }
                } else {
                    "No music".into()
                }
            }
            None => "Nothing playing".into(),
        }
    }

    pub fn seek(&self, seconds: i64) -> String {
        match *self.active.borrow() {
            Some(ArbPlayer::Video) => {
                if let Some(p) = self.video.borrow().as_ref() {
                    let pos = (p.position_secs() + seconds as f64).max(0.0);
                    let _ = p.seek_secs(pos);
                    return format!("Seek {seconds:+}s");
                }
            }
            Some(ArbPlayer::Music) => {
                if let Some(p) = self.music.borrow().as_ref() {
                    let pos = p.position_secs() as i64 + seconds;
                    let _ = p.seek_secs(pos.max(0) as u64);
                    return format!("Seek {seconds:+}s");
                }
            }
            None => {}
        }
        format!("Seek {seconds:+}s")
    }

    pub fn stop_active(&self) -> String {
        match self.active.borrow_mut().take() {
            Some(ArbPlayer::Video) => {
                if let Some(p) = self.video.borrow().as_ref() {
                    p.stop();
                }
                let cmds = self.arbiter.borrow_mut().stopped(ArbPlayer::Video);
                self.apply_cmds(&cmds);
                "Stopped".into()
            }
            Some(ArbPlayer::Music) => {
                if let Some(p) = self.music.borrow().as_ref() {
                    let _ = p.stop();
                }
                let cmds = self.arbiter.borrow_mut().stopped(ArbPlayer::Music);
                self.apply_cmds(&cmds);
                "Stopped".into()
            }
            None => "Nothing to stop".into(),
        }
    }

    pub fn mpris_name(&self) -> &'static str {
        identity::NAME
    }

    /// Drain GStreamer events; return a toast when buffering % changes or an error lands.
    pub fn take_buffer_toast(&self) -> Option<String> {
        let v = self.video.borrow();
        let Some(p) = v.as_ref() else { return None };
        let mut note = None;
        for ev in p.poll_events() {
            match ev {
                PlayerEvent::Buffering(pct) => {
                    let msg = if pct < 100 {
                        format!("Buffering {pct}%")
                    } else {
                        "Buffered".into()
                    };
                    if *self.last_buffer_msg.borrow() != msg {
                        *self.last_buffer_msg.borrow_mut() = msg.clone();
                        note = Some(msg);
                    }
                }
                PlayerEvent::Error(e) => note = Some(format!("Playback error: {e}")),
                _ => {}
            }
        }
        note
    }
}
