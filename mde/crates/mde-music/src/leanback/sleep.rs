//! Sleep (W1071): the remote's sleep button, or the sleep timer, fades the music out and pauses it, then puts the volume back
//! so it plays at the same level next time. The fade is a straight line to silence.

/// How long the fade takes.
pub const FADE_MS: u64 = 8000;
/// How often the volume is stepped during the fade.
pub const STEP_MS: u64 = 200;

/// The volume at `elapsed_ms` into a fade from `start` over `total_ms` (never negative, never above `start`).
pub fn gain_at(start: f64, elapsed_ms: u64, total_ms: u64) -> f64 {
    if total_ms == 0 || elapsed_ms >= total_ms {
        return 0.0;
    }
    (start * (1.0 - elapsed_ms as f64 / total_ms as f64)).clamp(0.0, start.max(0.0))
}

/// The sleep timer choices in minutes, in menu order; 0 is off.
pub const TIMER_CHOICES: [u32; 4] = [0, 15, 30, 60];

pub fn next_timer(current: u32) -> u32 {
    let i = TIMER_CHOICES.iter().position(|m| *m == current).unwrap_or(0);
    TIMER_CHOICES[(i + 1) % TIMER_CHOICES.len()]
}

pub fn timer_label(minutes: u32) -> String {
    if minutes == 0 { "off".into() } else { format!("{minutes} minutes") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fade_is_a_straight_line_from_the_start_volume_to_silence_and_never_overshoots() {
        assert_eq!(gain_at(0.8, 0, FADE_MS), 0.8);
        assert!((gain_at(0.8, FADE_MS / 2, FADE_MS) - 0.4).abs() < 1e-9);
        assert_eq!(gain_at(0.8, FADE_MS, FADE_MS), 0.0);
        assert_eq!(gain_at(0.8, FADE_MS * 3, FADE_MS), 0.0);
        assert_eq!(gain_at(0.5, 100, 0), 0.0);
        assert_eq!(gain_at(-1.0, 10, 100), 0.0, "a bad start volume is harmless");
        let mut last = 1.0;
        for i in 0..=(FADE_MS / STEP_MS) {
            let g = gain_at(1.0, i * STEP_MS, FADE_MS);
            assert!(g <= last + 1e-12, "never rises");
            last = g;
        }
    }

    #[test]
    fn the_timer_cycles_off_15_30_60_and_back_and_says_so_plainly() {
        let mut m = 0;
        let seen: Vec<String> = (0..4).map(|_| { m = next_timer(m); timer_label(m) }).collect();
        assert_eq!(seen, ["15 minutes", "30 minutes", "60 minutes", "off"]);
        assert_eq!(next_timer(7), 15);
    }
}
