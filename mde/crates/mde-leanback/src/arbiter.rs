//! Who gets the speakers (W1131). In one window Video and Music can both be started, so something has to
//! decide what happens to the other one. The rules, in the order a viewer expects them:
//!
//! * Starting Video while Music plays **pauses** Music, and Music **resumes** when Video stops (not when it is
//!   only paused). The viewer never has to go and press play on the music again.
//! * Starting Music while Video plays pauses Video and does not resume it: the viewer chose the music.
//! * An alert (the Chyron alert pipeline) **ducks everything** by [`ALERT_DUCK_DB`] while it is active, then
//!   brings it back.
//! * One MPRIS identity, "MDE Leanback", belongs to whichever player is playing, else the one used last.
//!
//! Pure: it only turns "this happened" into "do these" ([`Cmd`]); the host carries the commands out.

pub const ALERT_DUCK_DB: f32 = -12.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Player {
    Music,
    Video,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cmd {
    Pause(Player),
    Resume(Player),
    /// Lower everything by this many dB (negative).
    Duck { db: f32 },
    Unduck,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arbiter {
    music: Mode,
    video: Mode,
    /// Music was playing when Video started, so it comes back when Video stops.
    resume_music: bool,
    ducked: bool,
    last: Option<Player>,
}

impl Default for Arbiter {
    fn default() -> Self {
        Self { music: Mode::Stopped, video: Mode::Stopped, resume_music: false, ducked: false, last: None }
    }
}

impl Arbiter {
    pub fn new() -> Self {
        Self::default()
    }

    fn mode(&self, p: Player) -> Mode {
        match p {
            Player::Music => self.music,
            Player::Video => self.video,
        }
    }

    fn set(&mut self, p: Player, m: Mode) {
        match p {
            Player::Music => self.music = m,
            Player::Video => self.video = m,
        }
    }

    fn other(p: Player) -> Player {
        match p {
            Player::Music => Player::Video,
            Player::Video => Player::Music,
        }
    }

    /// `p` began or resumed playing.
    pub fn started(&mut self, p: Player) -> Vec<Cmd> {
        let mut out = Vec::new();
        let o = Self::other(p);
        if self.mode(o) == Mode::Playing {
            out.push(Cmd::Pause(o));
            self.set(o, Mode::Paused);
            // Only Video taking over from Music brings the music back afterwards.
            self.resume_music = p == Player::Video && o == Player::Music;
        } else if p == Player::Music {
            // The viewer chose music while video was idle or paused: nothing to resume later.
            self.resume_music = false;
        }
        self.set(p, Mode::Playing);
        self.last = Some(p);
        out
    }

    /// The viewer paused `p` (it keeps its place).
    pub fn paused(&mut self, p: Player) {
        if self.mode(p) == Mode::Playing {
            self.set(p, Mode::Paused);
        }
    }

    /// `p` ended or was stopped. Video stopping gives the speakers back to the music it paused.
    pub fn stopped(&mut self, p: Player) -> Vec<Cmd> {
        self.set(p, Mode::Stopped);
        let mut out = Vec::new();
        if p == Player::Video && self.resume_music {
            self.resume_music = false;
            if self.music == Mode::Paused {
                out.push(Cmd::Resume(Player::Music));
                self.music = Mode::Playing;
                self.last = Some(Player::Music);
            }
        }
        out
    }

    pub fn alert_started(&mut self) -> Vec<Cmd> {
        if self.ducked {
            return Vec::new();
        }
        self.ducked = true;
        vec![Cmd::Duck { db: ALERT_DUCK_DB }]
    }

    pub fn alert_ended(&mut self) -> Vec<Cmd> {
        if !self.ducked {
            return Vec::new();
        }
        self.ducked = false;
        vec![Cmd::Unduck]
    }

    pub fn is_ducked(&self) -> bool {
        self.ducked
    }

    /// The player the single MPRIS identity ("MDE Leanback") should speak for: whatever is playing, else the
    /// player used last that still has something loaded, else any player holding a paused item, else none.
    pub fn mpris_player(&self) -> Option<Player> {
        [Player::Video, Player::Music]
            .into_iter()
            .find(|p| self.mode(*p) == Mode::Playing)
            .or_else(|| self.last.filter(|p| self.mode(*p) != Mode::Stopped))
            // The last one used is gone (stopped): a player still holding a paused item takes over.
            .or_else(|| [Player::Video, Player::Music].into_iter().find(|p| self.mode(*p) == Mode::Paused))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Cmd::*;
    use Player::*;

    #[test]
    fn video_pauses_music_and_music_comes_back_when_video_stops() {
        let mut a = Arbiter::new();
        assert!(a.started(Music).is_empty());
        assert_eq!(a.started(Video), [Pause(Music)]);
        assert_eq!(a.stopped(Video), [Resume(Music)]);
        assert_eq!(a.mpris_player(), Some(Music));
    }

    #[test]
    fn pausing_the_video_does_not_bring_the_music_back_but_stopping_it_does() {
        let mut a = Arbiter::new();
        a.started(Music);
        a.started(Video);
        a.paused(Video);
        assert_eq!(a.mpris_player(), Some(Video), "the paused video is still the last one used");
        assert_eq!(a.stopped(Video), [Resume(Music)]);
    }

    #[test]
    fn music_started_over_video_pauses_it_and_it_stays_paused() {
        let mut a = Arbiter::new();
        a.started(Video);
        assert_eq!(a.started(Music), [Pause(Video)]);
        assert_eq!(a.stopped(Music), vec![], "no automatic resume of the video");
        assert_eq!(a.mpris_player(), Some(Video), "the paused video is what is left loaded");
    }

    #[test]
    fn music_chosen_while_video_is_only_paused_is_not_interrupted_later() {
        let mut a = Arbiter::new();
        a.started(Music);
        a.started(Video); // music paused, will resume
        a.paused(Video);
        assert!(a.started(Music).is_empty(), "video was paused, nothing to pause");
        assert_eq!(a.stopped(Video), vec![], "the viewer picked music: do not resume anything again");
    }

    #[test]
    fn nothing_resumes_if_the_music_was_not_playing_to_begin_with() {
        let mut a = Arbiter::new();
        assert!(a.started(Video).is_empty());
        assert_eq!(a.stopped(Video), vec![]);
        assert_eq!(a.mpris_player(), None);
    }

    #[test]
    fn music_stopped_by_the_viewer_while_video_plays_is_not_resumed() {
        let mut a = Arbiter::new();
        a.started(Music);
        a.started(Video);
        a.stopped(Music);
        assert_eq!(a.stopped(Video), vec![], "music was stopped, not just paused");
    }

    #[test]
    fn an_alert_ducks_everything_once_and_unducks_once() {
        let mut a = Arbiter::new();
        assert_eq!(a.alert_started(), [Duck { db: -12.0 }]);
        assert!(a.is_ducked());
        assert!(a.alert_started().is_empty(), "a second alert while ducked changes nothing");
        assert_eq!(a.alert_ended(), [Unduck]);
        assert!(a.alert_ended().is_empty());
        assert!(!a.is_ducked());
    }

    #[test]
    fn mpris_follows_what_is_playing_then_what_was_used_last() {
        let mut a = Arbiter::new();
        assert_eq!(a.mpris_player(), None);
        a.started(Music);
        assert_eq!(a.mpris_player(), Some(Music));
        a.started(Video);
        assert_eq!(a.mpris_player(), Some(Video));
        a.paused(Video);
        assert_eq!(a.mpris_player(), Some(Video));
        a.stopped(Video);
        a.stopped(Music);
        assert_eq!(a.mpris_player(), None, "both stopped: no player to speak for");
    }
}
