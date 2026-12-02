//! Accessibility looks (W1070): large text and high contrast, as a small CSS layer over the shared Lean Back theme. Pure: the
//! GTK layer installs the string it returns.

use crate::metrics::Metrics;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Look {
    #[default]
    Normal,
    Large,
    HighContrast,
    Both,
}

impl Look {
    /// The look the saved prefs describe.
    pub fn from_prefs(p: &crate::prefs::Prefs) -> Look {
        match (p.large_text, p.high_contrast) {
            (false, false) => Look::Normal,
            (true, false) => Look::Large,
            (false, true) => Look::HighContrast,
            (true, true) => Look::Both,
        }
    }

    /// Store this look in the prefs.
    pub fn store_in(self, p: &mut crate::prefs::Prefs) {
        p.large_text = matches!(self, Look::Large | Look::Both);
        p.high_contrast = matches!(self, Look::HighContrast | Look::Both);
    }

    /// Position in the Settings choice row (same order as [`Look::next`] cycles).
    pub fn index(self) -> usize {
        match self {
            Look::Normal => 0,
            Look::Large => 1,
            Look::HighContrast => 2,
            Look::Both => 3,
        }
    }

    pub fn from_index(i: usize) -> Look {
        [Look::Normal, Look::Large, Look::HighContrast, Look::Both].get(i).copied().unwrap_or(Look::Normal)
    }

    pub fn label(self) -> &'static str {
        match self {
            Look::Normal => "normal",
            Look::Large => "large text",
            Look::HighContrast => "high contrast",
            Look::Both => "large text and high contrast",
        }
    }

    pub fn next(self) -> Look {
        match self {
            Look::Normal => Look::Large,
            Look::Large => Look::HighContrast,
            Look::HighContrast => Look::Both,
            Look::Both => Look::Normal,
        }
    }

    pub fn large(self) -> bool {
        matches!(self, Look::Large | Look::Both)
    }

    pub fn contrast(self) -> bool {
        matches!(self, Look::HighContrast | Look::Both)
    }

    pub fn key(self) -> &'static str {
        match self {
            Look::Normal => "normal",
            Look::Large => "large",
            Look::HighContrast => "contrast",
            Look::Both => "both",
        }
    }

    pub fn from_key(s: &str) -> Look {
        match s {
            "large" => Look::Large,
            "contrast" => Look::HighContrast,
            "both" => Look::Both,
            _ => Look::Normal,
        }
    }
}

/// Text grows by a quarter for the large look.
pub const LARGE_FACTOR: f64 = 1.25;

/// The overriding CSS for a look (empty for Normal).
pub fn css(m: &Metrics, look: Look) -> String {
    let mut out = String::new();
    if look.large() {
        let (f, t, s) = ((m.font_px * LARGE_FACTOR).round(), (m.title_px * LARGE_FACTOR).round(), (m.small_px * LARGE_FACTOR).round());
        out.push_str(&format!(
            ".lb-root {{ font-size: {f}px; }}\n.lb-title {{ font-size: {t}px; }}\n.lb-heading, .lb-menu-item {{ font-size: {f}px; }}\n.lb-small, .lb-dim, .lb-tile-caption, .lb-legend-item, .lb-badge {{ font-size: {s}px; }}\n"
        ));
    }
    if look.contrast() {
        let ring = m.ring_px + 2;
        out.push_str(&format!(
            "window.lb-window, .lb-root {{ background: #000000; color: #ffffff; }}\n.lb-small, .lb-dim {{ color: #ffffff; }}\n.lb-menu {{ background: #000000; }}\n.lb-tile {{ background: #202020; border: 2px solid #ffffff; }}\n.lb-menu-item:selected, .lb-menu-item.lb-focused {{ background: #ffd400; color: #000000; }}\n.lb-focusable:focus, .lb-focusable.lb-focused, .lb-tile:focus, .lb-menu-item:focus {{ outline: {ring}px solid #ffd400; }}\n.lb-progress progress {{ background: #ffd400; }}\n.lb-legend {{ background: #000000; }}\n"
        ));
    }
    out
}

/// WCAG contrast ratio between two sRGB colours (each 0-255).
pub fn contrast_ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let lum = |(r, g, b): (u8, u8, u8)| {
        let f = |c: u8| {
            let c = c as f64 / 255.0;
            if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_look_round_trips_through_the_prefs_and_the_choice_index_for_all_four_looks() {
        for (i, look) in [Look::Normal, Look::Large, Look::HighContrast, Look::Both].into_iter().enumerate() {
            let mut p = crate::prefs::Prefs::default();
            look.store_in(&mut p);
            assert_eq!(Look::from_prefs(&p), look);
            assert_eq!((look.index(), Look::from_index(i)), (i, look));
        }
        assert_eq!(Look::from_index(99), Look::Normal, "a bad index is the normal look");
        let mut p = crate::prefs::Prefs { large_text: true, high_contrast: true, ..Default::default() };
        Look::Normal.store_in(&mut p);
        assert!(!p.large_text && !p.high_contrast, "choosing Normal clears both");
    }

    use super::*;

    #[test]
    fn the_looks_cycle_round_and_are_remembered_by_key() {
        let mut l = Look::Normal;
        let seen: Vec<Look> = (0..4).map(|_| { l = l.next(); l }).collect();
        assert_eq!(seen, [Look::Large, Look::HighContrast, Look::Both, Look::Normal]);
        for l in [Look::Normal, Look::Large, Look::HighContrast, Look::Both] {
            assert_eq!(Look::from_key(l.key()), l);
        }
        assert_eq!(Look::from_key("garbage"), Look::Normal);
    }

    #[test]
    fn large_text_grows_every_size_by_a_quarter_and_normal_adds_nothing() {
        let m = Metrics::for_output(1920, 1080);
        assert_eq!(css(&m, Look::Normal), "");
        let c = css(&m, Look::Large);
        assert!(c.contains("font-size: 35px"), "{c}");
        assert!(c.contains("font-size: 70px"), "title 56 -> 70");
        assert!(c.contains("font-size: 28px") || c.contains("27px") || c.contains("28"), "small text grows too: {c}");
        assert!(!c.contains("#000000"), "no colour changes in the large look");
    }

    #[test]
    fn high_contrast_is_pure_black_and_white_with_a_yellow_focus_that_clears_the_wcag_ratios() {
        let m = Metrics::for_output(1920, 1080);
        let c = css(&m, Look::HighContrast);
        assert!(c.contains("#000000") && c.contains("#ffffff") && c.contains("#ffd400"));
        assert!(contrast_ratio((255, 255, 255), (0, 0, 0)) >= 21.0 - 1e-9, "text on background is 21:1");
        assert!(contrast_ratio((0, 0, 0), (255, 212, 0)) >= 7.0, "black on the yellow focus is AAA");
        assert!(contrast_ratio((255, 212, 0), (0, 0, 0)) >= 3.0, "the yellow ring on black is far over 3:1");
        let both = css(&m, Look::Both);
        assert!(both.contains("35px") && both.contains("#ffd400"));
    }
}
