//! The WNY Now scope (W963): window geometry for the full-bleed radar scope, and the cache that
//! lets the static map layers be built once per zoom/size instead of every frame.
//!
//! Pure and headless. The GTK widget (`ui/wnynow/canvas.rs`) draws with these numbers.

use super::geo::{project, LatLon, RADIUS_MILES};

/// The scope in a window: centred on Buffalo, `miles` is how far the shorter half of the window
/// reaches (so zoom 10 shows 10 miles from the centre to the nearest window edge).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scope {
    pub w: f64,
    pub h: f64,
    pub miles: f64,
    /// The point at the middle of the window, in miles east and south of Buffalo. (0, 0) is Buffalo itself;
    /// the tour pans away from it to centre on a subject.
    pub pan: (f64, f64),
}

impl Scope {
    pub fn new(w: f64, h: f64, miles: f64) -> Self {
        Scope { w, h, miles: miles.max(0.1), pan: (0.0, 0.0) }
    }

    /// The same view centred on a point `east` and `south` miles from Buffalo.
    pub fn with_pan(mut self, east: f64, south: f64) -> Self {
        self.pan = (east, south);
        self
    }

    /// The middle of the window.
    pub fn window_centre(&self) -> (f64, f64) {
        (self.w / 2.0, self.h / 2.0)
    }

    /// Where Buffalo is, in window pixels: the window centre when not panned, moved the other way when the view
    /// is centred somewhere else.
    pub fn centre(&self) -> (f64, f64) {
        let k = self.px_per_mile();
        (self.w / 2.0 - self.pan.0 * k, self.h / 2.0 - self.pan.1 * k)
    }

    pub fn px_per_mile(&self) -> f64 {
        self.w.min(self.h) / 2.0 / self.miles
    }

    pub fn radius_px(&self, miles: f64) -> f64 {
        miles * self.px_per_mile()
    }

    /// Pixel position of a place. May be off the window; use [`Scope::on_window`] to test.
    pub fn to_px(&self, p: LatLon) -> (f64, f64) {
        let (x, y) = project(p);
        self.miles_to_px(x, y)
    }

    /// Pixel position of a point given in miles east and south of Buffalo.
    pub fn miles_to_px(&self, east: f64, south: f64) -> (f64, f64) {
        let (cx, cy) = self.centre();
        let k = self.px_per_mile();
        (cx + east * k, cy + south * k)
    }

    /// Miles east and south of Buffalo for a pixel (the inverse of `miles_to_px`).
    pub fn px_to_miles(&self, x: f64, y: f64) -> (f64, f64) {
        let (cx, cy) = self.centre();
        let k = self.px_per_mile();
        ((x - cx) / k, (y - cy) / k)
    }

    /// The place under a pixel.
    pub fn from_px(&self, x: f64, y: f64) -> LatLon {
        let (east, south) = self.px_to_miles(x, y);
        let miles_per_deg_lat = 3958.8f64.to_radians();
        let lat = super::geo::BUFFALO.lat - south / miles_per_deg_lat;
        let lon = super::geo::BUFFALO.lon + east / (miles_per_deg_lat * super::geo::BUFFALO.lat.to_radians().cos());
        LatLon { lat, lon }
    }

    /// Is the pixel inside the window, with `margin` px of slack?
    pub fn on_window(&self, x: f64, y: f64, margin: f64) -> bool {
        x >= -margin && y >= -margin && x <= self.w + margin && y <= self.h + margin
    }

    /// Is the pixel inside the 50-mile scope circle?
    pub fn inside_scope(&self, x: f64, y: f64) -> bool {
        let (east, south) = self.px_to_miles(x, y);
        east.hypot(south) <= RADIUS_MILES
    }

    /// Radius of the 50-mile scope circle in pixels.
    pub fn scope_radius_px(&self) -> f64 {
        self.radius_px(RADIUS_MILES)
    }
}

/// The range rings, in miles.
pub const RINGS: [f64; 4] = [5.0, 10.0, 25.0, 50.0];

impl Scope {
    /// Where each ring's distance label goes: the ring's upper-right (45 degrees) point, as
    /// (miles, x, y). A ring whose label point is off the window (with `margin`) is left out.
    pub fn ring_label_points(&self, margin: f64) -> Vec<(f64, f64, f64)> {
        let (cx, cy) = self.centre();
        let d = std::f64::consts::FRAC_1_SQRT_2;
        RINGS
            .iter()
            .filter_map(|&m| {
                let r = self.radius_px(m);
                let (x, y) = (cx + r * d, cy - r * d);
                self.on_window(x, y, -margin).then_some((m, x, y))
            })
            .collect()
    }
}

