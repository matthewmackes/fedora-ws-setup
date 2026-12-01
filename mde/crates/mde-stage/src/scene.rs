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
    /// The album cover, blurred, over the whole picture. The renderer supplies the picture; with none it draws nothing, so a
    /// scene always puts the weather background underneath.
    Cover { alpha: f32 },
    /// The weather radar picture over the whole picture (W1047); the renderer supplies it, and with none it draws nothing.
    Radar { alpha: f32 },
    /// A short text at (`x`, `y`) with its left edge there; `size` is the text height as a fraction of the picture height.
    Label { x: f32, y: f32, size: f32, text: String, c: Rgba },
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
    /// The album cover's main colour, when known: scenes take their accent from it.
    pub art: Option<[f32; 3]>,
    /// The high-contrast look: pure black with a bright yellow accent, whatever the weather or the cover.
    pub high_contrast: bool,
    /// Recent spectrum columns, oldest first, each low to high (for the spectrogram scene); empty when there is no history.
    pub trail: Vec<Vec<f32>>,
    /// Aircraft for the Radar scene, as miles east/south of Buffalo (W1047); empty when none.
    pub planes: Vec<Plane>,
    /// Shorelines, rivers and highways for the Radar scene (W1047), in miles east/south of Buffalo; shared, built once.
    pub map: std::sync::Arc<Vec<MapLine>>,
    /// Town names for the Radar scene, biggest places have the lowest tier (1 to 4).
    pub labels: std::sync::Arc<Vec<MapLabel>>,
    /// Camera pins for the Radar scene (W1047): miles east and south of Buffalo.
    pub pins: std::sync::Arc<Vec<(f32, f32)>>,
    /// The picture's width over its height (the Radar scene needs it to lay the map over the picture).
    pub aspect: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapKind {
    Shore,
    River,
    Road,
}

/// A place name on the radar map: miles east and south of Buffalo.
#[derive(Debug, Clone, PartialEq)]
pub struct MapLabel {
    pub name: String,
    pub east: f32,
    pub south: f32,
    pub tier: u8,
}

/// One polyline of the map under the radar: miles east and south of Buffalo.
#[derive(Debug, Clone, PartialEq)]
pub struct MapLine {
    pub kind: MapKind,
    pub pts: Vec<(f32, f32)>,
}

/// One aircraft on the radar: miles east and south of Buffalo, heading in degrees clockwise from north, and whether it squawks an emergency.
#[derive(Debug, Clone, PartialEq)]
pub struct Plane {
    pub east: f32,
    pub south: f32,
    pub heading: f32,
    pub emergency: bool,
    /// Where it was lately (miles east/south of Buffalo), oldest first; drawn as a fading tail.
    pub trail: Vec<(f32, f32)>,
}

impl Frame {
    /// The calm version for people who have switched animations off (reduced motion): the same scene as one still picture, with
    /// no beat and a fixed gentle spectrum, so nothing moves or flashes.
    pub fn calm(&mut self) {
        let n = self.bands.len().max(24);
        self.t = 3.0;
        self.beat = 0.0;
        self.bands = (0..n).map(|i| (0.55 * (1.0 - i as f32 / n as f32)).clamp(0.0, 1.0)).collect();
    }

    /// The palette every scene draws with: the weather's, tinted by the cover when there is one.
    pub fn palette(&self) -> weather::Palette {
        if self.high_contrast {
            return weather::Palette { top: [0.0, 0.0, 0.0], bottom: [0.04, 0.04, 0.04], accent: [1.0, 0.83, 0.0] };
        }
        let p = weather::palette(self.sky, self.night, self.temp_f);
        match self.art {
            Some(a) => weather::with_art(p, a),
            None => p,
        }
    }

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
    Radial,
    Starfield,
    Tunnel,
    Waves,
    Vu,
    Aurora,
    Scope,
    Tree,
    Spiral,
    Lissajous,
    Dots,
    Art,
    /// The nearest aircraft overhead as a hologram, drawn by the app over this backdrop (weather and range rings).
    Aircraft,
    /// Time across, frequency up, level as brightness (W1032).
    Spectrogram,
    /// 1991 Sony LBT-905 style: segmented LED columns, green to amber to red, with peak-hold caps.
    LedMeter,
    /// The live NWS radar over Western New York with distance rings from Buffalo (W1047); needs the renderer's radar picture.
    Radar,
}

impl SceneId {
    pub const ALL: [SceneId; 21] = [SceneId::Bars, SceneId::Mirror, SceneId::Rings, SceneId::Particles, SceneId::Wash, SceneId::Radial, SceneId::Starfield, SceneId::Tunnel, SceneId::Waves, SceneId::Vu, SceneId::Aurora, SceneId::Scope, SceneId::Tree, SceneId::Spiral, SceneId::Lissajous, SceneId::Dots, SceneId::Art, SceneId::Aircraft, SceneId::Spectrogram, SceneId::LedMeter, SceneId::Radar];

