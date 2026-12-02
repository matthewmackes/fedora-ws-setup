//! When downloads may run (W1185). Downloads never compete with playback or the viewer: they pause while
//! anything plays, run inside the overnight window (default 01:00-06:00), and also whenever the box has been idle
//! for 10 minutes. An optional bandwidth cap throttles them. `next_window_in_minutes` tells the box when to
//! wake itself (rtcwake) if it sleeps. Pure: the clock is an argument (minutes since local midnight).

pub const IDLE_MS: u64 = 10 * 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub start_min: u32,
    pub end_min: u32,
}

impl Default for Window {
    fn default() -> Self {
        Window { start_min: 60, end_min: 360 }
    }
}

impl Window {
    /// True inside the window; a window that crosses midnight (22:00-02:00) works too. Start == end is never.
    pub fn contains(&self, minute: u32) -> bool {
        let m = minute % 1440;
        if self.start_min == self.end_min {
            false
        } else if self.start_min < self.end_min {
            (self.start_min..self.end_min).contains(&m)
        } else {
            m >= self.start_min || m < self.end_min
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    /// Minutes since local midnight.
    pub minute: u32,
    pub playing: bool,
    pub idle_ms: u64,
}

pub fn may_download(window: &Window, s: &State) -> bool {
    !s.playing && (window.contains(s.minute) || s.idle_ms >= IDLE_MS)
}

/// How long to sleep after moving `bytes` in `elapsed_ms` so the average stays at or under `cap_bytes_per_s`
/// (0 = no cap). Never negative.
pub fn throttle_sleep_ms(bytes: u64, elapsed_ms: u64, cap_bytes_per_s: u64) -> u64 {
    if cap_bytes_per_s == 0 {
        return 0;
    }
    let needed_ms = bytes.saturating_mul(1000) / cap_bytes_per_s;
    needed_ms.saturating_sub(elapsed_ms)
}

/// Minutes until the window next opens (0 when it is open now), for scheduling a wake-up.
pub fn next_window_in_minutes(window: &Window, minute: u32) -> u32 {
    let m = minute % 1440;
    if window.contains(m) || window.start_min == window.end_min {
        return 0;
    }
    (window.start_min + 1440 - m) % 1440
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(minute: u32, playing: bool, idle_ms: u64) -> State {
        State { minute, playing, idle_ms }
    }

    #[test]
    fn the_default_window_is_one_to_six_am() {
        let w = Window::default();
        assert!(!w.contains(59) && w.contains(60) && w.contains(359) && !w.contains(360));
    }

    #[test]
    fn a_window_across_midnight_and_an_empty_one() {
        let w = Window { start_min: 22 * 60, end_min: 2 * 60 };
        assert!(w.contains(23 * 60) && w.contains(30) && !w.contains(3 * 60) && !w.contains(12 * 60));
        assert!(!Window { start_min: 100, end_min: 100 }.contains(100));
    }

    #[test]
    fn nothing_downloads_while_something_plays_even_overnight() {
        let w = Window::default();
        assert!(!may_download(&w, &st(120, true, 0)));
        assert!(!may_download(&w, &st(12 * 60, true, IDLE_MS * 9)));
    }

    #[test]
    fn it_runs_overnight_or_after_ten_idle_minutes() {
        let w = Window::default();
        assert!(may_download(&w, &st(120, false, 0)), "inside the window");
        assert!(!may_download(&w, &st(12 * 60, false, IDLE_MS - 1)), "daytime and recently used");
        assert!(may_download(&w, &st(12 * 60, false, IDLE_MS)), "daytime but idle for 10 min");
    }

    #[test]
    fn the_bandwidth_cap_sleeps_just_enough() {
        // 10 MB moved in 1 s against a 5 MB/s cap: it should have taken 2 s, so sleep 1 s more.
        assert_eq!(throttle_sleep_ms(10_000_000, 1000, 5_000_000), 1000);
        assert_eq!(throttle_sleep_ms(10_000_000, 3000, 5_000_000), 0, "already slower than the cap");
        assert_eq!(throttle_sleep_ms(10_000_000, 1, 0), 0, "no cap");
    }

    #[test]
    fn the_wake_time_counts_down_to_the_next_opening() {
        let w = Window::default();
        assert_eq!(next_window_in_minutes(&w, 120), 0, "open now");
        assert_eq!(next_window_in_minutes(&w, 23 * 60), 2 * 60, "23:00 -> 01:00");
        assert_eq!(next_window_in_minutes(&w, 12 * 60), 13 * 60, "noon -> 01:00");
        assert_eq!(next_window_in_minutes(&w, 360), 19 * 60, "just closed at 06:00");
    }
}
