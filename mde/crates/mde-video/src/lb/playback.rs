//! W864 / W862 / W863 / W864a / W865: the Lean Back playback key map as a pure model (R3, R5).
//!
//! | Key                         | Live (Pluto, Jellyfin TV)         | Episode / Bookmark / YouTube feed | Film |
//! |-----------------------------|-----------------------------------|-----------------------------------|------|
//! | Up / Down                   | previous / next channel           | previous / next episode / bookmark | info bar |
//! | Channel Up / Down, PgUp/Dn  | next / previous channel (guide order) | next / previous              | info bar |
//! | OK                          | pause + info bar                  | same                              | same |
//! | OK long, Menu               | options panel                     | same                              | same |
//! | Info                        | info bar; again while shown = options | same                          | same |
//! | Left / Right                | nothing (no seeking live)         | accelerated seek 10/30/60/300 s   | same |
//! | 0-9, then OK or 1.5 s       | tune channel number               | nothing                           | nothing |
//! | Back / Stop                 | stop, return to the list          | same                              | same |

use leanback::digits::DigitEntry;
use leanback::guide::{find_by_number, GuideChannel};
use leanback::osd::{InfoBar, OsdModel};
use leanback::screen::{Effect, Legend, Route, Screen};
use leanback::seek::{clamp_position, SeekAccel};
use leanback::Action;

/// What is playing decides what Up/Down and the digits mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    /// Pluto or Jellyfin Live TV.
    Live,
    /// A TV episode (Up/Down = previous/next episode).
    Episode,
    /// Started from the Bookmarks list (Up/Down walks the saved order).
    Bookmark,
    /// A YouTube video that did not come from Bookmarks (neighbours in its feed).
    Feed,
    /// A film or any single video: no neighbour.
    Film,
}

impl Context {
    pub fn has_neighbours(self) -> bool {
        !matches!(self, Context::Film)
    }

    pub fn is_live(self) -> bool {
        self == Context::Live
    }

    pub fn can_bookmark(self) -> bool {
        matches!(self, Context::Bookmark | Context::Feed)
    }
}

/// How long after the info bar appears a second Info press means "options".
const INFO_TO_OPTIONS_MS: u64 = 4000;

/// The Media Center remote's Replay (jump back) and Skip (jump forward), in seconds.
pub const REPLAY_SECS: i64 = 7;
pub const SKIP_SECS: i64 = 30;

pub struct PlaybackScreen {
    ctx: Context,
    playing: bool,
    position: i64,
    duration: Option<i64>,
    info: InfoBar,
    info_at: Option<u64>,
    seek: SeekAccel,
    digits: DigitEntry,
    channels: Vec<GuideChannel>,
    can_record: bool,
    /// The channel that was on before this one (live), for the previous-channel swap.
    previous_channel: Option<u32>,
}

impl PlaybackScreen {
    pub fn new(ctx: Context) -> Self {
        Self { ctx, playing: true, position: 0, duration: None, info: InfoBar::default(), info_at: None, seek: SeekAccel::default(), digits: DigitEntry::default(), channels: vec![], can_record: false, previous_channel: None }
    }

    pub fn context(&self) -> Context {
        self.ctx
    }

    /// The channels digit entry validates against (live only).
    pub fn with_channels(mut self, c: Vec<GuideChannel>) -> Self {
        self.channels = c;
        self
    }

    /// The channel watched before this one: Yellow swaps back to it (live TV), like the Last button on a TV remote.
    pub fn with_previous_channel(mut self, n: Option<u32>) -> Self {
        self.previous_channel = n;
        self
    }

    pub fn with_record(mut self, on: bool) -> Self {
        self.can_record = on;
        self
    }

    pub fn set_info(&mut self, info: InfoBar) {
        self.info = info;
    }

    pub fn set_clock(&mut self, position: i64, duration: Option<i64>) {
        self.position = position;
        self.duration = duration;
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn entering_number(&self) -> bool {
        self.digits.is_active()
    }

    /// Call from a ~4 Hz timer: commits typed digits after the pause (W839).
    pub fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
        match self.digits.tick(now_ms) {
            Some(n) => self.tune(n),
            None => vec![],
        }
    }

    fn show_info(&mut self, now: u64) -> Effect {
        self.info_at = Some(now);
        Effect::Osd(OsdModel::Info(self.info.clone()))
    }

    fn info_visible(&self, now: u64) -> bool {
        self.info_at.is_some_and(|t| now.saturating_sub(t) < INFO_TO_OPTIONS_MS)
    }

