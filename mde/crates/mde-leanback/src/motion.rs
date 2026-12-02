//! Motion tokens (W1136): how long things take on a 10-foot screen, and the reduced-motion switch.
//!
//! One set of numbers for Video, Music, Home and Settings: a focus change eases in 120 ms with the
//! tile growing to 1.04, the rail opens in 180 ms, the backdrop crossfades in 250 ms. Reduced motion
//! (GTK's "enable animations" off, the convention Music already follows for its stage, W1070) sets every
//! duration to zero and drops the grow, so nothing moves. Pure: [`css`] returns a string, tests read it.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    /// Focus ring and tile grow.
    pub focus_ms: u32,
    /// The left rail expanding.
    pub rail_ms: u32,
    /// The backdrop fanart crossfade.
    pub backdrop_ms: u32,
    /// Scale of the focused tile (1.0 = none).
    pub focus_scale: f64,
}

impl Motion {
    pub const STANDARD: Motion = Motion { focus_ms: 120, rail_ms: 180, backdrop_ms: 250, focus_scale: 1.04 };
    pub const REDUCED: Motion = Motion { focus_ms: 0, rail_ms: 0, backdrop_ms: 0, focus_scale: 1.0 };

    /// `animations` is GTK's `gtk-enable-animations` (true when the user has not turned them off).
    pub fn for_animations(animations: bool) -> Motion {
        if animations {
            Motion::STANDARD
        } else {
            Motion::REDUCED
        }
    }

    pub fn is_reduced(&self) -> bool {
        *self == Motion::REDUCED
    }
}

impl Default for Motion {
    fn default() -> Self {
        Motion::STANDARD
    }
}

/// The transition and focus-scale rules for these tokens.
pub fn css(m: &Motion) -> String {
    if m.is_reduced() {
        return ".lb-tile, .lb-menu-item, .lb-backdrop { transition: none; }\n.lb-tile.lb-focused, .lb-tile:focus { transform: none; }\n".to_string();
    }
    format!(
        ".lb-tile {{ transition: transform {f}ms ease-out, outline-color {f}ms ease-out; }}\n\
         .lb-tile.lb-focused, .lb-tile:focus {{ transform: scale({s}); }}\n\
         .lb-menu-item {{ transition: background {r}ms ease-out; }}\n\
         .lb-backdrop {{ transition: opacity {b}ms ease-in-out; }}\n",
        f = m.focus_ms,
        s = m.focus_scale,
        r = m.rail_ms,
        b = m.backdrop_ms
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_standard_tokens_are_the_agreed_numbers() {
        let m = Motion::STANDARD;
        assert_eq!((m.focus_ms, m.rail_ms, m.backdrop_ms, m.focus_scale), (120, 180, 250, 1.04));
        assert_eq!(Motion::default(), Motion::STANDARD);
        assert!(!m.is_reduced());
    }

    #[test]
    fn animations_off_means_reduced_motion_everywhere() {
        let r = Motion::for_animations(false);
        assert!(r.is_reduced());
        assert_eq!((r.focus_ms, r.rail_ms, r.backdrop_ms), (0, 0, 0));
        assert_eq!(r.focus_scale, 1.0);
        assert_eq!(Motion::for_animations(true), Motion::STANDARD);
    }

    #[test]
    fn nothing_is_slow_or_jumpy_on_a_tv() {
        let m = Motion::STANDARD;
        for ms in [m.focus_ms, m.rail_ms, m.backdrop_ms] {
            assert!(ms <= 300, "{ms} ms is too slow for a remote");
        }
        assert!(m.focus_scale > 1.0 && m.focus_scale <= 1.08, "a gentle grow only");
    }

    #[test]
    fn the_css_carries_the_tokens() {
        let c = css(&Motion::STANDARD);
        assert!(c.contains("transform 120ms") && c.contains("scale(1.04)"));
        assert!(c.contains("background 180ms") && c.contains("opacity 250ms"));
    }

    #[test]
    fn reduced_motion_css_has_no_durations_and_no_grow() {
        let c = css(&Motion::REDUCED);
        assert!(c.contains("transition: none") && c.contains("transform: none"));
        assert!(!c.contains("ms") && !c.contains("scale("));
    }
}
