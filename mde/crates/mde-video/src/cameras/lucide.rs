//! Lucide icons (W962), https://lucide.dev, ISC licence (`mde/assets/icons/lucide/LICENSE`).
//! The SVGs are vendored unmodified and compiled in, then recoloured per request (stroke colour,
//! stroke width, optional fill) and rasterised with resvg at any size, so one icon language serves
//! the whole screen. Replaces Font-GIS, Font Awesome and the Unicode symbols.
//!
//! Note: the spec suggested `mde_theme::icons::raster_svg`; it clamps to 16..128 px and returns
//! PNG bytes, so resvg is used directly for exact sizes and premultiplied pixels.

use super::theme::Rgb;
use std::collections::HashMap;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        /// Every vendored icon name.
        pub const NAMES: &[&str] = &[$($name),*];

        fn source(name: &str) -> Option<&'static str> {
            match name {
                $($name => Some(include_str!(concat!("../../../../assets/icons/lucide/", $name, ".svg"))),)*
                _ => None,
            }
        }
    };
}

icons!(
    "cctv", "car-front", "cloud-sun", "mountain", "anchor", "building-2", "shield", "flame", "radio", "plane", "plane-landing",
    "plane-takeoff", "tower-control", "landmark", "house", "crosshair", "sun", "moon", "cloud", "cloud-moon", "cloud-drizzle",
    "cloud-rain", "cloud-snow", "snowflake", "cloud-lightning", "cloud-fog", "wind", "thermometer", "droplets", "sunrise", "sunset",
    "navigation-2", "waves", "sailboat", "tornado", "user-round-search", "siren", "triangle-alert", "activity", "gauge", "newspaper",
    "radar", "menu", "settings", "play", "pause", "maximize", "info", "list-ordered", "zoom-in", "zoom-out", "keyboard", "external-link",
    "clock", "trending-up", "trending-down", "chevron-up", "chevron-down", "map-pin"
);

/// The Lucide plane points north-east, so a heading of `track` degrees needs this rotation (radians).
pub fn plane_rotation(track_deg: f64) -> f64 {
    (track_deg - 45.0).to_radians()
}

/// What to draw: which icon, how big, in what colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spec<'a> {
    pub name: &'a str,
    pub px: u32,
    pub colour: Rgb,
    /// 0.0..=1.0 opacity of the stroke.
    pub alpha: f64,
    /// Stroke width in the icon's 24-unit space (1.5 at every size: it scales with the icon).
    pub stroke: f64,
    /// Optional fill (colour, opacity), e.g. the lightly filled aircraft.
    pub fill: Option<(Rgb, f64)>,
}

impl<'a> Spec<'a> {
    pub fn new(name: &'a str, px: u32, colour: Rgb) -> Self {
        Spec { name, px, colour, alpha: 1.0, stroke: super::theme::LUCIDE_STROKE, fill: None }
    }

    pub fn filled(mut self, colour: Rgb, alpha: f64) -> Self {
        self.fill = Some((colour, alpha));
        self
    }

    pub fn alpha(mut self, a: f64) -> Self {
        self.alpha = a;
        self
    }

    pub fn stroke(mut self, s: f64) -> Self {
        self.stroke = s;
        self
    }

