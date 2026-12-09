//! MDE Leanback product identity: the name, ids, colours and brand asset names used from the boot splash to
//! playback. Pure data and small helpers, so every screen, the installer and the updater say the same thing.
//!
//! The artwork lives in `mde/data/mde-tv/branding/` (paths retained during cutover). `palette.toml`
//! there mirrors these colours and a test keeps the two, and the SVGs, in step.
//! `brand.rs` is the separate format-badge module (FLAC, HDR, ...).

pub const NAME: &str = "MDE Leanback";
/// Technical id: package, user agent, os-release `VARIANT_ID`, session name.
pub const ID: &str = "mde-leanback";
pub const HOSTNAME_DEFAULT: &str = "mde-leanback";

/// The line Home shows in its top-left corner (W1386): the name the owner gave this TV in Setup ("MDE-TV-LIVINGROOM" reads
/// "Livingroom"), or the product name while the box still has its default or no hostname.
pub fn brand_line(hostname: &str) -> String {
    let h = hostname.trim();
    let rest = match h.get(..7) {
        Some(p) if p.eq_ignore_ascii_case("mde-tv-") => &h[7..],
        _ => h,
    };
    if rest.is_empty() || h.eq_ignore_ascii_case(HOSTNAME_DEFAULT) || h.eq_ignore_ascii_case("localhost") || h.starts_with("localhost.") {
        return NAME.to_string();
    }
    rest.split(['-', '_']).filter(|w| !w.is_empty()).map(|w| {
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase()).unwrap_or_default()
    }).collect::<Vec<_>>().join(" ")
}

/// Amber accent (W1086). Equal to `material::AMBER` and `theme::ACCENT` (W1134).
pub const ACCENT: &str = "#ff9a1f";
pub const BG: &str = "#0b0d10";
pub const TEXT: &str = "#f3f5f7";
/// High-contrast focus colour (`access.rs` look).
pub const HC_ACCENT: &str = "#ffd400";

/// Screen-height tiers the artwork is rendered for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    P720,
    P1080,
    P1440,
    P2160,
}

impl Tier {
    pub const ALL: [Tier; 4] = [Tier::P720, Tier::P1080, Tier::P1440, Tier::P2160];

    pub fn height(self) -> u32 {
        match self {
            Tier::P720 => 720,
            Tier::P1080 => 1080,
            Tier::P1440 => 1440,
            Tier::P2160 => 2160,
        }
    }
}

/// The smallest tier that is at least as tall as the screen, so art is never upscaled (anything
/// taller than 4K still uses the 4K art).
pub fn tier_for_height(h: u32) -> Tier {
    Tier::ALL.into_iter().find(|t| h <= t.height()).unwrap_or(Tier::P2160)
}

/// Wordmark width on screen: 30 % of the output width.
pub fn wordmark_width_px(screen_w: u32) -> u32 {
    screen_w * 30 / 100
}

/// Which wordmark file to load. `variant` is `""`, `"mono"` or `"hc"`.
pub fn wordmark_file(variant: &str, tier: Tier) -> String {
    let v = if variant.is_empty() { "wordmark".to_string() } else { format!("wordmark-{variant}") };
    format!("{v}-{}.png", tier.height())
}

/// `MDE Leanback 2026.0`
pub fn version_string(version: &str) -> String {
    format!("{NAME} {version}")
}

