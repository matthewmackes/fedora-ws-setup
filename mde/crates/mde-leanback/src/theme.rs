//! The shared Lean Back look (Q16-Q18, Q28, W834/W835): one CSS for both apps, IBM Plex type, two themes (Evening and
//! Daytime). Plex Sans carries the UI, Plex Mono the numbers and times, Plex Serif the descriptions and notes, and Plex Sans
//! Condensed the dense lists (guide rows, long titles).

use crate::metrics::Metrics;

/// The technical face for instrument-style screens (Cameras, weather, scanner): fixed-width digits that
/// line up, and a readout look. IBM Plex Mono is bundled; the others are fallbacks.
pub const TECH_FONT_FAMILY: &str = "\"IBM Plex Mono\", \"Share Tech Mono\", \"JetBrains Mono\", \"DejaVu Sans Mono\", monospace";

pub const FONT_FAMILY: &str = "\"IBM Plex Sans\", Selawik, \"Segoe UI\", Cantarell, \"Noto Sans\", sans-serif";
/// Descriptions, notes and biographies: the reading text.
pub const SERIF_FAMILY: &str = "\"IBM Plex Serif\", \"Noto Serif\", Georgia, serif";
/// Dense lists: guide rows and long titles.
pub const CONDENSED_FAMILY: &str = "\"IBM Plex Sans Condensed\", \"IBM Plex Sans\", \"Noto Sans\", sans-serif";

/// The two looks. Evening is soft (the default after dark); Daytime is high contrast for a lit room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Evening,
    Daytime,
}

impl Theme {
    /// Daytime from 07:00 to 18:59 local time, Evening otherwise.
    pub fn for_hour(hour: u32) -> Theme {
        if (7..19).contains(&hour) {
            Theme::Daytime
        } else {
            Theme::Evening
        }
    }

    /// (page background, text, how opaque secondary text is). Evening keeps secondary text at 4.5:1 or better; Daytime at 7:1
    /// or better on a deeper black with pure white text.
    fn palette(self) -> (&'static str, &'static str, f64) {
        match self {
            Theme::Evening => ("#0b0d10", "#f3f5f7", 0.62),
            Theme::Daytime => ("#000000", "#ffffff", 0.82),
        }
    }

    /// Secondary-text colour over the background, as 0-255 channels (to measure contrast).
    pub fn dim_rgb(self) -> ([f64; 3], [f64; 3]) {
        let (bg, text, a) = self.palette();
        let ch = |h: &str| [u8::from_str_radix(&h[1..3], 16).unwrap() as f64, u8::from_str_radix(&h[3..5], 16).unwrap() as f64, u8::from_str_radix(&h[5..7], 16).unwrap() as f64];
        let (b, t) = (ch(bg), ch(text));
        ([t[0] * a + b[0] * (1.0 - a), t[1] * a + b[1] * (1.0 - a), t[2] * a + b[2] * (1.0 - a)], b)
    }
}