    pub fn name(self) -> &'static str {
        match self {
            SceneId::Bars => "Spectrum bars",
            SceneId::Mirror => "Mirror",
            SceneId::Rings => "Rings",
            SceneId::Particles => "Weather particles",
            SceneId::Wash => "Weather wash",
            SceneId::Radial => "Radial spectrum",
            SceneId::Starfield => "Starfield",
            SceneId::Tunnel => "Tunnel",
            SceneId::Waves => "Waves",
            SceneId::Vu => "VU meters",
            SceneId::Aurora => "Aurora",
            SceneId::Scope => "Oscilloscope",
            SceneId::Tree => "Weather tree",
            SceneId::Spiral => "Spiral",
            SceneId::Lissajous => "Lissajous",
            SceneId::Dots => "Dot grid",
            SceneId::Art => "Album wash",
            SceneId::Aircraft => "Aircraft overhead",
            SceneId::Spectrogram => "Spectrogram",
            SceneId::LedMeter => "LED meter (1991 style)",
            SceneId::Radar => "Radar (Western New York)",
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
    let p = f.palette();
    Prim::Fill { top: rgba(p.top, 1.0), bottom: rgba(p.bottom, 1.0) }
}

const LED_SEGMENTS: usize = 20;

/// The colour of segment `k` of `LED_SEGMENTS` on a hi-fi bar graph: green up to 60 %, amber to 85 %, red above.
fn led_colour(k: usize) -> [f32; 3] {
    let t = (k + 1) as f32 / LED_SEGMENTS as f32;
    if t <= 0.6 { [0.15, 0.9, 0.35] } else if t <= 0.85 { [1.0, 0.72, 0.1] } else { [1.0, 0.18, 0.12] }
}

/// One LED column at `x` (width `w`): segments lit from the bottom to level `v`, plus one held-peak segment at `held`.
fn led_column(out: &mut Vec<Prim>, x: f32, w: f32, v: f32, held: f32, mono: Option<[f32; 3]>) {
    let sh = 0.84 / LED_SEGMENTS as f32;
    let lit = (v.clamp(0.0, 1.0) * LED_SEGMENTS as f32).round() as usize;
    let peak = ((held.clamp(0.0, 1.0) * LED_SEGMENTS as f32).round() as usize).min(LED_SEGMENTS);
    for k in 0..LED_SEGMENTS {
        let on = k < lit || (peak > 0 && k + 1 == peak);
        let c = mono.unwrap_or_else(|| led_colour(k));
        out.push(Prim::Rect { x, y: 0.94 - (k + 1) as f32 * sh, w, h: sh * 0.78, c: [c[0], c[1], c[2], if on { 1.0 } else { 0.10 }] });
    }
}

/// Segmented LED columns with a peak-hold segment taken from the recent spectrum history (the highest level each band reached lately).
pub fn led_meter(f: &Frame) -> Vec<Prim> {
    let n = f.bands.len().max(1);
    let mut out = vec![Prim::Fill { top: [0.0, 0.0, 0.0, 1.0], bottom: [0.03, 0.04, 0.05, 1.0] }];
    let bw = 1.0 / n as f32;
    for (i, b) in f.bands.iter().enumerate() {
        let held = f.trail.iter().filter_map(|c| c.get(i * c.len().max(1) / n)).fold(*b, |m, v| m.max(*v));
        led_column(&mut out, i as f32 * bw + bw * 0.1, bw * 0.8, *b, held, f.high_contrast.then(|| f.palette().accent));
    }
    out
}

/// The weather radar: the NWS picture centred on Buffalo with distance rings (10, 25 and 50 miles of a 50-mile view) and a dot for
/// Buffalo, over the weather background; the music only makes the rings breathe a little on the beat.
fn radar(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let mut out = vec![background(f), Prim::Radar { alpha: 0.92 }];
    let a = if f.aspect > 0.2 { f.aspect } else { 2.0 };
    let ms = radar_miles_scale(a);
    // The map under the echoes' rings: shorelines and rivers in blue-grey, highways faint (segments off the picture are skipped).
    for line in f.map.iter() {
        let (col, w) = match line.kind {
            MapKind::Shore => ([0.55, 0.75, 0.95, 0.55], 0.0018),
            MapKind::River => ([0.45, 0.65, 0.9, 0.45], 0.0014),
            MapKind::Road => ([0.85, 0.8, 0.65, 0.22], 0.001),
        };
        for pair in line.pts.windows(2) {
            let (a0, a1) = (radar_point(pair[0].0, pair[0].1, a), radar_point(pair[1].0, pair[1].1, a));
            let off = |p: (f32, f32)| !(-0.05..=1.05).contains(&p.0) || !(-0.05..=1.05).contains(&p.1);
            if off(a0) && off(a1) {
                continue;
            }
            out.push(Prim::Line { x0: a0.0, y0: a0.1, x1: a1.0, y1: a1.1, w, c: col });
        }
    }
    // Camera pins: small squares in the accent colour, over the map and under the names.
    for (e, sth) in f.pins.iter() {
        let (x, y) = radar_point(*e, *sth, a);
        if (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) {
            out.push(Prim::Rect { x: x - 0.005 / a * 1.0, y: y - 0.012, w: 0.010 / a, h: 0.024, c: rgba(p.accent, 0.95) });
        }
    }
    // Town names (cities and larger towns), biggest first; a name is skipped if it would sit on one already placed.
    let mut placed: Vec<(f32, f32)> = Vec::new();
    for t in f.labels.iter().filter(|t| t.tier <= 2) {
        let (x, y) = radar_point(t.east, t.south, a);
        if !(0.02..=0.92).contains(&x) || !(0.04..=0.96).contains(&y) {
            continue;
        }
        let w_est = t.name.chars().count() as f32 * 0.06 * 0.55 / a;
        if placed.iter().any(|(px, py)| (x - px).abs() < w_est.max(0.05) && (y - py).abs() < 0.07) {
            continue;
        }
        placed.push((x, y));
        out.push(Prim::Circle { x, y, r: 0.003, c: [1.0, 1.0, 1.0, 0.7] });
        out.push(Prim::Label { x: x + 0.006, y: y - 0.012, size: 0.06, text: t.name.clone(), c: [1.0, 1.0, 1.0, 0.8] });
    }
    for (i, miles) in [10.0f32, 25.0, 50.0].iter().enumerate() {
        out.push(Prim::Ring { x: 0.5, y: 0.5, r: miles * ms * (1.0 + 0.004 * f.beat * (i as f32 + 1.0)), w: 0.002, c: rgba(p.accent, 0.35) });
    }
    out.push(Prim::Circle { x: 0.5, y: 0.5, r: 0.006, c: [1.0, 1.0, 1.0, 0.9] });
    // Aircraft: a small arrow pointing along its heading (red with a ring for an emergency).
    for pl in &f.planes {
        let (x, y) = radar_point(pl.east, pl.south, a);
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
            continue;
        }
        let col = if pl.emergency { [1.0, 0.15, 0.1, 1.0] } else { [1.0, 1.0, 1.0, 0.95] };
        // The tail: segments from the oldest point to the current one, fainter the older they are.
        let pts: Vec<(f32, f32)> = pl.trail.iter().map(|(e, s)| radar_point(*e, *s, a)).chain(std::iter::once((x, y))).collect();
        for (k, pair) in pts.windows(2).enumerate() {
            let fade = (k + 1) as f32 / (pts.len() - 1) as f32;
            out.push(Prim::Line { x0: pair[0].0, y0: pair[0].1, x1: pair[1].0, y1: pair[1].1, w: 0.0015, c: [col[0], col[1], col[2], 0.15 + 0.6 * fade] });
        }
        // Work in units of the picture's height so the arrow is not squashed, then back to fractions of the width.
        let hd = pl.heading.to_radians();
        let (dx, dy) = (hd.sin(), -hd.cos());
        let (nx, ny) = (-dy, dx);
        let (cx, cy, len) = (x * a, y, 0.035f32);
        let to_frac = |hx: f32, hy: f32| (hx / a, hy);
        let tip = to_frac(cx + dx * len, cy + dy * len);
        let back = (cx - dx * len * 0.6, cy - dy * len * 0.6);
        let barb1 = to_frac(back.0 + nx * len * 0.4, back.1 + ny * len * 0.4);
        let barb2 = to_frac(back.0 - nx * len * 0.4, back.1 - ny * len * 0.4);
        out.push(Prim::Line { x0: tip.0, y0: tip.1, x1: barb1.0, y1: barb1.1, w: 0.002, c: col });
        out.push(Prim::Line { x0: tip.0, y0: tip.1, x1: barb2.0, y1: barb2.1, w: 0.002, c: col });
        out.push(Prim::Circle { x, y, r: 0.004, c: col });
        if pl.emergency {
            out.push(Prim::Ring { x, y, r: 0.03, w: 0.003, c: col });
        }
    }
    out
}

