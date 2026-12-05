//! The playback bar (EPIC-PLAYBAR): one information bar over the bottom third of the screen for every kind of playback.
//!
//! This is the headless half: what is shown ([`PlayInfo`]), when it is shown ([`BarState`]) and the small calculations behind the
//! text (time left, "ends at", network quality). The window draws it.

use crate::status::CardStatus;

/// The bar closes this long after the last thing that raised it.
pub const HIDE_AFTER_MS: u64 = 5_000;
/// A countdown to the next video starts this many seconds before the end.
pub const COUNTDOWN_SECS: f64 = 10.0;

/// What the picture's network connection is like, from how much is buffered and whether playback has been stalling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetQuality {
    Unknown,
    Good,
    Fair,
    Poor,
}

impl NetQuality {
    /// 0–3 filled bars.
    pub fn bars(self) -> u8 {
        match self {
            NetQuality::Unknown => 0,
            NetQuality::Poor => 1,
            NetQuality::Fair => 2,
            NetQuality::Good => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            NetQuality::Unknown => "Network \u{2014}",
            NetQuality::Good => "Network good",
            NetQuality::Fair => "Network fair",
            NetQuality::Poor => "Network poor",
        }
    }
}

/// `buffered` is the seconds already downloaded ahead of the picture (if known); `buffering` is true while the player is refilling.
pub fn net_quality(buffered: Option<f64>, buffering: bool) -> NetQuality {
    match (buffered, buffering) {
        (_, true) => NetQuality::Poor,
        (None, false) => NetQuality::Unknown,
        (Some(b), _) if b >= 20.0 => NetQuality::Good,
        (Some(b), _) if b >= 6.0 => NetQuality::Fair,
        (Some(_), _) => NetQuality::Poor,
    }
}

/// "42 min left", "1 h 05 min left", "Live", or nothing when the length is not known.
pub fn remaining_text(position: f64, duration: Option<f64>, live: bool) -> String {
    if live {
        return "Live".into();
    }
    let Some(d) = duration.filter(|d| *d > 0.0) else { return String::new() };
    let left = (d - position).max(0.0).round() as u64;
    match left {
        0..=59 => format!("{left} s left"),
        60..=3599 => format!("{} min left", left.div_ceil(60)),
        _ => format!("{} h {:02} min left", left / 3600, left % 3600 / 60),
    }
}

/// The clock time the video ends, "ends 16:42", from the wall clock `now_hm` (seconds since local midnight).
pub fn ends_at_text(now_secs_of_day: u32, position: f64, duration: Option<f64>, live: bool) -> String {
    let Some(d) = duration.filter(|d| *d > 0.0 && !live) else { return String::new() };
    let left = (d - position).max(0.0) as u32;
    let t = (now_secs_of_day + left) % 86_400;
    format!("ends {:02}:{:02}", t / 3600, t % 3600 / 60)
}

/// "12:41" or "1:02:03".
pub fn clock_text(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Behind the live edge: "Live", or "28 s behind live".
pub fn behind_live_text(to_live: Option<f64>) -> String {
    match to_live {
        Some(s) if s >= 5.0 => format!("{} behind live", if s >= 60.0 { format!("{} min", (s / 60.0).round() as u64) } else { format!("{} s", s.round() as u64) }),
        _ => "Live".into(),
    }
}

/// What plays next.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NextUp {
    pub title: String,
    pub art_url: Option<String>,
}

/// Everything the bar shows, gathered by the window each time it draws.
#[derive(Debug, Clone, Default)]
pub struct PlayInfo {
    pub title: String,
    pub subtitle: String,
    pub description: String,
    pub art_url: Option<String>,
    /// "YouTube", "Pluto", "Samsung", "Tubi", "Jellyfin", "Podcast", "Radio"…
    pub source: String,
    /// "12  Channel name" for sources with channels.
    pub channel: String,
    pub status: CardStatus,
    /// "Posted 3 days ago", "S2 E4".
    pub aired: String,
    pub position: f64,
    pub duration: Option<f64>,
    pub live: bool,
    /// A live channel with a programme schedule: `position` / `duration` are into the programme on air, so progress, time left and
    /// the end time show as they do for a recording.
    pub scheduled: bool,
    pub paused: bool,
    pub buffered: Option<f64>,
    pub buffering: bool,
    pub behind_live: Option<f64>,
    pub next: Option<NextUp>,
    /// A commercial is covering a load: the bar says the video is loading.
    pub cover: bool,
    /// A streamed film you also own: what your copy is and how to switch to it.
    pub local_note: Option<String>,
    /// Audio only (radio, music, podcast without picture): no thumbnail fill, the artwork is the picture.
    pub audio_only: bool,
}

