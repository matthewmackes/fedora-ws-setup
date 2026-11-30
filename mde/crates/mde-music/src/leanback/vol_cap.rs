//! The maximum volume option (W1026): a safe listening limit the volume keys will not go past. It cycles
//! Off (the normal 100%) -> 50% -> 60% -> 70% -> 80% -> 90% -> Off, and is remembered between runs.

pub const STEPS: [f32; 5] = [0.5, 0.6, 0.7, 0.8, 0.9];

/// The next setting in the cycle.
pub fn next(cur: Option<f32>) -> Option<f32> {
    match cur {
        None => Some(STEPS[0]),
        Some(c) => STEPS.iter().copied().find(|s| *s > c + 1e-3),
    }
}

pub fn label(cap: Option<f32>) -> String {
    match cap {
        Some(c) => format!("Maximum volume {}%", (c * 100.0).round() as i32),
        None => "Maximum volume off (100%)".into(),
    }
}

/// How it is stored: empty for off, else the whole percent.
pub fn to_setting(cap: Option<f32>) -> String {
    cap.map(|c| ((c * 100.0).round() as i32).to_string()).unwrap_or_default()
}

pub fn from_setting(s: &str) -> Option<f32> {
    let p: i32 = s.trim().parse().ok()?;
    (10..=100).contains(&p).then(|| (p as f32 / 100.0).min(1.0)).filter(|c| *c < 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cycle_goes_off_to_fifty_up_by_tens_to_ninety_and_back_to_off() {
        let mut c = None;
        let mut seen = Vec::new();
        for _ in 0..7 {
            c = next(c);
            seen.push(c);
        }
        assert_eq!(seen, vec![Some(0.5), Some(0.6), Some(0.7), Some(0.8), Some(0.9), None, Some(0.5)]);
        assert_eq!(next(Some(0.65)), Some(0.7), "an odd stored value still moves to the next step up");
    }

    #[test]
    fn labels_and_the_stored_form_round_trip_and_nonsense_means_off() {
        assert_eq!(label(Some(0.7)), "Maximum volume 70%");
        assert_eq!(label(None), "Maximum volume off (100%)");
        assert_eq!(to_setting(Some(0.7)), "70");
        assert_eq!(to_setting(None), "");
        assert_eq!(from_setting("70"), Some(0.7));
        assert_eq!((from_setting(""), from_setting("abc"), from_setting("100"), from_setting("5"), from_setting("150")), (None, None, None, None, None));
    }
}