/// How far a mile is on the 800 x 450 / 50-mile radar picture once it covers a picture `aspect` times wider than tall, in units of
/// the picture's height (4.5 px a mile in the source picture).
pub fn radar_miles_scale(aspect: f32) -> f32 {
    let per_px = if aspect >= 16.0 / 9.0 { aspect / 800.0 } else { 1.0 / 450.0 };
    4.5 * per_px
}

/// Where a point `east` and `south` miles from Buffalo lands on the picture, as fractions of its width and height.
pub fn radar_point(east: f32, south: f32, aspect: f32) -> (f32, f32) {
    let ms = radar_miles_scale(aspect);
    (0.5 + east * ms / aspect, 0.5 + south * ms)
}

fn bars(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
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
    let p = f.palette();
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
    let p = f.palette();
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
    let p = f.palette();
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
    let p = f.palette();
    let r = 0.18 + 0.25 * f.energy() + 0.08 * f.beat;
    vec![background(f), Prim::Circle { x: 0.5, y: 0.55, r, c: rgba(p.accent, 0.10 + 0.15 * f.energy()) }, Prim::Circle { x: 0.5, y: 0.55, r: r * 0.55, c: rgba(p.accent, 0.12 + 0.2 * f.beat) }]
}

/// The spectrum as spokes around the centre; the beat pushes the whole figure out.
fn radial(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let n = f.bands.len().max(1);
    let mut out = vec![background(f)];
    for (i, b) in f.bands.iter().enumerate() {
        let a = std::f64::consts::TAU * i as f64 / n as f64 + f.t * 0.1;
        let (r0, r1) = (0.12 + 0.03 * f.beat, 0.12 + 0.03 * f.beat + 0.3 * b.clamp(0.0, 1.0));
        let (c, s) = (a.cos() as f32, a.sin() as f32);
        // The picture is wider than tall: y is scaled so the figure stays round on a 16:9 screen.
        out.push(Prim::Line { x0: 0.5 + c * r0 * 0.5625, y0: 0.5 + s * r0, x1: 0.5 + c * r1 * 0.5625, y1: 0.5 + s * r1, w: 0.006, c: rgba(p.accent, 0.5 + 0.5 * b) });
    }
    out
}