/// WCAG contrast ratio between two sRGB colours given as 0-255 channels.
pub fn contrast_ratio(a: [f64; 3], b: [f64; 3]) -> f64 {
    let lum = |c: [f64; 3]| {
        let f = |v: f64| {
            let v = v / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
    };
    let (la, lb) = (lum(a), lum(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}
/// Amber (W1086, W1134): focus ring, progress, selection. Equal to `identity::ACCENT`. Red stays for the Red colour key and LIVE.
pub const ACCENT: &str = "#ff9a1f";
pub const BG: &str = "#0b0d10";
pub const TEXT: &str = "#f3f5f7";

/// Colour-key legend colours (Q5).
pub const RED: &str = "#e5484d";
pub const GREEN: &str = "#3fb950";
pub const YELLOW: &str = "#e3b341";
pub const BLUE: &str = "#4493f8";

/// The CSS for a given output size. Pure: tests inspect the string, the GTK layer installs it.
pub fn css(m: &Metrics) -> String {
    css_for(m, Theme::Evening)
}

/// The CSS for an output size and a theme.
pub fn css_for(m: &Metrics, theme: Theme) -> String {
    let f = m.font_px;
    let (bg, text, dim) = theme.palette();
    format!(
        r#"
/* Lean Back (W834). Dark only; sizes scale with the output height. */
window.lb-window, .lb-root {{ background: {bg}; color: {text}; font-family: {FONT_FAMILY}; font-size: {f}px; font-feature-settings: "tnum" 1; }}
.lb-title {{ font-size: {title}px; font-weight: 700; letter-spacing: -0.01em; }}
.lb-heading {{ font-size: {f}px; font-weight: 700; }}
.lb-small, .lb-dim {{ font-size: {small}px; color: alpha({text}, {dim}); }}
.lb-safe {{ padding: {my}px {mx}px; }}
.lb-menu {{ min-width: {menu_w}px; background: alpha(black, 0.45); }}
.lb-menu-item {{ min-height: {row_h}px; padding: 0 {gap}px; border-radius: {rad}px; font-size: {f}px; }}
.lb-menu-item.lb-compact {{ min-height: {crow}px; padding: 0 {pad}px; font-size: {csmall}px; border-radius: {rad_s}px; }}
.lb-menu-item:selected, .lb-menu-item.lb-focused {{ background: alpha({ACCENT}, 0.28); }}
.lb-tile {{ min-width: {tw}px; min-height: {th}px; border-radius: {rad}px; background: #1a1e24; }}
.lb-tile-caption {{ font-size: {small}px; }}
.lb-yt-card {{ border-radius: {rad}px; background: #1a1e24; padding: 0; transition: opacity 180ms ease; }}
.lb-yt-card.lb-played {{ opacity: 0.5; }}
.lb-yt-card .lb-tile-caption-box {{ background: linear-gradient(to bottom, rgba(0,0,0,0), rgba(0,0,0,0.92) 60%); padding: 36px 12px 10px 12px; }}
.lb-yt-card .lb-tile-caption {{ font-weight: bold; text-shadow: 0 1px 3px rgba(0,0,0,0.9); }}
.lb-yt-check {{ background: rgba(0,0,0,0.65); color: #ff9a1f; border-radius: 999px; padding: 2px 9px; font-weight: bold; }}
.lb-yt-new {{ background: #e5484d; color: white; border-radius: 4px; padding: 1px 8px; font-weight: bold; font-size: {small}px; }}
/* Focus: thick ring on a dark scrim so it reads against any fanart (R10: contrast >= 3:1). */
.lb-tile, .lb-menu-item, .lb-focusable {{ transition: box-shadow 120ms ease, outline-color 120ms ease; }}
.lb-focusable:focus, .lb-focusable.lb-focused, .lb-tile:focus, .lb-menu-item:focus {{
  outline: {ring}px solid {ACCENT}; outline-offset: {ring}px;
  box-shadow: 0 0 0 {ring2}px alpha(black, 0.75), 0 {gap}px {gap2}px alpha(black, 0.6);
}}
.lb-legend {{ background: alpha(black, 0.72); padding: {pad}px {gap}px; }}
.lb-legend-item {{ font-size: {small}px; margin: 0 {gap}px; }}
.lb-key {{ min-width: {dot}px; min-height: {dot}px; border-radius: 999px; margin-right: {pad}px; }}
.lb-key-red {{ background: {RED}; }}
.lb-key-green {{ background: {GREEN}; }}
.lb-key-yellow {{ background: {YELLOW}; }}
.lb-key-blue {{ background: {BLUE}; }}
.lb-osd {{ background-image: linear-gradient(to top, alpha(black, 0.9), alpha(black, 0)); padding: {gap2}px {mx}px {my}px; }}
.lb-progress trough {{ min-height: {bar}px; background: alpha(white, 0.25); border-radius: 999px; }}
.lb-progress progress {{ min-height: {bar}px; background: {ACCENT}; border-radius: 999px; }}
.lb-key-cap {{ min-width: {tw2}px; min-height: {row_h}px; background: alpha(white, 0.1); border-radius: {rad}px; }}
.lb-key-cap.lb-focused {{ background: alpha({ACCENT}, 0.5); outline: {ring}px solid {ACCENT}; }}
.lb-suggestion {{ padding: 0 {gap}px; }}
.lb-tech, .lb-tech * {{ font-family: {TECH}; font-feature-settings: "tnum" 1, "zero" 1; letter-spacing: 0.01em; }}
.lb-scanner-panel {{ background: alpha(black, 0.88); color: {text}; padding: {pad2}px {gap}px; border-radius: {rad}px; font-size: {small}px; }}
.lb-alert-banner {{ background: #c4121a; color: white; padding: {pad}px {gap2}px; border-radius: {rad}px; font-size: {title2}px; font-weight: 700; }}
.lb-badge {{ background: alpha(white, 0.16); border-radius: {rad_s}px; padding: 0 {pad}px; font-size: {small}px; }}
.lb-count-badge {{ background: #ff9a1f; color: #111; font-weight: 800; border-radius: 999px; padding: 2px 12px; font-size: {small}px; }}
.lb-badge-live {{ background: {RED}; color: white; font-weight: 700; }}
/* --- guide block (W850-W856): Timeline, Shelf, focus panel, mini guide --- */
.lb-guide-header {{ font-family: {MONO}; font-size: {gsmall}px; color: alpha({text}, {dim}); min-height: {grow}px; }}
.lb-guide-chan {{ font-family: {COND}; min-height: {grow}px; padding: 0 {gpad}px; background: alpha(white, 0.06); border-radius: {rad}px; font-size: {gsmall}px; }}
.lb-guide-chan-fav {{ color: {YELLOW}; }}
.lb-preview-status {{ background: alpha(black, 0.62); color: white; font-size: {gsmall}px; font-weight: 600; padding: {pad}px {gap}px; border-radius: 999px; }}
.lb-guide-tag {{ font-size: {gsmall}px; font-weight: 600; letter-spacing: 0.08em; padding: 0 {pad}px; border-radius: {rad_s}px; color: white; background: alpha(white, 0.16); }}
.lb-tag-pluto {{ background: alpha(#f5c518, 0.40); }}
.lb-tag-samsung {{ background: alpha(#1c4fd6, 0.60); }}
.lb-tag-mbo {{ background: alpha(#ff9a1f, 0.55); color: #0b0d10; }}
.lb-tag-tubi {{ background: alpha(#7a4dff, 0.55); }}
.lb-guide-cell {{ font-family: {COND}; background: #1a1e24; border-radius: {rad_s}px; padding: 0 {pad}px; min-height: {grow}px; font-size: {gsmall}px; }}
.lb-guide-cell-airing {{ background: #232a33; }}
.lb-guide-cell-soon {{ background: alpha({YELLOW}, 0.22); }}
.lb-guide-cell-reminder {{ border-bottom: {pad}px solid {BLUE}; }}
.lb-guide-cell-focused {{ background: alpha({ACCENT}, 0.35); outline: {ring}px solid {ACCENT}; }}
.lb-guide-nowline {{ background: {ACCENT}; min-width: {ring}px; }}
.lb-guide-chip {{ padding: 0 {gap}px; border-radius: 999px; background: alpha(white, 0.1); font-size: {gsmall}px; }}
.lb-guide-chip-active {{ background: {ACCENT}; color: {bg}; }}
.lb-guide-card {{ background: #1a1e24; border-radius: {rad}px; padding: {pad}px; min-width: {tw}px; font-size: {gsmall}px; }}
.lb-guide-card-watched {{ opacity: 0.5; }}
.lb-guide-card-focused {{ background: alpha({ACCENT}, 0.35); outline: {ring}px solid {ACCENT}; }}
.lb-guide-panel {{ background: alpha(black, 0.6); border-radius: {rad}px; padding: {gap}px; }}
.lb-guide-skeleton {{ background: alpha(white, 0.1); border-radius: {rad_s}px; min-height: {gsmall}px; }}
.lb-guide-web {{ font-size: {gsmall}px; color: alpha({text}, 0.5); font-style: italic; }}
.lb-guide-mini {{ background: alpha(black, 0.8); padding: {pad}px {gap}px; }}
.lb-guide-prompt {{ background: alpha(black, 0.88); border: {ring}px solid {ACCENT}; border-radius: {rad}px; padding: {gap}px; }}
/* Radio dial: last, on air, and next. Every logo sits in the same plate. */
.lb-status-chip {{ background: alpha(black, 0.66); border-radius: 999px; padding: 2px 10px; }}
.lb-bar-new progress {{ background: {NEWC}; }}
.lb-bar-progress progress {{ background: {PROGC}; }}
.lb-bar-watched progress {{ background: {WATCHC}; }}
.lb-bar-new trough, .lb-bar-progress trough, .lb-bar-watched trough {{ min-height: 6px; background: alpha(white, 0.18); border-radius: 999px; }}
.lb-bar-new progress, .lb-bar-progress progress, .lb-bar-watched progress {{ min-height: 6px; border-radius: 999px; }}
.lb-card {{ padding: 8px; border: 3px solid transparent; border-radius: 16px; }}
.lb-card-focus {{ border-color: {ACCENT}; background: alpha({ACCENT}, 0.14); }}
.lb-tuner-index {{ font-family: {TECH}; font-size: {title}px; font-weight: 700; letter-spacing: 0.06em; }}
.lb-tuner-kicker {{ font-size: {small}px; font-weight: 700; letter-spacing: 0.18em; color: alpha({text}, 0.5); }}
.lb-tuner-kicker-now {{ font-size: {small}px; font-weight: 700; letter-spacing: 0.18em; color: {ACCENT}; }}
.lb-tuner-plate {{ background: #1f4b7a; border-radius: 22px; border: 3px solid transparent; }}
.lb-tuner-now {{ border-color: {ACCENT}; }}
.lb-series-base {{ background: #0b0d10; }}
.lb-series-trough {{ background: alpha(white, 0.22); border-radius: 4px; }}
.lb-series-fill {{ background: {ACCENT}; border-radius: 4px; }}
.lb-series-scrim {{ background: linear-gradient(to right, rgba(8,10,13,0.97) 0%, rgba(8,10,13,0.86) 38%, rgba(8,10,13,0.25) 78%, rgba(8,10,13,0.05) 100%); }}
.lb-series-scrim-list {{ background: rgba(8,10,13,0.90); }}
.lb-series-title {{ font-size: 54px; font-weight: 800; color: white; }}
.lb-series-meta {{ font-size: {f}px; font-weight: 700; color: {ACCENT}; }}
.lb-series-btn {{ background: rgba(8,10,13,0.96); color: white; font-weight: 700; padding: 12px 26px; border-radius: 16px; border: 2px solid alpha(white, 0.30); }}
.lb-series-btn-focus {{ background: {ACCENT}; color: #14161a; border-color: {ACCENT}; }}
.lb-series-tab {{ color: alpha(white, 0.55); font-weight: 700; padding: 6px 18px; border-radius: 12px; border: 2px solid transparent; }}
.lb-series-tab-on {{ color: white; border-color: {ACCENT}; }}
.lb-hero {{ background: rgba(8,10,13,0.96); border-radius: 16px; border: 2px solid rgba(255,255,255,0.16); padding: 12px; }}
.lb-hero-focus {{ border-color: {ACCENT}; }}
.lb-hero-kicker {{ color: {ACCENT}; font-weight: 800; letter-spacing: 1px; }}
.lb-series-row {{ background: rgba(8,10,13,0.96); border-radius: 16px; border: 2px solid alpha(white, 0.18); padding: 8px 14px; }}
.lb-series-row-focus {{ border-color: {ACCENT}; background: rgba(40,28,10,0.96); }}
.lb-series-row-title {{ color: white; font-weight: 700; }}
.lb-series-chip {{ color: alpha(white, 0.75); font-weight: 700; font-size: {small}px; border: 2px solid alpha(white, 0.35); border-radius: 10px; padding: 2px 10px; }}
.lb-series-chip-up {{ color: {ACCENT}; border-color: {ACCENT}; }}
.lb-series-thumb {{ background: alpha(white, 0.08); border-radius: 10px; }}
.lb-tuner-side {{ opacity: 0.78; }}
.lb-tuner-mark {{ font-size: 72px; font-weight: 700; color: white; }}
.lb-tuner-bug {{ font-family: {TECH}; font-size: {small}px; font-weight: 700; color: white; background: alpha(black, 0.55); border-radius: 8px; padding: 2px 8px; margin: 12px; }}
.lb-tuner-c0 {{ background: #1f4b7a; }}
.lb-tuner-c1 {{ background: #7a3e1f; }}
.lb-tuner-c2 {{ background: #1f5c45; }}
.lb-tuner-c3 {{ background: #5c2d55; }}
.lb-tuner-c4 {{ background: #3d4a22; }}
.lb-tuner-c5 {{ background: #2a3f66; }}
.lb-tuner-c6 {{ background: #6b3030; }}
.lb-tuner-c7 {{ background: #3a3a62; }}
/* Type roles (IBM Plex). Sans is the base; the others are chosen by what the text is. */
.lb-mono, .lb-mono * {{ font-family: {MONO}; font-feature-settings: "tnum" 1, "zero" 1; }}
.lb-serif {{ font-family: {SERIF}; font-size: {f}px; line-height: 1.35; }}
.lb-cond {{ font-family: {COND}; }}
.lb-brand {{ font-size: {title5}px; font-weight: 700; letter-spacing: -0.01em; }}
.lb-sub {{ font-size: {sub}px; font-weight: 600; }}
.lb-kicker {{ font-size: {small}px; font-weight: 600; letter-spacing: 0.16em; }}
{BRAND}
"#,
        BRAND = crate::brand::css(),
        MONO = TECH_FONT_FAMILY,
        NEWC = crate::status::NEW_COLOUR,
        PROGC = crate::status::IN_PROGRESS_COLOUR,
        WATCHC = crate::status::WATCHED_COLOUR,
        SERIF = SERIF_FAMILY,
        COND = CONDENSED_FAMILY,
        title5 = m.title5_px,
        sub = m.sub_px,
        bg = bg,
        text = text,
        dim = dim,
        TECH = TECH_FONT_FAMILY,
        title = m.title_px,
        title2 = (m.title_px * 0.5).round() as i32,
        pad2 = (14.0 * m.scale).round() as i32,
        small = m.small_px,
        gsmall = (m.small_px * 1.15).round(),
        grow = (m.row_h as f64 * 1.15).round() as i32,
        gpad = (10.0 * m.scale * 1.15).round() as i32,
        mx = m.margin_x,
        my = m.margin_y,
        menu_w = m.menu_w,
        row_h = m.row_h,
        crow = (m.row_h as f64 * 0.58).round() as i32,
        csmall = (m.small_px as f64 * 1.12).round() as i32,
        gap = m.gap,
        gap2 = m.gap * 2,
        rad = (12.0 * m.scale).round() as i32,
        rad_s = (6.0 * m.scale).round() as i32,
        tw = m.tile_w,
        tw2 = (m.tile_w as f64 * 0.45).round() as i32,
        th = m.tile_h,
        ring = m.ring_px,
        ring2 = m.ring_px * 2,
        pad = (10.0 * m.scale).round() as i32,
        dot = (22.0 * m.scale).round() as i32,
        bar = (8.0 * m.scale).round() as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_uses_selawik_and_the_scaled_size_and_the_techn_and_css_scales_with_the_output_and_focus_ring_is_thick() {
        // Merged from `css_uses_selawik_and_the_scaled_size_and_the_technical_font_class_exists_for_instrument_screens` and `css_scales_with_the_output_and_focus_ring_is_thick_and_has_a_scrim`; each runs in its own closure.
        (|| {
        // Merged from `css_uses_selawik_and_the_scaled_size` and `the_technical_font_class_exists_for_instrument_screens`; each runs in its own closure.
        (|| {
        let c = css(&Metrics::for_output(1920, 1080));
        assert!(c.contains("IBM Plex Sans"), "Plex Sans is the base face");
        assert!(c.contains("font-size: 28px"));
        assert!(c.contains("tnum"), "tabular numerals for times");
    })();
        (|| {
        let c = css(&Metrics::default());
        assert!(c.contains(".lb-tech"));
        assert!(c.contains("IBM Plex Mono"));
        assert!(c.contains("\"zero\" 1"), "slashed zero so 0 and O differ in readouts");
    })();
    })();
        (|| {
        // Merged from `css_scales_with_the_output` and `focus_ring_is_thick_and_has_a_scrim`; each runs in its own closure.
        (|| {
        let c = css(&Metrics::for_output(3840, 2160));
        assert!(c.contains("font-size: 126px"), "the screen title doubles at 4K");
    })();
        (|| {
        let c = css(&Metrics::default());
        assert!(c.contains("outline: 4px solid"));
        assert!(c.contains("alpha(black, 0.75)"), "scrim under the ring (R10)");
    })();
    })();
    }

    #[test]
    fn all_four_legend_colours_exist_and_braces_balance() {
        // Merged from `all_four_legend_colours_exist` and `braces_balance`; each runs in its own closure.
        (|| {
        let c = css(&Metrics::default());
        for k in ["lb-key-red", "lb-key-green", "lb-key-yellow", "lb-key-blue"] {
            assert!(c.contains(k), "{k}");
        }
    })();
        (|| {
        let c = css(&Metrics::default());
        assert_eq!(c.matches('{').count(), c.matches('}').count());
    })();
    }

    #[test]
    fn the_roles_have_their_own_faces_and_nothing_is_smaller_than_24px() {
        let c = css(&Metrics::default());
        for (class, face) in [(".lb-serif", "IBM Plex Serif"), (".lb-cond", "IBM Plex Sans Condensed"), (".lb-mono", "IBM Plex Mono")] {
            let line = c.lines().find(|l| l.starts_with(class)).unwrap_or_else(|| panic!("{class}"));
            assert!(line.contains(face), "{class}: {line}");
        }
        for token in c.split("font-size:").skip(1) {
            let px: f64 = token.trim_start().split("px").next().unwrap().parse().unwrap_or(24.0);
            assert!(px >= 24.0 || px == 0.0, "a font size below 24px: {px}");
        }
    }

    #[test]
    fn evening_is_soft_but_readable_and_daytime_is_high_contrast() {
        let (ev, bg) = Theme::Evening.dim_rgb();
        assert!(contrast_ratio(ev, bg) >= 4.5, "evening secondary text {:.2}", contrast_ratio(ev, bg));
        let (day, bg) = Theme::Daytime.dim_rgb();
        assert!(contrast_ratio(day, bg) >= 7.0, "daytime secondary text {:.2}", contrast_ratio(day, bg));
        assert_eq!((Theme::for_hour(6), Theme::for_hour(7), Theme::for_hour(18), Theme::for_hour(19)), (Theme::Evening, Theme::Daytime, Theme::Daytime, Theme::Evening));
        assert!(css_for(&Metrics::default(), Theme::Daytime).contains("#000000"));
    }
}
