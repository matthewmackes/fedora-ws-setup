//! The wind flow field for WNY Now (W976): faint particles drifting across the scope in the direction the
//! wind blows, as a quiet always-on layer. The field is interpolated from the real observations we
//! already have (the KBUF conditions and the METARs for KBUF, KIAG and KDKK); particles advect through it.
//!
//! The drift is faster than the real wind, so it can be seen (`TIME_SCALE`): it shows direction and
//! relative strength, not a literal speed. Everything here is deterministic (a seeded generator).

use super::geo::{miles_between, LatLon, RADIUS_MILES};
use super::layers::Metar;
use super::pins::airport_pos;
use super::weather::Conditions;

/// One wind observation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub pos: LatLon,
    /// The direction the wind blows FROM, degrees clockwise from north (meteorological).
    pub from_deg: f64,
    pub mph: f64,
}

/// The wind samples a scenario or the live layers give: the KBUF observation, then each METAR with a
/// known station position and a wind (calm or variable winds, with no direction, are left out).
pub fn samples_from(cond: &Conditions, metars: &[Metar]) -> Vec<Sample> {
    let mut out = Vec::new();
    if let (Some(dir), Some(mph)) = (cond.wind_from_deg, cond.wind_mph) {
        if let Some(pos) = airport_pos("KBUF") {
            out.push(Sample { pos, from_deg: dir, mph });
        }
    }
    for m in metars {
        // KBUF is already there from the (fresher) conditions reading.
        if m.id == "KBUF" && !out.is_empty() {
            continue;
        }
        if let (Some(dir), Some(kt), Some(pos)) = (m.wind_dir, m.wind_kt, airport_pos(&m.id)) {
            out.push(Sample { pos, from_deg: dir as f64, mph: kt as f64 * 1.150_78 });
        }
    }
    out
}

/// The wind vector of a sample as (east, north) in mph: it blows TOWARD the opposite of where it comes from.
pub fn vector(s: &Sample) -> (f64, f64) {
    let a = s.from_deg.to_radians();
    (-s.mph * a.sin(), -s.mph * a.cos())
}

/// Inverse-distance-squared interpolation of the samples' vectors at `p`, as (east, north) mph. A point on
/// top of a sample (within half a mile) takes that sample's value. `None` when there are no samples.
pub fn wind_at(samples: &[Sample], p: LatLon) -> Option<(f64, f64)> {
    if samples.is_empty() {
        return None;
    }
    let (mut sx, mut sy, mut sw) = (0.0, 0.0, 0.0);
    for s in samples {
        let d = miles_between(s.pos, p);
        let (ux, uy) = vector(s);
        if d < 0.5 {
            return Some((ux, uy));
        }
        let w = 1.0 / (d * d);
        sx += ux * w;
        sy += uy * w;
        sw += w;
    }
    Some((sx / sw, sy / sw))
}

/// One wind arrow at (`x`, `y`) on screen (y runs down) for a wind of (`east`, `north`) mph: the shaft's tail, its tip, and the two
/// barbs of the head. The arrow points the way the wind BLOWS, and a stronger wind makes a longer one (between `min_len` and
/// `max_len`). `None` for a calm.
pub fn arrow(x: f64, y: f64, east: f64, north: f64, min_len: f64, max_len: f64) -> Option<[(f64, f64); 4]> {
    let mph = east.hypot(north);
    if mph < 1.0 {
        return None;
    }
    let (ux, uy) = (east / mph, -north / mph);
    let len = (min_len + mph * 1.1).min(max_len);
    let (tx, ty) = (x - ux * len / 2.0, y - uy * len / 2.0);
    let (hx, hy) = (x + ux * len / 2.0, y + uy * len / 2.0);
    let barb = len * 0.32;
    let (nx, ny) = (-uy, ux);
    let back = (hx - ux * barb, hy - uy * barb);
    Some([(tx, ty), (hx, hy), (back.0 + nx * barb * 0.6, back.1 + ny * barb * 0.6), (back.0 - nx * barb * 0.6, back.1 - ny * barb * 0.6)])
}

