//! How the weather is drawn on the map (owner's rules, 2026-12-01): easy to read, never more than half hidden.
//!
//! * Snow, ice, rain and fog each have their own mark: rain is slanted dashes, snow is little asterisks, ice (freezing rain and
//!   sleet) is a cross-hatch, fog is long horizontal wisps. Heavier means denser marks, never a more opaque wash.
//! * The radar only measures how hard it is falling, not what. The kind comes from the nearest station's own report
//!   (its words, else its temperature), one kind for the whole map; it says so on the legend.
//! * The layers' opacities are budgeted so that, composited, they never cover more than half of what is underneath.
//! Pure: no drawing here.

use super::radar::{self, Frame};
use super::weather::Conditions;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precip {
    Rain,
    Snow,
    Ice,
}

impl Precip {
    pub fn label(self) -> &'static str {
        match self {
            Precip::Rain => "Rain",
            Precip::Snow => "Snow",
            Precip::Ice => "Ice",
        }
    }
}

/// What the map shows for the current conditions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
    pub precip: Precip,
    /// 0 = clear, 1 = dense fog (visibility under a quarter mile).
    pub fog: f64,
}

impl Default for Sky {
    fn default() -> Self {
        Sky { precip: Precip::Rain, fog: 0.0 }
    }
}

/// Decide the precipitation kind and the fog density from a station report.
pub fn infer(c: &Conditions, lake_effect: bool) -> Sky {
    let t = c.summary.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    let precip = if has(&["freezing", "sleet", "ice pellet", "wintry", "glaze"]) {
        Precip::Ice
    } else if has(&["snow", "flurr", "blizzard"]) {
        Precip::Snow
    } else if has(&["rain", "drizzle", "shower", "thunder", "storm"]) {
        Precip::Rain
    } else {
        // The report names no precipitation: go by how cold it is (and the lake-effect band, which is snow by definition).
        match c.temp_f {
            Some(f) if f <= 32.0 => Precip::Snow,
            Some(f) if f <= 40.0 && lake_effect => Precip::Snow,
            _ => Precip::Rain,
        }
    };
    let by_words = has(&["fog", "mist", "haze", "smoke"]);
    let by_sight: f64 = c.visibility_miles.map(|v| if v < 0.25 { 1.0 } else if v < 1.0 { 0.75 } else if v < 3.0 { 0.45 } else if v < 5.0 { 0.2 } else { 0.0 }).unwrap_or(0.0);
    let fog = if by_words { by_sight.max(0.3) } else { by_sight };
    Sky { precip, fog }
}

/// How hard it is falling, in three steps for the marks: 0 light, 1 moderate, 2 heavy.
pub fn level_of(dbz: f64) -> Option<usize> {
    if dbz < 6.0 {
        None
    } else if dbz < 25.0 {
        Some(0)
    } else if dbz < 40.0 {
        Some(1)
    } else {
        Some(2)
    }
}

