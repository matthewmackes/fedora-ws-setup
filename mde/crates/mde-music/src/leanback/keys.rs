//! Key handling every Music screen shares: transport and volume keys, and item-N jumps (Q6).

use ::leanback::digits::{DigitEntry, COMMIT_AFTER_MS};
use ::leanback::{Action, Effect};

/// Transport, volume and search keys that mean the same on every Music screen. Channel Up/Down and
/// Next/Previous skip tracks (Q31). The host ignores a skip when nothing is playing.
pub fn global(action: Action) -> Option<Effect> {
    Some(match action {
        // Next/Previous skip tracks. Channel Up/Down change channel (the next/previous YouTube Music channel, or, anywhere else,
        // they skip like Next/Previous, so radio stations step station to station).
        Action::Next => Effect::Step(1),
        Action::Previous => Effect::Step(-1),
        Action::ChannelUp => Effect::Custom("channel:1".into()),
        Action::ChannelDown => Effect::Custom("channel:-1".into()),
        Action::VolumeUp => Effect::VolumeStep(1),
        Action::VolumeDown => Effect::VolumeStep(-1),
        Action::Mute => Effect::VolumeMute,
        Action::PlayPause => Effect::TogglePause,
        Action::Play => Effect::Custom("play".into()),
        Action::Pause => Effect::Custom("pause".into()),
        Action::Search => Effect::OpenSearch,
        Action::Sleep => Effect::Custom("sleep".into()),
        _ => return None,
    })
}

/// What a digit press did.
#[derive(Debug, Clone, PartialEq)]
pub enum Jump {
    /// Focus this 0-based item.
    To(usize),
    /// There is no such item; the text is what was typed.
    Missing(String),
}

/// Item-N jump with multi-digit numbers: a digit pressed within 1.5 s of the last extends the
/// number ("1","2" = item 12); otherwise it starts a new one. Each press moves at once, so a short
/// list never waits on a timer. `0` alone means item 10, as in the toolkit's `GridScreen`.
#[derive(Debug, Default)]
pub struct NumberJump {
    entry: DigitEntry,
    last_ms: Option<u64>,
}

impl NumberJump {
    pub fn press(&mut self, digit: u8, len: usize, now_ms: u64) -> (Jump, String) {
        if self.last_ms.map(|t| now_ms.saturating_sub(t) >= COMMIT_AFTER_MS).unwrap_or(false) {
            self.entry.cancel();
        }
        self.last_ms = Some(now_ms);
        if self.entry.text().is_empty() && digit == 0 {
            self.entry.cancel();
            return Self::resolve(10, "10".into(), len);
        }
        self.entry.push(digit, now_ms);
        let mut n: usize = self.entry.text().parse().unwrap_or(0);
        if (n == 0 || n > len) && self.entry.text().len() > 1 {
            // Extending made a number that does not exist: start over with this digit.
            self.entry.cancel();
            self.entry.push(digit, now_ms);
            n = digit as usize;
        }
        let text = self.entry.text().to_string();
        Self::resolve(n, text, len)
    }

    fn resolve(n: usize, text: String, len: usize) -> (Jump, String) {
        if n >= 1 && n <= len {
            (Jump::To(n - 1), text)
        } else {
            (Jump::Missing(text.clone()), text)
        }
    }

    pub fn clear(&mut self) {
        self.entry.cancel();
        self.last_ms = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_keys_and_single_digit_jumps_at_once_and_zer_and_two_digits_within_the_window_make_one_number_and_a() {
        // Merged from `global_keys_and_single_digit_jumps_at_once_and_zero_is_ten` and `two_digits_within_the_window_make_one_number_and_a_pause_starts_a_new_number`; each runs in its own closure.
        (|| {
        // Merged from `global_keys` and `single_digit_jumps_at_once_and_zero_is_ten`; each runs in its own closure.
        (|| {
        assert_eq!(global(Action::ChannelUp), Some(Effect::Custom("channel:1".into())));
        assert_eq!(global(Action::ChannelDown), Some(Effect::Custom("channel:-1".into())));
        assert_eq!((global(Action::Next), global(Action::Previous)), (Some(Effect::Step(1)), Some(Effect::Step(-1))), "Next/Previous still skip tracks");
        assert_eq!(global(Action::VolumeUp), Some(Effect::VolumeStep(1)));
        assert_eq!(global(Action::Left), None);
    })();
        (|| {
        let mut j = NumberJump::default();
        assert_eq!(j.press(5, 20, 0).0, Jump::To(4));
        assert_eq!(j.press(0, 20, 5_000).0, Jump::To(9));
    })();
    })();
        (|| {
        // Merged from `two_digits_within_the_window_make_one_number` and `a_pause_starts_a_new_number`; each runs in its own closure.
        (|| {
        let mut j = NumberJump::default();
        assert_eq!(j.press(1, 30, 0).0, Jump::To(0));
        assert_eq!(j.press(2, 30, 400).0, Jump::To(11));
    })();
        (|| {
        let mut j = NumberJump::default();
        j.press(1, 30, 0);
        assert_eq!(j.press(2, 30, 2_000).0, Jump::To(1));
    })();
    })();
    }

    #[test]
    fn a_number_past_the_end_restarts_with_the_last_digit_and_missing_items_are_reported() {
        // Merged from `a_number_past_the_end_restarts_with_the_last_digit` and `missing_items_are_reported`; each runs in its own closure.
        (|| {
        let mut j = NumberJump::default();
        j.press(1, 15, 0);
        assert_eq!(j.press(9, 15, 100).0, Jump::To(8), "19 does not exist, so 9");
    })();
        (|| {
        let mut j = NumberJump::default();
        let (r, text) = j.press(7, 3, 0);
        assert_eq!(r, Jump::Missing("7".into()));
        assert_eq!(text, "7");
        assert_eq!(NumberJump::default().press(3, 0, 0).0, Jump::Missing("3".into()), "empty list");
    })();
    }
}