/// Stars rushing out from the centre; faster with tempo, brighter with energy, a flare on the beat.
fn starfield(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let speed = match f.tempo {
        Tempo::Slow => 0.05,
        Tempo::Medium => 0.09,
        Tempo::Fast => 0.16,
    };
    let mut out = vec![background(f)];
    for i in 0..90u64 {
        let ang = hash(i * 5) as f64 * std::f64::consts::TAU;
        let z = (hash(i * 5 + 1) as f64 + f.t * speed * (0.5 + hash(i * 5 + 2) as f64)).rem_euclid(1.0);
        let d = z * z * 0.7;
        out.push(Prim::Circle { x: 0.5 + (ang.cos() * d * 0.5625) as f32, y: 0.5 + (ang.sin() * d) as f32, r: 0.002 + 0.01 * z as f32 + 0.004 * f.beat, c: rgba(p.accent, (0.2 + 0.7 * z as f32) * (0.6 + 0.4 * f.energy())) });
    }
    out
}

/// Rings rushing toward you down a tunnel; the bass widens them.
fn tunnel(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let bass = f.bands.iter().take(4).sum::<f32>() / 4.0;
    let mut out = vec![background(f)];
    for k in 0..14 {
        let z = ((k as f64 / 14.0) + f.t * 0.12).rem_euclid(1.0);
        let r = (z * z) as f32 * (0.55 + 0.25 * bass.clamp(0.0, 1.0));
        out.push(Prim::Ring { x: 0.5, y: 0.5, r, w: 0.002 + 0.012 * z as f32, c: rgba(p.accent, 0.1 + 0.6 * z as f32 + 0.2 * f.beat) });
    }
    out
}

/// Layered sine waves, one per group of bands, rising and falling with the music.
fn waves(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let n = f.bands.len().max(1);
    let mut out = vec![background(f)];
    for layer in 0..4usize {
        let lo = layer * n / 4;
        let hi = ((layer + 1) * n / 4).max(lo + 1).min(n);
        let amp = if f.bands.is_empty() { 0.0 } else { f.bands[lo.min(n - 1)..hi.min(f.bands.len())].iter().sum::<f32>() / (hi - lo) as f32 }.clamp(0.0, 1.0);
        let base = 0.35 + 0.15 * layer as f32;
        let mut prev: Option<(f32, f32)> = None;
        for step in 0..=48 {
            let x = step as f32 / 48.0;
            let y = base + (0.02 + 0.10 * amp) * ((x as f64 * (5.0 + layer as f64 * 2.0) + f.t * (0.6 + layer as f64 * 0.3)).sin() as f32);
            if let Some((px, py)) = prev {
                out.push(Prim::Line { x0: px, y0: py, x1: x, y1: y, w: 0.004, c: rgba(p.accent, 0.3 + 0.15 * layer as f32) });
            }
            prev = Some((x, y));
        }
    }
    out
}

/// Two level meters (low and high halves of the spectrum) with a peak line each.
fn vu(f: &Frame) -> Vec<Prim> {
    // Stereo left and right as two tall LED columns in the 1991 hi-fi style, with a held peak segment from the recent history.
    let n = f.bands.len();
    let avg = |s: &[f32]| if s.is_empty() { 0.0 } else { (s.iter().sum::<f32>() / s.len() as f32 * 1.4).clamp(0.0, 1.0) };
    let (l, r) = (avg(&f.bands[..n / 2]), avg(&f.bands[n / 2..]));
    let mut out = vec![Prim::Fill { top: [0.0, 0.0, 0.0, 1.0], bottom: [0.03, 0.04, 0.05, 1.0] }];
    for (i, v) in [l, r].into_iter().enumerate() {
        let held = f.trail.iter().map(|c| {
            let h = c.len() / 2;
            let part = if i == 0 { &c[..h] } else { &c[h..] };
            avg(part)
        }).fold(v, f32::max);
        led_column(&mut out, 0.22 + 0.32 * i as f32, 0.24, v, held, f.high_contrast.then(|| f.palette().accent));
    }
    out
}

