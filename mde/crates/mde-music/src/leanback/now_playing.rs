//! Full-screen Now Playing (W871, W872): art, lyrics that follow the position, queue peek and
//! up-next. Keys: Channel Up/Down (and Next/Previous) skip tracks (Q31), Left/Right seek with
//! acceleration, OK pauses, OK-long/Menu/Info open options, digits jump in the queue.

use super::keys::{self, Jump, NumberJump};
use super::lyrics::{Lyrics, ShownLine};
use super::options::{ColourKeys, OptionItem};
use ::leanback::focus::Dir;
use ::leanback::osd::{InfoBar, OsdModel};
use ::leanback::screen::{Legend, Route, Screen};
use ::leanback::seek::{clamp_position, SeekAccel};
use ::leanback::{Action, Effect};

/// Queue rows shown under the art.
pub const PEEK: usize = 5;
/// Pressing Info twice within this opens options (R3).
const INFO_TWICE_MS: u64 = 4000;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueueItem {
    pub title: String,
    pub artist: String,
}

/// What the app knows about playback, refreshed by the host about once a second.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: Option<String>,
    pub position_secs: u64,
    pub duration_secs: Option<u64>,
    pub playing: bool,
    pub queue: Vec<QueueItem>,
    pub index: usize,
    pub shuffle: bool,
    pub liked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// Default: OK pauses.
    Transport,
    /// The queue peek has focus: OK plays the focused row.
    Queue,
}

pub struct NowPlaying {
    snap: Snapshot,
    lyrics: Lyrics,
    lyrics_for: Option<String>,
    show_lyrics: bool,
    accel: SeekAccel,
    jump: NumberJump,
    zone: Zone,
    cursor: usize,
    info_at: Option<u64>,
}

impl Default for NowPlaying {
    fn default() -> Self {
        Self::new()
    }
}

impl NowPlaying {
    pub fn new() -> Self {
        Self { snap: Snapshot::default(), lyrics: Lyrics::default(), lyrics_for: None, show_lyrics: true, accel: SeekAccel::default(), jump: NumberJump::default(), zone: Zone::Transport, cursor: 0, info_at: None }
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snap
    }

    /// Host refresh. A new track resets lyrics and the queue cursor.
    pub fn set_snapshot(&mut self, snap: Snapshot) {
        if snap.track_id != self.snap.track_id {
            self.lyrics = Lyrics::default();
            self.lyrics_for = None;
            self.zone = Zone::Transport;
            self.cursor = snap.index + 1;
        }
        self.snap = snap;
        self.estimate_lyrics();
        if self.zone == Zone::Transport {
            self.cursor = self.snap.index + 1;
        }
    }

    /// The track whose lyrics the host should fetch now, if they are missing.
    pub fn needs_lyrics(&self) -> Option<&str> {
        (!self.snap.track_id.is_empty() && self.lyrics_for.as_deref() != Some(self.snap.track_id.as_str())).then_some(self.snap.track_id.as_str())
    }

    /// Hand over what the server returned (`None` = no lyrics). Ignored if the track has moved on.
    pub fn set_lyrics(&mut self, track_id: &str, raw: Option<&str>) {
        if track_id != self.snap.track_id {
            return;
        }
        self.lyrics = raw.map(Lyrics::parse).unwrap_or_default();
        self.lyrics_for = Some(track_id.to_string());
        self.estimate_lyrics();
    }

    /// Plain lyrics get estimated timings once the track length is known (W871).
    fn estimate_lyrics(&mut self) {
        if let Some(d) = self.snap.duration_secs.filter(|d| *d > 0) {
            self.lyrics.estimate(d * 1000);
        }
    }

    /// True when the lines being followed are timed by a guess, not by the server.
    pub fn lyrics_estimated(&self) -> bool {
        self.lyrics.is_estimated()
    }

    pub fn lyrics(&self) -> &Lyrics {
        &self.lyrics
    }

    /// Lines to draw, following the playback position (W871).
    pub fn lyric_lines(&self, before: usize, after: usize) -> Vec<ShownLine> {
        if !self.show_lyrics {
            return vec![];
        }
        self.lyrics.window(self.snap.position_secs * 1000, before, after)
    }