    fn key(&self) -> Key {
        let q = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let f = self.fill.map(|(c, a)| (q(c.r), q(c.g), q(c.b), q(a)));
        Key {
            name: self.name.to_string(),
            px: self.px,
            rgb: (q(self.colour.r), q(self.colour.g), q(self.colour.b)),
            alpha: q(self.alpha),
            stroke_x100: (self.stroke * 100.0).round() as u32,
            fill: f,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    name: String,
    px: u32,
    rgb: (u8, u8, u8),
    alpha: u8,
    stroke_x100: u32,
    fill: Option<(u8, u8, u8, u8)>,
}

/// The icon's SVG with its colour, stroke width and fill replaced. `None` for an unknown name.
pub fn svg(spec: &Spec) -> Option<String> {
    let mut s = source(spec.name)?.to_string();
    let stroke = format!("stroke=\"{}\" stroke-opacity=\"{:.2}\"", spec.colour.css(), spec.alpha.clamp(0.0, 1.0));
    s = s.replace("stroke=\"currentColor\"", &stroke);
    s = s.replace("stroke-width=\"2\"", &format!("stroke-width=\"{}\"", trim(spec.stroke)));
    if let Some((c, a)) = spec.fill {
        // The first `fill="none"` is the root element's; shapes that set their own fill keep it.
        s = s.replacen("fill=\"none\"", &format!("fill=\"{}\" fill-opacity=\"{:.2}\"", c.css(), a.clamp(0.0, 1.0)), 1);
    }
    Some(s)
}

fn trim(v: f64) -> String {
    let t = format!("{v:.2}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A rasterised icon: `px` x `px`, premultiplied RGBA8.
#[derive(Debug, Clone, PartialEq)]
pub struct Raster {
    pub px: u32,
    pub rgba: Vec<u8>,
}

impl Raster {
    /// Total opacity (for tests and "is anything drawn").
    pub fn alpha_sum(&self) -> u64 {
        self.rgba.chunks_exact(4).map(|p| p[3] as u64).sum()
    }

    pub fn alpha_at(&self, x: u32, y: u32) -> u8 {
        self.rgba[((y * self.px + x) * 4 + 3) as usize]
    }

    /// Bytes in cairo's `ARgb32` order (little-endian B, G, R, A, premultiplied), for drawing from a
    /// `cairo::ImageSurface`.
    pub fn to_cairo_argb32(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.rgba.len());
        for p in self.rgba.chunks_exact(4) {
            out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
        out
    }
}

/// Rasterise a spec at its size. `None` for an unknown icon or a zero size.
pub fn rasterise(spec: &Spec) -> Option<Raster> {
    if spec.px == 0 {
        return None;
    }
    let doc = svg(spec)?;
    let tree = resvg::usvg::Tree::from_str(&doc, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(spec.px, spec.px)?;
    let scale = spec.px as f32 / tree.size().width().max(1.0);
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    Some(Raster { px: spec.px, rgba: pixmap.take() })
}

/// Rasterised icons by (name, size, colour, stroke, fill); each is rendered once.
#[derive(Default)]
pub struct Cache {
    map: HashMap<Key, Option<Raster>>,
    renders: usize,
}

impl Cache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&mut self, spec: &Spec) -> Option<&Raster> {
        let key = spec.key();
        if !self.map.contains_key(&key) {
            self.renders += 1;
            self.map.insert(key.clone(), rasterise(spec));
        }
        self.map.get(&key).and_then(|r| r.as_ref())
    }

    /// How many icons were actually rendered (cache misses).
    pub fn renders(&self) -> usize {
        self.renders
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::theme::c;

    const WHITE: Rgb = Rgb { r: 1.0, g: 1.0, b: 1.0 };

    #[test]
    fn every_icon_in_the_spec_is_vendored_and_draws_something() {
        let spec_names = [
            "cctv", "car-front", "cloud-sun", "mountain", "anchor", "building-2", "shield", "flame", "radio", "plane", "plane-landing",
            "plane-takeoff", "tower-control", "landmark", "house", "crosshair", "sun", "moon", "cloud", "cloud-moon",
            "cloud-drizzle", "cloud-rain", "cloud-snow", "snowflake", "cloud-lightning", "cloud-fog", "wind", "thermometer", "droplets",
            "sunrise", "sunset", "navigation-2", "waves", "sailboat", "tornado", "user-round-search", "siren", "triangle-alert",
            "activity", "gauge", "newspaper", "radar", "menu", "settings", "play", "pause", "maximize", "info", "list-ordered",
            "zoom-in", "zoom-out", "keyboard", "external-link", "clock", "trending-up", "trending-down", "chevron-up", "chevron-down", "map-pin",
        ];
        for n in spec_names {
            assert!(NAMES.contains(&n), "{n} must be vendored");
            let r = rasterise(&Spec::new(n, 32, WHITE)).unwrap_or_else(|| panic!("{n} did not rasterise"));
            assert!(r.alpha_sum() > 0, "{n} drew nothing");
        }
        assert_eq!(NAMES.len(), spec_names.len(), "the vendored list and the spec list above must stay equal");
    }

    #[test]
    fn the_licence_ships_with_the_icons() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons/lucide");
        let lic = std::fs::read_to_string(dir.join("LICENSE")).expect("LICENSE");
        assert!(lic.contains("ISC License"));
        for n in NAMES {
            assert!(dir.join(format!("{n}.svg")).exists(), "{n}.svg");
        }
    }

    #[test]
    fn colour_stroke_and_fill_are_rewritten_and_unknown_names_are_refused() {
        let s = svg(&Spec::new("plane", 24, c(0x22d3ee)).stroke(1.5).filled(c(0xa5f3fc), 0.25)).unwrap();
        assert!(s.contains("stroke=\"#22d3ee\"") && !s.contains("currentColor"));
        assert!(s.contains("stroke-width=\"1.5\""), "{s}");
        assert!(s.contains("fill=\"#a5f3fc\" fill-opacity=\"0.25\""));
        let plain = svg(&Spec::new("plane", 24, WHITE)).unwrap();
        assert!(plain.contains("fill=\"none\""), "no fill unless asked");
        assert!(svg(&Spec::new("not-an-icon", 24, WHITE)).is_none());
        assert!(rasterise(&Spec::new("plane", 0, WHITE)).is_none());
        assert!(rasterise(&Spec::new("../../etc/passwd", 24, WHITE)).is_none(), "names are a closed list, not paths");
    }

    #[test]
    fn the_raster_has_the_requested_size_and_a_transparent_background() {
        let r = rasterise(&Spec::new("crosshair", 48, WHITE)).unwrap();
        assert_eq!((r.px, r.rgba.len()), (48, 48 * 48 * 4));
        assert_eq!(r.alpha_at(0, 0), 0, "corner is empty");
        // The crosshair circle passes through the middle of the left edge region, the centre is empty.
        assert_eq!(r.alpha_at(24, 24), 0, "the crosshair centre is open");
        // A large icon is the same shape, just more pixels.
        let big = rasterise(&Spec::new("crosshair", 192, WHITE)).unwrap();
        assert_eq!(big.rgba.len(), 192 * 192 * 4);
    }

    #[test]
    fn the_stroke_colour_and_opacity_reach_the_pixels() {
        let r = rasterise(&Spec::new("sun", 64, c(0xff0000)).alpha(1.0)).unwrap();
        let hit = r.rgba.chunks_exact(4).find(|p| p[3] == 255).expect("an opaque pixel");
        assert_eq!((hit[0], hit[1], hit[2]), (255, 0, 0), "premultiplied red at full opacity");
        let faint = rasterise(&Spec::new("sun", 64, c(0xff0000)).alpha(0.5)).unwrap();
        assert!(faint.alpha_sum() < r.alpha_sum() * 6 / 10, "half opacity draws about half the ink");
    }

    #[test]
    fn a_thicker_stroke_draws_more_ink_and_the_fill_adds_the_inside() {
        let thin = rasterise(&Spec::new("shield", 64, WHITE).stroke(1.0)).unwrap().alpha_sum();
        let thick = rasterise(&Spec::new("shield", 64, WHITE).stroke(2.5)).unwrap().alpha_sum();
        assert!(thick > thin * 3 / 2, "{thin} -> {thick}");
        let hollow = rasterise(&Spec::new("shield", 64, WHITE)).unwrap().alpha_sum();
        let filled = rasterise(&Spec::new("shield", 64, WHITE).filled(WHITE, 1.0)).unwrap().alpha_sum();
        assert!(filled > hollow * 2, "{hollow} -> {filled}");
    }

    #[test]
    fn the_plane_points_north_east_so_a_heading_needs_track_minus_forty_five() {
        let r = rasterise(&Spec::new("plane", 96, WHITE).filled(WHITE, 1.0)).unwrap();
        // The topmost drawn row is the nose; its x is right of centre (north-east).
        let top = (0..96).find(|&y| (0..96).any(|x| r.alpha_at(x, y) > 128)).expect("ink");
        let xs: Vec<u32> = (0..96).filter(|&x| r.alpha_at(x, top) > 128).collect();
        let mean = xs.iter().sum::<u32>() as f64 / xs.len() as f64;
        assert!(mean > 48.0, "nose at x={mean}");
        // The lowest drawn row (the tail) is left of the nose.
        let bottom = (0..96).rev().find(|&y| (0..96).any(|x| r.alpha_at(x, y) > 128)).unwrap();
        let bx: Vec<u32> = (0..96).filter(|&x| r.alpha_at(x, bottom) > 128).collect();
        let tail = bx.iter().sum::<u32>() as f64 / bx.len() as f64;
        assert!(tail < mean, "tail x={tail} is left of nose x={mean}");
        assert!((plane_rotation(45.0)).abs() < 1e-9, "already facing north-east");
        assert!((plane_rotation(0.0) + std::f64::consts::FRAC_PI_4).abs() < 1e-9);
        assert!((plane_rotation(135.0) - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    }

    #[test]
    fn each_distinct_request_renders_once_and_repeats_hit_the_cache() {
        let mut cache = Cache::new();
        assert!(cache.is_empty());
        let a = Spec::new("cctv", 30, WHITE);
        assert!(cache.get(&a).is_some());
        assert!(cache.get(&a).is_some());
        assert_eq!(cache.renders(), 1, "second request is a hit");
        assert!(cache.get(&Spec::new("cctv", 31, WHITE)).is_some(), "other size");
        assert!(cache.get(&Spec::new("cctv", 30, c(0x22d3ee))).is_some(), "other colour");
        assert!(cache.get(&a.stroke(2.0)).is_some(), "other stroke");
        assert!(cache.get(&a.filled(WHITE, 0.2)).is_some(), "other fill");
        assert_eq!(cache.renders(), 5);
        // An unknown name is cached as a miss too, so it is not retried every frame.
        assert!(cache.get(&Spec::new("nope", 30, WHITE)).is_none());
        assert!(cache.get(&Spec::new("nope", 30, WHITE)).is_none());
        assert_eq!(cache.renders(), 6);
        assert_eq!(cache.len(), 6);
    }

    #[test]
    fn cairo_byte_order_swaps_red_and_blue() {
        let r = Raster { px: 1, rgba: vec![10, 20, 30, 255] };
        assert_eq!(r.to_cairo_argb32(), vec![30, 20, 10, 255]);
    }
}