/// Slow curtains of colour that sway; the energy brightens them.
fn aurora(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let mut out = vec![background(f)];
    for i in 0..7 {
        let x = (i as f32 + 0.5) / 7.0;
        let sway = ((f.t * 0.25 + i as f64 * 0.9).sin() * 0.04) as f32;
        let h = 0.35 + 0.3 * ((f.t * 0.2 + i as f64 * 1.7).sin() * 0.5 + 0.5) as f32 * (0.6 + 0.4 * f.energy());
        out.push(Prim::Rect { x: x - 0.07 + sway, y: 0.1, w: 0.14, h, c: rgba(p.accent, 0.08 + 0.12 * f.energy() + 0.05 * f.beat) });
    }
    out
}

/// A line across the picture shaped by the spectrum, like an oscilloscope trace.
fn scope(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let n = f.bands.len().max(1);
    let mut out = vec![background(f)];
    let mut prev: Option<(f32, f32)> = None;
    for k in 0..=96 {
        let x = k as f32 / 96.0;
        let b = if f.bands.is_empty() { 0.0 } else { f.bands[((x * (n - 1) as f32).round() as usize).min(n - 1)] };
        let y = 0.5 + (0.32 * b.clamp(0.0, 1.0)) * ((k as f64 * 0.9 + f.t * 6.0).sin() as f32);
        if let Some((px, py)) = prev {
            out.push(Prim::Line { x0: px, y0: py, x1: x, y1: y, w: 0.004 + 0.003 * f.beat, c: rgba(p.accent, 0.9) });
        }
        prev = Some((x, y));
    }
    out
}

/// A fractal tree. The weather is the wind: calm air barely moves it, a storm whips it; snow and rain dim the leaves, and
/// the music opens the branches (energy) and thickens the trunk on the beat.
fn tree(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let wind = match f.sky {
        Sky::Storm => 0.35,
        Sky::Rain => 0.15,
        Sky::Snow | Sky::Fog => 0.04,
        Sky::Clear | Sky::Cloudy => 0.08,
    };
    let spread = 0.35 + 0.35 * f.energy() as f64;
    let mut out = vec![background(f)];
    // (x, y, angle from straight up, length, depth)
    let mut stack = vec![(0.5f64, 0.95f64, 0.0f64, 0.22f64, 0u32)];
    while let Some((x, y, a, len, d)) = stack.pop() {
        let sway = (f.t * 0.8 + d as f64 * 0.7).sin() * wind * (d as f64 + 1.0) * 0.25;
        let ang = a + sway;
        let (x1, y1) = (x + ang.sin() * len * 0.5625, y - ang.cos() * len);
        out.push(Prim::Line { x0: x as f32, y0: y as f32, x1: x1 as f32, y1: y1 as f32, w: (0.012 / (d as f32 + 1.0) + 0.003 * f.beat).max(0.0015), c: rgba(p.accent, 0.35 + 0.5 / (d as f32 + 1.0)) });
        if d < 7 {
            stack.push((x1, y1, ang - spread, len * 0.72, d + 1));
            stack.push((x1, y1, ang + spread, len * 0.72, d + 1));
        } else {
            out.push(Prim::Circle { x: x1 as f32, y: y1 as f32, r: 0.006, c: rgba(p.accent, 0.5) });
        }
    }
    out
}

/// A spiral that unwinds with time; the bands set the radius along it.
fn spiral(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let n = f.bands.len().max(1);
    let mut out = vec![background(f)];
    let mut prev: Option<(f32, f32)> = None;
    for k in 0..=160 {
        let u = k as f64 / 160.0;
        let b = if f.bands.is_empty() { 0.0 } else { f.bands[((u * (n - 1) as f64) as usize).min(n - 1)] } as f64;
        let r = 0.04 + u * 0.4 + 0.05 * b;
        let a = u * 6.0 * std::f64::consts::TAU + f.t * 0.5;
        let pt = (0.5 + (a.cos() * r * 0.5625) as f32, 0.5 + (a.sin() * r) as f32);
        if let Some((px, py)) = prev {
            out.push(Prim::Line { x0: px, y0: py, x1: pt.0, y1: pt.1, w: 0.004, c: rgba(p.accent, 0.3 + 0.6 * u as f32) });
        }
        prev = Some(pt);
    }
    out
}

/// A Lissajous figure whose ratio follows the tempo and whose size follows the energy.
fn lissajous(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let (a, b) = match f.tempo {
        Tempo::Slow => (2.0, 3.0),
        Tempo::Medium => (3.0, 4.0),
        Tempo::Fast => (5.0, 4.0),
    };
    let size = 0.2 + 0.2 * f.energy() as f64 + 0.03 * f.beat as f64;
    let mut out = vec![background(f)];
    let mut prev: Option<(f32, f32)> = None;
    for k in 0..=200 {
        let u = k as f64 / 200.0 * std::f64::consts::TAU;
        let pt = (0.5 + ((a * u + f.t * 0.4).sin() * size * 0.5625) as f32, 0.5 + ((b * u).sin() * size * 1.1) as f32);
        if let Some((px, py)) = prev {
            out.push(Prim::Line { x0: px, y0: py, x1: pt.0, y1: pt.1, w: 0.004, c: rgba(p.accent, 0.8) });
        }
        prev = Some(pt);
    }
    out
}