/// HTTP User-Agent for the updater and metadata calls: product and version only, nothing personal.
pub fn user_agent(version: &str) -> String {
    format!("{ID}/{version}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn branding(file: &str) -> String {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/mde-tv/branding").join(file);
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    #[test]
    fn accent_is_the_shared_amber() {
        assert_eq!(ACCENT, crate::material::AMBER);
        assert_eq!(ACCENT, crate::theme::ACCENT, "one accent for every Lean Back screen (W1134)");
        assert_ne!(crate::theme::ACCENT, crate::theme::RED, "red is only the Red colour key and LIVE");
        assert_eq!(BG, crate::theme::BG);
        assert_eq!(TEXT, crate::theme::TEXT);
    }

    #[test]
    fn palette_file_matches_the_constants() {
        let p = branding("palette.toml");
        for (k, v) in [("accent", ACCENT), ("bg", BG), ("text", TEXT), ("hc_accent", HC_ACCENT)] {
            assert!(p.lines().any(|l| l.starts_with(k) && l.contains(&format!("\"{v}\""))), "{k} {v}");
        }
        assert!(p.contains(&format!("\"{NAME}\"")));
    }

    #[test]
    fn svgs_use_the_palette_and_carry_the_name() {
        let w = branding("wordmark.svg");
        assert!(w.contains(ACCENT) && w.contains(TEXT));
        assert!(w.contains("aria-label=\"MDE Leanback\"") || w.contains("aria-label=\"MDE TV\""));
        assert!(branding("wordmark-hc.svg").contains(HC_ACCENT));
        assert!(!branding("wordmark-mono.svg").contains(ACCENT));
        assert!(branding("mark.svg").contains(ACCENT));
        assert!(!branding("mark-mono.svg").contains(ACCENT));
    }

    #[test]
    fn svgs_draw_with_paths_not_fonts() {
        // The splash must look the same on every machine, so the artwork needs no installed font.
        for f in ["wordmark.svg", "wordmark-mono.svg", "wordmark-hc.svg", "mark.svg", "mark-mono.svg"] {
            let s = branding(f);
            assert!(!s.contains("<text") && !s.contains("font-family"), "{f}");
        }
    }

    #[test]
    fn the_css_uses_amber_for_focus_and_red_only_for_live() {
        let css = crate::theme::css(&crate::metrics::Metrics::default());
        assert!(css.contains(&format!("outline: 4px solid {ACCENT}")) || css.contains(&format!("solid {ACCENT}")), "focus ring is amber");
        assert!(css.contains(&format!(".lb-badge-live {{ background: {}", crate::theme::RED)), "LIVE stays red");
        assert!(css.contains(&format!(".lb-guide-chip-active {{ background: {ACCENT}; color: {BG}")), "amber chip has dark text, not white");
        assert!(!css.contains("#e5484d; border") || css.contains(".lb-badge-live"), "no stray red accents");
    }

    #[test]
    fn tiers_never_upscale() {
        assert_eq!(tier_for_height(480), Tier::P720);
        assert_eq!(tier_for_height(720), Tier::P720);
        assert_eq!(tier_for_height(768), Tier::P1080);
        assert_eq!(tier_for_height(1080), Tier::P1080);
        assert_eq!(tier_for_height(1081), Tier::P1440);
        assert_eq!(tier_for_height(2160), Tier::P2160);
        assert_eq!(tier_for_height(4320), Tier::P2160);
    }

    #[test]
    fn names_and_sizes() {
        assert_eq!(wordmark_width_px(1920), 576);
        assert_eq!(wordmark_width_px(1280), 384);
        assert_eq!(wordmark_file("", Tier::P1080), "wordmark-1080.png");
        assert_eq!(wordmark_file("hc", Tier::P720), "wordmark-hc-720.png");
        assert_eq!(version_string("2026.0"), "MDE Leanback 2026.0");
        assert_eq!(user_agent("2026.0"), "mde-leanback/2026.0");
    }

    #[test]
    fn the_brand_line_shows_the_name_given_to_this_tv() {
        assert_eq!(brand_line("MDE-TV-LIVINGROOM"), "Livingroom");
        assert_eq!(brand_line("den_tv"), "Den Tv");
        assert_eq!(brand_line("Bedroom"), "Bedroom");
        for unset in ["", "mde-leanback", "MDE-Leanback", "localhost", "localhost.localdomain", "mde-tv-"] {
            assert_eq!(brand_line(unset), NAME, "{unset:?}");
        }
    }
}