    fn tune(&mut self, n: u32) -> Vec<Effect> {
        match find_by_number(&self.channels, n) {
            Some(_) => vec![Effect::Tune(n)],
            None => vec![Effect::Osd(OsdModel::Toast(format!("No channel {n}")))],
        }
    }

    fn step(&mut self, delta: i32, now: u64) -> Vec<Effect> {
        if self.ctx.has_neighbours() {
            self.info_at = Some(now);
            vec![Effect::Step(delta)]
        } else {
            vec![self.show_info(now)]
        }
    }

    fn do_seek(&mut self, forward: bool, now: u64) -> Vec<Effect> {
        if self.ctx.is_live() {
            return vec![self.show_info(now)];
        }
        let step = self.seek.press(forward, now);
        let target = clamp_position(self.position + self.seek.total(), self.duration);
        vec![Effect::Seek { seconds: step }, Effect::Osd(OsdModel::Seek { position_secs: target, delta_secs: step, duration_secs: self.duration })]
    }

    /// A fixed jump along the timeline (the Media Center remote's Replay and Skip). The delta is what actually happens
    /// after clamping to the start and end, so the seek bar never shows a jump that did not occur.
    fn jump(&mut self, secs: i64) -> Vec<Effect> {
        let target = clamp_position(self.position + secs, self.duration);
        let delta = target - self.position;
        vec![Effect::Seek { seconds: delta }, Effect::Osd(OsdModel::Seek { position_secs: target, delta_secs: delta, duration_secs: self.duration })]
    }

    fn pause_toggle(&mut self, now: u64) -> Vec<Effect> {
        self.playing = !self.playing;
        vec![Effect::TogglePause, self.show_info(now)]
    }
}

impl Screen for PlaybackScreen {
    fn route(&self) -> Route {
        Route::Playback
    }

    fn handle(&mut self, action: Action, now: u64) -> Vec<Effect> {
        // Typing a channel number: digits extend it, OK confirms, Back (via captures_back) deletes.
        if let Action::Digit(d) = action {
            if self.ctx.is_live() {
                self.digits.push(d, now);
                return vec![Effect::Osd(OsdModel::ChannelEntry(self.digits.text().to_string()))];
            }
            return vec![self.show_info(now)];
        }
        if action == Action::Ok && self.digits.is_active() {
            return match self.digits.confirm() {
                Some(n) => self.tune(n),
                None => vec![],
            };
        }
        if action == Action::Back && self.digits.is_active() {
            self.digits.backspace();
            return if self.digits.is_active() { vec![Effect::Osd(OsdModel::ChannelEntry(self.digits.text().to_string()))] } else { vec![Effect::Osd(OsdModel::Toast(String::new()))] };
        }
        match action {
            Action::Up => self.step(-1, now),
            Action::Down => self.step(1, now),
            // Windows Media Center remote standard (2005): Skip jumps forward 30 s and Replay back 7 s along a film, episode or
            // bookmark. Channel +/- and Page keys still step to the neighbour; live TV has no timeline, so there they step too.
            Action::Next if !self.ctx.is_live() => self.jump(SKIP_SECS),
            Action::Previous if !self.ctx.is_live() => self.jump(-REPLAY_SECS),
            Action::ChannelUp | Action::Next | Action::PageDown => self.step(1, now),
            Action::ChannelDown | Action::Previous | Action::PageUp => self.step(-1, now),
            Action::Left | Action::SeekBack => self.do_seek(false, now),
            Action::Right | Action::SeekForward => self.do_seek(true, now),
            Action::Ok | Action::PlayPause => self.pause_toggle(now),
            Action::Play => {
                if self.playing { vec![self.show_info(now)] } else { self.pause_toggle(now) }
            }
            Action::Pause => {
                if self.playing { self.pause_toggle(now) } else { vec![self.show_info(now)] }
            }
            Action::OkLong | Action::Menu => vec![Effect::OpenOptions],
            Action::Info => {
                if self.info_visible(now) {
                    self.info_at = None;
                    vec![Effect::OpenOptions]
                } else {
                    vec![self.show_info(now)]
                }
            }
            Action::Stop => vec![Effect::Pop],
            Action::Guide => {
                if self.ctx.is_live() { vec![Effect::OpenGuide] } else { vec![self.show_info(now)] }
            }
            Action::Subtitles => vec![Effect::Custom("options:subtitles".into())],
            Action::Audio => vec![Effect::Custom("options:audio".into())],
            Action::VolumeUp => vec![Effect::VolumeStep(1)],
            Action::VolumeDown => vec![Effect::VolumeStep(-1)],
            Action::Mute => vec![Effect::VolumeMute],
            // Colour keys, mirrored in the options panel (R2).
            Action::Red if self.ctx.is_live() && self.can_record => vec![Effect::Custom("record".into())],
            Action::Green if self.ctx.is_live() => vec![Effect::OpenGuide],
            Action::Yellow if self.ctx.can_bookmark() => vec![Effect::Custom("bookmark".into())],
            Action::Yellow if self.ctx.is_live() => match self.previous_channel {
                Some(n) => self.tune(n),
                None => vec![Effect::Osd(OsdModel::Toast("No previous channel".into()))],
            },
            Action::Blue => vec![Effect::OpenOptions],
            // Anything else just brings the bar back ("any key", W865).
            _ => vec![self.show_info(now)],
        }
    }

