//! Aircraft trails for WNY Now (W974): the last three minutes of each plane's path, fading with age.
//! The trail shows where a plane has been, which reveals approach paths into BUF at a glance.
//!
//! Pure. Callers feed `record` with each plane's position as the map updates, and read `points` to draw.

use super::aircraft::Aircraft;
use super::geo::LatLon;
use std::collections::{HashMap, HashSet, VecDeque};

/// How long a trail point lives.
pub const TRAIL_SECS: f64 = 180.0;
/// A new point is kept only this long after the last one of the same plane (a plane at 10 fps would
/// otherwise add a point every frame).
pub const MIN_GAP_SECS: f64 = 2.0;

#[derive(Debug, Default)]
pub struct Trails {
    /// hex -> (time in seconds, position), oldest first.
    by_plane: HashMap<String, VecDeque<(f64, LatLon)>>,
}

impl Trails {
    pub fn new() -> Self {
        Self::default()
    }

    /// Remember `pos` for a plane at time `t` (seconds). Points closer in time than `MIN_GAP_SECS`
    /// to the last one are skipped, and a point older than the newest is ignored (time never runs back).
    pub fn record(&mut self, hex: &str, pos: LatLon, t: f64) {
        let q = self.by_plane.entry(hex.to_string()).or_default();
        if q.back().is_some_and(|(lt, _)| t - lt < MIN_GAP_SECS) {
            return;
        }
        q.push_back((t, pos));
    }

    /// Drop points older than the trail length, and the whole trail of any plane not in `live`.
    pub fn prune(&mut self, now: f64, live: &HashSet<String>) {
        self.by_plane.retain(|hex, q| {
            while q.front().is_some_and(|(t, _)| now - t >= TRAIL_SECS) {
                q.pop_front();
            }
            live.contains(hex) && !q.is_empty()
        });
    }

    /// The trail of one plane, oldest first, with each point's opacity: 1.0 for a point just made,
    /// falling to 0.0 at three minutes old.
    pub fn points(&self, hex: &str, now: f64) -> Vec<(LatLon, f64)> {
        self.by_plane
            .get(hex)
            .map(|q| q.iter().filter(|(t, _)| now - t < TRAIL_SECS).map(|(t, p)| (*p, (1.0 - (now - t) / TRAIL_SECS).clamp(0.0, 1.0))).collect())
            .unwrap_or_default()
    }

    pub fn planes(&self) -> usize {
        self.by_plane.len()
    }