impl PlayInfo {
    /// 0.0–1.0 along the video (0 when the length is unknown or live).
    pub fn fraction(&self) -> f32 {
        match self.duration.filter(|d| *d > 0.0) {
            Some(d) if !self.live || self.scheduled => (self.position / d).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        }
    }

    /// The buffered range's end as a fraction of the length.
    pub fn buffered_fraction(&self) -> f32 {
        match (self.duration.filter(|d| *d > 0.0), self.buffered) {
            (Some(d), Some(b)) if !self.live || self.scheduled => ((self.position + b) / d).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        }
    }

    pub fn quality(&self) -> NetQuality {
        net_quality(self.buffered, self.buffering)
    }

    /// Seconds to the end when it is close enough to count down to the next video.
    pub fn countdown(&self) -> Option<u32> {
        let d = self.duration.filter(|d| *d > 0.0)?;
        if (self.live && !self.scheduled) || self.next.is_none() {
            return None;
        }
        let left = d - self.position;
        (left > 0.0 && left <= COUNTDOWN_SECS).then(|| left.ceil() as u32)
    }

    /// The line over the "up next" card.
    pub fn next_line(&self) -> Option<String> {
        let n = self.next.as_ref()?;
        Some(match self.countdown() {
            Some(s) => format!("Up next in {s} s: {}", n.title),
            None => format!("Up next: {}", n.title),
        })
    }

    /// The headline while a commercial covers a load.
    pub fn display_title(&self) -> String {
        if self.cover {
            "Your video is loading".into()
        } else {
            self.title.clone()
        }
    }
}

/// What raised the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Raise {
    /// Info key, any other key, a new video or channel, or between videos.
    Event,
    /// The viewer asked for it explicitly (Info): it also leaves when asked again.
    Toggle,
}

/// When the bar is on screen.
#[derive(Debug, Default)]
pub struct BarState {
    until_ms: u64,
    open: bool,
    /// Keyboard focus is in the control row.
    pub in_controls: bool,
    pub focus: usize,
}

/// The buttons, left to right.
pub const CONTROLS: [&str; 5] = ["Previous", "Rewind", "Play/Pause", "Forward", "Next"];

impl BarState {
    /// Show the bar (or hide it, for a [`Raise::Toggle`] while it is open).
    pub fn raise(&mut self, now_ms: u64, how: Raise) {
        if how == Raise::Toggle && self.open {
            self.hide();
            return;
        }
        self.open = true;
        self.until_ms = now_ms + HIDE_AFTER_MS;
    }

    /// Any key while the bar is open keeps it open another few seconds.
    pub fn touch(&mut self, now_ms: u64) {
        if self.open {
            self.until_ms = now_ms + HIDE_AFTER_MS;
        }
    }

    pub fn hide(&mut self) {
        self.open = false;
        self.in_controls = false;
        self.focus = 2;
    }

    /// True while on screen: until the timeout, and for as long as the video is paused or a commercial is covering a load.
    pub fn visible(&mut self, now_ms: u64, hold: bool) -> bool {
        if self.open && !hold && now_ms >= self.until_ms {
            self.hide();
        }
        self.open
    }

    /// Down moves into the control row; Up leaves it. Returns true when the key was used.
    pub fn vertical(&mut self, down: bool) -> bool {
        if !self.open {
            return false;
        }
        if down && !self.in_controls {
            self.in_controls = true;
            self.focus = 2;
            true
        } else if !down && self.in_controls {
            self.in_controls = false;
            true
        } else {
            false
        }
    }

