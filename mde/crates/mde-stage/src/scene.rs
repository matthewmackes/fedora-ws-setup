//! Scenes: pure functions from a `Frame` (the music and the weather right now) to drawing primitives. Coordinates are
//! 0.0-1.0 across the picture (y grows downward), colours are RGBA 0.0-1.0, so any renderer can draw them at any size.

use crate::mood::{Mood, Tempo};
use crate::weather::{self, Sky};

pub type Rgba = [f32; 4];

#[derive(Debug, Clone, PartialEq)]
pub enum Prim {
    /// A vertical gradient over the whole picture.
    Fill { top: Rgba, bottom: Rgba },
    Rect { x: f32, y: f32, w: f32, h: f32, c: Rgba },
    Circle { x: f32, y: f32, r: f32, c: Rgba },
    /// A circle drawn as an outline of width `w` (a fraction of the picture width).
    Ring { x: f32, y: f32, r: f32, w: f32, c: Rgba },
    Line { x0: f32, y0: f32, x1: f32, y1: f32, w: f32, c: Rgba },
}

/// Everything a scene may use. `bands` are spectrum levels 0.0-1.0, low to high; `beat` is 1.0 on a beat and fades to 0.0.
#[derive(Debug, Clone)]
pub struct Frame {
    pub bands: Vec<f32>,
    pub t: f64,
    pub beat: f32,
    pub mood: Mood,
    pub tempo: Tempo,
    pub sky: Sky,
    pub night: bool,
    pub temp_f: Option<f64>,
}

