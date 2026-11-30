//! The one label placer for WNY Now (W970). Every label on the map (the focused pin's name, aircraft,
//! towns, road shields, ring distances ...) goes through here, so they never overlap each other or a
//! pin, and the most important always win. Replaces the per-layer placement of the old cairo map.
//!
//! Priority, highest first (spec 6.2): focus > emergency aircraft > alert > Home > pins > aircraft >
//! towns > road shields > ring labels. The focused label is always placed inside the window, even if
//! it has to sit on something less important.
//!
//! Pure: sizes come from a [`Measure`] (real Pango widths in the app), positions are in window pixels.

use super::labels::{Measure, Rect, GAP, LABEL_PAD};

/// What a label is, in increasing importance (the order of the variants is the priority).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    Ring,
    Road,
    Town,
    Aircraft,
    Pin,
    Home,
    Alert,
    Emergency,
    Focus,
}

impl Class {
    /// Higher is placed first.
    pub fn priority(self) -> i32 {
        self as i32 * 100
    }
}

/// Where the label goes relative to its anchor point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Beside a marker: right, then left, then above-right, then below-right.
    Beside,
    /// Centred on the point (a road shield, a ring label).
    Centred,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub class: Class,
    pub mode: Mode,
    pub text: String,
    pub size_px: f64,
    /// The marker or point the label belongs to, window pixels.
    pub x: f64,
    pub y: f64,
    /// Order within a class, 0..=99 (a bigger town outranks a smaller one). Never crosses into the next class.
    pub rank: i32,
}

impl Item {
    pub fn beside(class: Class, text: &str, size_px: f64, x: f64, y: f64) -> Self {
        Item { class, mode: Mode::Beside, text: text.to_string(), size_px, x, y, rank: 0 }
    }

    pub fn centred(class: Class, text: &str, size_px: f64, x: f64, y: f64) -> Self {
        Item { class, mode: Mode::Centred, text: text.to_string(), size_px, x, y, rank: 0 }
    }

    /// Set the rank within the class (clamped to 0..=99).
    pub fn ranked(mut self, rank: i32) -> Self {
        self.rank = rank.clamp(0, 99);
        self
    }

    fn priority(&self) -> i32 {
        self.class.priority() + self.rank
    }
}

fn candidates(it: &Item, w: f64, h: f64) -> Vec<Rect> {
    match it.mode {
        Mode::Centred => vec![Rect { x: it.x - w / 2.0, y: it.y - h / 2.0, w, h }],
        Mode::Beside => vec![
            Rect { x: it.x + GAP, y: it.y - h / 2.0, w, h },
            Rect { x: it.x - GAP - w, y: it.y - h / 2.0, w, h },
            Rect { x: it.x + GAP, y: it.y - h - 2.0, w, h },
            Rect { x: it.x + GAP, y: it.y + 2.0, w, h },
        ],
    }
}

fn inside(r: &Rect, b: (f64, f64, f64, f64)) -> bool {
    r.x >= b.0 && r.y >= b.1 && r.x + r.w <= b.0 + b.2 && r.y + r.h <= b.1 + b.3
}

/// Shift a rectangle the least it takes to lie inside `b`.
fn clamp_into(r: Rect, b: (f64, f64, f64, f64)) -> Rect {
    let x = r.x.min(b.0 + b.2 - r.w).max(b.0);
    let y = r.y.min(b.1 + b.3 - r.h).max(b.1);
    Rect { x, y, ..r }
}

