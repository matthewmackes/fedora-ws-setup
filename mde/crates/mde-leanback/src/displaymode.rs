//! Automatic frame-rate matching (W1161): switch the display to a refresh rate that shows the video without judder.
//! 24 fps film on a 60 Hz screen stutters (3:2 pull-down); on a 24, 48 or 72 Hz mode it does not. The rule is the
//! same one TVs use: prefer a rate that is an exact (or NTSC-exact) whole multiple of the frame rate, keep the
//! resolution, and do nothing when the screen is already fine. Pure: modes in, a choice out; `mde-comp` applies it,
//! with a short settle wait because a TV blanks while it re-syncs.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    /// Hz, e.g. 23.976, 24.0, 59.94.
    pub refresh: f64,
}

/// How far a refresh may be from an exact multiple of the frame rate and still count (24 vs 23.976 is 0.1 %).
const TOLERANCE: f64 = 0.0015;
/// A TV blanks for about this long while it re-syncs; playback starts after it (milliseconds).
pub const SETTLE_MS: u64 = 2000;

/// The whole multiple `k` such that `refresh` is `k` times `fps` within tolerance, if any.
pub fn multiple(refresh: f64, fps: f64) -> Option<u32> {
    if fps <= 0.0 || refresh <= 0.0 {
        return None;
    }
    let k = (refresh / fps).round();
    if k < 1.0 {
        return None;
    }
    ((refresh / (k * fps) - 1.0).abs() <= TOLERANCE).then_some(k as u32)
}

/// Is this mode fine for the video as it is? (Any whole multiple, within tolerance.)
pub fn is_smooth(m: &Mode, fps: f64) -> bool {
    multiple(m.refresh, fps).is_some()
}

/// The mode to switch to, or None to leave the screen alone. Only modes with the current resolution are considered,
/// so a switch never changes the picture size. Preference: the smallest multiple (24 fps -> 24 Hz before 48 or 72),
/// then the closest to the exact rate (23.976 fps -> 23.976 before 24).
pub fn choose(modes: &[Mode], current: &Mode, fps: f64) -> Option<Mode> {
    if is_smooth(current, fps) {
        return None;
    }
    modes
        .iter()
        .filter(|m| m.width == current.width && m.height == current.height)
        .filter_map(|m| multiple(m.refresh, fps).map(|k| (k, (m.refresh / (k as f64 * fps) - 1.0).abs(), *m)))
        .min_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(_, _, m)| m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(refresh: f64) -> Mode {
        Mode { width: 3840, height: 2160, refresh }
    }
    fn modes() -> Vec<Mode> {
        [23.976, 24.0, 25.0, 29.97, 30.0, 50.0, 59.94, 60.0].iter().map(|r| m(*r)).collect()
    }

    #[test]
    fn whole_multiples_are_found_within_tolerance() {
        assert_eq!(multiple(24.0, 24.0), Some(1));
        assert_eq!(multiple(48.0, 24.0), Some(2));
        assert_eq!(multiple(60.0, 30.0), Some(2));
        assert_eq!(multiple(59.94, 29.97), Some(2));
        assert_eq!(multiple(24.0, 23.976), Some(1), "24 Hz shows 23.976 fps within 0.1 %");
        assert_eq!(multiple(60.0, 24.0), None, "2.5x is judder");
        assert_eq!(multiple(60.0, 23.976), None);
        assert_eq!(multiple(0.0, 24.0), None);
        assert_eq!(multiple(24.0, 0.0), None);
    }

    #[test]
    fn film_on_a_60_hz_screen_switches_to_the_exact_film_rate() {
        assert_eq!(choose(&modes(), &m(60.0), 23.976), Some(m(23.976)), "exact beats the 0.1 % off 24");
        assert_eq!(choose(&modes(), &m(60.0), 24.0), Some(m(24.0)));
    }

    #[test]
    fn ntsc_video_picks_the_ntsc_rate_and_pal_the_pal_rate() {
        // From 50 Hz, 29.97 fps does not fit; the smallest multiple is 29.97 itself, not 59.94.
        assert_eq!(choose(&modes(), &m(50.0), 29.97), Some(m(29.97)));
        // From 60 Hz it already fits (2x within 0.1 %), so the screen is left alone: no pointless re-sync.
        assert_eq!(choose(&modes(), &m(60.0), 29.97), None);
        assert_eq!(choose(&modes(), &m(24.0), 25.0), Some(m(25.0)));
        assert_eq!(choose(&modes(), &m(60.0), 50.0), Some(m(50.0)));
    }

    #[test]
    fn a_screen_that_is_already_smooth_is_left_alone() {
        assert_eq!(choose(&modes(), &m(24.0), 23.976), None, "24 Hz already shows 23.976 fps without judder");
        assert_eq!(choose(&modes(), &m(60.0), 30.0), None, "60 is twice 30");
        assert_eq!(choose(&modes(), &m(59.94), 29.97), None);
        assert!(is_smooth(&m(48.0), 24.0) && !is_smooth(&m(60.0), 24.0));
    }

    #[test]
    fn it_never_changes_the_resolution_and_gives_up_when_no_mode_fits() {
        let only_1080 = vec![Mode { width: 1920, height: 1080, refresh: 24.0 }, m(60.0)];
        assert_eq!(choose(&only_1080, &m(60.0), 24.0), None, "the only 24 Hz mode is a different resolution");
        assert_eq!(choose(&[m(60.0), m(50.0)], &m(60.0), 24.0), None, "no film rate offered: stay on 60");
        assert_eq!(choose(&[], &m(60.0), 24.0), None);
        // 48 Hz exists but not 24: take it (a whole multiple) rather than judder.
        assert_eq!(choose(&[m(48.0), m(60.0)], &m(60.0), 24.0), Some(m(48.0)));
    }

    #[test]
    fn a_smaller_multiple_beats_a_larger_one() {
        assert_eq!(choose(&[m(72.0), m(48.0), m(24.0), m(60.0)], &m(60.0), 24.0), Some(m(24.0)));
        assert_eq!(choose(&[m(72.0), m(48.0), m(60.0)], &m(60.0), 24.0), Some(m(48.0)));
        assert_eq!(SETTLE_MS, 2000);
    }
}
