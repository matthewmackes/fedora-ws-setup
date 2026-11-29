//! Map and HUD text through Pango (W961). Replaces the old cairo "toy" text API and its guessed
//! 0.6 em glyph width: layouts are measured, so label collision uses real sizes; a missing
//! family falls back to the next candidate; and tabular, slashed-zero digits come from
//! OpenType features. Works headless (no display) through an image-surface context, so it is
//! unit-tested.

use super::labels::Measure;
use super::theme::{FONT_DATA, FONT_HERO, FONT_PROSE, TRACKING, UNIT_ALPHA, UNIT_SIZE};
use gtk4::pango::{self, prelude::*};

/// One entry of the type scale: which families to try (in order), weight, tracking, features.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    pub families: &'static [&'static str],
    pub weight: pango::Weight,
    /// Extra letter spacing as a fraction of the size (UPPERCASE labels use `TRACKING`).
    pub tracking: f64,
    /// OpenType features, e.g. "tnum, zero".
    pub features: &'static str,
    pub upper: bool,
}

/// The bundled Rubik files register as "Rubik Light" in fontconfig, so both names are tried.
const HERO_FAMILIES: &[&str] = &[FONT_HERO, "Rubik Light", "Inter", "Sans"];
const DATA_FAMILIES: &[&str] = &[FONT_DATA, "JetBrainsMono NF", "JetBrains Mono", "IBM Plex Mono", "Monospace"];
const PROSE_FAMILIES: &[&str] = &[FONT_PROSE, "Selawik", "Sans"];

pub const HERO: Face = Face { families: HERO_FAMILIES, weight: pango::Weight::Light, tracking: 0.0, features: "tnum", upper: false };
pub const HUD_BIG: Face = Face { families: HERO_FAMILIES, weight: pango::Weight::Normal, tracking: 0.0, features: "tnum", upper: false };
pub const CARD_TITLE: Face = Face { families: DATA_FAMILIES, weight: pango::Weight::Semibold, tracking: TRACKING, features: "tnum, zero", upper: true };
pub const LABEL: Face = Face { families: DATA_FAMILIES, weight: pango::Weight::Medium, tracking: TRACKING, features: "tnum, zero", upper: true };
pub const DATA: Face = Face { families: DATA_FAMILIES, weight: pango::Weight::Normal, tracking: 0.0, features: "tnum, zero", upper: false };
/// Map labels: place names stay in sentence case (spec Q24).
pub const MAP: Face = Face { families: DATA_FAMILIES, weight: pango::Weight::Medium, tracking: 0.0, features: "tnum, zero", upper: false };
pub const TICKER: Face = Face { families: DATA_FAMILIES, weight: pango::Weight::Bold, tracking: 0.0, features: "tnum, zero", upper: false };
pub const PROSE: Face = Face { families: PROSE_FAMILIES, weight: pango::Weight::Normal, tracking: 0.0, features: "", upper: false };

/// The first wanted family that is installed (case-insensitive), or `None`.
pub fn pick_family(available: &[String], wanted: &[&str]) -> Option<String> {
    wanted.iter().find_map(|w| available.iter().find(|a| a.eq_ignore_ascii_case(w)).cloned())
}

/// A Pango context that needs no display: an image-surface cairo context's font map.
pub fn headless_context() -> pango::Context {
    let surface = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, 1, 1).expect("1x1 surface");
    let cr = gtk4::cairo::Context::new(&surface).expect("cairo context");
    pangocairo::functions::create_context(&cr)
}

/// Installed family names for a context.
pub fn families(ctx: &pango::Context) -> Vec<String> {
    ctx.font_map().map(|m| m.list_families().iter().map(|f| f.name().to_string()).collect()).unwrap_or_default()
}

/// The family `face` will really use in this context. Falls back to the last candidate's generic
/// alias when none is installed, so text still draws.
pub fn resolve_family(ctx: &pango::Context, face: &Face) -> String {
    pick_family(&families(ctx), face.families).unwrap_or_else(|| face.families.last().copied().unwrap_or("Sans").to_string())
}

pub fn font_description(ctx: &pango::Context, face: &Face, size_px: f64) -> pango::FontDescription {
    let mut d = pango::FontDescription::new();
    d.set_family(&resolve_family(ctx, face));
    d.set_weight(face.weight);
    d.set_absolute_size(size_px * pango::SCALE as f64);
    d
}

fn attrs(face: &Face, size_px: f64) -> pango::AttrList {
    let list = pango::AttrList::new();
    if !face.features.is_empty() {
        list.insert(pango::AttrFontFeatures::new(face.features));
    }
    if face.tracking > 0.0 {
        list.insert(pango::AttrInt::new_letter_spacing((face.tracking * size_px * pango::SCALE as f64).round() as i32));
    }
    list
}

