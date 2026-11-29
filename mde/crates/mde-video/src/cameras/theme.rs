//! WNY Now design tokens (W960): the single source of truth for colour, type, shape and motion.
//! The map code reads these directly; `css()` turns them into the GTK stylesheet for widgets.
//! Pure and headless, so every rule below is unit-tested (including WCAG contrast of each pair).
//!
//! Spec: `mde-video/EPIC-WNY-NOW.md` section 4.

use super::hazard_colours::HAZARDS;
use super::weather::Severity;

// ---- colour ----------------------------------------------------------------------------------

/// An sRGB colour, channels 0.0..=1.0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgb {
    pub r: f64,
    pub g: f64,
    pub b: f64,
}

impl Rgb {
    pub fn new(r: f64, g: f64, b: f64) -> Self {
        Rgb { r, g, b }
    }

    pub fn from_hex(h: u32) -> Self {
        Rgb { r: ((h >> 16) & 0xff) as f64 / 255.0, g: ((h >> 8) & 0xff) as f64 / 255.0, b: (h & 0xff) as f64 / 255.0 }
    }

    pub fn tuple(self) -> (f64, f64, f64) {
        (self.r, self.g, self.b)
    }

    fn byte(v: f64) -> u32 {
        (v.clamp(0.0, 1.0) * 255.0).round() as u32
    }

    /// `#rrggbb`.
    pub fn css(self) -> String {
        format!("#{:02x}{:02x}{:02x}", Self::byte(self.r), Self::byte(self.g), Self::byte(self.b))
    }

    /// `rgba(r, g, b, a)` for GTK CSS.
    pub fn css_alpha(self, a: f64) -> String {
        format!("rgba({}, {}, {}, {:.2})", Self::byte(self.r), Self::byte(self.g), Self::byte(self.b), a.clamp(0.0, 1.0))
    }
}

pub const BG_BASE: u32 = 0x060a12;
pub const BG_LAND: u32 = 0x0a111c;
pub const BG_WATER: u32 = 0x03060c;
pub const BG_PANEL: u32 = 0x0c1422;
pub const BG_PANEL_RAISED: u32 = 0x111b2d;
pub const ACCENT: u32 = 0x22d3ee;
pub const ACCENT_DIM: u32 = 0x0e7490;
pub const COUNTY: u32 = 0x94a9b8;
pub const ROAD_HWY: u32 = 0x4b6178;
pub const ROAD_MINOR: u32 = 0x2c3a4b;
pub const TEXT_PRIMARY: u32 = 0xe6f1f5;
pub const TEXT_SECONDARY: u32 = 0x9fb3c2;
pub const TEXT_DIM: u32 = 0x64798a;
pub const STATE_LIVE: u32 = 0x22d3ee;
pub const STATE_STALE: u32 = 0xf5b942;
pub const STATE_DOWN: u32 = 0xff5a5f;
pub const ALT_UNKNOWN: u32 = 0x7b8a99;
pub const EMERGENCY: u32 = 0xff2d6f;

/// Alpha values the spec gives to the translucent tokens.
pub const LINE_HAIR_ALPHA: f64 = 0.30;
pub const COAST_ALPHA: f64 = 0.55;
pub const COAST_GLOW_ALPHA: f64 = 0.25;
pub const COUNTY_ALPHA: f64 = 0.18;
/// Everything outside the 50-mile scope is drawn at this brightness.
pub const OUTSIDE_SCOPE: f64 = 0.45;

pub fn c(hex: u32) -> Rgb {
    Rgb::from_hex(hex)
}

/// Airport flight-category colours (VFR, MVFR, IFR, LIFR).
pub fn flight_category(cat: &str) -> Option<Rgb> {
    match cat.to_ascii_uppercase().as_str() {
        "VFR" => Some(c(0x4cd964)),
        "MVFR" => Some(c(0x4a9bff)),
        "IFR" => Some(c(0xff5a52)),
        "LIFR" => Some(c(0xd070ff)),
        _ => None,
    }
}

// ---- WCAG contrast and OKLab/OKLCH -----------------------------------------------------------

