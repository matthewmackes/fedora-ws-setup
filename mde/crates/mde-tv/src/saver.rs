//! The screensaver's clock position. A static image is bad for a TV panel, so the clock moves a little every minute.

/// Where the clock sits this minute, as a shift in pixels from the centre: a slow walk, never more than 80 px sideways or
/// 50 px up/down (clear of the TV's safe margin), and a different place every minute of the hour.
pub fn drift(minute: u32) -> (i32, i32) {
    (((minute * 53) % 161) as i32 - 80, ((minute * 29) % 101) as i32 - 50)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn the_clock_never_leaves_its_box_and_never_sits_in_the_same_place_two_minutes_running() {
        let mut places = HashSet::new();
        for m in 0..60 {
            let (dx, dy) = drift(m);
            assert!((-80..=80).contains(&dx) && (-50..=50).contains(&dy), "minute {m}: {dx},{dy}");
            assert!(places.insert((dx, dy)), "minute {m} repeats a place within the hour");
            assert_ne!(drift(m), drift(m + 1), "minute {m} to {}", m + 1);
        }
        assert_eq!(drift(0), (-80, -50));
    }
}
