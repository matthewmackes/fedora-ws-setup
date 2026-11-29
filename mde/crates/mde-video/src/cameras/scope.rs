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
}

impl Scope {
    pub fn new(w: f64, h: f64, miles: f64) -> Self {
        Scope { w, h, miles: miles.max(0.1) }
    }

    /// Window centre, where Buffalo is.
    pub fn centre(&self) -> (f64, f64) {
        (self.w / 2.0, self.h / 2.0)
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