/// Grid points for the arrows: every `spacing` px, offset so the pattern sits the same however the window is sized.
pub fn arrow_grid(w: f64, h: f64, spacing: f64) -> Vec<(f64, f64)> {
    let mut v = Vec::new();
    let mut y = spacing / 2.0;
    while y < h {
        let mut x = spacing / 2.0;
        while x < w {
            v.push((x, y));
            x += spacing;
        }
        y += spacing;
    }
    v
}

/// Visual speed-up: a particle moves this many times faster than the wind, so a 15 mph breeze crosses the
/// scope in about 20 seconds.
pub const TIME_SCALE: f64 = 480.0;

/// How many particles to run: 300 at 1080p, scaled by the window's area and by the quality tier
/// (1.0 full, down to 0.0 off; the adaptive ladder in W998 turns it down when frames are slow).
pub fn particle_count(w: f64, h: f64, quality: f64) -> usize {
    ((300.0 * (w * h) / (1920.0 * 1080.0)) * quality.clamp(0.0, 1.0)).round().clamp(0.0, 900.0) as usize
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Particle {
    /// Miles east and south of Buffalo (the scope's own frame).
    pub x: f64,
    pub y: f64,
    /// Where it was a moment ago, for the streak.
    pub px: f64,
    pub py: f64,
    pub age: f64,
    pub life: f64,
}

impl Particle {
    /// 0 at birth, rising to 1 by a fifth of its life and falling back to 0 at the end: particles fade
    /// in and out instead of popping.
    pub fn opacity(&self) -> f64 {
        let t = (self.age / self.life).clamp(0.0, 1.0);
        (t / 0.2).min(1.0).min((1.0 - t) / 0.2).max(0.0)
    }
}

/// A small deterministic generator (xorshift64*).
#[derive(Debug, Clone)]
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[derive(Debug, Clone)]
pub struct Flow {
    pub particles: Vec<Particle>,
    rng: Rng,
}

impl Flow {
    pub fn new(count: usize, seed: u64) -> Self {
        let mut f = Flow { particles: Vec::with_capacity(count), rng: Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1) };
        for _ in 0..count {
            let mut p = f.spawn();
            p.age = f.rng.next() * p.life; // spread the ages so they do not all fade together
            f.particles.push(p);
        }
        f
    }

    fn spawn(&mut self) -> Particle {
        // Uniform over the disc.
        let r = RADIUS_MILES * self.rng.next().sqrt();
        let a = self.rng.next() * std::f64::consts::TAU;
        let (x, y) = (r * a.cos(), r * a.sin());
        Particle { x, y, px: x, py: y, age: 0.0, life: 6.0 + self.rng.next() * 6.0 }
    }

    /// Resize the swarm (the quality ladder): extra particles are dropped, new ones spawned.
    pub fn set_count(&mut self, count: usize) {
        self.particles.truncate(count);
        while self.particles.len() < count {
            let p = self.spawn();
            self.particles.push(p);
        }
    }

    /// Advance every particle by `dt` seconds along the wind. A particle that has lived its life, or left
    /// the 50-mile disc, is reborn somewhere else in it. With no wind data nothing moves (and nothing is
    /// drawn: see `opacity`).
    pub fn step(&mut self, dt: f64, samples: &[Sample]) {
        for i in 0..self.particles.len() {
            let mut p = self.particles[i];
            p.px = p.x;
            p.py = p.y;
            p.age += dt;
            let pos = unproject(p.x, p.y);
            if let Some((east, north)) = wind_at(samples, pos) {
                // mph -> miles per second, sped up; y runs south.
                let k = TIME_SCALE / 3600.0;
                p.x += east * k * dt;
                p.y -= north * k * dt;
            }
            if p.age >= p.life || p.x.hypot(p.y) > RADIUS_MILES {
                p = self.spawn();
            }
            self.particles[i] = p;
        }
    }
}