    fn legend(&self) -> Legend {
        Legend {
            red: (self.ctx.is_live() && self.can_record).then(|| "Record".into()),
            green: self.ctx.is_live().then(|| "Guide".into()),
            yellow: if self.ctx.can_bookmark() {
                Some("Bookmark".into())
            } else {
                (self.ctx.is_live() && self.previous_channel.is_some()).then(|| "Last channel".into())
            },
            blue: Some("Options".into()),
        }
    }

    fn captures_back(&self) -> bool {
        self.digits.is_active()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leanback::testkit::Harness;

    fn chans() -> Vec<GuideChannel> {
        (1..=3u32).map(|n| GuideChannel { id: format!("c{n}"), number: Some(n * 4), name: format!("Ch{n}"), logo_url: None, streamable: true, source: "Pluto".into() }).collect()
    }

    fn h(ctx: Context) -> Harness {
        let mut s = PlaybackScreen::new(ctx).with_channels(chans());
        s.set_clock(100, Some(3600));
        Harness::new(Box::new(s))
    }

    fn seek_of(fx: &[Effect]) -> Option<i64> {
        fx.iter().find_map(|e| if let Effect::Seek { seconds } = e { Some(*seconds) } else { None })
    }

    /// Windows Media Center remote standard (2005): Replay jumps back 7 s, Skip forward 30 s, in anything with a timeline.
    #[test]
    fn replay_and_skip_are_fixed_time_jumps_along_a_film_episode_or_bookmark() {
        for ctx in [Context::Episode, Context::Bookmark, Context::Feed] {
            let mut s = PlaybackScreen::new(ctx).with_channels(chans());
            s.set_clock(100, Some(3600));
            assert_eq!(seek_of(&s.handle(Action::Next, 0)), Some(30), "Skip, {ctx:?}");
            assert_eq!(seek_of(&s.handle(Action::Previous, 10)), Some(-7), "Replay, {ctx:?}");
            // The seek bar shows the position the jump leads to.
            let fx = s.handle(Action::Next, 20);
            assert!(fx.iter().any(|e| matches!(e, Effect::Osd(OsdModel::Seek { position_secs: 130, delta_secs: 30, .. }))), "{fx:?}");
        }
        assert_eq!((SKIP_SECS, REPLAY_SECS), (30, 7));
    }

    #[test]
    fn a_jump_is_clamped_to_the_start_and_end_and_reports_what_really_happened() {
        let mut s = PlaybackScreen::new(Context::Episode).with_channels(chans());
        s.set_clock(3, Some(3600));
        assert_eq!(seek_of(&s.handle(Action::Previous, 0)), Some(-3), "only 3 s to go back");
        s.set_clock(3590, Some(3600));
        assert_eq!(seek_of(&s.handle(Action::Next, 10)), Some(10), "only 10 s left");
        s.set_clock(0, Some(3600));
        assert_eq!(seek_of(&s.handle(Action::Previous, 20)), Some(0), "already at the start");
    }

    /// The colour-key legend of the playback screen in every context, as a markdown table. Generated from the real `legend()`
    /// so the docs cannot drift from the code (W1140); `UPDATE_GOLDEN=1 cargo test -p mde-video legend_doc` rewrites the file.
    fn legend_table() -> String {
        let cell = |o: Option<String>| o.unwrap_or_else(|| "\u{2014}".into());
        let mut out = String::from("# Video playback: what the colour keys do\n\nGenerated from `PlaybackScreen::legend()` by the test `legend_doc_matches_the_code`. Do not edit by hand.\n\n| Playing | Red | Green | Yellow | Blue |\n|---|---|---|---|---|\n");
        let rows: Vec<(&str, PlaybackScreen)> = vec![
            ("Live TV", PlaybackScreen::new(Context::Live)),
            ("Live TV, recording available", PlaybackScreen::new(Context::Live).with_record(true)),
            ("Live TV, with a previous channel", PlaybackScreen::new(Context::Live).with_previous_channel(Some(4))),
            ("TV episode", PlaybackScreen::new(Context::Episode)),
            ("From Bookmarks", PlaybackScreen::new(Context::Bookmark)),
            ("YouTube feed video", PlaybackScreen::new(Context::Feed)),
            ("Film", PlaybackScreen::new(Context::Film)),
        ];
        for (name, s) in rows {
            let l = s.legend();
            out += &format!("| {name} | {} | {} | {} | {} |\n", cell(l.red), cell(l.green), cell(l.yellow), cell(l.blue));
        }
        out
    }

    #[test]
    fn legend_doc_matches_the_code() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/PLAYBACK-LEGEND.md");
        let table = legend_table();
        if std::env::var("UPDATE_GOLDEN").map(|v| v == "1").unwrap_or(false) {
            std::fs::write(&path, &table).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap_or_default(), table, "docs/PLAYBACK-LEGEND.md is out of date: run with UPDATE_GOLDEN=1");
        // Every colour key is reachable another way (R2): Blue always opens Options.
        assert!(table.matches("| Options |").count() == 7, "every row ends with Blue = Options");
    }