/// A bearing tick on the 50-mile ring: `outer` is on the ring, `inner` is toward the centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tick {
    pub deg: u32,
    /// Every 30 degrees; the others are minor.
    pub major: bool,
    pub outer: (f64, f64),
    pub inner: (f64, f64),
}

impl Scope {
    /// The point on the 50-mile ring at a compass bearing (0 = north, clockwise), `inset` px inside it.
    pub fn ring_point(&self, deg: f64, inset: f64) -> (f64, f64) {
        let (cx, cy) = self.centre();
        let r = self.scope_radius_px() - inset;
        let a = deg.to_radians();
        (cx + r * a.sin(), cy - r * a.cos())
    }

    /// Bearing ticks every 10 degrees around the ring, pointing inward (`minor` and `major` px long).
    /// A tick whose outer end is off the window (with 1 px of slack for the edge) is left out, so a
    /// zoomed-in view, where the ring is off screen, has none.
    pub fn bearing_ticks(&self, minor: f64, major: f64) -> Vec<Tick> {
        (0..36)
            .filter_map(|i| {
                let deg = i * 10;
                let is_major = deg % 30 == 0;
                let outer = self.ring_point(deg as f64, 0.0);
                if !self.on_window(outer.0, outer.1, 1.0) {
                    return None;
                }
                let inner = self.ring_point(deg as f64, if is_major { major } else { minor });
                Some(Tick { deg, major: is_major, outer, inner })
            })
            .collect()
    }

    /// The bearing labels just inside the ring: N, E, S, W at the quarters and the bearing in degrees
    /// ("30", "60", "120" ...) at the other 30-degree marks. Off-window ones are left out.
    pub fn bearing_labels(&self, inset: f64) -> Vec<(String, f64, f64)> {
        (0..12)
            .filter_map(|i| {
                let deg = i * 30;
                let (x, y) = self.ring_point(deg as f64, inset);
                let text = match deg {
                    0 => "N".to_string(),
                    90 => "E".to_string(),
                    180 => "S".to_string(),
                    270 => "W".to_string(),
                    d => d.to_string(),
                };
                self.on_window(x, y, 0.0).then_some((text, x, y))
            })
            .collect()
    }
}

/// One built value kept until its key changes. Used for the static layers: the key is (window size,
/// zoom, data generation), so they are rebuilt only when one of those changes.
#[derive(Debug)]
pub struct StaticCache<K, V> {
    key: Option<K>,
    value: Option<V>,
    builds: usize,
}

impl<K, V> Default for StaticCache<K, V> {
    fn default() -> Self {
        StaticCache { key: None, value: None, builds: 0 }
    }
}