/// Premultiplied white RGBA for one intensity level of a (straight-alpha, NCEP-coloured) frame: the alpha is where that level is
/// (soft at the faint edge, like the old ramp), to be used as a mask for the level's pattern.
pub fn level_mask(rgba: &[u8], level: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    let mut memo: std::collections::HashMap<u32, u8> = std::collections::HashMap::new();
    for p in rgba.chunks_exact(4) {
        let a = if p[3] == 0 {
            0
        } else {
            let key = (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32;
            *memo.entry(key).or_insert_with(|| {
                let dbz = radar::dbz_of(p[0], p[1], p[2]);
                if level_of(dbz) == Some(level) {
                    // A weak echo has a soft edge (6..10 dBZ fades in), as before.
                    if level == 0 { (((dbz - 6.0) / 4.0).clamp(0.0, 1.0) * 255.0) as u8 } else { 255 }
                } else {
                    0
                }
            })
        };
        out.extend_from_slice(&[a, a, a, a]);
    }
    out
}

/// The window of frames the map animates: the last 15 minutes (oldest first), at least two when there are two.
pub const WINDOW_MS: i64 = 15 * 60 * 1000;

pub fn recent(frames: &[Frame]) -> &[Frame] {
    let Some(last) = frames.last() else { return frames };
    let from = frames.iter().position(|f| f.time_ms >= last.time_ms - WINDOW_MS - 1000).unwrap_or(0);
    &frames[from.min(frames.len().saturating_sub(2))..]
}

/// Estimated drift of the echoes between two frames, in pixels of the frames themselves (x to the right, y down), found by
/// block-matching coarse intensity images. (0, 0) when nothing moved or the match is no better than not moving.
pub fn shift_between(a: &Frame, b: &Frame) -> (f64, f64) {
    const DS: usize = 4;
    if a.w != b.w || a.h != b.h || a.w < 16 || a.h < 16 {
        return (0.0, 0.0);
    }
    let (w, h) = ((a.w as usize) / DS, (a.h as usize) / DS);
    let coarse = |f: &Frame| -> Vec<f32> {
        let mut v = vec![0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut s = 0f32;
                for dy in 0..DS {
                    for dx in 0..DS {
                        let i = ((y * DS + dy) * f.w as usize + x * DS + dx) * 4;
                        s += if f.rgba[i + 3] == 0 { 0.0 } else { radar::dbz_of(f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]).max(0.0) as f32 };
                    }
                }
                v[y * w + x] = s / (DS * DS) as f32;
            }
        }
        v
    };
    let (ca, cb) = (coarse(a), coarse(b));
    let cost = |sx: i32, sy: i32| -> f32 {
        let (mut s, mut n) = (0f32, 0f32);
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let (px, py) = (x - sx, y - sy);
                if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
                    continue;
                }
                s += (cb[(y as usize) * w + x as usize] - ca[(py as usize) * w + px as usize]).abs();
                n += 1.0;
            }
        }
        if n < (w * h) as f32 * 0.5 { f32::MAX } else { s / n }
    };
    let rad = 6;
    let base = cost(0, 0);
    let (mut best, mut best_c) = ((0, 0), base);
    for sy in -rad..=rad {
        for sx in -rad..=rad {
            let c = cost(sx, sy);
            if c < best_c {
                best_c = c;
                best = (sx, sy);
            }
        }
    }
    // Only trust a clear improvement over standing still.
    if best == (0, 0) || best_c > base * 0.9 {
        return (0.0, 0.0);
    }
    (best.0 as f64 * DS as f64, best.1 as f64 * DS as f64)
}

// ---- the opacity budget ----------------------------------------------------------------------

/// Highest opacity any mark of each weather layer may have. Composited (not added) they stay under half.
pub const RADAR_MARK_MAX: f64 = 0.30;
pub const FOG_MAX: f64 = 0.10;
pub const ALERT_FILL_MAX: f64 = 0.10;
pub const TINT_MAX: f64 = 0.04;
pub const COMBINED_MAX: f64 = 0.5;

/// As the radar sweep passes over weather it lights up to this much of solid (a moment's exception to the budget, asked for by
/// the owner), then fades back over the next `SWEEP_TRAIL_DEG` degrees of the sweep's turn.
pub const SWEEP_PEAK: f64 = 0.75;
pub const SWEEP_TRAIL_DEG: f64 = 75.0;

/// The opacity of the extra layer drawn in the sweep's wake so that, over the ordinary marks, the result is `SWEEP_PEAK` solid:
/// 1 - (1 - base)(1 - top) = peak.
pub fn sweep_top_opacity() -> f64 {
    1.0 - (1.0 - SWEEP_PEAK) / (1.0 - RADAR_MARK_MAX)
}

/// How much of what is underneath is covered where every layer is at its highest: 1 - Π(1 - aᵢ).
pub fn worst_case_cover() -> f64 {
    1.0 - [RADAR_MARK_MAX, FOG_MAX, ALERT_FILL_MAX, TINT_MAX].iter().map(|a| 1.0 - a).product::<f64>()
}

