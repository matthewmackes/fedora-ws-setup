//! After a YouTube video ends: a short, cancellable countdown before the next title on the
//! same channel (television-style). Pure labels + timing so the GTK layer can drive it.

/// Seconds the viewer has to cancel before the next video starts.
pub const COUNTDOWN_SECS: u64 = 5;

/// Line shown on the player overlay.
pub fn prompt_text(title: &str, secs_left: u64) -> String {
    let t = title.trim();
    let name = if t.is_empty() { "next video" } else { t };
    format!("Next: {name}\nStarting in {secs_left} s  ·  OK now  ·  Back cancels")
}

/// Whole seconds left until `deadline_ms`, floored, never below 0.
pub fn secs_left(now_ms: u64, deadline_ms: u64) -> u64 {
    deadline_ms.saturating_sub(now_ms).div_ceil(1000).min(COUNTDOWN_SECS)
}

/// True when the countdown has reached zero (start the next title).
pub fn due(now_ms: u64, deadline_ms: u64) -> bool {
    now_ms >= deadline_ms
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_names_the_title_and_counts_down() {
        let s = prompt_text("Hello", 3);
        assert!(s.contains("Hello") && s.contains("3 s") && s.contains("Back cancels"), "{s}");
        assert!(prompt_text("  ", 1).contains("next video"));
    }

    #[test]
    fn secs_left_and_due_round_trip() {
        assert_eq!(secs_left(0, 5000), 5);
        assert_eq!(secs_left(4500, 5000), 1);
        assert_eq!(secs_left(5000, 5000), 0);
        assert!(!due(4999, 5000));
        assert!(due(5000, 5000));
        assert!(due(9000, 5000));
    }
}
