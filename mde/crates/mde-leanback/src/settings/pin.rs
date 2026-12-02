//! The admin PIN gate (W1148, Q30): entering Settings, turning on remote access and destructive actions ask for
//! it. The PIN is 4 to 8 digits, stored only as a salted SHA-256 (never the digits), five wrong tries lock the gate
//! for 30 seconds, and a correct PIN keeps Settings open for 5 minutes of use. Pure: time and the salt are
//! arguments, so it is tested without a clock or randomness.

use sha2::{Digest, Sha256};

pub const MIN_DIGITS: usize = 4;
pub const MAX_DIGITS: usize = 8;
pub const MAX_FAILURES: u32 = 5;
pub const LOCKOUT_MS: u64 = 30_000;
pub const UNLOCK_MS: u64 = 5 * 60_000;

/// What is saved: a salt and the hash of salt + PIN, both hex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub salt: String,
    pub hash: String,
}

fn digest(salt: &str, pin: &str) -> String {
    let mut h = Sha256::new();
    h.update(salt.as_bytes());
    h.update([0u8]);
    h.update(pin.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A valid PIN is 4-8 ASCII digits.
pub fn is_valid_pin(pin: &str) -> bool {
    (MIN_DIGITS..=MAX_DIGITS).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verify {
    Ok,
    Wrong { tries_left: u32 },
    /// Too many wrong tries: wait this many milliseconds.
    LockedOut { wait_ms: u64 },
}

#[derive(Debug, Clone)]
pub struct PinGate {
    stored: Option<Stored>,
    failures: u32,
    locked_until_ms: u64,
    unlocked_until_ms: u64,
}

impl PinGate {
    pub fn new(stored: Option<Stored>) -> Self {
        Self { stored, failures: 0, locked_until_ms: 0, unlocked_until_ms: 0 }
    }

    pub fn has_pin(&self) -> bool {
        self.stored.is_some()
    }

    pub fn stored(&self) -> Option<&Stored> {
        self.stored.as_ref()
    }

    /// Set or change the PIN (the caller has already checked the old one). False when `pin` is not valid.
    pub fn set_pin(&mut self, pin: &str, salt: &str) -> bool {
        if !is_valid_pin(pin) {
            return false;
        }
        self.stored = Some(Stored { salt: salt.to_string(), hash: digest(salt, pin) });
        self.failures = 0;
        self.locked_until_ms = 0;
        self.unlocked_until_ms = 0;
        true
    }

    /// Remove the PIN (factory reset).
    pub fn clear(&mut self) {
        *self = Self::new(None);
    }

    /// Open when no PIN is set, or a correct PIN was entered less than 5 minutes ago.
    pub fn is_unlocked(&self, now_ms: u64) -> bool {
        self.stored.is_none() || now_ms < self.unlocked_until_ms
    }

    pub fn lock(&mut self) {
        self.unlocked_until_ms = 0;
    }

    /// Keep an open gate open while the viewer is active in Settings.
    pub fn touch(&mut self, now_ms: u64) {
        if self.stored.is_some() && now_ms < self.unlocked_until_ms {
            self.unlocked_until_ms = now_ms + UNLOCK_MS;
        }
    }

    pub fn verify(&mut self, attempt: &str, now_ms: u64) -> Verify {
        let Some(s) = &self.stored else { return Verify::Ok };
        if now_ms < self.locked_until_ms {
            return Verify::LockedOut { wait_ms: self.locked_until_ms - now_ms };
        }
        if digest(&s.salt, attempt) == s.hash {
            self.failures = 0;
            self.unlocked_until_ms = now_ms + UNLOCK_MS;
            return Verify::Ok;
        }
        self.failures += 1;
        if self.failures >= MAX_FAILURES {
            self.failures = 0;
            self.locked_until_ms = now_ms + LOCKOUT_MS;
            return Verify::LockedOut { wait_ms: LOCKOUT_MS };
        }
        Verify::Wrong { tries_left: MAX_FAILURES - self.failures }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate() -> PinGate {
        let mut g = PinGate::new(None);
        assert!(g.set_pin("1234", "salt1"));
        g
    }

    #[test]
    fn pins_are_four_to_eight_digits() {
        for ok in ["1234", "00000000", "9876543"] {
            assert!(is_valid_pin(ok), "{ok}");
        }
        for bad in ["", "123", "123456789", "12a4", "12 4", "١٢٣٤"] {
            assert!(!is_valid_pin(bad), "{bad}");
        }
        let mut g = PinGate::new(None);
        assert!(!g.set_pin("12", "s") && !g.has_pin());
    }

    #[test]
    fn no_pin_means_always_open_and_verify_passes() {
        let mut g = PinGate::new(None);
        assert!(g.is_unlocked(0) && !g.has_pin());
        assert_eq!(g.verify("anything", 0), Verify::Ok);
    }

    #[test]
    fn the_digits_are_never_stored_and_the_salt_matters() {
        let g = gate();
        let s = g.stored().unwrap();
        assert!(!s.hash.contains("1234") && s.hash.len() == 64);
        let mut other = PinGate::new(None);
        other.set_pin("1234", "salt2");
        assert_ne!(other.stored().unwrap().hash, s.hash, "same PIN, different salt, different hash");
    }

    #[test]
    fn a_correct_pin_opens_settings_for_five_minutes_and_activity_extends_it() {
        let mut g = gate();
        assert!(!g.is_unlocked(0), "a set PIN starts locked");
        assert_eq!(g.verify("1234", 1000), Verify::Ok);
        assert!(g.is_unlocked(1000 + UNLOCK_MS - 1));
        assert!(!g.is_unlocked(1000 + UNLOCK_MS));
        g.touch(1000 + UNLOCK_MS - 10);
        assert!(g.is_unlocked(1000 + UNLOCK_MS + 60_000), "activity slid the window");
        g.lock();
        assert!(!g.is_unlocked(1000 + UNLOCK_MS));
        g.touch(5);
        assert!(!g.is_unlocked(6), "touch never opens a locked gate");
    }

    #[test]
    fn wrong_tries_count_down_then_lock_out_and_a_good_pin_resets_the_count() {
        let mut g = gate();
        assert_eq!(g.verify("0000", 0), Verify::Wrong { tries_left: 4 });
        assert_eq!(g.verify("0000", 1), Verify::Wrong { tries_left: 3 });
        assert_eq!(g.verify("1234", 2), Verify::Ok);
        assert_eq!(g.verify("0000", 3), Verify::Wrong { tries_left: 4 }, "the good PIN reset the count");
        for t in 4..7 {
            g.verify("0000", t);
        }
        assert_eq!(g.verify("0000", 10), Verify::LockedOut { wait_ms: LOCKOUT_MS });
        assert_eq!(g.verify("1234", 10_000), Verify::LockedOut { wait_ms: LOCKOUT_MS - 9_990 }, "even the right PIN waits");
        assert_eq!(g.verify("1234", 10 + LOCKOUT_MS), Verify::Ok);
    }

    #[test]
    fn changing_or_clearing_the_pin_resets_everything() {
        let mut g = gate();
        g.verify("1234", 0);
        assert!(g.is_unlocked(1));
        assert!(g.set_pin("5678", "salt3"));
        assert!(!g.is_unlocked(1), "a new PIN starts locked");
        assert_eq!(g.verify("1234", 2), Verify::Wrong { tries_left: 4 });
        g.clear();
        assert!(!g.has_pin() && g.is_unlocked(3));
    }
}