/// A ready layout: the text (uppercased for labels), the face and tracking applied.
pub fn layout(ctx: &pango::Context, text: &str, face: &Face, size_px: f64) -> pango::Layout {
    let l = pango::Layout::new(ctx);
    l.set_font_description(Some(&font_description(ctx, face, size_px)));
    l.set_attributes(Some(&attrs(face, size_px)));
    if face.upper {
        l.set_text(&text.to_uppercase());
    } else {
        l.set_text(text);
    }
    l
}

/// Pixel (width, height) of a laid-out text.
pub fn size_px(l: &pango::Layout) -> (f64, f64) {
    let (w, h) = l.pixel_size();
    (w as f64, h as f64)
}

/// Measured width of `text` in `face` at `size_px`.
pub fn measure(ctx: &pango::Context, text: &str, face: &Face, size_px: f64) -> f64 {
    size_px_of(&layout(ctx, text, face, size_px)).0
}

fn size_px_of(l: &pango::Layout) -> (f64, f64) {
    // Logical extents in Pango units give sub-pixel accuracy (pixel_size rounds up).
    let (_, logical) = l.extents();
    (logical.width() as f64 / pango::SCALE as f64, logical.height() as f64 / pango::SCALE as f64)
}

/// Measures with real fonts; plugs into the label placer.
pub struct PangoMeasure {
    pub ctx: pango::Context,
    pub face: Face,
}

impl PangoMeasure {
    pub fn headless(face: Face) -> Self {
        PangoMeasure { ctx: headless_context(), face }
    }
}

impl Measure for PangoMeasure {
    fn width(&self, text: &str, size_px: f64) -> f64 {
        measure(&self.ctx, text, &self.face, size_px)
    }

    fn height(&self, size_px: f64) -> f64 {
        size_px_of(&layout(&self.ctx, "Mg", &self.face, size_px)).1
    }
}

/// A measurer that remembers widths, so re-placing labels on every frame of a zoom ease costs a map
/// lookup per label instead of a Pango layout.
pub struct CachedMeasure<M: Measure> {
    inner: M,
    widths: std::cell::RefCell<std::collections::HashMap<(String, u32), f64>>,
    misses: std::cell::Cell<usize>,
}

impl<M: Measure> CachedMeasure<M> {
    pub fn new(inner: M) -> Self {
        CachedMeasure { inner, widths: Default::default(), misses: std::cell::Cell::new(0) }
    }

    /// How many widths were actually measured (cache misses).
    pub fn misses(&self) -> usize {
        self.misses.get()
    }
}

impl<M: Measure> Measure for CachedMeasure<M> {
    fn width(&self, text: &str, size_px: f64) -> f64 {
        let key = (text.to_string(), (size_px * 10.0).round() as u32);
        if let Some(w) = self.widths.borrow().get(&key) {
            return *w;
        }
        self.misses.set(self.misses.get() + 1);
        let w = self.inner.width(text, size_px);
        self.widths.borrow_mut().insert(key, w);
        w
    }

    fn height(&self, size_px: f64) -> f64 {
        self.inner.height(size_px)
    }
}

/// Pango markup for a value with a smaller, dimmer unit: `unit_markup("48", "°F")`.
/// The unit is 60 % of the value's size at 55 % opacity (spec Q28); both parts are escaped.
pub fn unit_markup(value: &str, unit: &str) -> String {
    if unit.is_empty() {
        return escape(value);
    }
    format!(
        "{}<span size=\"{}%\" alpha=\"{}%\"> {}</span>",
        escape(value),
        (UNIT_SIZE * 100.0).round() as u32,
        (UNIT_ALPHA * 100.0).round() as u32,
        escape(unit)
    )
}