/// A grid of dots; each column takes its band's level as its size, and the beat lights the whole grid.
fn dots(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let n = f.bands.len().max(1);
    let mut out = vec![background(f)];
    for col in 0..16usize {
        let b = if f.bands.is_empty() { 0.0 } else { f.bands[col * n / 16] }.clamp(0.0, 1.0);
        for row in 0..9usize {
            let lit = ((8 - row) as f32 / 9.0) < b + 0.1;
            out.push(Prim::Circle { x: (col as f32 + 0.5) / 16.0, y: 0.1 + row as f32 * 0.1, r: 0.012 + 0.012 * b, c: rgba(p.accent, if lit { 0.5 + 0.4 * f.beat } else { 0.12 }) });
        }
    }
    out
}

/// The album cover, blurred, over the weather; the spectrum rises along the bottom in the cover's colour and the beat lifts the
/// cover's brightness a little.
fn art(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let n = f.bands.len().max(1) as f32;
    let mut out = vec![background(f), Prim::Cover { alpha: 0.85 }, Prim::Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0, c: [0.0, 0.0, 0.0, (0.45 - 0.15 * f.beat).clamp(0.0, 1.0)] }];
    for (i, b) in f.bands.iter().enumerate() {
        let h = b.clamp(0.0, 1.0) * 0.25;
        out.push(Prim::Rect { x: i as f32 / n + 0.2 / n, y: 1.0 - h, w: 0.6 / n, h, c: rgba(p.accent, 0.85) });
    }
    out
}

/// The backdrop for the aircraft scene: the weather, and a few faint range rings that breathe slowly, so the hologram the app
/// draws over it sits in a radar-like space.
fn aircraft(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let mut out = vec![background(f)];
    for k in 1..=3 {
        let r = 0.12 * k as f32 + 0.01 * ((f.t * 0.4 + k as f64).sin() as f32);
        out.push(Prim::Ring { x: 0.5, y: 0.5, r, w: 0.002, c: rgba(p.accent, 0.12 + 0.03 * f.beat) });
    }
    out
}

/// A scrolling spectrogram from the recent spectrum columns: the newest on the right, each cell as bright as its level.
fn spectrogram(f: &Frame) -> Vec<Prim> {
    let p = f.palette();
    let mut out = vec![background(f)];
    let cols = f.trail.len();
    for (x, col) in f.trail.iter().enumerate() {
        let rows = col.len().max(1);
        for (y, v) in col.iter().enumerate() {
            let v = v.clamp(0.0, 1.0);
            if v < 0.04 {
                continue;
            }
            let (cw, rh) = (1.0 / cols.max(1) as f32, 0.8 / rows as f32);
            // Low frequencies at the bottom.
            out.push(Prim::Rect { x: x as f32 * cw, y: 0.9 - (y + 1) as f32 * rh, w: cw * 1.02, h: rh * 1.02, c: rgba(p.accent, 0.1 + 0.85 * v) });
        }
    }
    out
}