fn lin(v: f64) -> f64 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn delin(v: f64) -> f64 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// WCAG relative luminance.
pub fn luminance(c: Rgb) -> f64 {
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// WCAG contrast ratio, 1.0..=21.0.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Black or white, whichever reads better on `fill` (for text over a hazard-coloured band).
pub fn text_on(fill: Rgb) -> Rgb {
    let (black, white) = (Rgb::new(0.0, 0.0, 0.0), Rgb::new(1.0, 1.0, 1.0));
    if contrast(fill, black) >= contrast(fill, white) { black } else { white }
}

#[derive(Debug, Clone, Copy)]
struct Lab {
    l: f64,
    a: f64,
    b: f64,
}

fn to_oklab(c: Rgb) -> Lab {
    let (r, g, b) = (lin(c.r), lin(c.g), lin(c.b));
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    Lab {
        l: 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        a: 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        b: 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    }
}

fn from_oklab(x: Lab) -> Rgb {
    let l = (x.l + 0.3963377774 * x.a + 0.2158037573 * x.b).powi(3);
    let m = (x.l - 0.1055613458 * x.a - 0.0638541728 * x.b).powi(3);
    let s = (x.l - 0.0894841775 * x.a - 1.2914855480 * x.b).powi(3);
    Rgb {
        r: delin(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
        g: delin(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
        b: delin(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s),
    }
}

/// Blend two colours in OKLab (perceptually even), `t` 0..=1.
pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let (x, y) = (to_oklab(a), to_oklab(b));
    let t = t.clamp(0.0, 1.0);
    from_oklab(Lab { l: x.l + (y.l - x.l) * t, a: x.a + (y.a - x.a) * t, b: x.b + (y.b - x.b) * t })
}

/// Lighten `fg` in OKLCH (same hue and chroma) until it reaches `min` contrast against `bg`.
/// Used for hazard colours drawn as text or lines on the dark panels (spec: 3:1).
pub fn lighten_to_contrast(fg: Rgb, bg: Rgb, min: f64) -> Rgb {
    if contrast(fg, bg) >= min {
        return fg;
    }
    let base = to_oklab(fg);
    let mut l = base.l;
    while l < 1.0 {
        l = (l + 0.01).min(1.0);
        // Keep the hue; scale chroma down only if the colour would leave the sRGB gamut.
        let mut k = 1.0;
        let out = loop {
            let cand = from_oklab(Lab { l, a: base.a * k, b: base.b * k });
            let inside = [cand.r, cand.g, cand.b].iter().all(|v| (-0.0005..=1.0005).contains(v));
            if inside || k < 0.05 {
                break cand;
            }
            k -= 0.05;
        };
        if contrast(out, bg) >= min {
            return out;
        }
    }
    Rgb::new(1.0, 1.0, 1.0)
}

// ---- hazards ---------------------------------------------------------------------------------

/// Events the NWS has retired or never listed, mapped to the colour of their nearest current event.
const HAZARD_ALIASES: &[(&str, &str)] = &[
    ("Lake Effect Snow Advisory", "Winter Weather Advisory"),
    ("Lake Effect Snow Watch", "Winter Storm Watch"),
    ("Wind Chill Warning", "Extreme Cold Warning"),
    ("Wind Chill Watch", "Extreme Cold Watch"),
    ("Wind Chill Advisory", "Cold Weather Advisory"),
    ("Hard Freeze Warning", "Freeze Warning"),
];

/// The official NWS map colour for an event name ("Lake Effect Snow Warning" -> #008B8B).
/// `None` for an event the NWS table does not know; use `alert_colour` to fall back by severity.
pub fn hazard_colour(event: &str) -> Option<Rgb> {
    let want = event.trim();
    let find = |name: &str| HAZARDS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, h)| c(*h));
    find(want).or_else(|| HAZARD_ALIASES.iter().find(|(a, _)| a.eq_ignore_ascii_case(want)).and_then(|(_, to)| find(to)))
}

/// Fallback colours when an event is not in the table.
pub fn severity_colour(s: Severity) -> Rgb {
    match s {
        Severity::Extreme => c(0xff3df0),
        Severity::Severe => c(0xff4d4d),
        Severity::Moderate => c(0xff9a3d),
        Severity::Minor | Severity::Unknown => c(0xffd23d),
    }
}

