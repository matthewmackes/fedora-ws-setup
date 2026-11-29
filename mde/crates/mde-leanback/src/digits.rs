//! Number-key entry (Q6, W839): type a channel number, commit on OK or after a short pause.

/// How long after the last digit the number commits by itself.
pub const COMMIT_AFTER_MS: u64 = 1500;
const MAX_DIGITS: usize = 4;

#[derive(Debug, Default)]
pub struct DigitEntry {
    buf: String,
    last_ms: u64,
}

impl DigitEntry {
    pub fn is_active(&self) -> bool {
        !self.buf.is_empty()
    }

    /// What to show on screen while typing.
    pub fn text(&self) -> &str {
        &self.buf
    }

    pub fn push(&mut self, digit: u8, now_ms: u64) {
        if self.buf.len() < MAX_DIGITS && digit <= 9 {
            self.buf.push((b'0' + digit) as char);
        }
        self.last_ms = now_ms;
    }

    /// OK pressed: commit now.
    pub fn confirm(&mut self) -> Option<u32> {
        let n = self.buf.parse::<u32>().ok();
        self.buf.clear();
        n
    }

    /// Back pressed while typing: drop the last digit (or return false if nothing to drop).
    pub fn backspace(&mut self) -> bool {
        self.buf.pop().is_some()
    }

    /// Call on a timer. Commits when the pause is long enough.
    pub fn tick(&mut self, now_ms: u64) -> Option<u32> {
        if self.is_active() && now_ms.saturating_sub(self.last_ms) >= COMMIT_AFTER_MS {
            return self.confirm();
        }
        None
    }

    pub fn cancel(&mut self) {
        self.buf.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_12_then_ok_tunes_12_and_a_pause_commits_by__and_each_digit_restarts_the_timer_and_at_most_four_dig() {
        // Merged from `typing_12_then_ok_tunes_12_and_a_pause_commits_by_itself` and `each_digit_restarts_the_timer_and_at_most_four_digits_and_backspace_works`; each runs in its own closure.
        (|| {
        // Merged from `typing_12_then_ok_tunes_12` and `a_pause_commits_by_itself`; each runs in its own closure.
        (|| {
        let mut d = DigitEntry::default();
        d.push(1, 0);
        d.push(2, 300);
        assert_eq!(d.text(), "12");
        assert_eq!(d.confirm(), Some(12));
        assert!(!d.is_active());
    })();
        (|| {
        let mut d = DigitEntry::default();
        d.push(7, 0);
        assert_eq!(d.tick(COMMIT_AFTER_MS - 1), None);
        assert_eq!(d.tick(COMMIT_AFTER_MS), Some(7));
    })();
    })();
        (|| {
        // Merged from `each_digit_restarts_the_timer` and `at_most_four_digits_and_backspace_works`; each runs in its own closure.
        (|| {
        let mut d = DigitEntry::default();
        d.push(1, 0);
        d.push(2, 1400);
        assert_eq!(d.tick(2000), None, "600 ms since the last digit");
        assert_eq!(d.tick(1400 + COMMIT_AFTER_MS), Some(12));
    })();
        (|| {
        let mut d = DigitEntry::default();
        for n in [1, 2, 3, 4, 5] {
            d.push(n, 0);
        }
        assert_eq!(d.text(), "1234");
        assert!(d.backspace());
        assert_eq!(d.text(), "123");
        d.cancel();
        assert!(!d.backspace());
    })();
    })();
    }

    #[test]
    fn leading_zero_is_fine() {
        let mut d = DigitEntry::default();
        d.push(0, 0);
        d.push(5, 10);
        assert_eq!(d.confirm(), Some(5));
    }
}