    pub fn len(&self) -> usize {
        self.by_plane.values().map(|q| q.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Fill in a plane's recent past by flying it backwards along its heading, for a screenshot or a
    /// freshly started map that has not been watching long: `secs` of history, a point every
    /// `MIN_GAP_SECS * 2`. A plane on the ground or with no speed or heading gets none.
    pub fn seed_backwards(&mut self, a: &Aircraft, now: f64, secs: f64) {
        let (Some(_), Some(track)) = (a.ground_speed_kt, a.track_deg) else { return };
        if a.on_ground {
            return;
        }
        let back = Aircraft { track_deg: Some((track + 180.0).rem_euclid(360.0)), age_secs: 0.0, ..a.clone() };
        let step = MIN_GAP_SECS * 2.0;
        let mut dt = secs.min(TRAIL_SECS);
        let mut pts = Vec::new();
        while dt > 0.0 {
            pts.push((now - dt, super::aircraft::dead_reckon(&back, dt)));
            dt -= step;
        }
        let q = self.by_plane.entry(a.hex.clone()).or_default();
        q.clear();
        q.extend(pts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(lat: f64, lon: f64) -> LatLon {
        LatLon { lat, lon }
    }

    fn plane(track: f64, gs: f64) -> Aircraft {
        Aircraft {
            hex: "abc123".into(),
            callsign: "TST1".into(),
            registration: None,
            kind: None,
            description: None,
            operator: None,
            pos: at(42.9, -78.8),
            altitude_ft: Some(5000),
            on_ground: false,
            ground_speed_kt: Some(gs),
            track_deg: Some(track),
            vertical_rate_fpm: None,
            squawk: None,
            emergency: false,
            age_secs: 0.0,
        }
    }

    #[test]
    fn a_trail_fades_from_fully_bright_to_gone_over_three_minutes() {
        let mut t = Trails::new();
        t.record("a", at(42.9, -78.8), 100.0);
        t.record("a", at(42.91, -78.8), 110.0);
        let p = t.points("a", 110.0);
        assert_eq!(p.len(), 2);
        assert_eq!(p[1].1, 1.0, "the newest point is full strength");
        assert!((p[0].1 - (1.0 - 10.0 / 180.0)).abs() < 1e-9);
        let later = t.points("a", 100.0 + 90.0);
        assert!((later[0].1 - 0.5).abs() < 1e-9, "half faded at 90 s");
        assert_eq!(t.points("a", 110.0 + 179.0).len(), 1, "the older point is gone, the newer still fades");
        assert!(t.points("a", 110.0 + 180.0).is_empty(), "everything is gone after three minutes");
        assert!(t.points("nobody", 0.0).is_empty());
    }

    #[test]
    fn points_closer_than_two_seconds_are_skipped_so_ten_fps_does_not_flood_the_trail() {
        let mut t = Trails::new();
        for i in 0..100 {
            t.record("a", at(42.9 + i as f64 * 1e-5, -78.8), 50.0 + i as f64 * 0.1); // 10 fps for 10 s
        }
        assert_eq!(t.len(), 5, "one point per two seconds over ten seconds: {}", t.len());
    }

    #[test]
    fn pruning_drops_old_points_and_planes_that_left() {
        let mut t = Trails::new();
        for k in 0..100 {
            t.record("a", at(42.9, -78.8 + k as f64 * 0.001), k as f64 * 3.0);
        }
        t.record("gone", at(43.0, -78.9), 290.0);
        let live: HashSet<String> = ["a".to_string()].into_iter().collect();
        t.prune(300.0, &live);
        assert_eq!(t.planes(), 1, "the plane that left lost its trail");
        let pts = t.points("a", 300.0);
        assert!(pts.iter().all(|p| p.1 > 0.0) && pts.len() <= 61, "only the last three minutes: {}", pts.len());
        assert!(t.len() <= 61);
        // A plane with nothing left is dropped even if it is live.
        let mut u = Trails::new();
        u.record("old", at(42.9, -78.8), 0.0);
        u.prune(1000.0, &["old".to_string()].into_iter().collect());
        assert_eq!(u.planes(), 0);
    }

    #[test]
    fn a_seeded_past_runs_back_along_the_heading_and_ends_just_behind_the_plane() {
        let mut t = Trails::new();
        let a = plane(90.0, 240.0); // due east at 240 kt
        t.seed_backwards(&a, 1000.0, 120.0);
        let pts = t.points("abc123", 1000.0);
        assert!(pts.len() >= 20, "{}", pts.len());
        // Earlier points are further WEST (the plane flew east), and all share the latitude.
        assert!(pts.windows(2).all(|w| w[0].0.lon < w[1].0.lon), "oldest is westmost");
        assert!(pts.iter().all(|p| (p.0.lat - 42.9).abs() < 0.001));
        // 240 kt for 120 s is 8 nautical-ish miles (9.2 mi): the oldest point is about that far back.
        let miles = (pts[0].0.lon - (-78.8)).abs() * 69.0 * 42.9f64.to_radians().cos();
        assert!((miles - 9.2).abs() < 0.8, "{miles}");
        // A plane on the ground, or with no heading, gets no past.
        let mut u = Trails::new();
        u.seed_backwards(&Aircraft { on_ground: true, ..a.clone() }, 1000.0, 120.0);
        u.seed_backwards(&Aircraft { track_deg: None, ..a.clone() }, 1000.0, 120.0);
        assert!(u.is_empty());
        // The seeded span never exceeds the trail length.
        let mut v = Trails::new();
        v.seed_backwards(&a, 1000.0, 10_000.0);
        assert!(v.points("abc123", 1000.0).iter().all(|p| p.1 >= 0.0));
        assert!(v.len() <= (TRAIL_SECS / (MIN_GAP_SECS * 2.0)).ceil() as usize + 1);
    }
}