    pub fn lyrics_visible(&self) -> bool {
        self.show_lyrics
    }

    pub fn toggle_lyrics(&mut self) {
        self.show_lyrics = !self.show_lyrics;
    }

    pub fn up_next(&self) -> Option<&QueueItem> {
        self.snap.queue.get(self.snap.index + 1)
    }

    pub fn zone(&self) -> Zone {
        self.zone
    }

    pub fn queue_cursor(&self) -> usize {
        self.cursor
    }

    /// Up to [`PEEK`] queue rows with their queue index, windowed around the cursor.
    pub fn queue_peek(&self) -> Vec<(usize, &QueueItem)> {
        let base = self.snap.index + 1;
        let start = if self.zone == Zone::Transport || self.cursor < base {
            if self.zone == Zone::Transport { base } else { self.cursor }
        } else if self.cursor < base + PEEK {
            base
        } else {
            self.cursor + 1 - PEEK
        };
        self.snap.queue.iter().enumerate().skip(start).take(PEEK).collect()
    }

    pub fn backdrop(&self) -> Option<String> {
        self.snap.art_url.clone()
    }

    pub fn progress(&self) -> Option<f32> {
        self.snap.duration_secs.filter(|d| *d > 0).map(|d| (self.snap.position_secs as f32 / d as f32).clamp(0.0, 1.0))
    }

    fn keys(&self) -> ColourKeys {
        ColourKeys {
            red: Some(OptionItem::new(if self.snap.shuffle { "Shuffle off" } else { "Shuffle on" }, Effect::Custom("shuffle".into()))),
            green: Some(OptionItem::new("Repeat", Effect::Custom("repeat".into()))),
            yellow: Some(OptionItem::new(if self.snap.liked { "Unlike" } else { "Like" }, Effect::Custom("like".into()))),
            blue: Some(OptionItem::new(if self.show_lyrics { "Hide lyrics" } else { "Show lyrics" }, Effect::Custom("lyrics:toggle".into()))),
        }
    }

    pub fn options(&self) -> Vec<OptionItem> {
        let mut v = self.keys().all();
        v.push(OptionItem::new("Output sample rate (automatic / 44.1 / 48 / 96 / 192 kHz)", Effect::Custom("cycle-rate".into())));
        v.push(OptionItem::new("Headphone crossfeed (off / light / medium / strong)", Effect::Custom("cycle-crossfeed".into())));
        v.push(OptionItem::new("ReplayGain (off / track / album)", Effect::Custom("cycle-replaygain".into())));
        v.push(OptionItem::new("Screensaver delay (5 / 10 / 30 / 60 minutes / off)", Effect::Custom("saver-delay".into())));
        v.push(OptionItem::new("Play on another device… (Chromecast / DLNA / AirPlay)", Effect::Custom("cast-devices".into())));
        v.push(OptionItem::new("Credits for this track", Effect::Custom("credits".into())));
        v.push(OptionItem::new("Cover and stage (cycle: both / cover only / stage only)", Effect::Custom("cover-mode".into())));
        v.push(OptionItem::new("Start an Instant Mix from this track", Effect::Custom("instant-mix".into())));
        v.push(OptionItem::new("Large lyrics over the stage (on / off)", Effect::Custom("toggle-stage-lyrics".into())));
        v.push(OptionItem::new("Headline ticker over the stage (on / off)", Effect::Custom("toggle-ticker".into())));
        v.push(OptionItem::new("Crossfade between albums (off / 3 / 6 / 10 s)", Effect::Custom("cycle-fade".into())));
        v.push(OptionItem::new("Gapless playback (on / off)", Effect::Custom("toggle-gapless".into())));
        v.push(OptionItem::new("Large text / high contrast (cycle)", Effect::Custom("cycle-look".into())));
        v.push(OptionItem::new("Sleep now (fade out and pause)", Effect::Custom("sleep".into())));
        v.push(OptionItem::new("Sleep timer (off / 15 / 30 / 60 minutes)", Effect::Custom("sleep-timer".into())));
        v.push(OptionItem::new("Flash limit (on / off)", Effect::Custom("stage:flash".into())));
        v.push(OptionItem::new("Full-screen stage (on / off)", Effect::Custom("stage:full".into())));
        v.push(OptionItem::new("Visual scene (cycle / automatic)", Effect::Custom("stage:next".into())));
        v.push(OptionItem::new("Bit-perfect mode (on / off)", Effect::Custom("toggle-bitperfect".into())));
        v.push(OptionItem::new("Signal path (show / hide)", Effect::Custom("toggle-path".into())));
        v.push(OptionItem::new("EQ…", Effect::Custom("open-eq".into())));
        v.push(OptionItem::new("Maximum volume (cycle)", Effect::Custom("cycle-volume-cap".into())));
        v.push(OptionItem::new("Output device…", Effect::Custom("settings:outputs".into())));
        v.push(OptionItem::new("Queue", Effect::Custom("open-queue".into())));
        v.push(OptionItem::new("Browse music", Effect::Pop));
        v
    }