/// The lat/lon of a point given in miles east and south of Buffalo (the inverse of `geo::project`).
pub fn unproject(x: f64, y: f64) -> LatLon {
    let miles_per_deg_lat = 3958.8f64.to_radians();
    LatLon { lat: super::geo::BUFFALO.lat - y / miles_per_deg_lat, lon: super::geo::BUFFALO.lon + x / (miles_per_deg_lat * super::geo::BUFFALO.lat.to_radians().cos()) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_arrow_points_the_way_the_wind_blows_and_calm_has_none() {
        // A west wind (from the west) blows east: the tip is to the right of the tail, level.
        let a = super::arrow(100.0, 100.0, 10.0, 0.0, 12.0, 30.0).unwrap();
        assert!(a[1].0 > a[0].0 && (a[1].1 - a[0].1).abs() < 1e-9);
        // A north wind blows south: down the screen.
        let b = super::arrow(100.0, 100.0, 0.0, -10.0, 12.0, 30.0).unwrap();
        assert!(b[1].1 > b[0].1);
        assert!(super::arrow(0.0, 0.0, 0.2, 0.2, 12.0, 30.0).is_none());
        let strong = super::arrow(0.0, 0.0, 40.0, 0.0, 12.0, 30.0).unwrap();
        assert!((strong[1].0 - strong[0].0 - 30.0).abs() < 1e-9, "capped at the longest");
    }

    #[test]
    fn the_arrow_grid_covers_the_window() {
        let g = super::arrow_grid(300.0, 200.0, 100.0);
        assert_eq!(g.len(), 6);
    }

    use super::*;
    use crate::cameras::scenario::{build, Scenario};

    fn at(lat: f64, lon: f64) -> LatLon {
        LatLon { lat, lon }
    }

    fn s(lat: f64, lon: f64, from: f64, mph: f64) -> Sample {
        Sample { pos: at(lat, lon), from_deg: from, mph }
    }

    #[test]
    fn a_wind_from_the_west_blows_east_and_one_from_the_north_blows_south() {
        let (e, n) = vector(&s(42.9, -78.8, 270.0, 20.0));
        assert!((e - 20.0).abs() < 1e-9 && n.abs() < 1e-9, "from the west -> east: {e},{n}");
        let (e, n) = vector(&s(42.9, -78.8, 0.0, 10.0));
        assert!(e.abs() < 1e-9 && (n + 10.0).abs() < 1e-9, "from the north -> south");
        let (e, n) = vector(&s(42.9, -78.8, 225.0, 14.0)); // from the south-west -> toward the north-east
        assert!(e > 0.0 && n > 0.0);
    }

    #[test]
    fn interpolation_returns_the_sample_on_top_of_it_a_blend_between_and_nothing_without_data() {
        let a = s(42.9, -78.8, 270.0, 20.0); // blows east
        let b = s(43.1, -78.8, 90.0, 20.0); // blows west
        assert_eq!(wind_at(&[], at(42.9, -78.8)), None);
        let on_a = wind_at(&[a, b], at(42.9, -78.8)).unwrap();
        assert!((on_a.0 - 20.0).abs() < 1e-9, "at a sample it is that sample");
        // Halfway between two opposite winds they cancel.
        let mid = wind_at(&[a, b], at(43.0, -78.8)).unwrap();
        assert!(mid.0.abs() < 0.5, "{mid:?}");
        // Nearer one dominates.
        let near_a = wind_at(&[a, b], at(42.95, -78.8)).unwrap();
        assert!(near_a.0 > 5.0, "closer to the east-blowing sample: {near_a:?}");
        let near_b = wind_at(&[a, b], at(43.05, -78.8)).unwrap();
        assert!(near_b.0 < -5.0);
        // A single sample is the wind everywhere.
        let far = wind_at(&[a], at(42.3, -79.5)).unwrap();
        assert!((far.0 - 20.0).abs() < 1e-9);
    }

    #[test]
    fn samples_come_from_the_conditions_and_the_metars_with_a_known_station() {
        let f = build(Scenario::LakeEffect);
        let smp = samples_from(&f.conditions, &f.metars);
        assert_eq!(smp.len(), 3, "KBUF from the conditions plus KIAG and KDKK from the METARs");
        assert_eq!(smp[0].from_deg, 240.0);
        assert!((smp[0].mph - 26.0).abs() < 1e-9);
        let kiag = smp.iter().find(|x| (x.pos.lat - 43.1075).abs() < 1e-6).unwrap();
        assert!((kiag.mph - 18.0 * 1.15078).abs() < 1e-6, "knots become mph");
        // No wind reading, no samples.
        let mut calm = f.conditions.clone();
        calm.wind_from_deg = None;
        assert!(samples_from(&calm, &[]).is_empty());
    }

    #[test]
    fn the_particle_count_scales_with_the_window_and_the_quality_tier() {
        assert_eq!(particle_count(1920.0, 1080.0, 1.0), 300);
        assert_eq!(particle_count(3840.0, 2160.0, 1.0), 900, "capped");
        assert_eq!(particle_count(1280.0, 720.0, 1.0), 133);
        assert_eq!(particle_count(1920.0, 1080.0, 0.5), 150);
        assert_eq!(particle_count(1920.0, 1080.0, 0.0), 0);
        assert_eq!(particle_count(1920.0, 1080.0, 7.0), 300, "quality is clamped");
    }

    #[test]
    fn particles_drift_with_the_wind_stay_in_the_scope_and_are_reborn_at_the_edge() {
        let smp = vec![s(42.9, -78.8, 270.0, 25.0)]; // a steady west wind
        let mut f = Flow::new(200, 7);
        assert_eq!(f.particles.len(), 200);
        assert!(f.particles.iter().all(|p| p.x.hypot(p.y) <= RADIUS_MILES));
        let before: Vec<f64> = f.particles.iter().map(|p| p.x).collect();
        for _ in 0..10 {
            f.step(0.1, &smp);
        }
        let moved_east = f.particles.iter().zip(&before).filter(|(p, b)| p.x > **b).count();
        assert!(moved_east > 150, "most particles moved east: {moved_east}");
        // Run a long time: none ever leaves the disc, the count holds, and ages stay within lives.
        for _ in 0..2000 {
            f.step(0.05, &smp);
            assert!(f.particles.iter().all(|p| p.x.hypot(p.y) <= RADIUS_MILES + 1.0));
        }
        assert_eq!(f.particles.len(), 200);
        assert!(f.particles.iter().all(|p| p.age <= p.life + 0.2));
    }

    #[test]
    fn it_is_deterministic_for_a_seed_and_particles_stand_still_without_wind() {
        let smp = vec![s(42.9, -78.8, 200.0, 12.0)];
        let (mut a, mut b) = (Flow::new(50, 42), Flow::new(50, 42));
        for _ in 0..30 {
            a.step(0.1, &smp);
            b.step(0.1, &smp);
        }
        assert_eq!(a.particles, b.particles);
        assert!(Flow::new(50, 43).particles != Flow::new(50, 42).particles, "another seed, another sky");
        let mut still = Flow::new(10, 1);
        let before: Vec<(f64, f64)> = still.particles.iter().map(|p| (p.x, p.y)).collect();
        still.step(0.01, &[]);
        assert_eq!(still.particles.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>(), before, "no wind data: nothing moves");
    }

    #[test]
    fn the_swarm_can_be_resized_for_the_quality_ladder_and_particles_fade_in_and_out() {
        let mut f = Flow::new(100, 3);
        f.set_count(40);
        assert_eq!(f.particles.len(), 40);
        f.set_count(120);
        assert_eq!(f.particles.len(), 120);
        let p = |age: f64| Particle { x: 0.0, y: 0.0, px: 0.0, py: 0.0, age, life: 10.0 };
        assert_eq!(p(0.0).opacity(), 0.0, "invisible at birth");
        assert_eq!(p(2.0).opacity(), 1.0, "fully in by a fifth of its life");
        assert_eq!(p(5.0).opacity(), 1.0);
        assert!(p(9.0).opacity() < 1.0 && p(9.0).opacity() > 0.0, "fading out");
        assert_eq!(p(10.0).opacity(), 0.0, "gone at the end");
    }

    #[test]
    fn unproject_inverts_the_scopes_projection() {
        let q = unproject(10.0, -5.0);
        let (x, y) = crate::cameras::geo::project(q);
        assert!((x - 10.0).abs() < 1e-6 && (y + 5.0).abs() < 1e-6, "{x},{y}");
    }
}