    #[test]
    fn yellow_swaps_back_to_the_previous_channel_in_live_tv_and_says_so_when_there_is_none() {
        // chans() are numbered 4, 8, 12.
        let mut s = PlaybackScreen::new(Context::Live).with_channels(chans()).with_previous_channel(Some(8));
        assert_eq!(s.legend().yellow.as_deref(), Some("Last channel"));
        assert_eq!(s.handle(Action::Yellow, 0), vec![Effect::Tune(8)]);
        let mut none = PlaybackScreen::new(Context::Live).with_channels(chans());
        assert_eq!(none.legend().yellow, None, "no legend entry when there is nothing to go back to");
        assert!(matches!(none.handle(Action::Yellow, 0).as_slice(), [Effect::Osd(OsdModel::Toast(m))] if m == "No previous channel"));
        // A previous channel that left the lineup is not tuned (the same check as typing a number).
        let mut gone = PlaybackScreen::new(Context::Live).with_channels(chans()).with_previous_channel(Some(99));
        assert!(matches!(gone.handle(Action::Yellow, 0).as_slice(), [Effect::Osd(OsdModel::Toast(m))] if m == "No channel 99"));
        // Outside live TV Yellow keeps its bookmark meaning.
        let mut feed = PlaybackScreen::new(Context::Feed).with_previous_channel(Some(8));
        assert_eq!(feed.handle(Action::Yellow, 0), vec![Effect::Custom("bookmark".into())]);
        assert_eq!(feed.legend().yellow.as_deref(), Some("Bookmark"));
    }

    #[test]
    fn channel_and_page_keys_still_step_and_live_tv_keeps_stepping_on_skip_and_replay() {
        let mut s = PlaybackScreen::new(Context::Episode).with_channels(chans());
        s.set_clock(100, Some(3600));
        for a in [Action::ChannelUp, Action::ChannelDown, Action::PageUp, Action::PageDown] {
            assert_eq!(seek_of(&s.handle(a, 0)), None, "{a:?} steps to the neighbour, it does not seek");
        }
        // Live TV has no timeline: Skip and Replay keep stepping to the neighbouring channel.
        let mut live = PlaybackScreen::new(Context::Live).with_channels(chans());
        live.set_clock(100, None);
        assert_eq!(seek_of(&live.handle(Action::Next, 0)), None);
        assert_eq!(seek_of(&live.handle(Action::Previous, 10)), None);
    }

    fn only(h: &Harness) -> Vec<Effect> {
        h.effects.iter().filter(|e| !matches!(e, Effect::Osd(_))).cloned().collect()
    }

