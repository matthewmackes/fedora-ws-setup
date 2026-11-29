//! Map label placement (polish round 2): labels flip to the other side near the map edge instead of
//! being cut off, and a label that would land on top of one already placed is left out (the marker
//! itself stays). Higher-priority labels (emergencies, the focused pin) are placed first.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    /// The marker position.
    pub x: f64,
    pub y: f64,
    /// Label size.
    pub w: f64,
    pub h: f64,
    /// Higher first.
    pub priority: i32,
}

/// Gap between a marker and its label.
pub const GAP: f64 = 12.0;

/// Place labels inside a `side`×`side` map. Returns one entry per input, in the same order: the
/// label's rectangle, or `None` when it was dropped. `reserved` rectangles (pins that must stay
/// visible) count as already taken.
pub fn place(wants: &[Want], side: f64, reserved: &[Rect]) -> Vec<Option<Rect>> {
    place_in(wants, (0.0, 0.0, side, side), reserved)
}

/// Like [`place`], inside any bounds `(x, y, width, height)`: a zoomed map is larger than the window, and
/// labels must stay inside the window.
pub fn place_in(wants: &[Want], bounds: (f64, f64, f64, f64), reserved: &[Rect]) -> Vec<Option<Rect>> {
    let (bx, by, bw, bh) = bounds;
    let mut order: Vec<usize> = (0..wants.len()).collect();
    order.sort_by(|&a, &b| wants[b].priority.cmp(&wants[a].priority).then(a.cmp(&b)));
    let mut taken: Vec<Rect> = reserved.to_vec();
    let mut out = vec![None; wants.len()];
    for i in order {
        let w = &wants[i];
        // Right of the marker, then left, then above-right.
        let candidates = [
            Rect { x: w.x + GAP, y: w.y - w.h / 2.0, w: w.w, h: w.h },
            Rect { x: w.x - GAP - w.w, y: w.y - w.h / 2.0, w: w.w, h: w.h },
            Rect { x: w.x + GAP, y: w.y - w.h - 2.0, w: w.w, h: w.h },
        ];
        let inside = |r: &Rect| r.x >= bx && r.y >= by && r.x + r.w <= bx + bw && r.y + r.h <= by + bh;
        if let Some(r) = candidates.iter().find(|r| inside(r) && !taken.iter().any(|t| t.overlaps(r))) {
            taken.push(*r);
            out[i] = Some(*r);
        }
    }
    out
}

/// Width of `text` in a monospace face at `font_px` (IBM Plex Mono's advance is 0.6 em).
/// A guess: kept for code that has no font to measure with; prefer a real [`Measure`].
pub fn mono_width(text: &str, font_px: f64) -> f64 {
    text.chars().count() as f64 * font_px * 0.6
}

/// Something that can say how big a label is. `text::PangoMeasure` measures with the real font;
/// [`GuessWidth`] is the old 0.6 em guess for headless callers.
pub trait Measure {
    fn width(&self, text: &str, size_px: f64) -> f64;
    fn height(&self, size_px: f64) -> f64 {
        (size_px * 1.4).round()
    }
}

pub struct GuessWidth;

impl Measure for GuessWidth {
    fn width(&self, text: &str, size_px: f64) -> f64 {
        mono_width(text, size_px)
    }
}

/// Horizontal padding added to a measured label so neighbours do not touch.
pub const LABEL_PAD: f64 = 4.0;

/// A placement request for `text` at a marker, sized by `m`.
pub fn want_for(m: &dyn Measure, text: &str, size_px: f64, x: f64, y: f64, priority: i32) -> Want {
    Want { x, y, w: m.width(text, size_px) + LABEL_PAD, h: m.height(size_px), priority }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(x: f64, y: f64, priority: i32) -> Want {
        Want { x, y, w: 60.0, h: 24.0, priority }
    }

    #[test]
    fn a_label_goes_to_the_right_of_its_marker_and_near_the_right_edge_the_label_flips_to_the_left_in() {
        // Merged from `a_label_goes_to_the_right_of_its_marker` and `near_the_right_edge_the_label_flips_to_the_left_instead_of_being_cut_off`; each runs in its own closure.
        (|| {
        let r = place(&[want(100.0, 100.0, 0)], 800.0, &[])[0].unwrap();
        assert!((r.x - 112.0).abs() < 1e-9 && (r.y - 88.0).abs() < 1e-9);
    })();
        (|| {
        let r = place(&[want(780.0, 100.0, 0)], 800.0, &[])[0].unwrap();
        assert!(r.x + r.w <= 800.0, "{r:?}");
        assert!(r.x + r.w < 780.0, "it sits left of the marker");
    })();
    }

    #[test]
    fn overlapping_labels_are_dropped_lowest_priority_fir_and_an_emergency_label_is_never_dropped_for_an_ordinar() {
        // Merged from `overlapping_labels_are_dropped_lowest_priority_first` and `an_emergency_label_is_never_dropped_for_an_ordinary_one`; each runs in its own closure.
        (|| {
        let w = vec![want(100.0, 100.0, 0), want(110.0, 104.0, 5)];
        let p = place(&w, 800.0, &[]);
        assert!(p[1].is_some(), "the higher-priority label is placed first");
        assert!(p[0].is_none() || !p[0].unwrap().overlaps(&p[1].unwrap()), "and the other never lands on it");
    })();
        (|| {
        let w = vec![want(200.0, 200.0, 0), want(205.0, 202.0, 100)];
        let p = place(&w, 800.0, &[]);
        assert!(p[1].is_some());
    })();
    }

    #[test]
    fn labels_stay_clear_of_reserved_pins_and_labels_stay_inside_a_window_that_is_part_of_a_larger_map() {
        // Merged from `labels_stay_clear_of_reserved_pins` and `labels_stay_inside_a_window_that_is_part_of_a_larger_map`; each runs in its own closure.
        (|| {
        let pin = Rect { x: 105.0, y: 90.0, w: 40.0, h: 20.0 };
        let r = place(&[want(100.0, 100.0, 0)], 800.0, &[pin]);
        if let Some(l) = r[0] {
            assert!(!l.overlaps(&pin), "{l:?}");
        }
    })();
        (|| {
        // A zoomed map: the window shows x 1000..1800, y 500..1100 of the map.
        let w = Want { x: 1795.0, y: 800.0, w: 60.0, h: 24.0, priority: 0 };
        let r = place_in(&[w], (1000.0, 500.0, 800.0, 600.0), &[])[0].unwrap();
        assert!(r.x + r.w <= 1800.0 && r.x >= 1000.0, "{r:?}: flipped left, not off the window");
        let off = Want { x: 100.0, y: 100.0, w: 60.0, h: 24.0, priority: 0 };
        assert_eq!(place_in(&[off], (1000.0, 500.0, 800.0, 600.0), &[]), vec![None], "a marker outside the window gets no label");
    })();
    }

    #[test]
    fn nothing_fits_in_a_tiny_map_and_nothing_panics_and_widths() {
        // Merged from `nothing_fits_in_a_tiny_map_and_nothing_panics` and `widths`; each runs in its own closure.
        (|| {
        assert_eq!(place(&[want(10.0, 10.0, 0)], 30.0, &[]), vec![None]);
        assert!(place(&[], 800.0, &[]).is_empty());
    })();
        (|| {
        assert!((mono_width("POE2449", 11.0) - 46.2).abs() < 1e-9);
        assert_eq!(mono_width("", 11.0), 0.0);
    })();
    }
}