pub fn alert_colour(event: &str, severity: Severity) -> Rgb {
    hazard_colour(event).unwrap_or_else(|| severity_colour(severity))
}

/// The hazard colour made legible as text or a line on `bg.panel` (3:1).
pub fn alert_ink(event: &str, severity: Severity) -> Rgb {
    lighten_to_contrast(alert_colour(event, severity), c(BG_PANEL), 3.0)
}

// ---- aircraft altitude and radar ramps -------------------------------------------------------

const ALT_STOPS: [(f64, u32); 5] = [(0.0, 0xa5f3fc), (5_000.0, 0x22d3ee), (15_000.0, 0x38bdf8), (25_000.0, 0x818cf8), (35_000.0, 0xc084fc)];

/// Aircraft colour by altitude in feet; unknown altitude is a neutral grey.
pub fn altitude_colour(ft: Option<i64>) -> Rgb {
    let Some(ft) = ft else { return c(ALT_UNKNOWN) };
    let f = ft as f64;
    if f <= ALT_STOPS[0].0 {
        return c(ALT_STOPS[0].1);
    }
    for w in ALT_STOPS.windows(2) {
        if f <= w[1].0 {
            return mix(c(w[0].1), c(w[1].1), (f - w[0].0) / (w[1].0 - w[0].0));
        }
    }
    c(ALT_STOPS[4].1)
}

const RADAR_STOPS: [(f64, u32, f64); 5] =
    [(10.0, 0x0e4f5c, 0.45), (20.0, 0x0891b2, 0.60), (30.0, 0x22d3ee, 0.75), (45.0, 0xe0f7ff, 0.85), (55.0, 0xff3df0, 0.90)];

/// Console radar colour and opacity for a reflectivity in dBZ. Nothing shows below 6 dBZ; from 6 the echo
/// fades in to its full first-stop opacity at 10, so a weak echo has a soft edge instead of a hard one.
pub fn radar_colour(dbz: f64) -> (Rgb, f64) {
    if dbz < RADAR_STOPS[0].0 {
        let feather = ((dbz - 6.0) / (RADAR_STOPS[0].0 - 6.0)).clamp(0.0, 1.0);
        return (c(RADAR_STOPS[0].1), RADAR_STOPS[0].2 * feather);
    }
    for w in RADAR_STOPS.windows(2) {
        if dbz <= w[1].0 {
            let t = (dbz - w[0].0) / (w[1].0 - w[0].0);
            return (mix(c(w[0].1), c(w[1].1), t), w[0].2 + (w[1].2 - w[0].2) * t);
        }
    }
    let last = RADAR_STOPS[4];
    (c(last.1), last.2)
}

// ---- day/night tint --------------------------------------------------------------------------

/// How far the console has moved into night: 0.0 by day, 1.0 deep night.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tint {
    pub night: f64,
}

/// Twilight length used for the ease at sunset and sunrise.
pub const TWILIGHT_MIN: f64 = 40.0;

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `minute` is minutes after local midnight; `sun` is (sunrise, sunset) in the same unit
/// (`layers::sun_times`). Without a sun time (polar day or night) the tint is by the clock
/// (night from 21:00 to 06:00), so the console still dims.
pub fn tint(minute: f64, sun: Option<(f64, f64)>) -> Tint {
    let m = minute.rem_euclid(1440.0);
    let (rise, set) = sun.unwrap_or((360.0, 1260.0));
    let night = if m >= set {
        smooth((m - set) / TWILIGHT_MIN)
    } else if m < rise {
        // Before dawn: the reverse ease over the last TWILIGHT_MIN minutes before sunrise.
        1.0 - smooth((m - (rise - TWILIGHT_MIN)) / TWILIGHT_MIN)
    } else {
        0.0
    };
    Tint { night }
}

impl Tint {
    /// Overall brightness factor: 1.0 by day, 0.72 at night.
    pub fn brightness(self) -> f64 {
        1.0 - 0.28 * self.night
    }

    /// The colour as it should be drawn now: dimmer and slightly warmer at night.
    pub fn apply(self, col: Rgb) -> Rgb {
        let k = self.brightness();
        let (rm, bm) = (1.0 + 0.04 * self.night, 1.0 - 0.10 * self.night);
        Rgb::new((col.r * k * rm).min(1.0), col.g * k, (col.b * k * bm).min(1.0))
    }
}