    #[test]
    fn up_down_step_in_every_context_that_has_neighbours_and_a_film_has_no_neighbour_so_up_down_just_show_the_bar() {
        // Merged from `up_down_step_in_every_context_that_has_neighbours` and `a_film_has_no_neighbour_so_up_down_just_show_the_bar`; each runs in its own closure.
        (|| {
        for ctx in [Context::Live, Context::Episode, Context::Bookmark, Context::Feed] {
            let mut x = h(ctx);
            x.run("Up Down");
            assert_eq!(only(&x), vec![Effect::Step(-1), Effect::Step(1)], "{ctx:?}");
        }
    })();
        (|| {
        let mut x = h(Context::Film);
        x.run("Up Down ChannelUp");
        assert!(only(&x).is_empty());
        assert!(x.effects.iter().all(|e| matches!(e, Effect::Osd(OsdModel::Info(_)))));
    })();
    }

    #[test]
    fn channel_keys_and_page_keys_step_like_the_spec_and_ok_pauses_and_shows_the_bar_in_all_contexts() {
        // Merged from `channel_keys_and_page_keys_step_like_the_spec` and `ok_pauses_and_shows_the_bar_in_all_contexts`; each runs in its own closure.
        (|| {
        let mut x = h(Context::Live);
        x.run("ChannelUp ChannelDown PageDown PageUp Next Previous");
        assert_eq!(only(&x), vec![Effect::Step(1), Effect::Step(-1), Effect::Step(1), Effect::Step(-1), Effect::Step(1), Effect::Step(-1)]);
    })();
        (|| {
        for ctx in [Context::Live, Context::Episode, Context::Bookmark, Context::Film] {
            let mut x = h(ctx);
            x.run("Ok");
            assert!(x.took(&Effect::TogglePause), "{ctx:?}");
            assert!(x.effects.iter().any(|e| matches!(e, Effect::Osd(OsdModel::Info(_)))), "{ctx:?}");
        }
    })();
    }

    #[test]
    fn options_open_from_ok_long_menu_and_info_twice_and__and_left_right_seek_with_acceleration_and_a_preview_ta() {
        // Merged from `options_open_from_ok_long_menu_and_info_twice_and_blue` and `left_right_seek_with_acceleration_and_a_preview_target`; each runs in its own closure.
        (|| {
        for key in ["OkLong", "Menu", "Blue"] {
            let mut x = h(Context::Film);
            x.run(key);
            assert!(x.took(&Effect::OpenOptions), "{key}");
        }
        let mut x = h(Context::Film);
        x.run("Info");
        assert!(!x.took(&Effect::OpenOptions), "the first Info only shows the bar");
        x.run("Info");
        assert!(x.took(&Effect::OpenOptions), "Info again while the bar is up: options (R3, CEC remotes)");
    })();
        (|| {
        let mut x = h(Context::Film);
        x.run("Right Right Right Right Left");
        let seeks: Vec<i64> = x.effects.iter().filter_map(|e| if let Effect::Seek { seconds } = e { Some(*seconds) } else { None }).collect();
        assert_eq!(seeks, vec![10, 30, 60, 300, -10], "10 -> 30 -> 60 -> 300 then a reversal restarts");
        let last_osd = x.effects.iter().rev().find_map(|e| if let Effect::Osd(OsdModel::Seek { position_secs, duration_secs, .. }) = e { Some((*position_secs, *duration_secs)) } else { None }).unwrap();
        assert_eq!(last_osd.1, Some(3600));
    })();
    }

    #[test]
    fn seek_target_is_clamped_to_the_media_and_live_does_not_seek() {
        // Merged from `seek_target_is_clamped_to_the_media` and `live_does_not_seek`; each runs in its own closure.
        (|| {
        let mut s = PlaybackScreen::new(Context::Episode);
        s.set_clock(5, Some(100));
        let e = s.handle(Action::Left, 0);
        assert!(matches!(&e[1], Effect::Osd(OsdModel::Seek { position_secs: 0, .. })));
    })();
        (|| {
        let mut x = h(Context::Live);
        x.run("Left Right SeekBack");
        assert!(only(&x).is_empty());
    })();
    }

    #[test]
    fn typing_a_channel_number_tunes_it_on_ok_and_an_unknown_number_says_so_and_never_tunes() {
        // Merged from `typing_a_channel_number_tunes_it_on_ok` and `an_unknown_number_says_so_and_never_tunes`; each runs in its own closure.
        (|| {
        let mut x = h(Context::Live);
        x.run("Digit1 Digit2 Ok");
        assert!(x.took(&Effect::Tune(12)), "{:?}", x.effects);
        assert!(x.took(&Effect::Osd(OsdModel::ChannelEntry("12".into()))));
    })();
        (|| {
        let mut x = h(Context::Live);
        x.run("Digit9 Digit9 Ok");
        assert!(x.took(&Effect::Osd(OsdModel::Toast("No channel 99".into()))));
        assert!(!x.effects.iter().any(|e| matches!(e, Effect::Tune(_))));
    })();
    }