    /// Left/Right inside the control row.
    pub fn step(&mut self, delta: i32) {
        self.focus = (self.focus as i32 + delta).clamp(0, CONTROLS.len() as i32 - 1) as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_quality_comes_from_the_buffer_and_refilling() {
        assert_eq!(net_quality(Some(40.0), false), NetQuality::Good);
        assert_eq!(net_quality(Some(10.0), false), NetQuality::Fair);
        assert_eq!(net_quality(Some(2.0), false), NetQuality::Poor);
        assert_eq!(net_quality(Some(40.0), true), NetQuality::Poor, "refilling is poor whatever was buffered");
        assert_eq!(net_quality(None, false), NetQuality::Unknown);
        assert_eq!([NetQuality::Unknown, NetQuality::Poor, NetQuality::Fair, NetQuality::Good].map(NetQuality::bars), [0, 1, 2, 3]);
    }

    #[test]
    fn time_left_and_end_time_read_naturally() {
        assert_eq!(remaining_text(0.0, Some(2520.0), false), "42 min left");
        assert_eq!(remaining_text(100.0, Some(3700.0), false), "1 h 00 min left");
        assert_eq!(remaining_text(95.0, Some(100.0), false), "5 s left");
        assert_eq!(remaining_text(0.0, None, false), "");
        assert_eq!(remaining_text(0.0, Some(10.0), true), "Live");
        assert_eq!(ends_at_text(15 * 3600, 0.0, Some(2520.0), false), "ends 15:42");
        assert_eq!(ends_at_text(23 * 3600 + 50 * 60, 0.0, Some(1200.0), false), "ends 00:10", "wraps past midnight");
        assert_eq!(ends_at_text(0, 0.0, Some(10.0), true), "");
        assert_eq!((clock_text(761.0), clock_text(3723.0)), ("12:41".to_string(), "1:02:03".to_string()));
        assert_eq!((behind_live_text(Some(28.0)), behind_live_text(Some(2.0)), behind_live_text(Some(300.0))), ("28 s behind live".to_string(), "Live".to_string(), "5 min behind live".to_string()));
    }

    #[test]
    fn progress_buffered_range_and_the_countdown() {
        let mut i = PlayInfo { position: 50.0, duration: Some(100.0), buffered: Some(20.0), next: Some(NextUp { title: "Next".into(), art_url: None }), ..Default::default() };
        assert_eq!((i.fraction(), i.buffered_fraction()), (0.5, 0.7));
        assert_eq!(i.countdown(), None);
        assert_eq!(i.next_line().as_deref(), Some("Up next: Next"));
        i.position = 93.5;
        assert_eq!(i.countdown(), Some(7));
        assert_eq!(i.next_line().as_deref(), Some("Up next in 7 s: Next"));
        i.next = None;
        assert_eq!(i.countdown(), None, "nothing to count down to");
        let live = PlayInfo { live: true, duration: Some(100.0), position: 99.0, next: Some(NextUp::default()), ..Default::default() };
        assert_eq!((live.fraction(), live.countdown()), (0.0, None));
    }

    #[test]
    fn a_live_channel_with_a_schedule_shows_progress_into_the_programme_but_a_bare_live_stream_does_not() {
        let mut i = PlayInfo { live: true, scheduled: true, position: 600.0, duration: Some(1800.0), ..Default::default() };
        assert!((i.fraction() - 1.0 / 3.0).abs() < 1e-6);
        i.scheduled = false;
        assert_eq!(i.fraction(), 0.0);
    }

    #[test]
    fn a_commercial_cover_says_the_video_is_loading() {
        let i = PlayInfo { title: "Real title".into(), cover: true, ..Default::default() };
        assert_eq!(i.display_title(), "Your video is loading");
        assert_eq!(PlayInfo { title: "Real title".into(), ..Default::default() }.display_title(), "Real title");
    }

    #[test]
    fn the_bar_opens_on_an_event_closes_after_five_seconds_and_stays_while_held() {
        let mut b = BarState::default();
        assert!(!b.visible(0, false));
        b.raise(1_000, Raise::Event);
        assert!(b.visible(5_999, false));
        assert!(!b.visible(6_000, false), "five seconds after the last event");
        b.raise(10_000, Raise::Event);
        assert!(b.visible(60_000, true), "paused: it stays");
        assert!(!b.visible(60_001, false), "and closes once playing again");
    }

    #[test]
    fn a_key_press_keeps_it_open_and_info_toggles_it() {
        let mut b = BarState::default();
        b.touch(0);
        assert!(!b.visible(1, false), "a key does not open a closed bar by itself; the window raises it");
        b.raise(0, Raise::Event);
        b.touch(4_000);
        assert!(b.visible(8_999, false));
        b.raise(9_000, Raise::Toggle);
        assert!(!b.visible(9_001, false), "Info while open closes it");
        b.raise(9_002, Raise::Toggle);
        assert!(b.visible(9_003, false), "and opens it when closed");
    }

    #[test]
    fn down_enters_the_controls_up_leaves_and_left_right_move_within() {
        let mut b = BarState::default();
        assert!(!b.vertical(true), "closed bar: not used");
        b.raise(0, Raise::Event);
        assert!(b.vertical(true) && b.in_controls && b.focus == 2, "starts on Play/Pause");
        b.step(-1);
        b.step(-5);
        assert_eq!(b.focus, 0);
        b.step(9);
        assert_eq!(b.focus, CONTROLS.len() - 1);
        assert!(!b.vertical(true), "already inside");
        assert!(b.vertical(false) && !b.in_controls);
        assert!(!b.vertical(false));
    }
}
