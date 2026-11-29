//! W836: key-hint toasts. The first few times a video starts in Lean Back, a toast says which keys do what, in the
//! words of the remote ("Ch +/-", "OK"), then it stops so it never nags.

/// How many playbacks get a hint.
pub const HINT_PLAYBACKS: u32 = 3;

/// The hint for a playback, or None once `seen` playbacks have had one.
pub fn playback_hint(live: bool, seen: u32) -> Option<&'static str> {
    if seen >= HINT_PLAYBACKS {
        return None;
    }
    Some(if live { "Ch + / Ch -: change channel   ·   OK: pause   ·   Info: options" } else { "Left / Right: skip   ·   OK: pause   ·   Info: options" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_stop_after_three_playbacks() {
        assert!(playback_hint(true, 0).unwrap().contains("change channel"));
        assert!(playback_hint(false, 2).unwrap().contains("skip"));
        assert_eq!(playback_hint(true, 3), None);
        assert_eq!(playback_hint(false, 99), None);
    }

    #[test]
    fn live_and_on_demand_get_different_keys() {
        assert_ne!(playback_hint(true, 0), playback_hint(false, 0));
    }
}