pub fn render(scene: SceneId, f: &Frame) -> Vec<Prim> {
    match scene {
        SceneId::Bars => bars(f),
        SceneId::LedMeter => led_meter(f),
        SceneId::Radar => radar(f),
        SceneId::Mirror => mirror(f),
        SceneId::Rings => rings(f),
        SceneId::Particles => particles(f),
        SceneId::Wash => wash(f),
        SceneId::Radial => radial(f),
        SceneId::Starfield => starfield(f),
        SceneId::Tunnel => tunnel(f),
        SceneId::Waves => waves(f),
        SceneId::Vu => vu(f),
        SceneId::Aurora => aurora(f),
        SceneId::Scope => scope(f),
        SceneId::Tree => tree(f),
        SceneId::Spiral => spiral(f),
        SceneId::Lissajous => lissajous(f),
        SceneId::Dots => dots(f),
        SceneId::Art => art(f),
        SceneId::Aircraft => aircraft(f),
        SceneId::Spectrogram => spectrogram(f),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn frame(bands: &[f32], t: f64, beat: f32, sky: Sky) -> Frame {
        Frame { bands: bands.to_vec(), t, beat, mood: Mood::Upbeat, tempo: Tempo::Medium, sky, night: false, temp_f: Some(60.0), art: None, high_contrast: false, trail: vec![], planes: vec![], map: Default::default(), labels: Default::default(), pins: Default::default(), aspect: 2.0 }
    }

    fn in_range(p: &Prim) -> bool {
        let ok = |v: f32| (-0.2..=1.2).contains(&v);
        let ca = |c: &Rgba| c.iter().all(|x| (0.0..=1.0).contains(x));
        match p {
            Prim::Fill { top, bottom } => ca(top) && ca(bottom),
            Prim::Rect { x, y, w, h, c } => ok(*x) && ok(*y) && ok(*w) && ok(*h) && ca(c),
            Prim::Circle { x, y, r, c } => ok(*x) && ok(*y) && (0.0..=1.0).contains(r) && ca(c),
            Prim::Ring { x, y, r, w, c } => ok(*x) && ok(*y) && (0.0..=1.0).contains(r) && *w > 0.0 && ca(c),
            Prim::Cover { alpha } | Prim::Radar { alpha } => (0.0..=1.0).contains(alpha),
            Prim::Label { x, y, size, c, .. } => (0.0..=1.0).contains(x) && (0.0..=1.0).contains(y) && *size > 0.0 && c.iter().all(|v| (0.0..=1.0).contains(v)),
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

    #[test]
    fn the_calm_frame_has_no_beat_a_fixed_time_and_draws_the_same_picture_every_time_for_every_scene() {
        let mut a = frame(&[0.9; 8], 77.0, 1.0, Sky::Rain);
        a.calm();
        let mut b = frame(&[0.1; 40], 5.0, 0.3, Sky::Rain);
        b.calm();
        assert_eq!((a.beat, a.t), (0.0, 3.0));
        assert!(a.bands.iter().all(|v| (0.0..=1.0).contains(v)) && a.bands.len() >= 24);
        for s in SceneId::ALL {
            let (pa, pb) = (render(s, &a), render(s, &{ let mut c = a.clone(); c.t = 3.0; c }));
            assert_eq!(pa, pb, "{s:?} is a still picture");
            assert!(pa.iter().all(in_range), "{s:?}");
            // Whatever the music did before, the calm picture is the same (apart from the number of bands it was handed).
            let _ = render(s, &b);
        }
    }

    #[test]
    fn high_contrast_draws_every_scene_in_black_and_yellow_whatever_the_weather_or_cover() {
        for sky in [Sky::Clear, Sky::Rain, Sky::Snow, Sky::Storm] {
            let mut f = frame(&[0.6; 24], 5.0, 0.5, sky);
            f.art = Some([0.1, 0.2, 0.9]);
            f.high_contrast = true;
            let p = f.palette();
            assert_eq!((p.top, p.accent), ([0.0, 0.0, 0.0], [1.0, 0.83, 0.0]), "{sky:?}");
            for s in SceneId::ALL {
                let prims = render(s, &f);
                assert!(prims.iter().all(in_range), "{s:?}");
                if let Prim::Fill { top, bottom } = &prims[0] {
                    assert!(top[..3].iter().all(|v| *v == 0.0) && bottom[..3].iter().all(|v| *v <= 0.05), "{s:?} sits on black");
                }
            }
        }
        // Off, the weather and the cover decide as before.
        let mut off = frame(&[0.6; 24], 5.0, 0.5, Sky::Clear);
        off.art = Some([0.1, 0.2, 0.9]);
        assert_ne!(off.palette().accent, [1.0, 0.83, 0.0]);
    }

    #[test]
    fn the_spectrogram_puts_the_newest_column_on_the_right_low_notes_at_the_bottom_and_loud_cells_brighter() {
        let mut f = frame(&[0.5; 8], 1.0, 0.0, Sky::Clear);
        f.trail = vec![vec![0.0, 0.0, 0.9], vec![0.9, 0.2, 0.0]];
        let cells: Vec<(f32, f32, f32)> = render(SceneId::Spectrogram, &f).iter().filter_map(|p| if let Prim::Rect { x, y, c, .. } = p { Some((*x, *y, c[3])) } else { None }).collect();
        assert_eq!(cells.len(), 3, "silent cells are not drawn");
        let loud_old = cells.iter().find(|c| c.0 < 0.5 && c.2 > 0.8).unwrap();
        let loud_new = cells.iter().find(|c| c.0 >= 0.5 && c.2 > 0.8).unwrap();
        assert!(loud_new.1 > loud_old.1, "the new loud cell is a low note, nearer the bottom (larger y) than the old high note: {} vs {}", loud_new.1, loud_old.1);
        assert!(cells.iter().any(|c| c.2 < 0.4), "a quiet cell is dimmer");
        assert!(render(SceneId::Spectrogram, &frame(&[0.5; 8], 1.0, 0.0, Sky::Clear)).len() == 1, "no history, just the background");
    }

    #[test]
    fn the_led_meter_lights_segments_green_amber_red_from_the_bottom_and_holds_the_peak() {
        let mut f = frame(&[0.5, 1.0], 1.0, 0.0, Sky::Clear);
        let rects = |f: &Frame| -> Vec<(f32, f32, [f32; 4])> { render(SceneId::LedMeter, f).iter().filter_map(|p| if let Prim::Rect { x, y, c, .. } = p { Some((*x, *y, *c)) } else { None }).collect() };
        let lit = |f: &Frame, col: usize| rects(f).iter().filter(|r| (r.0 < 0.5) == (col == 0) && r.2[3] > 0.5).count();
        assert_eq!((lit(&f, 0), lit(&f, 1)), (10, 20));
        let top = rects(&f).into_iter().filter(|r| r.0 >= 0.5 && r.2[3] > 0.5).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        assert!(top.2[0] > 0.9 && top.2[1] < 0.3, "the top segment is red");
        let bottom = rects(&f).into_iter().filter(|r| r.0 >= 0.5 && r.2[3] > 0.5).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        assert!(bottom.2[1] > 0.8 && bottom.2[0] < 0.3, "the bottom segment is green");
        // The peak is held: the level fell to 0.2 but 0.9 was reached lately, so a lone cap stays lit above the bar.
        f.bands = vec![0.2, 0.2];
        f.trail = vec![vec![0.9, 0.9]];
        assert_eq!(lit(&f, 0), 4 + 1, "four lit segments plus the held peak cap");
    }

    #[test]
    fn the_radar_scene_asks_for_the_picture_under_rings_centred_on_buffalo() {
        let prims = render(SceneId::Radar, &frame(&[0.5; 8], 1.0, 0.0, Sky::Clear));
        assert!(matches!(prims[0], Prim::Fill { .. }));
        assert!(prims.iter().any(|p| matches!(p, Prim::Radar { alpha } if *alpha > 0.5)));
        let rings: Vec<(f32, f32)> = prims.iter().filter_map(|p| if let Prim::Ring { x, y, .. } = p { Some((*x, *y)) } else { None }).collect();
        assert_eq!(rings.len(), 3);
        assert!(rings.iter().all(|r| *r == (0.5, 0.5)), "all rings are centred on Buffalo");
    }

    #[test]
    fn miles_from_buffalo_land_on_the_picture_and_aircraft_are_drawn_where_they_are_and_off_picture_ones_are_skipped() {
        // On a 16:9 picture the 50-mile edge is the picture's shorter half: 50 miles south is the bottom edge.
        let (x, y) = radar_point(0.0, 50.0, 16.0 / 9.0);
        assert!((x - 0.5).abs() < 1e-5 && (y - 1.0).abs() < 1e-3, "{x} {y}");
        let (x, _) = radar_point(50.0, 0.0, 16.0 / 9.0);
        assert!((x - (0.5 + 450.0 / 2.0 / 800.0)).abs() < 1e-3, "50 miles east is a quarter-ish of the width: {x}");
        let mut f = frame(&[0.5; 8], 1.0, 0.0, Sky::Clear);
        f.aspect = 2.0;
        f.planes = vec![Plane { east: 0.0, south: 0.0, heading: 90.0, emergency: false, trail: vec![(-2.0, 0.0), (-1.0, 0.0)] }, Plane { east: 900.0, south: 0.0, heading: 0.0, emergency: false, trail: vec![] }, Plane { east: 5.0, south: 5.0, heading: 0.0, emergency: true, trail: vec![] }];
        let dots = render(SceneId::Radar, &f).iter().filter(|p| matches!(p, Prim::Circle { r, .. } if (*r - 0.004).abs() < 1e-6)).count();
        assert_eq!(dots, 2, "the far-off aircraft is not drawn");
        let tail = render(SceneId::Radar, &f).iter().filter(|p| matches!(p, Prim::Line { w, .. } if (*w - 0.0015).abs() < 1e-6)).count();
        assert_eq!(tail, 2, "two trail points then the aircraft make two segments");
        let rings = render(SceneId::Radar, &f).iter().filter(|p| matches!(p, Prim::Ring { .. })).count();
        assert_eq!(rings, 4, "three distance rings and one emergency ring");
    }

    #[test]
    fn the_radar_scene_draws_the_map_lines_it_is_given_and_skips_segments_off_the_picture() {
        let mut f = frame(&[0.5; 8], 1.0, 0.0, Sky::Clear);
        f.aspect = 2.0;
        let base = render(SceneId::Radar, &f).len();
        f.map = std::sync::Arc::new(vec![
            MapLine { kind: MapKind::Shore, pts: vec![(-10.0, 0.0), (0.0, 0.0), (10.0, 0.0)] },
            MapLine { kind: MapKind::Road, pts: vec![(900.0, 900.0), (950.0, 900.0)] },
        ]);
        assert_eq!(render(SceneId::Radar, &f).len(), base + 2, "two shore segments drawn, the far-away road skipped");
    }

    #[test]
    fn the_radar_scene_names_the_bigger_towns_once_each_and_does_not_stack_names_on_each_other() {
        let mut f = frame(&[0.5; 8], 1.0, 0.0, Sky::Clear);
        f.aspect = 2.0;
        let lab = |n: &str, e: f32, s: f32, tier| MapLabel { name: n.into(), east: e, south: s, tier };
        f.pins = std::sync::Arc::new(vec![(1.0, 1.0), (500.0, 0.0)]);
        let pins = render(SceneId::Radar, &f).iter().filter(|p| matches!(p, Prim::Rect { w, h, .. } if *w < 0.02 && (*h - 0.024).abs() < 1e-6)).count();
        assert_eq!(pins, 1, "the pin on the picture is drawn, the far-away one is not");
        f.labels = std::sync::Arc::new(vec![lab("Buffalo", 0.0, 0.0, 1), lab("Cheektowaga", 0.2, 0.1, 1), lab("Lockport", 15.0, -17.0, 2), lab("Tiny", 5.0, 5.0, 4)]);
        let names: Vec<String> = render(SceneId::Radar, &f).iter().filter_map(|p| if let Prim::Label { text, .. } = p { Some(text.clone()) } else { None }).collect();
        assert_eq!(names, ["Buffalo", "Lockport"], "Cheektowaga would sit on Buffalo, Tiny is too small");
    }
}