    fn info_bar(&self) -> InfoBar {
        InfoBar {
            title: self.snap.title.clone(),
            subtitle: Some(format!("{} \u{2014} {}", self.snap.artist, self.snap.album)),
            next: self.up_next().map(|n| format!("Up next: {} \u{2014} {}", n.title, n.artist)),
            progress: self.progress(),
            ..Default::default()
        }
    }

    fn seek(&mut self, forward: bool, now_ms: u64) -> Vec<Effect> {
        let delta = self.accel.press(forward, now_ms);
        let dur = self.snap.duration_secs.map(|d| d as i64);
        let pos = clamp_position(self.snap.position_secs as i64 + delta, dur);
        self.snap.position_secs = pos as u64;
        vec![Effect::Seek { seconds: delta }, Effect::Osd(OsdModel::Seek { position_secs: pos, delta_secs: self.accel.total(), duration_secs: dur })]
    }
}

impl Screen for NowPlaying {
    fn route(&self) -> Route {
        Route::NowPlaying
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        let qlen = self.snap.queue.len();
        match action {
            Action::Left | Action::SeekBack => self.seek(false, now_ms),
            Action::Right | Action::SeekForward => self.seek(true, now_ms),
            Action::Down => {
                if self.zone == Zone::Transport {
                    if self.snap.index + 1 < qlen {
                        self.zone = Zone::Queue;
                        self.cursor = self.snap.index + 1;
                    }
                } else if self.cursor + 1 < qlen {
                    self.cursor += 1;
                }
                vec![]
            }
            Action::Up => {
                if self.zone == Zone::Queue {
                    if self.cursor > self.snap.index + 1 {
                        self.cursor -= 1;
                    } else {
                        self.zone = Zone::Transport;
                    }
                }
                vec![]
            }
            Action::Ok => match self.zone {
                Zone::Transport => vec![Effect::TogglePause],
                Zone::Queue => vec![Effect::Custom(format!("play-index:{}", self.cursor))],
            },
            Action::Play if !self.snap.playing => vec![Effect::TogglePause],
            Action::Pause if self.snap.playing => vec![Effect::TogglePause],
            Action::Play | Action::Pause => vec![],
            Action::OkLong | Action::Menu => vec![Effect::OpenOptions],
            Action::Info => {
                if self.info_at.map(|t| now_ms.saturating_sub(t) < INFO_TWICE_MS).unwrap_or(false) {
                    self.info_at = None;
                    vec![Effect::OpenOptions]
                } else {
                    self.info_at = Some(now_ms);
                    vec![Effect::Osd(OsdModel::Info(self.info_bar()))]
                }
            }
            Action::Digit(d) => match self.jump.press(d, qlen, now_ms) {
                (Jump::To(i), text) => {
                    self.zone = Zone::Queue;
                    self.cursor = i;
                    vec![Effect::Osd(OsdModel::ChannelEntry(text))]
                }
                (Jump::Missing(t), _) => vec![Effect::Toast(format!("No track {t}"))],
            },
            Action::Red | Action::Green | Action::Yellow => self.keys().item(action).map(|i| vec![i.effect.clone()]).unwrap_or_default(),
            Action::Blue => {
                self.toggle_lyrics();
                vec![]
            }
            Action::Home => vec![Effect::LeaveLeanBack],
            a => {
                let _ = Dir::from_action(a);
                keys::global(a).into_iter().collect()
            }
        }
    }

    fn legend(&self) -> Legend {
        self.keys().legend()
    }