    #[test]
    fn an_unstreamable_channel_cannot_be_tuned_by_number_and_digits_commit_after_the_pause_and_back_edits_befor() {
        // Merged from `an_unstreamable_channel_cannot_be_tuned_by_number` and `digits_commit_after_the_pause_and_back_edits_before_leaving`; each runs in its own closure.
        (|| {
        let mut c = chans();
        c[0].streamable = false;
        let mut s = PlaybackScreen::new(Context::Live).with_channels(c);
        s.handle(Action::Digit(4), 0);
        assert_eq!(s.handle(Action::Ok, 10), vec![Effect::Osd(OsdModel::Toast("No channel 4".into()))]);
    })();
        (|| {
        let mut s = PlaybackScreen::new(Context::Live).with_channels(chans());
        s.handle(Action::Digit(8), 0);
        assert!(s.captures_back());
        assert!(s.tick(1000).is_empty());
        assert_eq!(s.tick(1600), vec![Effect::Tune(8)]);
        assert!(!s.captures_back());
        s.handle(Action::Digit(1), 2000);
        s.handle(Action::Back, 2100);
        assert!(!s.entering_number(), "Back deleted the digit instead of leaving");
    })();
    }

    #[test]
    fn back_stops_playback_through_the_navigator_and_digi_and_yellow_bookmarks_only_where_it_makes_sense_and_the() {
        // Merged from `back_stops_playback_through_the_navigator_and_digits_are_nothing_on_demand` and `yellow_bookmarks_only_where_it_makes_sense_and_the_legend_matches`; each runs in its own closure.
        (|| {
        let mut x = h(Context::Episode);
        x.run("Digit1 Digit2 Ok");
        assert!(!x.effects.iter().any(|e| matches!(e, Effect::Tune(_))));
        x.run("Back");
        assert!(x.took(&Effect::AskLeave) || x.took(&Effect::Pop), "root playback screen: Back reaches the host");
    })();
        (|| {
        let mut y = h(Context::Feed);
        y.run("Yellow");
        assert!(y.took(&Effect::Custom("bookmark".into())));
        let mut f = h(Context::Film);
        f.run("Yellow");
        assert!(!f.took(&Effect::Custom("bookmark".into())));
        assert_eq!(PlaybackScreen::new(Context::Feed).legend().yellow.as_deref(), Some("Bookmark"));
        assert_eq!(PlaybackScreen::new(Context::Film).legend().yellow, None);
        assert_eq!(PlaybackScreen::new(Context::Live).legend().green.as_deref(), Some("Guide"));
    })();
    }

    #[test]
    fn volume_keys_become_volume_effects_for_the_host_r4_and_explicit_play_and_pause_follow_the_state() {
        // Merged from `volume_keys_become_volume_effects_for_the_host_r4` and `explicit_play_and_pause_follow_the_state`; each runs in its own closure.
        (|| {
        let mut x = h(Context::Film);
        x.run("VolumeUp VolumeDown Mute");
        assert_eq!(only(&x), vec![Effect::VolumeStep(1), Effect::VolumeStep(-1), Effect::VolumeMute]);
    })();
        (|| {
        let mut s = PlaybackScreen::new(Context::Film);
        assert!(!s.handle(Action::Play, 0).contains(&Effect::TogglePause), "already playing");
        assert!(s.handle(Action::Pause, 10).contains(&Effect::TogglePause));
        assert!(!s.is_playing());
        assert!(s.handle(Action::Play, 20).contains(&Effect::TogglePause));
    })();
    }

    /// R3: no key leaves playback without an exit and every action is reachable without colour keys.
    #[test]
    fn r3_nothing_is_unreachable_in_playback() {
        for ctx in [Context::Live, Context::Episode, Context::Bookmark, Context::Feed, Context::Film] {
            let mut x = h(ctx);
            x.run("Menu");
            assert!(x.took(&Effect::OpenOptions), "options reachable: {ctx:?}");
            x.run("Stop");
            assert!(x.took(&Effect::Pop) || x.took(&Effect::AskLeave), "playback can always be left: {ctx:?}");
        }
    }
}
