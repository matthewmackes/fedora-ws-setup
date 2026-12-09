//! Host media session: one arbiter, one video pipeline, one music pipeline.
//! Remote transitions call into this so speakers never double and buffering is visible.

use crate::mpris_host::{Cmd as MprisCmd, HostMprisHandle};
use gstreamer::prelude::*;
use gtk4 as gtk;
use leanback::app::{AppId, NowPlaying};
use leanback::arbiter::{Arbiter, Cmd, Player as ArbPlayer};
use leanback::identity;
use std::cell::RefCell;
use nv::player::{PlayState, PlayerEvent};

#[derive(Clone)]
enum Replay {
    Video { uri: String, live: bool },
    YouTube { video: String, audio: String, title: String, live: bool },
    Radio { uri: String, title: String, subtitle: String },
    Music(String),
    Podcast { uri: String, title: String, show: String, id: String },
}

/// Wall-clock milliseconds.
fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub struct HostMedia {
    arbiter: RefCell<Arbiter>,
    video: RefCell<Option<nv::player::Player>>,
    music: RefCell<Option<nm::player::Player>>,
    active: RefCell<Option<ArbPlayer>>,
    last_buffer_msg: RefCell<String>,
    /// A buffering line the window has not shown yet. A stall is not a viewer pause.
    buffer_note: RefCell<Option<String>>,
    /// -1 until this play sends a buffering percent.
    music_pct: std::cell::Cell<i32>,
    video_pct: std::cell::Cell<i32>,
    /// (time ms, position secs) so a moving picture is not covered.
    pos_mark: std::cell::Cell<(u64, f64)>,
    source_host: RefCell<String>,
    /// When this play started, and whether the buffer has filled (or playback ran without a stall).
    play_at: std::cell::Cell<u64>,
    /// When the picture first played after a start (0 until it does), for timing how fast a tune started.
    first_play: std::cell::Cell<u64>,
    buffer_ready: std::cell::Cell<bool>,
    /// Live radio keeps playing through a buffer report. Pausing it leaves the cover up and the audio silent.
    live_audio: std::cell::Cell<bool>,
    replay: RefCell<Option<Replay>>,
    /// Full-screen (or page) surface for the main video pipeline.
    video_picture: RefCell<Option<gtk::Picture>>,
    /// Paintable for the single-URI playbin (files, HLS, muxed YouTube).
    playbin_paintable: RefCell<Option<gtk::gdk::Paintable>>,
    /// Paintable for the YouTube split pipeline (separate video and audio URLs).
    split_paintable: RefCell<Option<gtk::gdk::Paintable>>,
    split_ready: std::cell::Cell<bool>,
    /// Last title shown on the Home Now Playing chip (W1143).
    chip_title: RefCell<String>,
    chip_subtitle: RefCell<String>,
    /// ICY StreamTitle from the music pipeline (live radio).
    stream_title: RefCell<String>,
    /// The viewer chose Pause. A buffer stall is not this.
    user_paused: std::cell::Cell<bool>,
    /// A newer tune cancels an older fade so it cannot leave the volume at zero.
    fade_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    mpris: HostMprisHandle,
    /// The podcast being listened to: resume, speed, sleep timer.
    pod: RefCell<crate::podcasts::Session>,
    /// The video reached its end (set by the player's event, taken by the window).
    video_eos: std::cell::Cell<bool>,
    /// The music pipeline reached the end of a stream (seen while the message queue was being read for tags and buffering).
    music_eos: std::cell::Cell<bool>,
    /// A new play has begun: the stall watchdog takes its starting time at the next check.
    stall_fresh: std::cell::Cell<bool>,
    /// The stream was playing and the watchdog is reconnecting it: the cover waits longer before giving up.
    reconnecting: std::cell::Cell<bool>,
    /// The Airsonic song being played, for sync: id, when it started (unix ms), whether the play was counted, and the last resume point sent.
    sync_track: RefCell<Option<SyncTrack>>,
    /// When the last station fade started (wall clock ms).
    fade_started_ms: std::cell::Cell<u64>,
    /// The playing media is dipped under the transition tone until this time (0 = not dipped).
    duck_until_ms: std::cell::Cell<u64>,
    /// The stall count to carry over the re-base that follows a reconnect.
    stall_keep: std::cell::Cell<Option<u32>>,
    /// Watches video for a stall (position frozen while it should be playing) and reconnects.
    stall: RefCell<crate::stall::StallWatch>,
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
            buffer_note: RefCell::new(None),
            music_pct: std::cell::Cell::new(-1),
            video_pct: std::cell::Cell::new(-1),
            pos_mark: std::cell::Cell::new((0, -1.0)),
            source_host: RefCell::new(String::new()),
            play_at: std::cell::Cell::new(0),
            first_play: std::cell::Cell::new(0),
            buffer_ready: std::cell::Cell::new(true),
            live_audio: std::cell::Cell::new(false),
            replay: RefCell::new(None),
            video_picture: RefCell::new(None),
            playbin_paintable: RefCell::new(None),
            split_paintable: RefCell::new(None),
            split_ready: std::cell::Cell::new(false),
            chip_title: RefCell::new(String::new()),
            chip_subtitle: RefCell::new(String::new()),
            stream_title: RefCell::new(String::new()),
            user_paused: std::cell::Cell::new(false),
            fade_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            mpris: HostMprisHandle::new(),
            pod: RefCell::new(crate::podcasts::Session::default()),
            video_eos: std::cell::Cell::new(false),
            music_eos: std::cell::Cell::new(false),
            stall_fresh: std::cell::Cell::new(false),
            reconnecting: std::cell::Cell::new(false),
            sync_track: RefCell::new(None),
            fade_started_ms: std::cell::Cell::new(0),
            duck_until_ms: std::cell::Cell::new(0),
            stall_keep: std::cell::Cell::new(None),
            stall: RefCell::new(crate::stall::StallWatch::default()),
        }
    }

    /// Export `org.mpris.MediaPlayer2.MDELeanback` (Round 3 Q12).
    pub fn ensure_mpris(&self) {
        self.mpris.ensure_spawned();
    }

    /// Apply any MPRIS Play/Pause/Stop commands from the session bus.
    pub fn drain_mpris(&self) {
        for c in self.mpris.take_cmds() {
            match c {
                MprisCmd::Play | MprisCmd::Pause | MprisCmd::Toggle => {
                    let _ = self.toggle_pause();
                }
                MprisCmd::Stop => {
                    let _ = self.stop_active();
                }
                MprisCmd::OpenUri(uri) => {
                    let audio = uri.contains("audio/")
                        || uri.ends_with(".oga")
                        || uri.ends_with(".ogg")
                        || uri.ends_with(".mp3")
                        || uri.ends_with(".flac")
                        || uri.ends_with(".m4a");
                    let _ = if audio {
                        self.play_music(&uri)
                    } else {
                        self.play_video(&uri, false)
                    };
                }
            }
        }
    }

    fn remember_chip(&self, title: &str, subtitle: &str) {
        *self.chip_title.borrow_mut() = title.to_string();
        *self.chip_subtitle.borrow_mut() = subtitle.to_string();
        let playing = match { let a = *self.active.borrow(); a } {
            Some(ArbPlayer::Music) => self.music.borrow().as_ref().map(|p| p.is_playing()).unwrap_or(false),
            Some(ArbPlayer::Video) => self
                .video
                .borrow()
                .as_ref()
                .map(|p| matches!(p.state(), PlayState::Playing))
                .unwrap_or(false),
            None => false,
        };
        let has = self.active.borrow().is_some();
        self.mpris.publish(title, subtitle, playing, has);
    }

    /// Now Playing chip model for the status strip (W1143). `None` when nothing is active.
    pub fn now_playing_chip(&self) -> Option<(AppId, NowPlaying)> {
        let active = *self.active.borrow();
        let title = self.chip_title.borrow().clone();
        let subtitle = self.chip_subtitle.borrow().clone();
        match active {
            Some(ArbPlayer::Music) => {
                // What the player is really doing, not just whether the viewer pressed pause (a stream filling its buffer still counts).
                let actual = self.music.borrow().as_ref().map(|p| p.is_playing()).unwrap_or(false) || (0..100).contains(&self.music_pct.get());
                let playing = !self.user_paused.get() && actual;
                Some((
                    AppId::Music,
                    NowPlaying {
                        title: if title.is_empty() { "Music".into() } else { title },
                        subtitle,
                        playing,
                        art: None,
                    },
                ))
            }
            Some(ArbPlayer::Video) => {
                let actual = self.video.borrow().as_ref().map(|p| matches!(p.state(), PlayState::Playing) || p.is_buffering()).unwrap_or(false) || (0..100).contains(&self.video_pct.get());
                let playing = !self.user_paused.get() && actual;
                Some((
                    AppId::Video,
                    NowPlaying {
                        title: if title.is_empty() { "Video".into() } else { title },
                        subtitle,
                        playing,
                        art: None,
                    },
                ))
            }
            None => None,
        }
    }

    /// Bind the main video pipeline to a GTK picture (gtk4paintablesink). Call once after GStreamer init.
    pub fn bind_video_picture(&self, pic: &gtk::Picture) -> Result<(), String> {
        *self.video_picture.borrow_mut() = Some(pic.clone());
        if self.video.borrow().is_some() {
            return Ok(());
        }
        self.ensure_video()
    }

    fn ensure_video(&self) -> Result<(), String> {
        if self.video.borrow().is_some() {
            return Ok(());
        }
        let pic = self.video_picture.borrow().clone();
        let p = if let Some(pic) = pic {
            let sink = gstreamer::ElementFactory::make("gtk4paintablesink")
                .build()
                .map_err(|_| "gtk4paintablesink missing".to_string())?;
            let paintable = sink.property::<gtk::gdk::Paintable>("paintable");
            pic.set_paintable(Some(&paintable));
            *self.playbin_paintable.borrow_mut() = Some(paintable);
            nv::player::Player::new(Some(sink), None).map_err(|e| e.to_string())?
        } else {
            nv::player::Player::new(None, None).map_err(|e| e.to_string())?
        };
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
        self.sync_track.borrow_mut().take();
        self.ensure_video()?;
        // The watchdog starts counting from the next check (not from 0: that made every new play look long frozen at once).
        self.stall_fresh.set(true);
        let cmds = self.arbiter.borrow_mut().started(ArbPlayer::Video);
        self.apply_cmds(&cmds);
        *self.active.borrow_mut() = Some(ArbPlayer::Video);
        self.user_paused.set(false);
        // A split YouTube video leaves the picture attached to the split pipeline: plain playback (nature clips, Live TV)
        // must show its own output again or it plays with sound and a black screen.
        self.show_playbin();
        let v = self.video.borrow();
        let p = v.as_ref().ok_or_else(|| "video player missing".to_string())?;
        p.set_live(live);
        p.set_uri(uri);
        self.note_source(uri);
        *self.replay.borrow_mut() = Some(Replay::Video { uri: uri.to_string(), live });
        p.play().map_err(|e| e.to_string())?;
        let host = self.source_host.borrow().clone();
        self.remember_chip(if live { "Live TV" } else { "Video" }, &chip_source(&host));
        Ok(if live {
            "Live — buffering…".into()
        } else {
            "Playing — buffering…".into()
        })
    }

    /// Show a title on the Now Playing chip before a slow resolve finishes.
    pub fn announce(&self, title: &str, subtitle: &str) {
        self.remember_chip(title, subtitle);
    }

    pub fn chip_heading(&self) -> String {
        let t = self.chip_title.borrow().clone();
        if t.is_empty() { "Playback".into() } else { t }
    }

    /// Play a resolved YouTube pair. Empty `audio` means one muxed URL.
    pub fn play_youtube_urls(&self, video: &str, audio: &str, title: &str, live: bool) -> Result<String, String> {
        self.sync_track.borrow_mut().take();
        self.stall_fresh.set(true);
        self.ensure_video()?;
        let cmds = self.arbiter.borrow_mut().started(ArbPlayer::Video);
        self.apply_cmds(&cmds);
        *self.active.borrow_mut() = Some(ArbPlayer::Video);
        self.user_paused.set(false);
        if audio.is_empty() {
            self.show_playbin();
            let v = self.video.borrow();
            let p = v.as_ref().ok_or_else(|| "video player missing".to_string())?;
            p.set_live(live);
            p.set_uri(video);
            self.note_source(video);
            *self.replay.borrow_mut() = Some(Replay::YouTube { video: video.to_string(), audio: String::new(), title: title.to_string(), live });
            p.play().map_err(|e| e.to_string())?;
        } else {
            self.ensure_split()?;
            self.show_split();
            let v = self.video.borrow();
            let p = v.as_ref().ok_or_else(|| "video player missing".to_string())?;
            p.set_live(live);
            self.note_source(video);
            *self.replay.borrow_mut() = Some(Replay::YouTube { video: video.to_string(), audio: audio.to_string(), title: title.to_string(), live });
            p.set_av_uris(video, audio).map_err(|e| e.to_string())?;
            p.play().map_err(|e| e.to_string())?;
        }
        let heading = if title.is_empty() { "YouTube" } else { title };
        self.remember_chip(heading, if live { "Live" } else { "YouTube" });
        Ok(if live { "YouTube live — buffering…".into() } else { "YouTube — buffering…".into() })
    }

    fn show_playbin(&self) {
        if let (Some(pic), Some(p)) = (self.video_picture.borrow().as_ref(), self.playbin_paintable.borrow().as_ref()) {
            pic.set_paintable(Some(p));
        }
    }

    fn show_split(&self) {
        if let (Some(pic), Some(p)) = (self.video_picture.borrow().as_ref(), self.split_paintable.borrow().as_ref()) {
            pic.set_paintable(Some(p));
        }
    }

    fn ensure_split(&self) -> Result<(), String> {
        if self.split_ready.get() {
            return Ok(());
        }
        let sink = gstreamer::ElementFactory::make("gtk4paintablesink").build().map_err(|_| "gtk4paintablesink missing".to_string())?;
        let paintable = sink.property::<gtk::gdk::Paintable>("paintable");
        let v = self.video.borrow();
        let p = v.as_ref().ok_or_else(|| "video player missing".to_string())?;
        p.enable_split(sink, None).map_err(|e| e.to_string())?;
        drop(v);
        *self.split_paintable.borrow_mut() = Some(paintable);
        self.split_ready.set(true);
        Ok(())
    }

    /// Start a radio station. The current station fades out, then the new one fades in over about 800 ms.
    pub fn play_radio(&self, uri: &str, title: &str, subtitle: &str) -> Result<String, String> {
        self.pod.borrow_mut().stop();
        self.ensure_music()?;
        let cmds = self.arbiter.borrow_mut().started(ArbPlayer::Music);
        self.apply_cmds(&cmds);
        *self.active.borrow_mut() = Some(ArbPlayer::Music);
        self.user_paused.set(false);
        let p = self.music.borrow().as_ref().ok_or_else(|| "music player missing".to_string())?.clone();
        p.set_buffer_secs(20);
        self.note_source(uri);
        self.live_audio.set(true);
        *self.replay.borrow_mut() = Some(Replay::Radio { uri: uri.to_string(), title: title.to_string(), subtitle: subtitle.to_string() });
        let uri = uri.to_string();
        let was_playing = p.is_playing();
        let gen = self.fade_gen.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        self.fade_started_ms.set(now_ms());
        let fade_gen = self.fade_gen.clone();
        std::thread::spawn(move || {
            let current = |g: &std::sync::atomic::AtomicU64| g.load(std::sync::atomic::Ordering::Relaxed) == gen;
            if was_playing {
                for step in (0..4).rev() {
                    if !current(&fade_gen) {
                        return;
                    }
                    p.set_volume(step as f64 / 4.0);
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            if !current(&fade_gen) {
                return;
            }
            p.set_volume(0.0);
            if p.play_uri(&uri).is_err() {
                if current(&fade_gen) {
                    p.set_volume(1.0);
                }
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(120));
            for step in 1..=16 {
                if !current(&fade_gen) {
                    return;
                }
                p.set_volume(step as f64 / 16.0);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
        let sub = if subtitle.is_empty() { "Buffering" } else { subtitle };
        *self.stream_title.borrow_mut() = String::new();
        self.remember_chip(title, sub);
        Ok(format!("Buffering {title}\u{2026}"))
    }

    pub fn stream_title(&self) -> Option<String> {
        let current = self.stream_title.borrow().clone();
        (!current.is_empty()).then_some(current)
    }

    /// Read ICY/stream tags off the music bus and keep the latest title.
    pub fn poll_stream_title(&self) -> Option<String> {
        let music = self.music.borrow();
        let Some(p) = music.as_ref() else { return None };
        let bus = p.bus();
        let mut found = None;
        while let Some(msg) = bus.pop() {
            if matches!(msg.view(), gstreamer::MessageView::Eos(_)) {
                self.music_eos.set(true);
            }
            if let gstreamer::MessageView::Buffering(b) = msg.view() {
                let pct = b.percent();
                // A file or podcast pauses until the buffer is full. A live station does not: those
                // reports keep coming below 100 and would hold the cover over audio that is already playing.
                if !self.live_audio.get() {
                    p.on_buffering(pct);
                }
                self.music_pct.set(pct);
                let text = if pct < 100 { format!("Buffering {pct}%") } else { "Buffered".into() };
                if *self.last_buffer_msg.borrow() != text {
                    *self.last_buffer_msg.borrow_mut() = text;
                }
            }
            if let gstreamer::MessageView::Tag(tag) = msg.view() {
                if let Some(title) = tag.tags().get::<gstreamer::tags::Title>().map(|t| t.get().to_string()).filter(|s| !s.trim().is_empty()) {
                    found = Some(title);
                }
            }
        }
        if let Some(title) = found.clone() {
            *self.stream_title.borrow_mut() = title.clone();
            let station = self.chip_title.borrow().clone();
            if !station.is_empty() {
                self.remember_chip(&station, &title);
            }
        }
        let current = self.stream_title.borrow().clone();
        (!current.is_empty()).then_some(current)
    }

    /// Start music / radio / podcast URI.
    pub fn play_music(&self, uri: &str) -> Result<String, String> {
        self.pod.borrow_mut().stop();
        self.music_eos.set(false);
        // A song from the Airsonic server is reported back: "now playing" at once, the play when it has been heard.
        *self.sync_track.borrow_mut() = crate::sync::stream_id(uri).map(|id| {
            let started_ms = chrono::Utc::now().timestamp_millis();
            crate::sync::scrobble(&id, started_ms, false);
            SyncTrack { id, started_ms, counted: false, last_bookmark: std::time::Instant::now(), resume_asked: false }
        });
        self.ensure_music()?;
        let cmds = self.arbiter.borrow_mut().started(ArbPlayer::Music);
        self.apply_cmds(&cmds);
        *self.active.borrow_mut() = Some(ArbPlayer::Music);
        self.user_paused.set(false);
        self.note_source(uri);
        self.live_audio.set(false);
        *self.replay.borrow_mut() = Some(Replay::Music(uri.to_string()));
        let m = self.music.borrow();
        let p = m.as_ref().ok_or_else(|| "music player missing".to_string())?;
        p.play_uri(uri).map_err(|e| e.to_string())?;
        let short = uri.rsplit('/').next().unwrap_or(uri);
        self.remember_chip("Music", short);
        Ok("Music — buffering…".into())
    }

    /// Start a podcast episode. It resumes where the listener left off, at their chosen speed.
    pub fn play_podcast(&self, uri: &str, title: &str, show: &str, track_id: &str) -> Result<String, String> {
        self.sync_track.borrow_mut().take();
        self.ensure_music()?;
        let cmds = self.arbiter.borrow_mut().started(ArbPlayer::Music);
        self.apply_cmds(&cmds);
        *self.active.borrow_mut() = Some(ArbPlayer::Music);
        self.user_paused.set(false);
        self.note_source(uri);
        self.live_audio.set(false);
        *self.stream_title.borrow_mut() = String::new();
        *self.replay.borrow_mut() = Some(Replay::Podcast { uri: uri.into(), title: title.into(), show: show.into(), id: track_id.into() });
        self.pod.borrow_mut().start(track_id);
        let m = self.music.borrow();
        // Buffering beats a dropout: a podcast keeps 30 s ahead.
        if let Some(p) = m.as_ref() {
            p.set_buffer_secs(30);
        }
        let p = m.as_ref().ok_or_else(|| "music player missing".to_string())?;
        p.play_uri(uri).map_err(|e| e.to_string())?;
        drop(m);
        self.remember_chip(title, show);
        Ok(format!("Playing {title}\u{2026}"))
    }

    /// Numbers for the bar while a song plays: position, length, live (false), buffered (unknown), refilling, behind live (none), paused.
    /// The music player's spectrum tap (switched on while the column's equaliser is showing), when audio is the active player.
    pub fn spectrum_tap(&self, on: bool) -> Option<nm::leanback::spectrum::SpectrumTap> {
        let m = self.music.borrow();
        let tap = m.as_ref()?.spectrum()?.clone();
        tap.set_enabled(on);
        Some(tap)
    }

    pub fn music_numbers(&self) -> (f64, Option<f64>, bool, Option<f64>, bool, Option<f64>, bool) {
        let m = self.music.borrow();
        let Some(p) = m.as_ref() else { return (0.0, None, false, None, false, None, false) };
        let dur = p.duration_secs();
        (p.position_secs() as f64, (dur > 0).then_some(dur as f64), false, None, false, None, self.user_paused.get())
    }

    /// A song of the queue has finished (the music pipeline reached the end of its stream). True once per end.
    pub fn take_music_eos(&self) -> bool {
        if !matches!(*self.active.borrow(), Some(ArbPlayer::Music)) || self.live_audio.get() || self.pod.borrow().active() {
            return false;
        }
        // The queue is read by `poll_stream_title` every tick; it notes the end there. Read it here too in case it has not run yet.
        let m = self.music.borrow();
        let Some(p) = m.as_ref() else { return false };
        if p.bus().timed_pop_filtered(gstreamer::ClockTime::ZERO, &[gstreamer::MessageType::Eos]).is_some() {
            self.music_eos.set(true);
        }
        self.music_eos.replace(false)
    }

    /// The picture the main video surface is showing right now (the mini player shows the same one, so it moves).
    pub fn video_paintable(&self) -> Option<gtk::gdk::Paintable> {
        self.video_picture.borrow().as_ref().and_then(|p| p.paintable())
    }

    /// The Airsonic song that is playing (for Like and rating), if one is.
    pub fn sync_song_id(&self) -> Option<String> {
        if !matches!(*self.active.borrow(), Some(ArbPlayer::Music)) || self.live_audio.get() {
            return None;
        }
        self.sync_track.borrow().as_ref().map(|t| t.id.clone())
    }

    /// Called about twice a second: report the Airsonic song that is playing. A play counts after 30 s or half the song, and a long
    /// one (ten minutes or more: a mix, an audiobook) has its place saved every 30 s so another device can carry on from it.
    pub fn sync_tick(&self) {
        if !matches!(*self.active.borrow(), Some(ArbPlayer::Music)) || self.pod.borrow().active() || self.live_audio.get() {
            return;
        }
        let (pos, dur, playing) = {
            let m = self.music.borrow();
            let Some(p) = m.as_ref() else { return };
            (p.position_secs(), p.duration_secs(), p.is_playing())
        };
        let mut guard = self.sync_track.borrow_mut();
        let Some(t) = guard.as_mut() else { return };
        if !playing {
            return;
        }
        // A play counts after 30 s, or half of a song shorter than a minute.
        let (pos, dur) = (pos as f64, dur as f64);
        if !t.counted && pos >= (dur * 0.5).clamp(1.0, 30.0) && (dur > 0.0 || pos >= 30.0) {
            t.counted = true;
            crate::sync::scrobble(&t.id, t.started_ms, true);
        }
        // A long song (10 minutes or more) carries on where another device, or an earlier listen, stopped.
        if dur >= 600.0 && !t.resume_asked {
            t.resume_asked = true;
            let id = t.id.clone();
            crate::sync::pull_bookmark(&t.id.clone(), move |secs| {
                if let Ok(mut r) = RESUME.lock() {
                    *r = Some((id, secs));
                }
            });
        }
        let arrived = RESUME.lock().ok().and_then(|mut r| if r.as_ref().is_some_and(|(id, _)| *id == t.id) { r.take() } else { None });
        if let Some((_, secs)) = arrived {
            if let Some(to) = resume_target(secs, pos, dur) {
                if let Some(p) = self.music.borrow().as_ref() {
                    let _ = p.seek_secs(to);
                }
                t.last_bookmark = std::time::Instant::now();
            }
        }
        if dur >= 600.0 && pos >= 10.0 && t.last_bookmark.elapsed() >= std::time::Duration::from_secs(30) {
            t.last_bookmark = std::time::Instant::now();
            crate::sync::bookmark(&t.id, pos as u64);
        }
    }

    /// Called about twice a second: save the place, resume, apply the speed, mark finished, run the sleep timer, and publish
    /// the state the episode card shows.
    pub fn tick_podcast(&self) {
        let playing_podcast = self.pod.borrow().active() && matches!(*self.active.borrow(), Some(ArbPlayer::Music));
        if !playing_podcast {
            crate::podcasts::publish(None);
            return;
        }
        let now = std::time::Instant::now();
        let (pos, dur, playing) = {
            let m = self.music.borrow();
            let Some(p) = m.as_ref() else { return };
            (p.position_secs(), p.duration_secs(), p.is_playing())
        };
        let (plan, track_id, rate, sleep_min, left) = {
            let mut s = self.pod.borrow_mut();
            let plan = s.plan(pos, dur, now);
            (plan, s.track_id.clone(), s.rate, s.sleep_min, s.sleep_left_min(now))
        };
        {
            let m = self.music.borrow();
            if let Some(p) = m.as_ref() {
                if let Some(t) = plan.seek_to {
                    let _ = p.seek_secs(t);
                }
                if let Some(r) = plan.set_rate {
                    let _ = p.set_rate(r);
                }
                if plan.sleep_now {
                    let _ = p.pause();
                }
            }
        }
        if plan.sleep_now {
            self.user_paused.set(true);
            *self.buffer_note.borrow_mut() = Some("Sleep timer: paused".into());
        }
        if plan.mark_played {
            nm::podcasts::library::set_played(&track_id, true);
        }
        if dur > 0 {
            nm::podcasts::note_progress(&track_id, pos);
        }
        crate::podcasts::publish(Some(crate::podcasts::Status { track_id, pos, dur, playing: playing && !self.user_paused.get(), rate, sleep_min, sleep_left_min: left }));
    }

    /// Called about twice a second: if video that should be moving has frozen, reconnect it and give the next buffer more cushion.
    pub fn watch_stall(&self, now_ms: u64, on_playback_screen: bool) -> bool {
        if self.stall_fresh.replace(false) {
            // A reconnect restarted the stream: re-base the clocks but keep the stall count (a new title starts from none).
            match self.stall_keep.take() {
                Some(kept) => self.stall.borrow_mut().reset_keeping(now_ms, kept),
                None => self.stall.borrow_mut().reset(now_ms),
            }
            return false;
        }
        // Only a video the viewer is actually watching can stall: with the guide or a menu on screen nothing is expected to move.
        if !on_playback_screen {
            self.stall.borrow_mut().reset(now_ms);
            return false;
        }
        let (pos, expected, started) = {
            let v = self.video.borrow();
            let Some(p) = v.as_ref() else { return false };
            let video_active = matches!(*self.active.borrow(), Some(ArbPlayer::Video));
            let pos = p.position_secs();
            let dur = p.duration_secs();
            let at_end = dur.is_some_and(|d| d > 0.0 && pos + 3.0 >= d);
            let playing = p.state() == PlayState::Playing;
            // Moving is expected whenever a video is meant to be playing: not paused by the viewer and not at the end. A stream
            // that never gets as far as "playing" (or sits buffering for ever) counts too: it must not leave a black screen.
            // A video that has just ended is not stalled: the window moves on to the next one.
            let ended = self.video_eos.get();
            (pos, video_active && !self.user_paused.get() && !at_end && !ended, playing && !p.is_buffering())
        };
        // Take the action first: the retry below resets the same watchdog, so its borrow must be over.
        // A stream that has not started yet but whose buffer is filling is making headway: count the percentage as movement so the
        // watchdog does not restart a download that is working (a film from a slow link fills in its own time).
        let progress = if started { pos } else { pos + self.video_pct.get().max(0) as f64 };
        let action = self.stall.borrow_mut().tick(now_ms, progress, expected, started);
        match action {
            crate::stall::Action::Reconnect { target_secs } => {
                if let Some(p) = self.video.borrow().as_ref() {
                    p.set_live_target_secs(target_secs);
                }
                *self.buffer_note.borrow_mut() = Some("Connection hiccup: reconnecting\u{2026}".into());
                log_stall(&format!("reconnect at {pos:.1}s (started={started}, buffer {}%, target {target_secs:?}) title={:?}", self.video_pct.get(), self.chip_title.borrow()));
                let kept = self.stall.borrow().stalls;
                let _ = self.retry_current();
                self.stall_keep.set(Some(kept));
                // It was playing: the cover that follows is a reconnect, so it is patient.
                self.reconnecting.set(true);
                false
            }
            crate::stall::Action::GiveUp => {
                log_stall(&format!("gave up at {pos:.1}s (started={started}) title={:?}", self.chip_title.borrow()));
                true
            }
            crate::stall::Action::None => false,
        }
    }

    /// Dip whatever is playing while the transition tone sounds, so the tone is heard over it. The volume comes back in
    /// [`Self::guard_music_volume`].
    pub fn duck_for_cue(&self, ms: u64) {
        if !self.has_playback() {
            return;
        }
        if let Some(p) = self.video.borrow().as_ref() {
            p.set_volume(0.25);
        }
        if let Some(p) = self.music.borrow().as_ref() {
            p.set_volume(0.25);
        }
        // The guard must not put music back early, nor a fade started just now be cut off: hold both until the dip ends.
        self.fade_started_ms.set(now_ms());
        self.duck_until_ms.set(now_ms() + ms);
    }

    /// A fade-in that was abandoned part-way (a newer station took over, or a thread died) must never leave the stream silent.
    /// The app's own stream volume is always full (the loudness is the system volume), so if music is playing, no fade has
    /// started in the last few seconds and the volume is below full, put it back.
    pub fn guard_music_volume(&self) {
        // The dip under the transition tone ends here: bring the media back to full.
        let until = self.duck_until_ms.get();
        if until != 0 && now_ms() >= until {
            self.duck_until_ms.set(0);
            if let Some(p) = self.video.borrow().as_ref() {
                p.set_volume(1.0);
            }
            if let Some(p) = self.music.borrow().as_ref() {
                p.set_volume(1.0);
            }
        }
        // Whatever is playing, its sink stays at full volume (the sound server must never remember a silent stream).
        if let Some(p) = self.video.borrow().as_ref() {
            p.ensure_sink_volume();
        }
        if let Some(p) = self.music.borrow().as_ref() {
            p.ensure_sink_volume();
        }
        let fading = now_ms().saturating_sub(self.fade_started_ms.get()) < 3_000;
        if fading || !matches!(*self.active.borrow(), Some(ArbPlayer::Music)) {
            return;
        }
        if let Some(p) = self.music.borrow().as_ref() {
            if p.is_playing() && p.volume() < 0.98 {
                p.set_volume(1.0);
            }
        }
    }

    /// What the radio card should say about the sound: playing, paused, or buffering at a percent.
    pub fn music_state(&self) -> (bool, bool, i32) {
        let playing = self.music.borrow().as_ref().is_some_and(|p| p.is_playing());
        (playing, self.user_paused.get(), self.music_pct.get())
    }

    /// How long this station or episode has been playing, in seconds.
    pub fn listening_secs(&self, now_ms: u64) -> u64 {
        let start = self.play_at.get();
        if start == 0 { 0 } else { now_ms.saturating_sub(start) / 1000 }
    }

    /// The video that was playing reached its end (true once per end).
    /// The video reached its end and `take_video_eos` has not been called yet (a peek: it leaves the flag as it is).
    /// The video player is the active one but has nothing: it reached its end or was stopped. The column and corner pill must not
    /// stay up over a black frame.
    pub fn video_dead(&self) -> bool {
        self.active_is_video() && (self.video_ended() || self.video.borrow().as_ref().map(|p| matches!(p.state(), nv::player::PlayState::Stopped)).unwrap_or(true))
    }

    pub fn video_ended(&self) -> bool {
        self.drain_video_buffer();
        self.video_eos.get()
    }

    pub fn take_video_eos(&self) -> bool {
        self.drain_video_buffer();
        self.video_eos.replace(false)
    }

    /// Numbers for the playback bar: position, length, live, buffered seconds ahead, refilling, seconds behind live, paused.
    pub fn bar_numbers(&self) -> (f64, Option<f64>, bool, Option<f64>, bool, Option<f64>, bool) {
        let v = self.video.borrow();
        let Some(p) = v.as_ref() else { return (0.0, None, false, None, false, None, false) };
        let st = p.live_stats();
        (p.position_secs(), p.duration_secs().filter(|d| *d > 0.0), p.is_live(), st.ahead, p.is_buffering(), st.to_live, self.user_paused.get())
    }

    /// The title and subtitle last announced for what is playing.
    pub fn chip_lines(&self) -> (String, String) {
        (self.chip_title.borrow().clone(), self.chip_subtitle.borrow().clone())
    }

    /// Seconds left in the video that is playing, when its length is known.
    pub fn video_remaining(&self) -> Option<f64> {
        let v = self.video.borrow();
        let p = v.as_ref()?;
        let dur = p.duration_secs().filter(|d| *d > 0.0)?;
        Some((dur - p.position_secs()).max(0.0))
    }

    /// Something is playing or paused (video, music, radio, a podcast).
    pub fn active_is_video(&self) -> bool {
        matches!(*self.active.borrow(), Some(ArbPlayer::Video))
    }

    pub fn has_playback(&self) -> bool {
        self.active.borrow().is_some()
    }

    /// The viewer has paused it.
    pub fn is_user_paused(&self) -> bool {
        self.user_paused.get()
    }

    /// What is playing is live (a channel or a station): it cannot be sought.
    pub fn is_live(&self) -> bool {
        self.live_audio.get() || matches!(*self.replay.borrow(), Some(Replay::Video { live: true, .. }) | Some(Replay::YouTube { live: true, .. }))
    }

    /// Step the podcast speed (1x, 1.25x, ...); applies at once when an episode is playing.
    pub fn cycle_speed(&self) -> String {
        let rate = self.pod.borrow_mut().cycle_speed();
        if self.pod.borrow().active() {
            if let Some(p) = self.music.borrow().as_ref() {
                let _ = p.set_rate(rate);
            }
        }
        format!("Speed {}", nm::leanback::podcasts::speed_label(rate))
    }

    /// Step the sleep timer (off, 15, 30, 45, 60, 90 minutes).
    pub fn cycle_sleep(&self) -> String {
        match self.pod.borrow_mut().cycle_sleep(std::time::Instant::now()) {
            0 => "Sleep timer off".into(),
            m => format!("Sleep in {m} min"),
        }
    }

    /// Jump to an absolute position (a chapter) in the audio that is playing.
    pub fn seek_to(&self, secs: u64) -> String {
        if let Some(p) = self.music.borrow().as_ref() {
            let _ = p.seek_secs(secs);
        }
        format!("{}", nm::leanback::clock(secs))
    }

    /// Video gained UI focus (Q11): pause music via arbiter.
    pub fn video_focused(&self) -> Option<String> {
        let cmds = self.arbiter.borrow_mut().started(ArbPlayer::Video);
        if cmds.is_empty() {
            // Still mark Video as the last focus so pause/play targets the right side, but only when there is something to play:
            // opening a video page with nothing started must not raise a mini player and a pill that just say "Video".
            if self.replay.borrow().is_some() {
                *self.active.borrow_mut() = Some(ArbPlayer::Video);
            }
            return None;
        }
        self.apply_cmds(&cmds);
        *self.active.borrow_mut() = Some(ArbPlayer::Video);
        self.user_paused.set(true);
        // Keep the chip/MPRIS, but show paused after Music yields the speakers.
        let title = self.chip_title.borrow().clone();
        let sub = self.chip_subtitle.borrow().clone();
        if !title.is_empty() {
            self.mpris.publish(&title, &sub, false, true);
        }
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
        self.user_paused.set(false);
        Some("Video paused".into())
    }

    pub fn toggle_pause(&self) -> String {
        match { let a = *self.active.borrow(); a } {
            Some(ArbPlayer::Video) => {
                if let Some(p) = self.video.borrow().as_ref() {
                    match p.state() {
                        PlayState::Playing => {
                            let _ = p.pause();
                            self.user_paused.set(true);
                            self.arbiter.borrow_mut().paused(ArbPlayer::Video);
                            "Paused".into()
                        }
                        _ => {
                            let _ = p.play();
                            self.user_paused.set(false);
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
                        self.user_paused.set(true);
                        self.arbiter.borrow_mut().paused(ArbPlayer::Music);
                        "Paused".into()
                    } else {
                        let _ = p.play();
                        self.user_paused.set(false);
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
        match { let a = *self.active.borrow(); a } {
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
        self.pod.borrow_mut().stop();
        match { let a = self.active.borrow_mut().take(); a } {
            Some(ArbPlayer::Video) => {
                if let Some(p) = self.video.borrow().as_ref() {
                    p.stop();
                }
                let cmds = self.arbiter.borrow_mut().stopped(ArbPlayer::Video);
                self.apply_cmds(&cmds);
                self.mpris.clear();
                *self.chip_title.borrow_mut() = String::new();
                *self.chip_subtitle.borrow_mut() = String::new();
                "Stopped".into()
            }
            Some(ArbPlayer::Music) => {
                if let Some(p) = self.music.borrow().as_ref() {
                    let _ = p.stop();
                }
                let cmds = self.arbiter.borrow_mut().stopped(ArbPlayer::Music);
                self.apply_cmds(&cmds);
                self.mpris.clear();
                *self.chip_title.borrow_mut() = String::new();
                *self.chip_subtitle.borrow_mut() = String::new();
                "Stopped".into()
            }
            None => "Nothing to stop".into(),
        }
    }

    pub fn mpris_name(&self) -> &'static str {
        identity::NAME
    }

    /// Drain GStreamer events; return a toast when buffering % changes or an error lands.
    /// Live radio keeps the tuner on screen. The buffering cover is for video.
    pub fn live_radio(&self) -> bool {
        self.live_audio.get()
    }

    pub fn music_is_current(&self) -> bool {
        matches!(*self.active.borrow(), Some(ArbPlayer::Music))
    }

    fn drain_video_buffer(&self) {
        if let Some(p) = self.video.borrow().as_ref() {
            for ev in p.poll_events() {
                match ev {
                    PlayerEvent::Buffering(pct) => self.video_pct.set(pct),
                    PlayerEvent::Eos => self.video_eos.set(true),
                    PlayerEvent::Error(e) => *self.buffer_note.borrow_mut() = Some(format!("Playback error: {e}")),
                    _ => {}
                }
            }
        }
    }

    /// Errors from the video pipeline. Buffering itself is the full-screen cover, not a toast.
    pub fn take_buffer_toast(&self) -> Option<String> {
        self.drain_video_buffer();
        self.buffer_note.borrow_mut().take()
    }

    fn note_source(&self, uri: &str) {
        let host = uri.split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("").split('@').next_back().unwrap_or("").split(':').next().unwrap_or("");
        *self.source_host.borrow_mut() = host.to_string();
        self.music_pct.set(-1);
        self.video_pct.set(-1);
        self.pos_mark.set((0, -1.0));
        self.play_at.set(0);
        self.first_play.set(0);
        self.buffer_ready.set(false);
        self.live_audio.set(false);
        self.reconnecting.set(false);
    }

    /// What the buffering cover should show. A viewer pause is not a wait.
    pub fn buffer_face(&self, now_ms: u64) -> crate::bufcover::Face {
        self.drain_video_buffer();
        let user = self.user_paused.get();
        if self.play_at.get() == 0 {
            self.play_at.set(now_ms);
        }
        let age = now_ms.saturating_sub(self.play_at.get());
        let host = self.source_host.borrow().clone();
        let idle = crate::bufcover::Face { waiting: false, signals: nv::bufscreen::Signals::default(), host: host.clone(), percent: None, patient: false };
        match { let a = *self.active.borrow(); a } {
            Some(ArbPlayer::Video) => {
                let v = self.video.borrow();
                let Some(p) = v.as_ref() else { return idle };
                let playing = p.state() == PlayState::Playing;
                if playing && self.first_play.get() == 0 {
                    self.first_play.set(now_ms.max(1));
                    // A clip from this box's own files (the channel-change stinger, a commercial) is not the channel: only a stream counts.
                    if !self.source_host.borrow().is_empty() {
                        crate::warmring::note_started(now_ms.saturating_sub(self.play_at.get()));
                    }
                }
                let pos = p.position_secs();
                let (at, last) = self.pos_mark.get();
                let advancing = if (pos - last).abs() > 0.25 {
                    self.pos_mark.set((now_ms, pos));
                    playing && at != 0
                } else {
                    playing && at != 0 && now_ms.saturating_sub(at) < 700
                };
                let pct = self.video_pct.get();
                let buffering = p.is_buffering() || (0..100).contains(&pct);
                if pct == 100 || advancing || (playing && !buffering && age > 1_200) {
                    self.buffer_ready.set(true);
                    self.reconnecting.set(false);
                }
                let waiting = !user && !self.buffer_ready.get();
                crate::bufcover::Face {
                    waiting,
                    signals: nv::bufscreen::Signals {
                        reconnect: None,
                        prerolled: playing || pct > 0,
                        started: playing || pct >= 0,
                        buffered: None,
                        stalled: waiting && (playing || pct > 0),
                    },
                    host,
                    percent: (0..100).contains(&pct).then_some(pct),
                    patient: self.reconnecting.get(),
                }
            }
            Some(ArbPlayer::Music) => {
                let m = self.music.borrow();
                let Some(p) = m.as_ref() else { return idle };
                let playing = p.is_playing();
                let pct = self.music_pct.get();
                let buffering = (0..100).contains(&pct);
                let ready = if self.live_audio.get() { playing && age > 800 } else { pct == 100 || (playing && !buffering && age > 1_200) };
                if ready {
                    self.buffer_ready.set(true);
                }
                let waiting = !user && !self.buffer_ready.get();
                crate::bufcover::Face {
                    waiting,
                    signals: nv::bufscreen::Signals {
                        reconnect: None,
                        prerolled: playing || pct > 0,
                        started: playing || pct >= 0,
                        buffered: None,
                        stalled: buffering,
                    },
                    host,
                    percent: (0..100).contains(&pct).then_some(pct),
                    patient: self.reconnecting.get(),
                }
            }
            None => idle,
        }
    }

    /// OK on the buffering cover: start the same thing again.
    pub fn retry_current(&self) -> Result<String, String> {
        // Copy it out first: the match must not hold the borrow while play_* re-records the replay.
        let replay = self.replay.borrow().clone();
        match replay {
            Some(Replay::Video { uri, live }) => {
                // The same thing again keeps its name: play_video alone would call a film "Video".
                let (title, subtitle) = self.chip_lines();
                let r = self.play_video(&uri, live);
                if r.is_ok() && !title.is_empty() && title != "Video" && title != "Live TV" {
                    self.remember_chip(&title, &subtitle);
                }
                r
            }
            Some(Replay::YouTube { video, audio, title, live }) => self.play_youtube_urls(&video, &audio, &title, live),
            Some(Replay::Radio { uri, title, subtitle }) => self.play_radio(&uri, &title, &subtitle),
            Some(Replay::Music(uri)) => self.play_music(&uri),
            Some(Replay::Podcast { uri, title, show, id }) => self.play_podcast(&uri, &title, &show, &id),
            None => Err("Nothing to retry".into()),
        }
    }

    /// Fade the picture's sound with the cover. The music pipeline already pauses itself while it refills.
    pub fn set_buffer_gain(&self, gain: f64) {
        if let Some(p) = self.video.borrow().as_ref() {
            p.set_fade_gain(gain);
        }
    }
}

/// Pull a YouTube video id out of a host effect (`play:youtube:`, `open:youtube|yt:`, or a launch deep link).
pub fn youtube_id_of(key: &str) -> Option<&str> {
    let id = if let Some(id) = key.strip_prefix("play:youtube:") {
        id
    } else if let Some(id) = key.strip_prefix("launch:video:youtube:watch:") {
        id
    } else if let Some(rest) = key.strip_prefix("open:") {
        let part = rest.split('|').nth(1)?;
        part.strip_prefix("yt:").unwrap_or(part)
    } else {
        return None;
    };
    (id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then_some(id)
}

/// A song from the Airsonic server that is playing, as far as sync is concerned.
struct SyncTrack {
    id: String,
    started_ms: i64,
    counted: bool,
    last_bookmark: std::time::Instant,
    /// The server's resume point has been asked for (once per play, for long songs).
    resume_asked: bool,
}

/// A resume point that arrived from the server: (song id, seconds).
static RESUME: std::sync::Mutex<Option<(String, u64)>> = std::sync::Mutex::new(None);

/// Where to carry on from, if at all: a place worth resuming (30 s or more in), well before the end, and the song only just started.
pub fn resume_target(bookmark_secs: u64, position_secs: f64, duration_secs: f64) -> Option<u64> {
    (bookmark_secs >= 30 && position_secs < 15.0 && (bookmark_secs as f64) + 30.0 < duration_secs).then_some(bookmark_secs)
}

/// Resolved YouTube videos waiting to be played, so the next one starts at once: id -> (when resolved, result).
static YT_READY: std::sync::Mutex<Option<std::collections::HashMap<String, (std::time::Instant, (String, String, bool, String))>>> = std::sync::Mutex::new(None);
/// Resolved addresses are good for a long while; reuse them for this long.
const YT_READY_FOR: std::time::Duration = std::time::Duration::from_secs(20 * 60);

/// The `YTJSON:` message for a video that has already been resolved, if one is waiting.
pub fn youtube_ready_message(id: &str) -> Option<String> {
    let g = YT_READY.lock().ok()?;
    let (at, (video, audio, live, title)) = g.as_ref()?.get(id)?;
    (at.elapsed() < YT_READY_FOR).then(|| format!("YTJSON:{}", serde_json::json!({ "video": video, "audio": audio, "live": live, "title": title })))
}

/// Resolve one video with yt-dlp. Runs off the UI thread. Returns `(video_url, audio_url, live, title)` and remembers it for
/// [`youtube_ready_message`].
pub fn resolve_youtube(id: &str) -> Result<(String, String, bool, String), String> {
    static CACHE: std::sync::OnceLock<nv::youtube::ResolveCache> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(nv::youtube::ResolveCache::default);
    let caps = nv::profile::Capabilities::from_factories(&["avdec_h264", "avdec_aac", "avdec_opus", "avdec_vp9"]);
    let policy = nv::youtube::HwPolicy::from_caps(&caps, 0);
    let mut item = nv::model::Item::default();
    item.id = nv::youtube::item_id(id);
    item.backend_id = nv::youtube::BACKEND_ID.into();
    item.kind = nv::model::ItemKind::YouTube;
    item.title = "YouTube".into();
    let plan = nv::youtube::plan(cache, &item, &nv::backend::PlayOpts::default(), &policy).map_err(|e| e.to_string())?;
    let live = plan.container.as_deref() == Some("hls");
    let result = (plan.url, plan.audio_url.unwrap_or_default(), live, "YouTube".to_string());
    if let Ok(mut g) = YT_READY.lock() {
        g.get_or_insert_with(Default::default).insert(id.to_string(), (std::time::Instant::now(), result.clone()));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::youtube_id_of;

    #[test]
    fn youtube_ids_come_from_play_open_and_launch_keys() {
        assert_eq!(youtube_id_of("play:youtube:dQw4w9WgXcQ"), Some("dQw4w9WgXcQ"));
        assert_eq!(youtube_id_of("open:youtube|yt:dQw4w9WgXcQ"), Some("dQw4w9WgXcQ"));
        assert_eq!(youtube_id_of("launch:video:youtube:watch:dQw4w9WgXcQ"), Some("dQw4w9WgXcQ"));
        assert_eq!(youtube_id_of("open:youtube|short"), None);
        assert_eq!(youtube_id_of("play:video:http://x"), None);
    }
}

/// One line in `~/.local/state/mde/stall.log` each time the watchdog steps in, so a stall that happens when nobody is watching can still be explained.
pub fn log_stall(what: &str) {
    use std::io::Write;
    let home = std::env::var("HOME").unwrap_or_default();
    let dir = format!("{home}/.local/state/mde");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(format!("{dir}/stall.log")) {
        let _ = writeln!(f, "{} {what}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}

#[cfg(test)]
mod resume_tests {
    use super::resume_target;

    #[test]
    fn a_long_song_resumes_from_the_servers_place_only_when_it_is_worth_it() {
        assert_eq!(resume_target(1200, 2.0, 3600.0), Some(1200));
        assert_eq!(resume_target(10, 2.0, 3600.0), None, "a few seconds in is not worth it");
        assert_eq!(resume_target(1200, 300.0, 3600.0), None, "already well into it: leave it be");
        assert_eq!(resume_target(3590, 2.0, 3600.0), None, "it was almost finished: start again");
    }
}


/// What the Now Playing chip says about where the picture comes from: the host, unless there is no host or it is this box's own relay
/// (a viewer should never read "127.0.0.1").
fn chip_source(host: &str) -> String {
    let h = host.trim();
    if h.is_empty() || h == "localhost" || h.starts_with("127.") || h == "::1" || h == "0.0.0.0" || h.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return "On now".into();
    }
    // "cfd-v4-service-channel-stitcher-use1-1.prd.pluto.tv" is a server's name, not something to read: show the site (pluto.tv).
    let labels: Vec<&str> = h.split('.').collect();
    if labels.len() > 2 {
        labels[labels.len() - 2..].join(".")
    } else {
        h.to_string()
    }
}

#[cfg(test)]
mod chip_source_tests {
    use super::chip_source;

    #[test]
    fn the_chip_never_shows_this_boxs_own_address() {
        assert_eq!(chip_source("127.0.0.1"), "On now");
        assert_eq!(chip_source("localhost"), "On now");
        assert_eq!(chip_source(""), "On now");
        assert_eq!(chip_source("example.org"), "example.org");
        assert_eq!(chip_source("cfd-v4-service-channel-stitcher-use1-1.prd.pluto.tv"), "pluto.tv");
        assert_eq!(chip_source("192.168.1.5"), "On now");
    }
}