impl<K: PartialEq, V> StaticCache<K, V> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The cached value for `key`, building it with `build` only when the key changed.
    pub fn get_or_build(&mut self, key: K, build: impl FnOnce() -> V) -> &V {
        if self.key.as_ref() != Some(&key) || self.value.is_none() {
            self.value = Some(build());
            self.key = Some(key);
            self.builds += 1;
        }
        self.value.as_ref().expect("just built")
    }

    pub fn invalidate(&mut self) {
        self.key = None;
        self.value = None;
    }

    /// How many times the value was actually built.
    pub fn builds(&self) -> usize {
        self.builds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::geo::BUFFALO;

    #[test]
    fn buffalo_is_the_window_centre_and_the_shorter_half_reaches_the_zoom_distance() {
        let s = Scope::new(1920.0, 1080.0, 10.0);
        assert_eq!(s.centre(), (960.0, 540.0));
        let (x, y) = s.to_px(BUFFALO);
        assert!((x - 960.0).abs() < 1e-9 && (y - 540.0).abs() < 1e-9);
        assert!((s.px_per_mile() - 54.0).abs() < 1e-9, "540 px / 10 mi");
        assert!((s.radius_px(10.0) - 540.0).abs() < 1e-9);
        // A portrait window uses its width.
        assert!((Scope::new(600.0, 1000.0, 10.0).px_per_mile() - 30.0).abs() < 1e-9);
    }

    #[test]
    fn north_is_up_and_east_is_right_and_the_inverse_round_trips() {
        let s = Scope::new(1000.0, 1000.0, 25.0);
        let north = s.to_px(LatLon { lat: BUFFALO.lat + 0.1, lon: BUFFALO.lon });
        let east = s.to_px(LatLon { lat: BUFFALO.lat, lon: BUFFALO.lon + 0.1 });
        assert!(north.1 < 500.0 && (north.0 - 500.0).abs() < 1e-6, "north is up");
        assert!(east.0 > 500.0 && (east.1 - 500.0).abs() < 1e-6, "east is right");
        for (x, y) in [(120.0, 80.0), (900.0, 640.0), (500.0, 500.0)] {
            let p = s.from_px(x, y);
            let (bx, by) = s.to_px(p);
            assert!((bx - x).abs() < 1e-6 && (by - y).abs() < 1e-6, "({x},{y}) -> {p:?} -> ({bx},{by})");
        }
    }

    #[test]
    fn a_known_place_lands_where_the_miles_say() {
        // Niagara Falls NY is about 17 miles from Buffalo, north-north-west.
        let s = Scope::new(1000.0, 1000.0, 25.0);
        let (x, y) = s.to_px(LatLon { lat: 43.0962, lon: -79.0377 });
        let miles = ((x - 500.0).hypot(y - 500.0)) / s.px_per_mile();
        assert!((14.0..=18.0).contains(&miles), "{miles}");
        assert!(y < 500.0 && x < 500.0);
    }

    #[test]
    fn window_and_scope_tests_use_pixels_and_the_fifty_mile_circle() {
        let s = Scope::new(1000.0, 800.0, 25.0);
        assert!(s.on_window(0.0, 0.0, 0.0) && s.on_window(1000.0, 800.0, 0.0));
        assert!(!s.on_window(-1.0, 10.0, 0.0) && s.on_window(-1.0, 10.0, 5.0));
        // At 25 mi the shorter half (400 px) is 25 miles, so 50 miles is 800 px from the centre.
        assert!((s.scope_radius_px() - 800.0).abs() < 1e-9);
        assert!(s.inside_scope(500.0 + 790.0, 400.0) && !s.inside_scope(500.0 + 810.0, 400.0));
        // Zooming in (smaller miles) magnifies.
        assert!(Scope::new(1000.0, 800.0, 5.0).px_per_mile() > s.px_per_mile() * 4.9);
        // A degenerate zoom never divides by zero.
        assert!(Scope::new(100.0, 100.0, 0.0).px_per_mile().is_finite());
    }

    #[test]
    fn ring_labels_sit_on_the_upper_right_of_each_ring_and_off_window_ones_are_skipped() {
        let s = Scope::new(1000.0, 800.0, 25.0);
        let pts = s.ring_label_points(10.0);
        // At 25 mi the shorter half is 400 px: 5 mi = 80 px, 10 = 160, 25 = 400 px; 50 mi (800 px) is off the window.
        let miles: Vec<f64> = pts.iter().map(|p| p.0).collect();
        assert_eq!(miles, vec![5.0, 10.0, 25.0]);
        for (m, x, y) in &pts {
            let r = s.radius_px(*m);
            assert!((x - 500.0 - r * 0.7071).abs() < 0.01 && (400.0 - y - r * 0.7071).abs() < 0.01, "{m}");
            assert!(*x > 500.0 && *y < 400.0, "upper right");
        }
        // Zoomed far in, only the rings whose label point is on the window remain.
        let near = Scope::new(1000.0, 800.0, 5.0).ring_label_points(10.0);
        assert_eq!(near.iter().map(|p| p.0).collect::<Vec<_>>(), vec![5.0]);
    }

    #[test]
    fn bearing_ticks_run_every_ten_degrees_with_a_major_every_thirty_and_north_is_up() {
        // A square window at the widest zoom: the 50-mile ring touches all four edges.
        let s = Scope::new(800.0, 800.0, 50.0);
        let ticks = s.bearing_ticks(6.0, 12.0);
        assert_eq!(ticks.len(), 36);
        assert_eq!(ticks.iter().filter(|t| t.major).count(), 12);
        let n = ticks.iter().find(|t| t.deg == 0).unwrap();
        assert!((n.outer.0 - 400.0).abs() < 1e-6 && n.outer.1.abs() < 1e-6, "north is the top centre: {:?}", n.outer);
        let e = ticks.iter().find(|t| t.deg == 90).unwrap();
        assert!((e.outer.0 - 800.0).abs() < 1e-6 && (e.outer.1 - 400.0).abs() < 1e-6, "east is the right edge");
        let south = ticks.iter().find(|t| t.deg == 180).unwrap();
        assert!((south.outer.1 - 800.0).abs() < 1e-6);
        // Ticks point inward, by their own length.
        let len = |t: &Tick| (t.outer.0 - t.inner.0).hypot(t.outer.1 - t.inner.1);
        assert!((len(n) - 12.0).abs() < 1e-6 && (len(ticks.iter().find(|t| t.deg == 10).unwrap()) - 6.0).abs() < 1e-6);
        assert!(ticks.iter().all(|t| (t.inner.0 - 400.0).hypot(t.inner.1 - 400.0) < (t.outer.0 - 400.0).hypot(t.outer.1 - 400.0)));
    }

    #[test]
    fn the_bearing_labels_are_the_four_letters_and_the_other_thirty_degree_numbers() {
        let s = Scope::new(800.0, 800.0, 50.0);
        let l = s.bearing_labels(24.0);
        let text: Vec<&str> = l.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(text, vec!["N", "30", "60", "E", "120", "150", "S", "210", "240", "W", "300", "330"]);
        let (_, nx, ny) = &l[0];
        assert!((nx - 400.0).abs() < 1e-6 && (ny - 24.0).abs() < 1e-6, "just inside the top of the ring");
    }

    #[test]
    fn zoomed_in_where_the_ring_is_off_the_window_there_are_no_ticks_or_bearing_labels() {
        let s = Scope::new(800.0, 800.0, 25.0); // the 50-mile ring is 800 px from the centre
        assert!(s.bearing_ticks(6.0, 12.0).is_empty());
        assert!(s.bearing_labels(24.0).is_empty());
        // A wide window at the widest zoom still has all of them: the ring only touches the short edges.
        let wide = Scope::new(1280.0, 720.0, 50.0);
        assert_eq!(wide.bearing_ticks(6.0, 12.0).len(), 36);
        assert_eq!(wide.bearing_labels(24.0).len(), 12);
    }

    #[test]
    fn panning_moves_buffalo_the_other_way_and_the_pan_target_lands_in_the_window_centre() {
        let s = Scope::new(1000.0, 800.0, 25.0);
        assert_eq!(s.centre(), (500.0, 400.0), "unpanned: Buffalo is in the middle");
        assert_eq!(s.window_centre(), (500.0, 400.0));
        // Centre on a point 10 miles east and 5 miles south: Buffalo moves left and up by that much.
        let p = s.with_pan(10.0, 5.0);
        let k = p.px_per_mile();
        let (bx, by) = p.centre();
        assert!((bx - (500.0 - 10.0 * k)).abs() < 1e-9 && (by - (400.0 - 5.0 * k)).abs() < 1e-9);
        assert_eq!(p.window_centre(), (500.0, 400.0), "the window itself does not move");
        // The pan target is exactly in the middle.
        let (tx, ty) = p.miles_to_px(10.0, 5.0);
        assert!((tx - 500.0).abs() < 1e-9 && (ty - 400.0).abs() < 1e-9);
        // The inverse still round-trips, and a place reads the same either way.
        let (e, so) = p.px_to_miles(tx, ty);
        assert!((e - 10.0).abs() < 1e-9 && (so - 5.0).abs() < 1e-9);
        let place = p.from_px(123.0, 456.0);
        let (px, py) = p.to_px(place);
        assert!((px - 123.0).abs() < 1e-6 && (py - 456.0).abs() < 1e-6);
        // Panning does not change the scale.
        assert_eq!(p.px_per_mile(), s.px_per_mile());
        // The 50-mile scope circle moves with Buffalo.
        assert!(p.inside_scope(500.0, 400.0) && !p.inside_scope(500.0 + 4.0 * 800.0, 400.0));
    }

    #[test]
    fn the_static_cache_builds_once_per_key() {
        let mut c: StaticCache<(i32, i32, u32), String> = StaticCache::new();
        assert_eq!(c.builds(), 0);
        assert_eq!(c.get_or_build((1920, 1080, 10), || "a".into()), "a");
        assert_eq!(c.get_or_build((1920, 1080, 10), || panic!("must not rebuild")), "a");
        assert_eq!(c.builds(), 1, "a repeat frame is a hit");
        assert_eq!(c.get_or_build((1920, 1080, 25), || "b".into()), "b", "zoom changed");
        assert_eq!(c.get_or_build((1366, 768, 25), || "c".into()), "c", "size changed");
        assert_eq!(c.builds(), 3);
        c.invalidate();
        assert_eq!(c.get_or_build((1366, 768, 25), || "d".into()), "d", "invalidated");
        assert_eq!(c.builds(), 4);
    }
}