// ---- type, shape, motion ---------------------------------------------------------------------

pub const FONT_DATA: &str = "JetBrainsMono Nerd Font";
/// The bundled Rubik files register as "Rubik Light" in fontconfig; `text::HERO` and the CSS try both.
pub const FONT_HERO: &str = "Rubik";
pub const FONT_PROSE: &str = "Inter";

/// Base sizes at 1080p; `Type::px` scales them with the output height.
pub const SZ_HERO: f64 = 112.0;
pub const SZ_HUD_BIG: f64 = 40.0;
pub const SZ_CARD_TITLE: f64 = 24.0;
pub const SZ_LABEL: f64 = 18.0;
pub const SZ_DATA: f64 = 22.0;
pub const SZ_MAP: f64 = 16.0;
pub const SZ_TICKER: f64 = 26.0;
pub const SZ_PROSE: f64 = 22.0;
/// Units (°F, mph, min, ft) are drawn at this fraction of their number, at this opacity.
pub const UNIT_SIZE: f64 = 0.60;
pub const UNIT_ALPHA: f64 = 0.55;
/// Label tracking (UPPERCASE labels and headers), as a fraction of the size.
pub const TRACKING: f64 = 0.08;

/// Pixel sizes for one output. `scale` is `output_height / 1080`, clamped like
/// `mde_leanback::metrics` (0.6..=3.0) so the map and the CSS text always agree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Type {
    pub scale: f64,
}

impl Type {
    pub fn for_output(height: i32) -> Self {
        Type { scale: (height as f64 / 1080.0).clamp(0.6, 3.0) }
    }

    pub fn px(self, base: f64) -> f64 {
        (base * self.scale).round().max(1.0)
    }

    /// 8 px grid, scaled.
    pub fn space(self, n: f64) -> f64 {
        (8.0 * n * self.scale).round()
    }

    /// Hairline width: 1 px at 1080p, never below 1.
    pub fn hairline(self) -> f64 {
        self.scale.round().max(1.0)
    }

    pub fn chamfer_card(self) -> f64 {
        (10.0 * self.scale).round()
    }

    pub fn chamfer_tile(self) -> f64 {
        (6.0 * self.scale).round()
    }
}

pub const PIN_CAMERA: f64 = 30.0;
pub const PIN_FEED: f64 = 24.0;
pub const PIN_CLUSTER: f64 = 34.0;
pub const BRACKET_ARM: f64 = 14.0;
pub const LUCIDE_STROKE: f64 = 1.5;

/// Durations in milliseconds.
pub const DUR_QUICK: u32 = 180;
pub const DUR_BASE: u32 = 280;
pub const DUR_WIPE: u32 = 450;
pub const DUR_FLY: u32 = 1200;
pub const DUR_ZOOM: u32 = 600;
pub const DUR_CROSSFADE: u32 = 300;
pub const DUR_ROLL: u32 = 400;
pub const DUR_FLASH: u32 = 600;
pub const TYPE_ON_MS_PER_CHAR: u32 = 25;
pub const TREND_ARROW_SECS: u32 = 60;
pub const SWEEP_SECS: f64 = 8.0;
pub const BREATH_SECS: f64 = 3.0;
pub const BLINK_HZ: f64 = 1.0;

// ---- generated GTK CSS -----------------------------------------------------------------------