/// Place every item inside `bounds` (x, y, width, height). The result has one entry per input, in
/// order: the label's rectangle, or `None` when it was left out. `reserved` rectangles (pin tiles)
/// count as already taken. Ties go to the earlier item.
pub fn place(items: &[Item], bounds: (f64, f64, f64, f64), reserved: &[Rect], m: &dyn Measure) -> Vec<Option<Rect>> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| items[b].priority().cmp(&items[a].priority()).then(a.cmp(&b)));
    let mut taken: Vec<Rect> = reserved.to_vec();
    let mut out = vec![None; items.len()];
    for i in order {
        let it = &items[i];
        let (w, h) = (m.width(&it.text, it.size_px) + LABEL_PAD, m.height(it.size_px));
        let cands = candidates(it, w, h);
        let chosen = cands.iter().find(|r| inside(r, bounds) && !taken.iter().any(|t| t.overlaps(r))).copied().or_else(|| {
            // The focused label is never dropped: put it as near its marker as the window allows, on top
            // of whatever is there. Everything placed after it keeps clear of it.
            (it.class == Class::Focus).then(|| clamp_into(cands[0], bounds))
        });
        if let Some(r) = chosen {
            taken.push(r);
            out[i] = Some(r);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::labels::GuessWidth;

    const B: (f64, f64, f64, f64) = (0.0, 0.0, 1000.0, 700.0);

    fn at(c: Class, text: &str, x: f64, y: f64) -> Item {
        Item::beside(c, text, 16.0, x, y)
    }

    #[test]
    fn the_priority_order_is_the_specs_from_focus_down_to_ring_labels() {
        let order = [Class::Focus, Class::Emergency, Class::Alert, Class::Home, Class::Pin, Class::Aircraft, Class::Town, Class::Road, Class::Ring];
        for w in order.windows(2) {
            assert!(w[0].priority() > w[1].priority(), "{:?} outranks {:?}", w[0], w[1]);
        }
    }

    #[test]
    fn the_more_important_label_wins_a_collision_and_the_other_is_left_out() {
        let items = [at(Class::Town, "Lockport", 300.0, 300.0), at(Class::Aircraft, "SWA1490", 305.0, 303.0)];
        let p = place(&items, B, &[], &GuessWidth);
        assert!(p[1].is_some(), "the aircraft outranks the town");
        assert!(p[0].is_none() || !p[0].unwrap().overlaps(&p[1].unwrap()));
        // Reverse the order of the inputs: the outcome follows the class, not the position in the list.
        let rev = [items[1].clone(), items[0].clone()];
        let q = place(&rev, B, &[], &GuessWidth);
        assert!(q[0].is_some());
    }

    #[test]
    fn an_emergency_beats_an_alert_beats_home_beats_a_pin() {
        let mut items = vec![];
        for c in [Class::Pin, Class::Home, Class::Alert, Class::Emergency] {
            items.push(at(c, "LABEL", 400.0, 400.0));
        }
        let p = place(&items, B, &[], &GuessWidth);
        assert!(p[3].is_some(), "the emergency label is placed first, so it gets the first spot");
        let r3 = p[3].unwrap();
        assert!(r3.x > 400.0, "the first spot is to the right of the marker");
        for i in 0..3 {
            if let Some(r) = p[i] {
                assert!(!r.overlaps(&r3), "{i} must not sit on the emergency label");
            }
        }
    }

    #[test]
    fn within_a_class_the_higher_rank_wins_but_never_beats_a_higher_class() {
        let items = [at(Class::Town, "Small", 300.0, 300.0).ranked(10), at(Class::Town, "Big", 305.0, 303.0).ranked(40)];
        let p = place(&items, B, &[], &GuessWidth);
        assert!(p[1].is_some(), "the bigger town is placed first");
        assert!(p[0].is_none() || !p[0].unwrap().overlaps(&p[1].unwrap()));
        let mixed = [at(Class::Town, "Biggest", 300.0, 300.0).ranked(99), at(Class::Aircraft, "N1", 305.0, 303.0).ranked(0)];
        let q = place(&mixed, B, &[], &GuessWidth);
        assert!(q[1].is_some(), "rank 99 of a lower class still loses to rank 0 of a higher class");
        assert_eq!(at(Class::Pin, "x", 0.0, 0.0).ranked(500).rank, 99, "clamped");
    }

    #[test]
    fn labels_keep_clear_of_reserved_pin_tiles() {
        let pin = Rect { x: 310.0, y: 280.0, w: 60.0, h: 40.0 };
        let p = place(&[at(Class::Town, "Hamburg", 300.0, 300.0)], B, &[pin], &GuessWidth);
        if let Some(r) = p[0] {
            assert!(!r.overlaps(&pin), "{r:?}");
        }
    }

    #[test]
    fn a_label_near_an_edge_flips_to_the_other_side_and_inside_the_window() {
        let p = place(&[at(Class::Pin, "Peace Bridge", 980.0, 100.0)], B, &[], &GuessWidth);
        let r = p[0].expect("it fits on the left");
        assert!(r.x + r.w <= 1000.0 && r.x + r.w < 980.0, "{r:?}");
        // A marker outside the window gets nothing (the focused one excepted).
        assert_eq!(place(&[at(Class::Pin, "far", 2000.0, 100.0)], B, &[], &GuessWidth), vec![None]);
    }

    #[test]
    fn the_focused_label_is_always_inside_the_window_even_when_nothing_is_free() {
        // Boxed in by reserved tiles on every side of the marker, and right at the corner.
        let boxed: Vec<Rect> = (0..10).flat_map(|i| (0..7).map(move |j| Rect { x: i as f64 * 100.0, y: j as f64 * 100.0, w: 100.0, h: 100.0 })).collect();
        let p = place(&[at(Class::Focus, "I-190 at Church St", 995.0, 695.0)], B, &boxed, &GuessWidth);
        let r = p[0].expect("the focus label is never dropped");
        assert!(inside(&r, B), "{r:?}");
        // Even a marker that is off the window gets a label that is inside it.
        let off = place(&[at(Class::Focus, "Peace Bridge", 3000.0, -50.0)], B, &[], &GuessWidth)[0].unwrap();
        assert!(inside(&off, B), "{off:?}");
        // Others placed after it keep clear.
        let items = [at(Class::Focus, "Church St", 500.0, 300.0), at(Class::Town, "Buffalo", 505.0, 303.0)];
        let q = place(&items, B, &[], &GuessWidth);
        assert!(q[1].is_none() || !q[1].unwrap().overlaps(&q[0].unwrap()));
    }

    #[test]
    fn centred_labels_sit_on_their_point_and_yield_to_higher_ones() {
        let items = [Item::centred(Class::Road, "90", 14.0, 500.0, 300.0), Item::centred(Class::Ring, "25 mi", 14.0, 510.0, 300.0)];
        let p = place(&items, B, &[], &GuessWidth);
        let shield = p[0].unwrap();
        assert!((shield.x + shield.w / 2.0 - 500.0).abs() < 1e-9 && (shield.y + shield.h / 2.0 - 300.0).abs() < 1e-9, "centred");
        assert!(p[1].is_none(), "the ring label has one spot and the shield outranks it");
    }

    #[test]
    fn nothing_overlaps_anything_across_a_crowded_map_and_the_result_is_deterministic() {
        let mut items = vec![];
        let classes = [Class::Town, Class::Aircraft, Class::Pin, Class::Road, Class::Home, Class::Ring, Class::Alert];
        for i in 0..120 {
            let c = classes[i % classes.len()];
            let (x, y) = (50.0 + (i * 53 % 900) as f64, 40.0 + (i * 37 % 620) as f64);
            items.push(if c == Class::Road || c == Class::Ring { Item::centred(c, &format!("L{i}"), 14.0, x, y) } else { at(c, &format!("Place {i}"), x, y) });
        }
        let pin = Rect { x: 480.0, y: 300.0, w: 40.0, h: 40.0 };
        let a = place(&items, B, &[pin], &GuessWidth);
        assert_eq!(a, place(&items, B, &[pin], &GuessWidth), "deterministic");
        let placed: Vec<Rect> = a.iter().flatten().copied().collect();
        assert!(placed.len() > 30, "a crowded map still labels plenty: {}", placed.len());
        for (i, r) in placed.iter().enumerate() {
            assert!(inside(r, B), "{r:?}");
            assert!(!r.overlaps(&pin), "no label sits on a pin: {r:?}");
            for o in &placed[i + 1..] {
                assert!(!r.overlaps(o), "{r:?} overlaps {o:?}");
            }
        }
    }
}