/// The faint temperature wash colour for a reading in °F: cold blue to warm amber, at most `TINT_MAX` opaque.
pub fn tint_for(temp_f: f64) -> ((f64, f64, f64), f64) {
    let t = ((temp_f - 10.0) / 80.0).clamp(0.0, 1.0);
    let cold = (0.30, 0.55, 1.0);
    let warm = (1.0, 0.62, 0.20);
    let mixc = |a: f64, b: f64| a + (b - a) * t;
    ((mixc(cold.0, warm.0), mixc(cold.1, warm.1), mixc(cold.2, warm.2)), TINT_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cond(summary: &str, temp: Option<f64>, vis: Option<f64>) -> Conditions {
        Conditions { station: "KBUF".into(), timestamp: String::new(), summary: summary.into(), temp_f: temp, wind_mph: None, wind_from_deg: None, visibility_miles: vis }
    }

    #[test]
    fn the_four_kinds_are_told_apart_from_the_report() {
        assert_eq!(infer(&cond("Light Snow", Some(30.0), None), false).precip, Precip::Snow);
        assert_eq!(infer(&cond("Freezing Rain", Some(31.0), None), false).precip, Precip::Ice);
        assert_eq!(infer(&cond("Sleet", Some(33.0), None), false).precip, Precip::Ice);
        assert_eq!(infer(&cond("Light Rain", Some(45.0), None), false).precip, Precip::Rain);
        assert_eq!(infer(&cond("Cloudy", Some(25.0), None), false).precip, Precip::Snow, "no words: cold means snow");
        assert_eq!(infer(&cond("Cloudy", Some(55.0), None), false).precip, Precip::Rain);
        assert_eq!(infer(&cond("Cloudy", Some(38.0), None), true).precip, Precip::Snow, "lake effect is snow");
        let fog = infer(&cond("Fog/Mist", Some(40.0), Some(0.5)), false);
        assert!(fog.fog >= 0.7, "dense fog by words and sight: {}", fog.fog);
        assert_eq!(infer(&cond("Clear", Some(60.0), Some(10.0)), false).fog, 0.0);
        assert!(infer(&cond("Cloudy", Some(60.0), Some(2.0)), false).fog > 0.0, "low visibility alone is fog");
    }

    #[test]
    fn intensity_has_three_steps_and_nothing_below_six_dbz() {
        assert_eq!(level_of(3.0), None);
        assert_eq!(level_of(15.0), Some(0));
        assert_eq!(level_of(30.0), Some(1));
        assert_eq!(level_of(50.0), Some(2));
    }

    #[test]
    fn however_many_layers_are_on_less_than_half_is_covered() {
        assert!(worst_case_cover() <= COMBINED_MAX, "{:.3}", worst_case_cover());
        assert!(ALERT_FILL_MAX <= 0.15, "the alert fill is at most 15 %");
        let (_, a) = tint_for(20.0);
        assert!(a <= TINT_MAX);
    }

    #[test]
    fn the_sweep_lights_weather_to_three_quarters_solid_over_the_ordinary_marks() {
        let top = sweep_top_opacity();
        let result = 1.0 - (1.0 - RADAR_MARK_MAX) * (1.0 - top);
        assert!((result - SWEEP_PEAK).abs() < 1e-9, "{result}");
        assert!(top > 0.0 && top < 1.0);
    }

    #[test]
    fn the_last_fifteen_minutes_of_frames_are_kept() {
        let f = |m: i64| Frame { time_ms: m * 60_000, w: 1, h: 1, rgba: vec![0; 4] };
        let frames: Vec<Frame> = (0..=12).map(|k| f(k * 5)).collect();
        let r = recent(&frames);
        assert_eq!(r.len(), 4, "now and the three before it");
        assert_eq!(r.last().unwrap().time_ms, 60 * 60_000);
        assert_eq!(recent(&frames[..1]).len(), 1);
    }

    #[test]
    fn a_storm_that_moved_right_is_seen_to_move_right() {
        let cells_a = [(0.30, 0.5, 0.18, 45.0)];
        let cells_b = [(0.40, 0.5, 0.18, 45.0)];
        let a = radar::synthetic_frames(128, 128, &cells_a, 0.0, 1, 0).remove(0);
        let b = radar::synthetic_frames(128, 128, &cells_b, 0.0, 1, 0).remove(0);
        let (dx, dy) = shift_between(&a, &b);
        assert!(dx > 6.0 && dx < 20.0, "about 0.10 of 128 px to the right: {dx}");
        assert!(dy.abs() < 5.0, "{dy}");
        assert_eq!(shift_between(&a, &a), (0.0, 0.0));
    }

    #[test]
    fn a_level_mask_covers_only_its_own_echoes() {
        let f = radar::synthetic_frames(32, 32, &[(0.5, 0.5, 0.45, 50.0)], 0.0, 1, 0).remove(0);
        let alpha = |m: &[u8]| m.chunks_exact(4).filter(|p| p[3] > 0).count();
        let (l0, l2) = (level_mask(&f.rgba, 0), level_mask(&f.rgba, 2));
        assert!(alpha(&l0) > 0 && alpha(&l2) > 0);
        let both = l0.chunks_exact(4).zip(l2.chunks_exact(4)).filter(|(a, b)| a[3] > 0 && b[3] > 0).count();
        assert_eq!(both, 0, "no pixel is in two levels");
    }
}
