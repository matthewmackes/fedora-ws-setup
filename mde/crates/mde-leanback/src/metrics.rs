//! 10-foot sizing (Q17, W834): everything scales with the output height so 1080p, 4K and a small
//! laptop panel all look right at couch distance.
//!
//! Type scale at 1080p (px): caption 24, body 28, subheading 30, heading 42, title 48, screen title 63, hero 81. That is
//! Carbon's productive scale (14/16/20/28/32/42/54) multiplied by 1.5, with the smallest step lifted to the 24 px floor.

/// 1080p is the reference: 28 px text, tiles of at least 200×300.
const REF_HEIGHT: f64 = 1080.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub scale: f64,
    /// Base text size in px.
    pub font_px: f64,
    pub title_px: f64,
    pub small_px: f64,
    /// The rest of the type scale (Carbon's productive scale x1.5 for a TV; nothing is below 24 px at 1080p).
    pub sub_px: f64,
    pub head_px: f64,
    pub title5_px: f64,
    pub hero_px: f64,
    pub tile_w: i32,
    pub tile_h: i32,
    pub gap: i32,
    /// Focus ring thickness in px.
    pub ring_px: i32,
    /// Safe margin (5 % of each dimension) so nothing sits under TV overscan.
    pub margin_x: i32,
    pub margin_y: i32,
    pub menu_w: i32,
    pub row_h: i32,
}

impl Metrics {
    pub fn for_output(width: i32, height: i32) -> Self {
        let scale = (height as f64 / REF_HEIGHT).clamp(0.6, 3.0);
        let px = |v: f64| (v * scale).round();
        Metrics {
            scale,
            font_px: px(28.0),
            title_px: px(63.0),
            small_px: px(24.0),
            sub_px: px(30.0),
            head_px: px(42.0),
            title5_px: px(48.0),
            hero_px: px(81.0),
            tile_w: px(220.0) as i32,
            tile_h: px(330.0) as i32,
            gap: px(24.0) as i32,
            ring_px: px(4.0).max(3.0) as i32,
            margin_x: (width as f64 * 0.05).round() as i32,
            margin_y: (height as f64 * 0.05).round() as i32,
            menu_w: px(380.0) as i32,
            row_h: px(64.0) as i32,
        }
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self::for_output(1920, 1080)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_1080p_and_scales_with_height_and_scale_is_bounded_and_focus_ring_never_vanishes_on_small_panels() {
        // Merged from `reference_1080p_and_scales_with_height` and `scale_is_bounded_and_focus_ring_never_vanishes_on_small_panels`; each runs in its own closure.
        (|| {
        // Merged from `reference_1080p` and `scales_with_height`; each runs in its own closure.
        (|| {
        let m = Metrics::for_output(1920, 1080);
        assert_eq!(m.font_px, 28.0);
        assert!(m.tile_w >= 200 && m.tile_h >= 300, "tiles at least 200x300");
        assert_eq!(m.margin_x, 96);
        assert_eq!(m.margin_y, 54);
        assert!(m.ring_px >= 3);
    })();
        (|| {
        let uhd = Metrics::for_output(3840, 2160);
        assert_eq!(uhd.font_px, 56.0);
        assert_eq!(uhd.tile_w, 440);
        let small = Metrics::for_output(1366, 768);
        assert!(small.font_px < 28.0 && small.font_px > 18.0);
        let m = Metrics::for_output(1920, 1080);
        assert_eq!(m.small_px, 24.0, "nothing is smaller than 24 px at 1080p");
        assert!(m.small_px < m.font_px && m.font_px < m.sub_px && m.sub_px < m.head_px && m.head_px < m.title5_px && m.title5_px < m.title_px && m.title_px < m.hero_px, "the scale rises step by step");
        assert!(small.tile_w >= 150, "still usable on the T480 panel");
    })();
    })();
        (|| {
        // Merged from `scale_is_bounded` and `focus_ring_never_vanishes_on_small_panels`; each runs in its own closure.
        (|| {
        assert_eq!(Metrics::for_output(100, 100).scale, 0.6);
        assert_eq!(Metrics::for_output(20000, 20000).scale, 3.0);
    })();
        (|| {
        assert!(Metrics::for_output(800, 480).ring_px >= 3);
    })();
    })();
    }
}
