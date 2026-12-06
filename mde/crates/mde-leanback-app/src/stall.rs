//! Stall watchdog for video: when playback that should be moving has stopped advancing, reconnect (with a growing back-off)
//! and deepen the buffer each time, so a flaky connection gets more cushion instead of repeated freezes. Pure: the media layer
//! feeds it the position and acts on what it returns.

/// A position that has not moved for this long, while it should be playing, is a stall.
pub const STALL_AFTER_MS: u64 = 6_000;
/// A stream that has not even started playing gets longer (a slow start is not a stall), but not forever.
pub const NOT_STARTED_AFTER_MS: u64 = 12_000;
/// After this many reconnects with no progress the channel is given up on (a message, then back) rather than left black.
pub const GIVE_UP_AFTER: u32 = 4;
/// Smooth playback for this long forgives earlier stalls.
pub const FORGIVE_AFTER_MS: u64 = 90_000;

#[derive(Debug, Default)]
pub struct StallWatch {
    last_pos: f64,
    last_move_ms: u64,
    last_retry_ms: u64,
    smooth_since_ms: u64,
    pub stalls: u32,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    None,
    /// Reconnect now, with this live buffer target in seconds.
    Reconnect { target_secs: u32 },
    /// Too many reconnects in a row without a moving picture.
    GiveUp,
}

/// How long to wait before the next reconnect after `stalls` of them: 6 s, 12 s, 24 s, then 30 s.
pub fn backoff_ms(stalls: u32) -> u64 {
    (STALL_AFTER_MS << stalls.min(3)).min(30_000)
}

impl StallWatch {
    /// Forget everything (a new title started).
    pub fn reset(&mut self, now_ms: u64) {
        *self = StallWatch { last_move_ms: now_ms, smooth_since_ms: now_ms, last_retry_ms: now_ms, ..Default::default() };
    }

    /// Restart the clocks after a reconnect but keep the count of stalls: the reconnect restarts the stream, and a stream that stalls
    /// again must be waited on longer and eventually given up on, not treated as a fresh title.
    pub fn reset_keeping(&mut self, now_ms: u64, stalls: u32) {
        self.reset(now_ms);
        self.stalls = stalls;
    }

    /// `expected` is whether playback should be moving right now (playing, not paused by the viewer, not already waiting on the
    /// buffer, not at the end). `pos` is the position in seconds.
    pub fn tick(&mut self, now_ms: u64, pos: f64, expected: bool, started: bool) -> Action {
        if !expected || (pos - self.last_pos).abs() > 0.25 {
            self.last_pos = pos;
            self.last_move_ms = now_ms;
            if expected && self.stalls > 0 && now_ms.saturating_sub(self.smooth_since_ms) >= FORGIVE_AFTER_MS {
                self.stalls -= 1;
                self.smooth_since_ms = now_ms;
            }
            return Action::None;
        }
        let patience = if started { STALL_AFTER_MS } else { NOT_STARTED_AFTER_MS };
        if now_ms.saturating_sub(self.last_move_ms) < patience || now_ms.saturating_sub(self.last_retry_ms) < backoff_ms(self.stalls) {
            return Action::None;
        }
        if self.stalls >= GIVE_UP_AFTER {
            return Action::GiveUp;
        }
        self.stalls += 1;
        self.last_retry_ms = now_ms;
        self.smooth_since_ms = now_ms;
        Action::Reconnect { target_secs: nv::plutocache::target_for(self.stalls) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_playback_is_never_a_stall_and_a_paused_one_is_not_either() {
        let mut w = StallWatch::default();
        w.reset(0);
        for i in 1..50 {
            assert_eq!(w.tick(i * 1_000, i as f64, true, true), Action::None);
        }
        assert_eq!(w.tick(100_000, 50.0, false, true), Action::None);
        assert_eq!(w.tick(200_000, 50.0, false, true), Action::None, "paused by the viewer for a long time");
        assert_eq!(w.stalls, 0);
    }

    #[test]
    fn a_frozen_position_reconnects_after_six_seconds_and_each_stall_deepens_the_buffer_and_waits_longer() {
        let mut w = StallWatch::default();
        w.reset(0);
        w.tick(1_000, 10.0, true, true);
        assert_eq!(w.tick(6_000, 10.0, true, true), Action::None, "not yet");
        assert_eq!(w.tick(7_000, 10.0, true, true), Action::Reconnect { target_secs: 45 });
        assert_eq!(w.tick(9_000, 10.0, true, true), Action::None, "the back-off holds it");
        assert_eq!(w.tick(7_000 + 12_000, 10.0, true, true), Action::Reconnect { target_secs: 60 }, "second stall, deeper buffer");
        assert_eq!(w.stalls, 2);
    }

    #[test]
    fn a_reconnect_that_restarts_the_stream_keeps_the_count_so_the_back_off_grows_and_it_is_given_up() {
        let mut w = StallWatch::default();
        w.reset(0);
        w.tick(1_000, 0.0, true, false);
        let mut t = 14_000;
        let mut reconnects = 0;
        // Each reconnect restarts the stream (the media layer re-bases the watchdog), the stream never starts.
        for _ in 0..400 {
            match w.tick(t, 0.0, true, false) {
                Action::Reconnect { .. } => {
                    reconnects += 1;
                    let kept = w.stalls;
                    w.reset_keeping(t, kept);
                }
                Action::GiveUp => break,
                Action::None => {}
            }
            t += 1_000;
        }
        assert_eq!(reconnects, GIVE_UP_AFTER, "four tries, then it gives up instead of reconnecting for ever");
    }

    #[test]
    fn long_smooth_playback_forgives_a_stall() {
        let mut w = StallWatch::default();
        w.reset(0);
        w.tick(1_000, 10.0, true, true);
        assert!(matches!(w.tick(8_000, 10.0, true, true), Action::Reconnect { .. }));
        let mut t = 8_000;
        let mut pos = 10.0;
        while t < 8_000 + FORGIVE_AFTER_MS + 2_000 {
            t += 1_000;
            pos += 1.0;
            w.tick(t, pos, true, true);
        }
        assert_eq!(w.stalls, 0);
    }

    #[test]
    fn a_stream_that_never_starts_gets_longer_then_reconnects_and_after_four_tries_is_given_up() {
        let mut w = StallWatch::default();
        w.reset(0);
        w.tick(1_000, 0.0, true, false);
        assert_eq!(w.tick(8_000, 0.0, true, false), Action::None, "7 s of nothing is still a slow start");
        assert!(matches!(w.tick(14_000, 0.0, true, false), Action::Reconnect { .. }));
        let mut t = 14_000;
        for _ in 0..3 {
            t += 40_000;
            assert!(matches!(w.tick(t, 0.0, true, false), Action::Reconnect { .. }), "retry at {t}");
        }
        t += 40_000;
        assert_eq!(w.tick(t, 0.0, true, false), Action::GiveUp, "four reconnects with nothing to show");
    }

    #[test]
    fn the_back_off_grows_and_is_capped() {
        assert_eq!((backoff_ms(0), backoff_ms(1), backoff_ms(2), backoff_ms(3), backoff_ms(9)), (6_000, 12_000, 24_000, 30_000, 30_000));
    }
}