impl Frame {
    pub fn energy(&self) -> f32 {
        if self.bands.is_empty() { 0.0 } else { (self.bands.iter().sum::<f32>() / self.bands.len() as f32).clamp(0.0, 1.0) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SceneId {
    Bars,
    Mirror,
    Rings,
    Particles,
    Wash,
}

impl SceneId {
    pub const ALL: [SceneId; 5] = [SceneId::Bars, SceneId::Mirror, SceneId::Rings, SceneId::Particles, SceneId::Wash];

    pub fn name(self) -> &'static str {
        match self {
            SceneId::Bars => "Spectrum bars",
            SceneId::Mirror => "Mirror",
            SceneId::Rings => "Rings",
            SceneId::Particles => "Weather particles",
            SceneId::Wash => "Weather wash",
        }
    }

    /// The next scene in the list, wrapping (the manual "next scene" key).
    pub fn next(self) -> SceneId {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

/// A repeatable pseudo-random number in 0.0-1.0 for an integer seed (SplitMix64).
fn hash(seed: u64) -> f32 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 40) as f32 / (1u64 << 24) as f32
}

fn rgba(c: [f32; 3], a: f32) -> Rgba {
    [c[0], c[1], c[2], a.clamp(0.0, 1.0)]
}

fn background(f: &Frame) -> Prim {
    let p = weather::palette(f.sky, f.night, f.temp_f);
    Prim::Fill { top: rgba(p.top, 1.0), bottom: rgba(p.bottom, 1.0) }
}

fn bars(f: &Frame) -> Vec<Prim> {
    let p = weather::palette(f.sky, f.night, f.temp_f);
    let n = f.bands.len().max(1) as f32;
    let mut out = vec![background(f)];
    for (i, b) in f.bands.iter().enumerate() {
        let h = b.clamp(0.0, 1.0) * 0.8;
        let bw = 1.0 / n;
        out.push(Prim::Rect { x: i as f32 * bw + bw * 0.12, y: 0.95 - h, w: bw * 0.76, h, c: rgba(p.accent, 0.6 + 0.4 * b) });
    }
    out
}

fn mirror(f: &Frame) -> Vec<Prim> {
    let p = weather::palette(f.sky, f.night, f.temp_f);
    let n = f.bands.len().max(1) as f32;
    let mut out = vec![background(f)];
    for (i, b) in f.bands.iter().enumerate() {
        let h = b.clamp(0.0, 1.0) * 0.42;
        let bw = 1.0 / n;
        out.push(Prim::Rect { x: i as f32 * bw + bw * 0.15, y: 0.5 - h, w: bw * 0.7, h: h * 2.0, c: rgba(p.accent, 0.5 + 0.5 * b) });
    }
    out
}

fn rings(f: &Frame) -> Vec<Prim> {
    let p = weather::palette(f.sky, f.night, f.temp_f);
    let n = f.bands.len().max(1);
    let mut out = vec![background(f)];
    for (i, b) in f.bands.iter().enumerate() {
        let base = (i + 1) as f32 / n as f32 * 0.45;
        let r = base * (1.0 + 0.35 * b.clamp(0.0, 1.0) + 0.12 * f.beat);
        out.push(Prim::Ring { x: 0.5, y: 0.5, r, w: 0.004 + 0.012 * b.clamp(0.0, 1.0) + 0.006 * f.beat, c: rgba(p.accent, 0.25 + 0.6 * b.clamp(0.0, 1.0)) });
    }
    out
}

/// A field of particles whose motion is the weather: rain falls fast, snow drifts down slowly, a storm falls and shakes,
/// clear and cloudy skies let them rise. The music sets the speed (tempo) and the brightness (energy).
fn particles(f: &Frame) -> Vec<Prim> {
    let p = weather::palette(f.sky, f.night, f.temp_f);
    let speed = match f.tempo {
        Tempo::Slow => 0.04,
        Tempo::Medium => 0.07,
        Tempo::Fast => 0.11,
    } as f64;
    let (dy, sway, len): (f64, f64, f32) = match f.sky {
        Sky::Rain => (3.0, 0.0, 0.06),
        Sky::Storm => (4.0, 0.5, 0.07),
        Sky::Snow => (0.6, 1.0, 0.0),
        Sky::Fog => (0.15, 0.4, 0.0),
        Sky::Clear | Sky::Cloudy => (-0.5, 0.3, 0.0),
    };
    let e = f.energy();
    let mut out = vec![background(f)];
    for i in 0..80u64 {
        let (hx, hy, hs) = (hash(i * 3) as f64, hash(i * 3 + 1) as f64, hash(i * 3 + 2));
        let y = (hy + f.t * speed * dy * (0.6 + hs as f64)).rem_euclid(1.0);
        let x = (hx + (f.t * 0.3 + hy * 6.28).sin() * 0.02 * sway).rem_euclid(1.0);
        let a = 0.25 + 0.5 * e + 0.2 * f.beat;
        if len > 0.0 {
            out.push(Prim::Line { x0: x as f32, y0: y as f32, x1: x as f32, y1: y as f32 + len, w: 0.002 + 0.002 * hs, c: rgba(p.accent, a) });
        } else {
            out.push(Prim::Circle { x: x as f32, y: y as f32, r: 0.004 + 0.008 * hs + 0.01 * f.beat * hs, c: rgba(p.accent, a) });
        }
    }
    out
}

/// A slow wash of the weather's colours with a glow that breathes with the beat and the energy.
fn wash(f: &Frame) -> Vec<Prim> {
    let p = weather::palette(f.sky, f.night, f.temp_f);
    let r = 0.18 + 0.25 * f.energy() + 0.08 * f.beat;
    vec![background(f), Prim::Circle { x: 0.5, y: 0.55, r, c: rgba(p.accent, 0.10 + 0.15 * f.energy()) }, Prim::Circle { x: 0.5, y: 0.55, r: r * 0.55, c: rgba(p.accent, 0.12 + 0.2 * f.beat) }]
}

pub fn render(scene: SceneId, f: &Frame) -> Vec<Prim> {
    match scene {
        SceneId::Bars => bars(f),
        SceneId::Mirror => mirror(f),
        SceneId::Rings => rings(f),
        SceneId::Particles => particles(f),
        SceneId::Wash => wash(f),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn frame(bands: &[f32], t: f64, beat: f32, sky: Sky) -> Frame {
        Frame { bands: bands.to_vec(), t, beat, mood: Mood::Upbeat, tempo: Tempo::Medium, sky, night: false, temp_f: Some(60.0) }
    }

    fn in_range(p: &Prim) -> bool {
        let ok = |v: f32| (-0.2..=1.2).contains(&v);
        let ca = |c: &Rgba| c.iter().all(|x| (0.0..=1.0).contains(x));
        match p {
            Prim::Fill { top, bottom } => ca(top) && ca(bottom),
            Prim::Rect { x, y, w, h, c } => ok(*x) && ok(*y) && ok(*w) && ok(*h) && ca(c),
            Prim::Circle { x, y, r, c } => ok(*x) && ok(*y) && (0.0..=1.0).contains(r) && ca(c),
            Prim::Ring { x, y, r, w, c } => ok(*x) && ok(*y) && (0.0..=1.0).contains(r) && *w > 0.0 && ca(c),
            Prim::Line { x0, y0, x1, y1, w, c } => ok(*x0) && ok(*y0) && ok(*x1) && ok(*y1) && *w > 0.0 && ca(c),
        }
    }

    #[test]
    fn every_scene_draws_inside_the_picture_for_every_sky_and_is_repeatable() {
        let bands: Vec<f32> = (0..24).map(|i| (i as f32 / 24.0).sin().abs()).collect();
        for sky in [Sky::Clear, Sky::Cloudy, Sky::Rain, Sky::Snow, Sky::Storm, Sky::Fog] {
            for s in SceneId::ALL {
                let f = frame(&bands, 12.5, 0.7, sky);
                let a = render(s, &f);
                assert!(!a.is_empty() && a.iter().all(in_range), "{s:?} {sky:?}");
                assert!(matches!(a[0], Prim::Fill { .. }), "{s:?} starts with the weather background");
                assert_eq!(a, render(s, &f), "{s:?} gives the same picture for the same frame");
            }
        }
        // Silence and an empty spectrum never panic.
        for s in SceneId::ALL {
            assert!(render(s, &frame(&[], 0.0, 0.0, Sky::Clear)).iter().all(in_range));
        }
    }

    #[test]
    fn bars_follow_the_spectrum_and_the_mirror_is_symmetric_about_the_middle() {
        let f = frame(&[0.2, 0.9], 0.0, 0.0, Sky::Clear);
        let heights: Vec<f32> = render(SceneId::Bars, &f).iter().filter_map(|p| if let Prim::Rect { h, .. } = p { Some(*h) } else { None }).collect();
        assert_eq!(heights.len(), 2);
        assert!(heights[1] > heights[0] * 3.0, "{heights:?}");
        for p in render(SceneId::Mirror, &f) {
            if let Prim::Rect { y, h, .. } = p {
                assert!((y + h / 2.0 - 0.5).abs() < 1e-5, "centred on the middle line");
            }
        }
    }

    #[test]
    fn the_beat_enlarges_rings_and_wash_and_energy_brightens_particles() {
        let quiet = frame(&[0.3; 8], 1.0, 0.0, Sky::Clear);
        let hit = frame(&[0.3; 8], 1.0, 1.0, Sky::Clear);
        let radius = |f: &Frame, s| render(s, f).iter().filter_map(|p| match p { Prim::Circle { r, .. } | Prim::Ring { r, .. } => Some(*r), _ => None }).fold(0.0f32, f32::max);
        assert!(radius(&hit, SceneId::Rings) > radius(&quiet, SceneId::Rings));
        assert!(radius(&hit, SceneId::Wash) > radius(&quiet, SceneId::Wash));
        let alpha = |f: &Frame| match render(SceneId::Particles, f).get(1) {
            Some(Prim::Circle { c, .. }) | Some(Prim::Line { c, .. }) => c[3],
            _ => 0.0,
        };
        assert!(alpha(&frame(&[0.9; 8], 1.0, 0.0, Sky::Clear)) > alpha(&frame(&[0.0; 8], 1.0, 0.0, Sky::Clear)));
    }

    #[test]
    fn the_weather_moves_the_particles_rain_falls_as_streaks_snow_drifts_and_clear_air_rises() {
        let y_of_first = |sky, t: f64| match render(SceneId::Particles, &frame(&[0.5; 8], t, 0.0, sky)).get(1) {
            Some(Prim::Circle { y, .. }) => *y,
            Some(Prim::Line { y0, .. }) => *y0,
            _ => f32::NAN,
        };
        // Rain is drawn as lines, snow and clear air as dots.
        assert!(matches!(render(SceneId::Particles, &frame(&[0.5; 8], 0.0, 0.0, Sky::Rain))[1], Prim::Line { .. }));
        assert!(matches!(render(SceneId::Particles, &frame(&[0.5; 8], 0.0, 0.0, Sky::Snow))[1], Prim::Circle { .. }));
        let wrap_down = |a: f32, b: f32| (b - a).rem_euclid(1.0);
        let rain = wrap_down(y_of_first(Sky::Rain, 0.0), y_of_first(Sky::Rain, 0.2));
        let snow = wrap_down(y_of_first(Sky::Snow, 0.0), y_of_first(Sky::Snow, 0.2));
        assert!(rain > snow * 2.0, "rain falls faster than snow ({rain} vs {snow})");
        let clear_up = wrap_down(y_of_first(Sky::Clear, 0.2), y_of_first(Sky::Clear, 0.0));
        assert!(clear_up < 0.5, "clear air rises (y decreases): {clear_up}");
    }

    #[test]
    fn scenes_cycle_in_order_and_wrap_and_every_scene_has_a_name() {
        let mut s = SceneId::Bars;
        let mut seen = vec![s];
        for _ in 0..SceneId::ALL.len() {
            s = s.next();
            seen.push(s);
        }
        assert_eq!(seen.first(), seen.last(), "after a full turn it is back at the start");
        assert!(SceneId::ALL.iter().all(|s| !s.name().is_empty()));
    }
}