/// Escape text for Pango markup.
pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_first_installed_family_wins_and_matching_ignores_case() {
        let have = names(&["Inter", "Rubik Light", "DejaVu Sans Mono"]);
        assert_eq!(pick_family(&have, &["Rubik", "Rubik Light", "Sans"]).as_deref(), Some("Rubik Light"), "the bundled Rubik registers under this name");
        assert_eq!(pick_family(&have, &["inter"]).as_deref(), Some("Inter"));
        assert_eq!(pick_family(&have, &["Nope", "Nada"]), None);
        assert_eq!(pick_family(&[], &["Inter"]), None);
        // The data face prefers the bundled JetBrains Mono, then the system one.
        assert_eq!(pick_family(&names(&["JetBrains Mono", "Inter"]), DATA.families).as_deref(), Some("JetBrains Mono"));
    }

    #[test]
    fn every_face_lists_a_generic_last_resort_so_text_always_draws() {
        for f in [HERO, HUD_BIG, CARD_TITLE, LABEL, DATA, MAP, TICKER, PROSE] {
            let last = f.families.last().unwrap();
            assert!(["Sans", "Monospace"].contains(last), "{f:?}");
        }
        // With no listed family installed, resolution still returns something drawable.
        let ctx = headless_context();
        let f = Face { families: &["Definitely Not Installed", "Sans"], ..DATA };
        assert_eq!(resolve_family(&ctx, &f), "Sans");
    }

    #[test]
    fn measured_width_is_real_not_the_old_guess() {
        let m = PangoMeasure::headless(MAP);
        let w = m.width("POE2449", 16.0);
        assert!(w > 20.0, "text has width: {w}");
        // The guess is 0.6 em per character; a proportional face is not that for narrow letters.
        let prose = PangoMeasure::headless(PROSE);
        let (narrow, wide) = (prose.width("iiiiiii", 20.0), prose.width("WWWWWWW", 20.0));
        assert!(wide > narrow * 1.5, "a proportional face distinguishes i from W: {narrow} vs {wide}");
        assert!((wide - super::super::labels::mono_width("WWWWWWW", 20.0)).abs() > 1.0, "differs from the 0.6 em guess");
        // Width scales with size, and an empty string is zero wide.
        assert!(m.width("ABC", 32.0) > m.width("ABC", 16.0) * 1.8);
        assert_eq!(m.width("", 16.0), 0.0);
    }

    #[test]
    fn labels_are_uppercased_and_tracked_but_place_names_are_not() {
        let ctx = headless_context();
        let l = layout(&ctx, "Peace Bridge", &LABEL, 18.0);
        assert_eq!(l.text(), "PEACE BRIDGE");
        let m = layout(&ctx, "Peace Bridge", &MAP, 18.0);
        assert_eq!(m.text(), "Peace Bridge", "sentence case on the map");
        // Tracking widens a label against the same text untracked.
        let plain = Face { tracking: 0.0, ..LABEL };
        assert!(measure(&ctx, "Peace Bridge", &LABEL, 18.0) > measure(&ctx, "Peace Bridge", &plain, 18.0));
    }

    #[test]
    fn tabular_digits_make_numbers_line_up() {
        // With "tnum" every digit is the same width, so 1111 and 8888 measure alike in any face
        // that has the feature (the monospace data face always does).
        let m = PangoMeasure::headless(DATA);
        assert!((m.width("1111", 22.0) - m.width("8888", 22.0)).abs() < 0.01);
    }

    #[test]
    fn height_is_positive_and_grows_with_the_size() {
        let m = PangoMeasure::headless(MAP);
        assert!(m.height(16.0) > 10.0 && m.height(32.0) > m.height(16.0) * 1.8);
    }

    #[test]
    fn the_width_cache_measures_each_string_and_size_once() {
        let m = CachedMeasure::new(PangoMeasure::headless(MAP));
        let w1 = m.width("Niagara Falls", 17.0);
        let w2 = m.width("Niagara Falls", 17.0);
        assert_eq!(w1, w2);
        assert_eq!(m.misses(), 1, "the repeat is a hit");
        m.width("Niagara Falls", 20.0);
        m.width("Lockport", 17.0);
        assert_eq!(m.misses(), 3, "another size and another string are new");
        assert!(m.height(17.0) > 0.0);
        // The cached number equals the real one.
        assert_eq!(m.width("Lockport", 17.0), PangoMeasure::headless(MAP).width("Lockport", 17.0));
    }

    #[test]
    fn units_are_smaller_dimmer_and_escaped() {
        assert_eq!(unit_markup("48", "°F"), "48<span size=\"60%\" alpha=\"55%\"> °F</span>");
        assert_eq!(unit_markup("A&B", "<mi>"), "A&amp;B<span size=\"60%\" alpha=\"55%\"> &lt;mi&gt;</span>");
        assert_eq!(unit_markup("12", ""), "12");
        // The markup is valid Pango.
        let ctx = headless_context();
        let l = pango::Layout::new(&ctx);
        l.set_markup(&unit_markup("20", "min"));
        assert_eq!(l.text(), "20 min");
    }

    #[test]
    fn the_label_placer_uses_the_measurer_it_is_given() {
        use super::super::labels::{want_for, GuessWidth};
        let real = PangoMeasure::headless(MAP);
        let a = want_for(&real, "Niagara Falls Blvd", 16.0, 100.0, 100.0, 0);
        let b = want_for(&GuessWidth, "Niagara Falls Blvd", 16.0, 100.0, 100.0, 0);
        assert!(a.w > 0.0 && b.w > 0.0);
        assert!((a.w - b.w).abs() > 0.5, "measured and guessed differ: {} vs {}", a.w, b.w);
    }
}
