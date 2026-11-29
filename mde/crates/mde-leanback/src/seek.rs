//! Accelerating seek (Q10, W864a): the step grows as you keep pressing.

/// Step sizes in seconds, by consecutive press count: 10, 30, 60, then 300.
pub const STEPS: [i64; 4] = [10, 30, 60, 300];
/// A pause longer than this resets the acceleration.
pub const RESET_AFTER_MS: u64 = 1500;

#[derive(Debug, Default)]
pub struct SeekAccel {
    count: usize,
    last_ms: Option<u64>,
    total: i64,
}

impl SeekAccel {
    /// A press in `forward` (true) or backward direction. Returns the signed step to apply now.
    /// Reversing direction starts again from the smallest step.
    pub fn press(&mut self, forward: bool, now_ms: u64) -> i64 {
        let stale = self.last_ms.map(|t| now_ms.saturating_sub(t) > RESET_AFTER_MS).unwrap_or(true);
        let reversed = self.total != 0 && (self.total > 0) != forward;
        if stale || reversed {
            self.count = 0;
            self.total = 0;
        }
        let step = STEPS[self.count.min(STEPS.len() - 1)];
        self.count += 1;
        self.last_ms = Some(now_ms);
        let signed = if forward { step } else { -step };
        self.total += signed;
        signed
    }

    /// Net seek applied since the acceleration last reset (for the OSD).
    pub fn total(&self) -> i64 {
        self.total
    }
}

/// Clamp a target position into the media: never before 0, never past the end (live: no end).
pub fn clamp_position(position: i64, duration: Option<i64>) -> i64 {
    let p = position.max(0);
    match duration {
        Some(d) if d > 0 => p.min(d),
        _ => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_escalate_10_30_60_300_and_a_pause_resets_to__and_reversing_direction_restarts_small_and_clamping() {
        // Merged from `steps_escalate_10_30_60_300_and_a_pause_resets_to_ten_seconds` and `reversing_direction_restarts_small_and_clamping`; each runs in its own closure.
        (|| {
        // Merged from `steps_escalate_10_30_60_300` and `a_pause_resets_to_ten_seconds`; each runs in its own closure.
        (|| {
        let mut s = SeekAccel::default();
        let got: Vec<i64> = (0..6).map(|i| s.press(true, i * 200)).collect();
        assert_eq!(got, vec![10, 30, 60, 300, 300, 300]);
        assert_eq!(s.total(), 10 + 30 + 60 + 300 * 3);
    })();
        (|| {
        let mut s = SeekAccel::default();
        s.press(true, 0);
        s.press(true, 200);
        assert_eq!(s.press(true, 200 + RESET_AFTER_MS + 1), 10);
    })();
    })();
        (|| {
        // Merged from `reversing_direction_restarts_small` and `clamping`; each runs in its own closure.
        (|| {
        let mut s = SeekAccel::default();
        s.press(true, 0);
        s.press(true, 100);
        assert_eq!(s.press(false, 200), -10);
    })();
        (|| {
        assert_eq!(clamp_position(-30, Some(600)), 0);
        assert_eq!(clamp_position(900, Some(600)), 600);
        assert_eq!(clamp_position(900, None), 900, "live has no end");
    })();
    })();
    }
}