    fn focused(&self) -> Option<u32> {
        Some(if self.zone == Zone::Queue { self.cursor as u32 + 1 } else { 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::leanback::testkit::{GridScreen, Harness};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn snap(n: usize, index: usize) -> Snapshot {
        Snapshot {
            track_id: format!("t{index}"),
            title: format!("Song {index}"),
            artist: "Band".into(),
            album: "LP".into(),
            art_url: Some("http://art/lp".into()),
            position_secs: 30,
            duration_secs: Some(240),
            playing: true,
            queue: (0..n).map(|i| QueueItem { title: format!("Song {i}"), artist: "Band".into() }).collect(),
            index,
            ..Default::default()
        }
    }

    fn np(n: usize, index: usize) -> (Harness, Rc<RefCell<NowPlaying>>) {
        let s = Rc::new(RefCell::new(NowPlaying::new()));
        s.borrow_mut().set_snapshot(snap(n, index));
        let mut h = Harness::new(Box::new(GridScreen::new(Route::MusicHome, &[1])));
        h.nav.push(Box::new(super::super::Shared(s.clone())));
        (h, s)
    }

    #[test]
    fn channel_keys_and_next_previous_skip_tracks_and_ok__and_seeking_accelerates_and_updates_the_position_and_s() {
        // Merged from `channel_keys_and_next_previous_skip_tracks_and_ok_pauses_and_play_pause_follow_the_state` and `seeking_accelerates_and_updates_the_position_and_seeking_never_leaves_the_track`; each runs in its own closure.
        (|| {
        // Merged from `channel_keys_and_next_previous_skip_tracks` and `ok_pauses_and_play_pause_follow_the_state`; each runs in its own closure.
        (|| {
        let (mut h, _) = np(10, 2);
        h.run("ChannelUp ChannelDown Next Previous");
        assert_eq!(h.effects, vec![Effect::Custom("channel:1".into()), Effect::Custom("channel:-1".into()), Effect::Step(1), Effect::Step(-1)], "Channel keys change channel (a plain skip when no channel is playing); Next/Previous skip tracks");
    })();
        (|| {
        let (mut h, s) = np(10, 2);
        h.run("Ok");
        assert!(h.took(&Effect::TogglePause));
        h.effects.clear();
        h.run("Play");
        assert!(h.effects.is_empty(), "already playing");
        h.run("Pause");
        assert_eq!(h.effects, vec![Effect::TogglePause]);
        let mut sn = snap(10, 2);
        sn.playing = false;
        s.borrow_mut().set_snapshot(sn);
        h.effects.clear();
        h.run("Pause Play PlayPause");
        assert_eq!(h.effects, vec![Effect::TogglePause, Effect::TogglePause]);
    })();
    })();
        (|| {
        // Merged from `seeking_accelerates_and_updates_the_position` and `seeking_never_leaves_the_track`; each runs in its own closure.
        (|| {
        let (mut h, s) = np(10, 2);
        h.press(&[Action::Right, Action::Right, Action::Right]);
        let seeks: Vec<i64> = h.effects.iter().filter_map(|e| if let Effect::Seek { seconds } = e { Some(*seconds) } else { None }).collect();
        assert_eq!(seeks, vec![10, 30, 60]);
        assert_eq!(s.borrow().snapshot().position_secs, 130);
        h.wait(3000).run("Left");
        assert!(h.took(&Effect::Seek { seconds: -10 }), "a pause resets to 10 s");
        assert!(h.effects.iter().any(|e| matches!(e, Effect::Osd(OsdModel::Seek { .. }))));
    })();
        (|| {
        let (mut h, s) = np(3, 0);
        for _ in 0..8 {
            h.press(&[Action::Right]);
        }
        assert_eq!(s.borrow().snapshot().position_secs, 240);
        for _ in 0..12 {
            h.press(&[Action::Left]);
        }
        assert_eq!(s.borrow().snapshot().position_secs, 0);
    })();
    })();
    }

    #[test]
    fn up_next_and_queue_peek_and_down_enters_the_queue_o_and_the_peek_window_scrolls_with_the_cursor_and_digits() {
        // Merged from `up_next_and_queue_peek_and_down_enters_the_queue_ok_plays_there_and_up_returns` and `the_peek_window_scrolls_with_the_cursor_and_digits_jump_to_queue_item_n`; each runs in its own closure.
        (|| {
        // Merged from `up_next_and_queue_peek` and `down_enters_the_queue_ok_plays_there_and_up_returns`; each runs in its own closure.
        (|| {
        let (_, s) = np(10, 2);
        let s = s.borrow();
        assert_eq!(s.up_next().unwrap().title, "Song 3");
        let p: Vec<usize> = s.queue_peek().iter().map(|(i, _)| *i).collect();
        assert_eq!(p, vec![3, 4, 5, 6, 7]);
        let (_, last) = np(3, 2);
        assert!(last.borrow().up_next().is_none());
        assert!(last.borrow().queue_peek().is_empty());
    })();
        (|| {
        let (mut h, s) = np(10, 2);
        h.run("Down Down Ok");
        assert_eq!(s.borrow().zone(), Zone::Queue);
        assert!(h.took(&Effect::Custom("play-index:4".into())));
        h.run("Up Up");
        assert_eq!(s.borrow().zone(), Zone::Transport);
        h.effects.clear();
        h.run("Ok");
        assert_eq!(h.effects, vec![Effect::TogglePause], "back on the transport OK pauses");
    })();
    })();
        (|| {
        // Merged from `the_peek_window_scrolls_with_the_cursor` and `digits_jump_to_queue_item_n`; each runs in its own closure.
        (|| {
        let (mut h, s) = np(20, 0);
        for _ in 0..8 {
            h.run("Down");
        }
        let s = s.borrow();
        let p: Vec<usize> = s.queue_peek().iter().map(|(i, _)| *i).collect();
        assert_eq!(s.queue_cursor(), 8);
        assert!(p.contains(&8) && p.len() == PEEK, "{p:?}");
    })();
        (|| {
        let (mut h, s) = np(12, 0);
        h.run("Digit4");
        assert_eq!(s.borrow().queue_cursor(), 3);
        h.run("Ok");
        assert!(h.took(&Effect::Custom("play-index:3".into())));
        h.wait(3000).run("Digit9 Digit9");
        assert_eq!(s.borrow().queue_cursor(), 8, "99 is missing so 9");
        let (mut h, _) = np(2, 0);
        h.run("Digit7");
        assert!(h.took(&Effect::Toast("No track 7".into())));
    })();
    })();
    }

    #[test]
    fn lyrics_follow_the_position_and_ignore_stale_result_and_plain_lyrics_follow_by_estimate_and_say_so_and_inf() {
        // Merged from `lyrics_follow_the_position_and_ignore_stale_result_and_missing_lyrics_are_remembered_so_they_are_not_refe` and `plain_lyrics_follow_by_estimate_and_say_so_and_info_shows_the_bar_then_opens_options_and_menu_and_ok_long_too`; each runs in its own closure.
        (|| {
        // Merged from `lyrics_follow_the_position_and_ignore_stale_results` and `missing_lyrics_are_remembered_so_they_are_not_refetched`; each runs in its own closure.
        (|| {
        let (_, s) = np(5, 1);
        let mut s = s.borrow_mut();
        assert_eq!(s.needs_lyrics(), Some("t1"));
        s.set_lyrics("other", Some("[00:01.00]nope"));
        assert_eq!(s.needs_lyrics(), Some("t1"), "a stale reply is ignored");
        s.set_lyrics("t1", Some("[00:10.00]a\n[00:30.00]b\n[00:50.00]c"));
        assert_eq!(s.needs_lyrics(), None);
        let lines = s.lyric_lines(1, 1);
        assert_eq!(lines.iter().find(|l| l.current).unwrap().text, "b", "position is 30 s");
        let mut sn = snap(5, 1);
        sn.position_secs = 55;
        s.set_snapshot(sn);
        assert_eq!(s.lyric_lines(0, 0)[0].text, "c");
        s.toggle_lyrics();
        assert!(s.lyric_lines(1, 1).is_empty());
        s.set_snapshot(snap(5, 2));
        assert!(s.lyrics().is_empty(), "a new track clears the lyrics");
    })();
        (|| {
        let (_, s) = np(5, 0);
        let mut s = s.borrow_mut();
        s.set_lyrics("t0", None);
        assert_eq!(s.needs_lyrics(), None);
        assert!(s.lyric_lines(2, 2).is_empty());
    })();
    })();
        (|| {
        // Merged from `plain_lyrics_follow_by_estimate_and_say_so` and `info_shows_the_bar_then_opens_options_and_menu_and_ok_long_too`; each runs in its own closure.
        (|| {
        let (_, s) = np(5, 0);
        let mut s = s.borrow_mut();
        s.set_lyrics("t0", Some("aaaa aaaa\nbbbb bbbb\ncccc cccc\ndddd dddd"));
        assert!(s.lyrics_estimated(), "duration 240 s is known");
        let mut sn = snap(5, 0);
        sn.position_secs = 230;
        s.set_snapshot(sn);
        assert_eq!(s.lyric_lines(0, 0)[0].text, "dddd dddd");
        s.set_lyrics("t0", Some("[00:10.00]x"));
        assert!(!s.lyrics_estimated());
    })();
        (|| {
        let (mut h, _) = np(5, 0);
        h.run("Info");
        assert!(matches!(h.effects.last(), Some(Effect::Osd(OsdModel::Info(b))) if b.title == "Song 0" && b.next.as_deref().unwrap().contains("Song 1")));
        h.effects.clear();
        h.run("Info Menu OkLong");
        assert_eq!(h.effects, vec![Effect::OpenOptions; 3]);
    })();
    })();
    }

    #[test]
    fn volume_and_mute_work_here_too_and_back_goes_to_browse_and_blue_toggles_lyrics() {
        // Merged from `volume_and_mute_work_here_too` and `back_goes_to_browse_and_blue_toggles_lyrics`; each runs in its own closure.
        (|| {
        let (mut h, _) = np(5, 0);
        h.run("VolumeUp VolumeDown Mute");
        assert_eq!(h.effects, vec![Effect::VolumeStep(1), Effect::VolumeStep(-1), Effect::VolumeMute]);
    })();
        (|| {
        let (mut h, s) = np(5, 0);
        h.run("Blue");
        assert!(!s.borrow().lyrics_visible());
        assert_eq!(s.borrow().legend().blue.as_deref(), Some("Show lyrics"));
        h.run("Back");
        assert_eq!(h.route(), Route::MusicHome);
    })();
    }

    // ---- R2 / R3 ----

    #[test]
    fn r2_every_colour_action_is_also_in_the_options_pane_and_an_empty_queue_is_safe() {
        // Merged from `r2_every_colour_action_is_also_in_the_options_panel_and_r3_nothing_is_unreachable_while_playing` and `an_empty_queue_is_safe`; each runs in its own closure.
        (|| {
        // Merged from `r2_every_colour_action_is_also_in_the_options_panel` and `r3_nothing_is_unreachable_while_playing`; each runs in its own closure.
        (|| {
        let (_, s) = np(5, 0);
        let s = s.borrow();
        let lg = s.legend();
        let opts = s.options();
        for label in [&lg.red, &lg.green, &lg.yellow, &lg.blue].into_iter().flatten() {
            assert!(opts.iter().any(|o| &o.label == label), "{label}");
        }
    })();
        (|| {
        // Options reachable three ways, skipping with the arrow route too, and Back always leaves.
        let (mut h, _) = np(6, 1);
        for k in ["Menu", "OkLong", "Info Info"] {
            h.effects.clear();
            h.run(k);
            assert!(h.took(&Effect::OpenOptions), "{k}");
        }
        h.effects.clear();
        h.run("Down Ok");
        assert!(h.effects.iter().any(|e| matches!(e, Effect::Custom(s) if s.starts_with("play-index:"))), "a track is reachable by D-pad + OK alone");
        h.run("Back");
        assert_eq!(h.route(), Route::MusicHome);
        h.run("Back Back");
        assert!(h.took(&Effect::LeaveLeanBack));
    })();
    })();
        (|| {
        let s = Rc::new(RefCell::new(NowPlaying::new()));
        let mut h = Harness::new(Box::new(super::super::Shared(s.clone())));
        h.run("Down Up Ok Left Right Digit3 Info Blue Red");
        assert!(s.borrow().queue_peek().is_empty());
    })();
    }
}
