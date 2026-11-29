//! Spatial D-pad focus (W833, rule R2): move to the nearest focusable in the pressed direction.

use crate::action::Action;
use std::collections::{HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    fn right(&self) -> i32 {
        self.x + self.w
    }
    fn bottom(&self) -> i32 {
        self.y + self.h
    }
    fn cx(&self) -> i32 {
        self.x + self.w / 2
    }
    fn cy(&self) -> i32 {
        self.y + self.h / 2
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

impl Dir {
    pub fn from_action(a: Action) -> Option<Dir> {
        Some(match a {
            Action::Up => Dir::Up,
            Action::Down => Dir::Down,
            Action::Left => Dir::Left,
            Action::Right => Dir::Right,
            _ => return None,
        })
    }
}

pub type NodeId = u32;

#[derive(Debug, Clone, Default)]
pub struct FocusGraph {
    nodes: Vec<(NodeId, Rect)>,
    focus: Option<NodeId>,
    /// Wrap from the last item back to the first along a row (Left/Right).
    pub wrap_h: bool,
    /// Wrap from the bottom to the top along a column (Up/Down).
    pub wrap_v: bool,
}

impl FocusGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, id: NodeId, rect: Rect) {
        self.nodes.push((id, rect));
        if self.focus.is_none() {
            self.focus = Some(id);
        }
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.focus = None;
    }

    pub fn focused(&self) -> Option<NodeId> {
        self.focus
    }

    pub fn set_focus(&mut self, id: NodeId) -> bool {
        let known = self.nodes.iter().any(|(n, _)| *n == id);
        if known {
            self.focus = Some(id);
        }
        known
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    fn rect_of(&self, id: NodeId) -> Option<Rect> {
        self.nodes.iter().find(|(n, _)| *n == id).map(|(_, r)| *r)
    }

    /// Where focus would go from `from` in `dir`, without moving it.
    pub fn neighbour(&self, from: NodeId, dir: Dir) -> Option<NodeId> {
        let cur = self.rect_of(from)?;
        let mut best: Option<(i64, NodeId)> = None;
        for (id, r) in &self.nodes {
            if *id == from {
                continue;
            }
            // Distance along the pressed axis (must be strictly ahead) and across it.
            let (ahead, across, overlap) = match dir {
                Dir::Right => (r.x - cur.right(), (r.cy() - cur.cy()).abs(), ranges_overlap(cur.y, cur.bottom(), r.y, r.bottom())),
                Dir::Left => (cur.x - r.right(), (r.cy() - cur.cy()).abs(), ranges_overlap(cur.y, cur.bottom(), r.y, r.bottom())),
                Dir::Down => (r.y - cur.bottom(), (r.cx() - cur.cx()).abs(), ranges_overlap(cur.x, cur.right(), r.x, r.right())),
                Dir::Up => (cur.y - r.bottom(), (r.cx() - cur.cx()).abs(), ranges_overlap(cur.x, cur.right(), r.x, r.right())),
            };
            // Centre-based test so partly overlapping tiles (staggered rows) still count as ahead.
            let centre_ahead = match dir {
                Dir::Right => r.cx() > cur.cx(),
                Dir::Left => r.cx() < cur.cx(),
                Dir::Down => r.cy() > cur.cy(),
                Dir::Up => r.cy() < cur.cy(),
            };
            if !centre_ahead || ahead < -(cur.w.min(cur.h) / 2) {
                continue;
            }
            let ahead = ahead.max(0) as i64;
            // Aligned candidates always beat unaligned ones; then nearest; then least off-axis.
            let penalty = if overlap { 0 } else { 1_000_000 };
            let score = penalty + ahead * 4 + across as i64;
            if best.map(|(s, _)| score < s).unwrap_or(true) {
                best = Some((score, *id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// The wrap-around target for `dir` from `from`: the farthest node in the opposite direction
    /// that shares the row/column.
    fn wrap_target(&self, from: NodeId, dir: Dir) -> Option<NodeId> {
        let cur = self.rect_of(from)?;
        let aligned = |r: &Rect| match dir {
            Dir::Left | Dir::Right => ranges_overlap(cur.y, cur.bottom(), r.y, r.bottom()),
            Dir::Up | Dir::Down => ranges_overlap(cur.x, cur.right(), r.x, r.right()),
        };
        let mut best: Option<(i32, NodeId)> = None;
        for (id, r) in &self.nodes {
            if *id == from || !aligned(r) {
                continue;
            }
            // Want the extreme on the far side: smallest x for Right, largest x for Left, and so on.
            let key = match dir {
                Dir::Right => r.cx(),
                Dir::Left => -r.cx(),
                Dir::Down => r.cy(),
                Dir::Up => -r.cy(),
            };
            if best.map(|(k, _)| key < k).unwrap_or(true) {
                best = Some((key, *id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// Move focus. Returns true if it moved.
    pub fn move_focus(&mut self, dir: Dir) -> bool {
        let Some(from) = self.focus else { return false };
        let wrap = match dir {
            Dir::Left | Dir::Right => self.wrap_h,
            Dir::Up | Dir::Down => self.wrap_v,
        };
        let target = self.neighbour(from, dir).or_else(|| if wrap { self.wrap_target(from, dir) } else { None });
        match target {
            Some(t) => {
                self.focus = Some(t);
                true
            }
            None => false,
        }
    }

    /// Nodes that cannot be reached from `start` by D-pad moves (rule R2: this must be empty for
    /// every screen).
    pub fn unreachable_from(&self, start: NodeId) -> Vec<NodeId> {
        let mut seen: HashSet<NodeId> = HashSet::new();
        let mut q = VecDeque::new();
        seen.insert(start);
        q.push_back(start);
        while let Some(n) = q.pop_front() {
            for d in [Dir::Up, Dir::Down, Dir::Left, Dir::Right] {
                let next = self.neighbour(n, d).or_else(|| {
                    let wrap = matches!(d, Dir::Left | Dir::Right).then_some(self.wrap_h).unwrap_or(self.wrap_v);
                    wrap.then(|| self.wrap_target(n, d)).flatten()
                });
                if let Some(m) = next {
                    if seen.insert(m) {
                        q.push_back(m);
                    }
                }
            }
        }
        self.nodes.iter().map(|(id, _)| *id).filter(|id| !seen.contains(id)).collect()
    }
}

fn ranges_overlap(a0: i32, a1: i32, b0: i32, b1: i32) -> bool {
    a0 < b1 && b0 < a1
}

/// Build a regular grid of `rows × cols` tiles with ids `row * cols + col`. Rows may be shorter via
/// `row_lens` (ragged last row).
pub fn grid(row_lens: &[usize], tile_w: i32, tile_h: i32, gap: i32) -> FocusGraph {
    let mut g = FocusGraph::new();
    let mut id = 0;
    for (r, len) in row_lens.iter().enumerate() {
        for c in 0..*len {
            g.add(id, Rect::new(c as i32 * (tile_w + gap), r as i32 * (tile_h + gap), tile_w, tile_h));
            id += 1;
        }
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_through_a_grid_and_edges_stop_without_wrap_and_rows_wrap_when_asked_and_ragged_last_row_goes_to_t() {
        // Merged from `moves_through_a_grid_and_edges_stop_without_wrap` and `rows_wrap_when_asked_and_ragged_last_row_goes_to_the_nearest_tile`; each runs in its own closure.
        (|| {
        // Merged from `moves_through_a_grid` and `edges_stop_without_wrap`; each runs in its own closure.
        (|| {
        let mut g = grid(&[3, 3], 100, 150, 10);
        assert_eq!(g.focused(), Some(0));
        assert!(g.move_focus(Dir::Right));
        assert_eq!(g.focused(), Some(1));
        assert!(g.move_focus(Dir::Down));
        assert_eq!(g.focused(), Some(4));
        assert!(g.move_focus(Dir::Left));
        assert!(g.move_focus(Dir::Up));
        assert_eq!(g.focused(), Some(0));
    })();
        (|| {
        let mut g = grid(&[3], 100, 150, 10);
        assert!(!g.move_focus(Dir::Left));
        assert!(!g.move_focus(Dir::Up));
        g.set_focus(2);
        assert!(!g.move_focus(Dir::Right));
        assert_eq!(g.focused(), Some(2));
    })();
    })();
        (|| {
        // Merged from `rows_wrap_when_asked` and `ragged_last_row_goes_to_the_nearest_tile`; each runs in its own closure.
        (|| {
        let mut g = grid(&[4], 100, 150, 10);
        g.wrap_h = true;
        g.set_focus(3);
        assert!(g.move_focus(Dir::Right));
        assert_eq!(g.focused(), Some(0));
        assert!(g.move_focus(Dir::Left));
        assert_eq!(g.focused(), Some(3));
    })();
        (|| {
        // Row 0 has 4 tiles, row 1 has 2. From the far-right top tile, Down lands on the last tile
        // that exists below, not nowhere.
        let mut g = grid(&[4, 2], 100, 150, 10);
        g.set_focus(3);
        assert!(g.move_focus(Dir::Down), "something exists below");
        assert_eq!(g.focused(), Some(5));
    })();
    })();
    }

    #[test]
    fn menu_and_rows_layout_is_fully_reachable_and_a_floa_and_empty_graph_never_panics() {
        // Merged from `menu_and_rows_layout_is_fully_reachable_and_a_floating_node_is_reported_unreachable_only_if_it_really_is` and `empty_graph_never_panics`; each runs in its own closure.
        (|| {
        // Merged from `menu_and_rows_layout_is_fully_reachable` and `a_floating_node_is_reported_unreachable_only_if_it_really_is`; each runs in its own closure.
        (|| {
        // A left menu column (ids 100..104) beside three widget rows (ids 0..): the Estuary shape.
        let mut g = grid(&[5, 5, 5], 200, 300, 20);
        for i in 0..5 {
            g.add(100 + i, Rect::new(-260, i as i32 * 120, 220, 100));
        }
        for start in [0, 7, 100, 104] {
            assert!(g.unreachable_from(start).is_empty(), "from {start}: {:?}", g.unreachable_from(start));
        }
        // And you can get from the widget rows back to the menu with Left.
        g.set_focus(0);
        assert!(g.move_focus(Dir::Left));
        assert!(g.focused().unwrap() >= 100);
    })();
        (|| {
        let mut g = grid(&[2], 100, 150, 10);
        // Far diagonal node: still reachable by chaining moves because it is "ahead" of something.
        g.add(50, Rect::new(5000, 5000, 100, 100));
        assert!(g.unreachable_from(0).is_empty());
    })();
    })();
        (|| {
        let mut g = FocusGraph::new();
        assert!(!g.move_focus(Dir::Down));
        assert_eq!(g.focused(), None);
        assert!(!g.set_focus(3));
    })();
    }
}
