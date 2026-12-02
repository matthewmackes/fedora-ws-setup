//! Suspend/wake correctness (W1195). The host's timer ticks about twice a second off a clock that keeps counting (or
//! stops) across suspend depending on the clock; a long gap between ticks means the box slept (or the process was
//! frozen), and the things that can have changed meanwhile must be looked at again: the output (the TV may have been
//! switched), CEC, the servers' sessions and any pipeline that was playing (a decoder does not survive a suspend).
//!
//! Pure: the detector is fed the clock, the plan is a list of named steps the host carries out in order.

/// A gap this long between ticks is a wake, not a slow frame.
pub const WAKE_GAP_MS: u64 = 10_000;

#[derive(Debug, Default)]
pub struct WakeDetector {
    last_ms: Option<u64>,
}

impl WakeDetector {
    /// Feed every tick. Returns how long the box was away when this tick follows a wake, else `None`. A clock that goes
    /// backwards (adjusted by NTP after wake) is not a wake.
    pub fn tick(&mut self, now_ms: u64) -> Option<u64> {
        let gap = match self.last_ms {
            Some(prev) if now_ms > prev => Some(now_ms - prev),
            _ => None,
        };
        self.last_ms = Some(now_ms);
        gap.filter(|g| *g >= WAKE_GAP_MS)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Drop any playing pipeline: decoders and sockets do not survive suspend. Playback restarts from the saved position.
    StopStalePlayback,
    /// Read the connected outputs and their modes again (the TV may have been replaced or switched off meanwhile).
    ReprobeOutputs,
    /// Say hello to the TV over CEC again and take the active source.
    AnnounceCec,
    /// Quietly reconnect the servers (no toast unless it fails).
    ReconnectServers,
    /// Re-read the facts Settings shows (network, time) and redraw.
    RefreshFacts,
}

/// What to do after `away_ms` of absence. Short naps (< 1 minute: a screen blank, a frozen frame) only refresh what is
/// on screen; a real sleep re-checks the outside world; and playback is always dropped because a decoder cannot be trusted.
pub fn plan(away_ms: u64, was_playing: bool) -> Vec<Step> {
    let mut steps = Vec::new();
    if was_playing {
        steps.push(Step::StopStalePlayback);
    }
    if away_ms >= 60_000 {
        steps.extend([Step::ReprobeOutputs, Step::AnnounceCec, Step::ReconnectServers]);
    }
    steps.push(Step::RefreshFacts);
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_gap_is_a_wake_and_normal_ticks_a_backwards_clock_and_the_first_tick_are_not() {
        let mut d = WakeDetector::default();
        assert_eq!(d.tick(1_000), None, "the first tick has nothing to compare with");
        assert_eq!(d.tick(1_500), None);
        assert_eq!(d.tick(11_499), None, "just under the limit is a slow frame");
        assert_eq!(d.tick(21_499), Some(10_000), "exactly the limit");
        assert_eq!(d.tick(21_999), None, "only the tick after the gap reports it");
        assert_eq!(d.tick(500), None, "the clock went backwards (NTP step after wake): not a wake");
        assert_eq!(d.tick(1_000), None, "and the detector carries on from the new time");
        assert_eq!(d.tick(3_600_000), Some(3_599_000), "an hour asleep");
    }

    #[test]
    fn playback_is_always_dropped_after_a_wake_and_the_outside_world_is_rechecked_only_after_a_real_sleep() {
        assert_eq!(plan(12_000, true), [Step::StopStalePlayback, Step::RefreshFacts]);
        assert_eq!(plan(12_000, false), [Step::RefreshFacts], "a short nap with nothing playing just redraws");
        assert_eq!(plan(60_000, false), [Step::ReprobeOutputs, Step::AnnounceCec, Step::ReconnectServers, Step::RefreshFacts]);
        let long = plan(8 * 3_600_000, true);
        assert_eq!(long.first(), Some(&Step::StopStalePlayback), "stop playback before touching anything else");
        assert_eq!(long.last(), Some(&Step::RefreshFacts));
        assert_eq!(long.len(), 5);
    }
}
