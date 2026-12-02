//! The Live TV prebuffer gate (W1163, owner choice in W1106): decode three channels either side of the focused one
//! and hold them paused so a channel change is instant, but ONLY while the box can afford it. The T480 has no
//! H.264 hardware decode (one 1080p stream costs about 77 % CPU), so software decoding never prebuffers; with
//! hardware decode it must also keep the CPU under 60 % and the 99th-percentile frame under 33 ms (R9). Otherwise
//! the guide falls back to fetch-only (fetch the stream's first segments, decode nothing). Hysteresis stops flapping:
//! enabling needs [`ENABLE_AFTER`] good samples in a row, one bad sample turns it off at once, and after that it
//! needs [`REENABLE_AFTER`] good ones. Pure: samples are arguments.

pub const EACH_SIDE: u32 = 3;
pub const ENABLE_AFTER: u32 = 3;
pub const REENABLE_AFTER: u32 = 10;
pub const CPU_LIMIT_PCT: f64 = 60.0;
pub const P99_LIMIT_MS: f64 = 33.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub cpu_pct: f64,
    /// Decoders already running for the viewer (the focused channel and the preview).
    pub decoders_in_use: u32,
    pub hw_decode: bool,
    pub frame_p99_ms: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Decode and hold this many channels on each side.
    Prebuffer { each_side: u32 },
    FetchOnly,
}

impl Sample {
    fn affordable(&self) -> bool {
        self.hw_decode && self.cpu_pct < CPU_LIMIT_PCT && self.frame_p99_ms <= P99_LIMIT_MS && self.decoders_in_use <= 2
    }
}

#[derive(Debug, Default)]
pub struct Gate {
    good_streak: u32,
    on: bool,
    /// Turned off by a bad sample: needs the longer streak to come back.
    was_off_for_load: bool,
}

impl Gate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn decide(&mut self, s: &Sample) -> Decision {
        if s.affordable() {
            self.good_streak += 1;
            let need = if self.was_off_for_load { REENABLE_AFTER } else { ENABLE_AFTER };
            if !self.on && self.good_streak >= need {
                self.on = true;
                self.was_off_for_load = false;
            }
        } else {
            if self.on {
                self.was_off_for_load = true;
            }
            self.on = false;
            self.good_streak = 0;
        }
        if self.on {
            Decision::Prebuffer { each_side: EACH_SIDE }
        } else {
            Decision::FetchOnly
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> Sample {
        Sample { cpu_pct: 30.0, decoders_in_use: 1, hw_decode: true, frame_p99_ms: 20.0 }
    }

    #[test]
    fn software_decoding_never_prebuffers_however_idle_the_cpu() {
        let mut g = Gate::new();
        let sw = Sample { hw_decode: false, cpu_pct: 5.0, ..good() };
        for _ in 0..50 {
            assert_eq!(g.decide(&sw), Decision::FetchOnly);
        }
    }

    #[test]
    fn hardware_decode_with_headroom_turns_on_after_three_good_samples() {
        let mut g = Gate::new();
        assert_eq!(g.decide(&good()), Decision::FetchOnly);
        assert_eq!(g.decide(&good()), Decision::FetchOnly);
        assert_eq!(g.decide(&good()), Decision::Prebuffer { each_side: 3 });
        assert_eq!(g.decide(&good()), Decision::Prebuffer { each_side: 3 });
    }

    #[test]
    fn any_bad_sample_turns_it_off_at_once_and_coming_back_takes_ten_good_ones() {
        let mut g = Gate::new();
        for _ in 0..3 {
            g.decide(&good());
        }
        assert_eq!(g.decide(&Sample { cpu_pct: 75.0, ..good() }), Decision::FetchOnly, "CPU over 60 %");
        for _ in 0..9 {
            assert_eq!(g.decide(&good()), Decision::FetchOnly);
        }
        assert_eq!(g.decide(&good()), Decision::Prebuffer { each_side: 3 }, "the tenth good sample");
    }

    #[test]
    fn each_limit_blocks_on_its_own() {
        for bad in [Sample { cpu_pct: 60.0, ..good() }, Sample { frame_p99_ms: 34.0, ..good() }, Sample { decoders_in_use: 3, ..good() }] {
            let mut g = Gate::new();
            for _ in 0..20 {
                assert_eq!(g.decide(&bad), Decision::FetchOnly, "{bad:?}");
            }
        }
    }

    #[test]
    fn a_streak_broken_before_it_enables_starts_over_without_the_long_penalty() {
        let mut g = Gate::new();
        g.decide(&good());
        g.decide(&good());
        g.decide(&Sample { cpu_pct: 90.0, ..good() });
        assert_eq!(g.decide(&good()), Decision::FetchOnly);
        g.decide(&good());
        assert_eq!(g.decide(&good()), Decision::Prebuffer { each_side: 3 }, "three in a row again, it was never on");
    }
}