/// The stylesheet for the widgets (HUD, sheet, cards, hints). Everything on the map itself is drawn
/// from the tokens above, so there is one place to change a colour.
pub fn css(t: Type, tint: Tint) -> String {
    let k = |hex: u32| tint.apply(c(hex)).css();
    let (hair, line) = (c(ACCENT).css_alpha(LINE_HAIR_ALPHA), t.hairline());
    let ch = t.chamfer_tile();
    format!(
        r#"
.wn-root {{ background-color: {base}; color: {text}; font-family: "{prose}", sans-serif; font-size: {prose_px}px; }}
.wn-hud, .wn-sheet, .wn-card, .wn-keycard {{ background-color: {panel}; color: {text}; border: {line}px solid {hair}; border-radius: 0; }}
.wn-hud {{ border-width: 0 0 {line}px 0; padding: 0 {sp2}px; min-height: {hud_h}px; }}
.wn-sheet {{ border-width: {line}px 0 0 0; padding: {sp2}px; }}
.wn-card {{ padding: {sp2}px; }}
.wn-keycard {{ padding: {sp}px {sp2}px; }}
.wn-label {{ font-family: "{data}", monospace; font-weight: 500; font-size: {label_px}px; letter-spacing: {track}px; color: {text2}; }}
.wn-title {{ font-family: "{data}", monospace; font-weight: 600; font-size: {title_px}px; letter-spacing: {track_t}px; color: {accent}; }}
.wn-data {{ font-family: "{data}", monospace; font-size: {data_px}px; font-feature-settings: "tnum", "zero"; color: {text}; }}
.wn-hud-big {{ font-family: "{hero}", "Rubik Light", sans-serif; font-size: {hudbig_px}px; color: {text}; }}
.wn-hero {{ font-family: "{hero}", "Rubik Light", sans-serif; font-weight: 300; font-size: {hero_px}px; color: {text}; }}
.wn-prose {{ font-family: "{prose}", sans-serif; font-size: {prose_px}px; color: {text}; }}
.wn-dim {{ color: {dim}; }}
.wn-unit {{ font-size: 60%; opacity: {unit_a}; }}
.wn-live {{ color: {live}; }} .wn-stale {{ color: {stale}; }} .wn-down {{ color: {down}; }}
.wn-tab {{ font-family: "{data}", monospace; font-size: {label_px}px; color: {accent_dim}; padding: {sp}px {sp2}px; border-radius: 0; background: none; border: none; }}
.wn-tab:checked, .wn-tab.selected {{ color: {accent}; background-color: {raised}; }}
.wn-tile {{ background-color: {raised}; border: {line}px solid {hair}; border-radius: {ch}px; padding: {sp}px; }}
.wn-tile:focus, .wn-tile.focused {{ border-color: {accent}; }}
"#,
        base = k(BG_BASE),
        panel = k(BG_PANEL),
        raised = k(BG_PANEL_RAISED),
        text = k(TEXT_PRIMARY),
        text2 = k(TEXT_SECONDARY),
        dim = k(TEXT_DIM),
        accent = k(ACCENT),
        accent_dim = k(ACCENT_DIM),
        live = k(STATE_LIVE),
        stale = k(STATE_STALE),
        down = k(STATE_DOWN),
        data = FONT_DATA,
        hero = FONT_HERO,
        prose = FONT_PROSE,
        hero_px = t.px(SZ_HERO),
        hudbig_px = t.px(SZ_HUD_BIG),
        title_px = t.px(SZ_CARD_TITLE),
        label_px = t.px(SZ_LABEL),
        data_px = t.px(SZ_DATA),
        prose_px = t.px(SZ_PROSE),
        track = (SZ_LABEL * TRACKING * t.scale).round(),
        track_t = (SZ_CARD_TITLE * TRACKING * t.scale).round(),
        unit_a = UNIT_ALPHA,
        sp = t.space(1.0),
        sp2 = t.space(2.0),
        hud_h = t.px(64.0),
        line = line,
        hair = hair,
        ch = ch,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_and_surface_pair_meets_wcag_aa() {
        let surfaces = [c(BG_BASE), c(BG_PANEL), c(BG_PANEL_RAISED)];
        for s in surfaces {
            for (name, fg, min) in [
                ("primary", TEXT_PRIMARY, 4.5),
                ("secondary", TEXT_SECONDARY, 4.5),
                ("accent", ACCENT, 4.5),
                // Large text and decoration only (spec): 3:1.
                ("dim", TEXT_DIM, 3.0),
                ("accent.dim", ACCENT_DIM, 3.0),
                ("live", STATE_LIVE, 3.0),
                ("stale", STATE_STALE, 3.0),
                ("down", STATE_DOWN, 3.0),
                ("emergency", EMERGENCY, 3.0),
                ("alt unknown", ALT_UNKNOWN, 3.0),
            ] {
                let r = contrast(c(fg), s);
                assert!(r >= min, "{name} on {}: {r:.2} < {min}", s.css());
            }
        }
        for (ft, _) in ALT_STOPS {
            assert!(contrast(altitude_colour(Some(ft as i64)), c(BG_BASE)) >= 3.0, "{ft} ft");
        }
    }

    #[test]
    fn contrast_maths_matches_the_wcag_reference_values() {
        let (b, w) = (Rgb::new(0.0, 0.0, 0.0), Rgb::new(1.0, 1.0, 1.0));
        assert!((contrast(b, w) - 21.0).abs() < 1e-9);
        assert!((contrast(w, w) - 1.0).abs() < 1e-9);
        assert_eq!(text_on(c(0xFFFF00)), b, "dark text on yellow");
        assert_eq!(text_on(c(0x8B0000)), w, "light text on dark red");
    }

    #[test]
    fn the_nws_table_is_complete_and_the_lake_effect_warning_is_dark_cyan() {
        assert_eq!(HAZARDS.len(), 111);
        assert_eq!(hazard_colour("Lake Effect Snow Warning").unwrap().css(), "#008b8b");
        assert_eq!(hazard_colour("tornado warning").unwrap().css(), "#ff0000", "case-insensitive");
        assert_eq!(hazard_colour("Small Craft Advisory").unwrap().css(), "#d8bfd8");
        assert!(hazard_colour("Made Up Event").is_none());
        // Events the NWS table lacks resolve through a documented alias.
        assert_eq!(hazard_colour("Lake Effect Snow Advisory"), hazard_colour("Winter Weather Advisory"));
        assert_eq!(hazard_colour("Wind Chill Warning"), hazard_colour("Extreme Cold Warning"));
        assert_eq!(alert_colour("Made Up Event", Severity::Extreme).css(), "#ff3df0");
        assert_eq!(alert_colour("Made Up Event", Severity::Minor).css(), "#ffd23d");
    }

    #[test]
    fn every_hazard_colour_is_legible_as_text_on_the_panel_and_its_label_is_black_or_white() {
        let panel = c(BG_PANEL);
        for (name, hex) in HAZARDS {
            let ink = lighten_to_contrast(c(*hex), panel, 3.0);
            assert!(contrast(ink, panel) >= 3.0, "{name}: {:.2}", contrast(ink, panel));
            let fill = c(*hex);
            let t = text_on(fill);
            assert!(contrast(fill, t) >= 4.5, "{name} band text {:.2}", contrast(fill, t));
        }
        // A colour that already reads is left alone; a too-dark one keeps its hue but gets lighter.
        assert_eq!(lighten_to_contrast(c(0xFFFF00), panel, 3.0), c(0xFFFF00));
        let dark = lighten_to_contrast(c(0x8B0000), panel, 3.0);
        assert!(luminance(dark) > luminance(c(0x8B0000)) && dark.r > dark.g && dark.r > dark.b);
    }

    #[test]
    fn altitude_ramp_runs_cyan_to_violet_and_unknown_is_grey() {
        assert_eq!(altitude_colour(Some(0)).css(), "#a5f3fc");
        assert_eq!(altitude_colour(Some(5_000)).css(), "#22d3ee");
        assert_eq!(altitude_colour(Some(35_000)).css(), "#c084fc");
        assert_eq!(altitude_colour(Some(50_000)).css(), "#c084fc");
        assert_eq!(altitude_colour(None).css(), "#7b8a99");
        let mid = altitude_colour(Some(10_000));
        assert_ne!(mid.css(), "#22d3ee");
        assert_ne!(mid.css(), "#38bdf8");
    }

    #[test]
    fn radar_ramp_is_transparent_below_six_dbz_feathers_in_to_ten_and_is_hot_magenta_at_the_top() {
        assert_eq!(radar_colour(5.0).1, 0.0);
        let soft = radar_colour(8.0).1;
        assert!(soft > 0.0 && soft < 0.45, "a weak echo fades in rather than starting hard: {soft}");
        assert!((radar_colour(10.0).1 - 0.45).abs() < 1e-9);
        assert_eq!(radar_colour(30.0).0.css(), "#22d3ee");
        let (top, a) = radar_colour(70.0);
        assert_eq!(top.css(), "#ff3df0");
        assert!((a - 0.90).abs() < 1e-9);
        // Opacity never decreases as the echo gets stronger.
        let mut last = 0.0;
        for d in 10..=60 {
            let a = radar_colour(d as f64).1;
            assert!(a >= last - 1e-9, "{d} dBZ");
            last = a;
        }
    }

    #[test]
    fn tint_is_day_at_noon_dusk_in_between_and_full_night_at_midnight() {
        let sun = Some((420.0, 1020.0)); // sunrise 7:00, sunset 17:00
        assert_eq!(tint(12.0 * 60.0, sun).night, 0.0);
        assert_eq!(tint(1020.0, sun).night, 0.0, "exactly at sunset it has not started");
        let mid = tint(1020.0 + 20.0, sun).night;
        assert!(mid > 0.3 && mid < 0.7, "half way through twilight: {mid}");
        assert_eq!(tint(1020.0 + 40.0, sun).night, 1.0);
        assert_eq!(tint(0.0, sun).night, 1.0, "midnight");
        // Dawn is the reverse: fully dark 40 min before sunrise, day at sunrise.
        assert_eq!(tint(420.0 - 40.0, sun).night, 1.0);
        assert_eq!(tint(420.0, sun).night, 0.0);
        let dawn = tint(420.0 - 20.0, sun).night;
        assert!(dawn > 0.3 && dawn < 0.7);
        // No sun time (polar): by the clock.
        assert_eq!(tint(12.0 * 60.0, None).night, 0.0);
        assert_eq!(tint(23.0 * 60.0, None).night, 1.0);
    }

    #[test]
    fn night_dims_and_warms_but_day_is_untouched() {
        let col = c(0x22d3ee);
        assert_eq!(Tint { night: 0.0 }.apply(col), col);
        let n = Tint { night: 1.0 }.apply(col);
        assert!((Tint { night: 1.0 }.brightness() - 0.72).abs() < 1e-9);
        assert!(n.g < col.g, "dimmer");
        assert!(n.b < col.b * 0.72 + 1e-9, "blue cut harder");
        // The nightly console must still meet AA for primary text.
        let night = Tint { night: 1.0 };
        assert!(contrast(night.apply(c(TEXT_PRIMARY)), night.apply(c(BG_PANEL))) >= 4.5);
    }

    #[test]
    fn type_scale_follows_output_height_and_is_bounded() {
        let t = Type::for_output(1080);
        assert_eq!(t.px(SZ_HERO), 112.0);
        assert_eq!(t.hairline(), 1.0);
        assert_eq!(Type::for_output(2160).px(SZ_LABEL), 36.0);
        assert_eq!(Type::for_output(768).px(SZ_DATA), (22.0f64 * 768.0 / 1080.0).round());
        assert_eq!(Type::for_output(10).scale, 0.6);
        assert_eq!(Type::for_output(100_000).scale, 3.0);
        assert!(Type::for_output(1).hairline() >= 1.0);
        assert_eq!(t.space(2.0), 16.0);
    }

    #[test]
    fn css_names_every_family_and_scales_with_the_output() {
        let day = Tint { night: 0.0 };
        let a = css(Type::for_output(1080), day);
        let b = css(Type::for_output(2160), day);
        for f in [FONT_DATA, FONT_HERO, FONT_PROSE] {
            assert!(a.contains(f), "{f}");
        }
        assert!(a.contains("font-size: 112px"), "hero at 1080p");
        assert!(b.contains("font-size: 224px"), "hero at 4K");
        assert!(a.contains("#060a12") && a.contains("#0c1422"));
        assert!(a.contains("border-radius: 0"), "chamfers are drawn, not CSS-rounded");
        assert!(!a.contains("{{") && !a.contains("}}"), "no unescaped format braces");
        // Night changes the colours the widgets use.
        assert_ne!(a, css(Type::for_output(1080), Tint { night: 1.0 }));
    }

    #[test]
    fn flight_categories_and_css_helpers() {
        assert_eq!(flight_category("ifr").unwrap().css(), "#ff5a52");
        assert!(flight_category("???").is_none());
        assert_eq!(c(0x22d3ee).css(), "#22d3ee");
        assert_eq!(c(0x22d3ee).css_alpha(0.3), "rgba(34, 211, 238, 0.30)");
    }
}
