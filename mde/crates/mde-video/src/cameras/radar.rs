//! The radar layer for WNY Now (W972): the last hour of weather radar, fetched for exactly what the
//! window shows, recoloured into the console's ramp, and looped with crossfades.
//!
//! Source: NOAA/NCEP's quality-controlled base reflectivity (MRMS) map layer, `conus_bref_qcd`
//! (opengeo.ncep.noaa.gov, a public US government WMS, no key), which has a time dimension with a frame
//! about every two minutes. Replaces the single stretched still of the old map.
//!
//! Pure except for `fetch_*`: frame choice, view geometry, recolouring and the loop clock are all
//! tested, and `synthetic_frames` gives the demo scenarios radar with no network.

use super::radar_palette::PALETTE;
use super::scope::Scope;
use super::theme;

pub const WMS: &str = "https://opengeo.ncep.noaa.gov/geoserver/conus/conus_bref_qcd/ows";
pub const USER_AGENT: &str = "neighbourhood-video radar";
/// One frame every five minutes over the last hour: up to 13 frames.
pub const SPAN_MS: i64 = 3_600_000;
pub const STEP_MS: i64 = 300_000;
pub const MAX_FRAMES: usize = 13;

pub fn caps_url() -> String {
    format!("{WMS}?service=WMS&version=1.3.0&request=GetCapabilities")
}

/// The frame times (Unix ms) listed in a GetCapabilities reply's time dimension, ascending. Interval
/// ("start/end/period") entries and unparsable ones are skipped.
pub fn parse_times(caps_xml: &str) -> Vec<i64> {
    let Some(i) = caps_xml.find("<Dimension name=\"time\"") else { return vec![] };
    let rest = &caps_xml[i..];
    let (Some(a), Some(b)) = (rest.find('>'), rest.find("</Dimension>")) else { return vec![] };
    let mut v: Vec<i64> = rest[a + 1..b]
        .split(',')
        .filter(|t| !t.contains('/'))
        .filter_map(|t| chrono::DateTime::parse_from_rfc3339(t.trim()).ok().map(|d| d.timestamp_millis()))
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The frames to show: for each five-minute step back from the latest frame, the listed frame nearest to
/// it (within half a step), oldest first, ending on the latest.
pub fn frame_times(times: &[i64]) -> Vec<i64> {
    let Some(&latest) = times.last() else { return vec![] };
    let mut out: Vec<i64> = Vec::new();
    for k in 0..MAX_FRAMES as i64 {
        let target = latest - k * STEP_MS;
        if target < latest - SPAN_MS {
            break;
        }
        if let Some(&t) = times.iter().min_by_key(|t| (**t - target).abs()) {
            if (t - target).abs() <= STEP_MS / 2 && !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out.sort_unstable();
    out
}

fn iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map(|d| d.format("%Y-%m-%dT%H:%M:%S.000Z").to_string()).unwrap_or_default()
}

/// A GetMap URL for a lon/lat box. `CRS:84` keeps the axis order longitude, latitude.
pub fn frame_url(bbox: (f64, f64, f64, f64), width: u32, height: u32, time_ms: i64) -> String {
    let (w, s, e, n) = bbox;
    format!(
        "{WMS}?service=WMS&version=1.3.0&request=GetMap&layers=conus_bref_qcd&styles=&format=image/png&transparent=true&crs=CRS:84&bbox={w:.5},{s:.5},{e:.5},{n:.5}&width={width}&height={height}&time={}",
        iso(time_ms)
    )
}

/// The lon/lat box the window shows, with `margin_px` extra on every side.
pub fn view_bbox(scope: &Scope, margin_px: f64) -> (f64, f64, f64, f64) {
    let nw = scope.from_px(-margin_px, -margin_px);
    let se = scope.from_px(scope.w + margin_px, scope.h + margin_px);
    (nw.lon, se.lat, se.lon, nw.lat)
}

/// Where an image for `bbox` goes in the current window, as (x, y, width, height) pixels: it follows
/// the zoom, so a frame fetched at one zoom still lines up while the zoom eases.
pub fn bbox_rect(scope: &Scope, bbox: (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
    let (w, s, e, n) = bbox;
    let (x0, y0) = scope.to_px(super::geo::LatLon { lat: n, lon: w });
    let (x1, y1) = scope.to_px(super::geo::LatLon { lat: s, lon: e });
    (x0, y0, x1 - x0, y1 - y0)
}

/// The pixel size to request for a window: half its size (the radar is 1 km native, so more adds only
/// blur), between 256 and 800 wide, keeping the window's shape.
pub fn request_size(scope: &Scope) -> (u32, u32) {
    let w = (scope.w / 2.0).clamp(256.0, 800.0);
    (w.round() as u32, (w * scope.h / scope.w).round().max(1.0) as u32)
}

// ---- recolouring -----------------------------------------------------------------------------

/// The reflectivity of a pixel, from the nearest colour in NOAA's own ramp. Approximate (a few dBZ);
/// colours beyond the ramp's strongest end read as that end.
pub fn dbz_of(r: u8, g: u8, b: u8) -> f64 {
    let d = |p: &(f64, u8, u8, u8)| {
        let (dr, dg, db) = (p.1 as i32 - r as i32, p.2 as i32 - g as i32, p.3 as i32 - b as i32);
        dr * dr + dg * dg + db * db
    };
    PALETTE.iter().min_by_key(|p| d(p)).map(|p| p.0).unwrap_or(0.0)
}

/// Recolour straight-alpha RGBA pixels (a decoded frame) into premultiplied RGBA in the console ramp:
/// transparent stays transparent, echoes under 6 dBZ vanish (6 to 10 fade in), the rest take `theme::radar_colour`.
pub fn recolour(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    let mut memo: std::collections::HashMap<u32, [u8; 4]> = std::collections::HashMap::new();
    for p in rgba.chunks_exact(4) {
        if p[3] == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let key = (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32;
        let px = *memo.entry(key).or_insert_with(|| {
            let (col, alpha) = theme::radar_colour(dbz_of(p[0], p[1], p[2]));
            let a = (alpha * 255.0).round() as f64;
            let m = |v: f64| (v.clamp(0.0, 1.0) * a).round() as u8; // premultiply
            [m(col.r), m(col.g), m(col.b), a as u8]
        });
        out.extend_from_slice(&px);
    }
    out
}

// ---- the loop --------------------------------------------------------------------------------

/// Steps through the frames, holds on the latest, and crossfades between neighbours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopClock {
    pub frames: usize,
    /// Time on each frame, including its crossfade into the next.
    pub step_ms: u64,
    /// Extra time held on the latest frame before the loop restarts.
    pub hold_ms: u64,
    pub fade_ms: u64,
}

/// Which two frames to draw and how far the second is faded in (0.0 = only `from`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopPos {
    pub from: usize,
    pub to: usize,
    pub blend: f64,
}

impl LoopClock {
    pub fn new(frames: usize) -> Self {
        LoopClock { frames, step_ms: 450, hold_ms: 1800, fade_ms: 300 }
    }

    pub fn cycle_ms(&self) -> u64 {
        self.step_ms * self.frames.saturating_sub(1) as u64 + self.hold_ms
    }

    pub fn at(&self, now_ms: u64) -> LoopPos {
        if self.frames <= 1 {
            return LoopPos { from: 0, to: 0, blend: 0.0 };
        }
        let last = self.frames - 1;
        let p = now_ms % self.cycle_ms();
        let moving = self.step_ms * last as u64;
        if p >= moving {
            return LoopPos { from: last, to: last, blend: 0.0 };
        }
        let i = (p / self.step_ms) as usize;
        let into = p % self.step_ms;
        let fade_start = self.step_ms - self.fade_ms;
        let blend = if into >= fade_start { (into - fade_start) as f64 / self.fade_ms as f64 } else { 0.0 };
        LoopPos { from: i, to: i + 1, blend }
    }
}

// ---- synthetic frames for the demo scenarios --------------------------------------------------

/// A frame of radar-coloured pixels, `w` x `h`, as a decoded NCEP image would be (straight alpha).
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub time_ms: i64,
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

fn ramp_colour(dbz: f64) -> [u8; 4] {
    // Colours straight from NOAA's own ramp, so recolouring a synthetic frame is the real path.
    let p = PALETTE.iter().min_by(|a, b| (a.0 - dbz).abs().partial_cmp(&(b.0 - dbz).abs()).unwrap()).unwrap();
    [p.1, p.2, p.3, 255]
}

/// Echo cells drifting east over the window: `cells` are (centre x, centre y, radius, peak dBZ) in
/// 0..1 window fractions; `drift` moves them right by that fraction per frame. Deterministic.
pub fn synthetic_frames(w: u32, h: u32, cells: &[(f64, f64, f64, f64)], drift: f64, frames: usize, end_ms: i64) -> Vec<Frame> {
    (0..frames)
        .map(|k| {
            let back = (frames - 1 - k) as f64;
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let (fx, fy) = (x as f64 / w as f64, y as f64 / h as f64);
                    let mut dbz = f64::NEG_INFINITY;
                    for &(cx, cy, r, peak) in cells {
                        let cx = cx - drift * back; // earlier frames are further west
                        let d = ((fx - cx) * (w as f64 / h as f64)).hypot(fy - cy) / r;
                        if d < 1.0 {
                            dbz = dbz.max(peak * (1.0 - d * d) + 8.0 * d * d);
                        }
                    }
                    if dbz > f64::NEG_INFINITY {
                        let i = ((y * w + x) * 4) as usize;
                        rgba[i..i + 4].copy_from_slice(&ramp_colour(dbz));
                    }
                }
            }
            Frame { time_ms: end_ms - (frames - 1 - k) as i64 * STEP_MS, w, h, rgba }
        })
        .collect()
}

// ---- live fetch ------------------------------------------------------------------------------

fn get(url: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let r = ureq::get(url).set("User-Agent", USER_AGENT).timeout(std::time::Duration::from_secs(25)).call().ok()?;
    let mut b = Vec::new();
    r.into_reader().take(6_000_000).read_to_end(&mut b).ok()?;
    Some(b)
}

/// The listed frame times (Unix ms), or `None` when NOAA did not answer.
pub fn fetch_times() -> Option<Vec<i64>> {
    let xml = String::from_utf8_lossy(&get(&caps_url())?).into_owned();
    let t = parse_times(&xml);
    (!t.is_empty()).then_some(t)
}

/// One decoded frame for a box, or `None` on any failure.
pub fn fetch_frame(bbox: (f64, f64, f64, f64), w: u32, h: u32, time_ms: i64) -> Option<Frame> {
    let png = get(&frame_url(bbox, w, h, time_ms))?;
    let im = image::load_from_memory(&png).ok()?.to_rgba8();
    Some(Frame { time_ms, w: im.width(), h: im.height(), rgba: im.into_raw() })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS: &str = r#"<Layer><Dimension name="time" units="ISO8601" default="2026-11-29T17:58:00.000Z">2026-11-29T16:58:00.000Z,2026-11-29T17:00:10.000Z,2026-11-29T17:02:05.000Z,2026-11-29T17:04:00.000Z,2026-11-29T17:08:00.000Z,2026-11-29T17:10:00.000Z,2026-11-29T17:14:00.000Z,2026-11-29T17:16:00.000Z,2026-11-29T17:20:00.000Z,2026-11-29T17:24:00.000Z,2026-11-29T17:28:00.000Z,2026-11-29T17:30:00.000Z,2026-11-29T17:34:00.000Z,2026-11-29T17:38:00.000Z,2026-11-29T17:40:00.000Z,2026-11-29T17:44:00.000Z,2026-11-29T17:48:00.000Z,2026-11-29T17:50:00.000Z,2026-11-29T17:54:00.000Z,2026-11-29T17:58:00.000Z</Dimension></Layer>"#;

    fn ms(s: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(s).unwrap().timestamp_millis()
    }

    #[test]
    fn the_time_dimension_is_parsed_sorted_and_deduplicated() {
        let t = parse_times(CAPS);
        assert_eq!(t.len(), 20);
        assert_eq!(*t.last().unwrap(), ms("2026-11-29T17:58:00Z"));
        assert!(t.windows(2).all(|w| w[0] < w[1]));
        assert!(parse_times("<nothing/>").is_empty());
        assert!(parse_times("<Dimension name=\"time\">2026-11-29T17:00:00Z/2026-11-29T18:00:00Z/PT2M</Dimension>").is_empty(), "an interval entry is not a frame");
    }

    #[test]
    fn one_frame_every_five_minutes_over_the_last_hour_ending_on_the_latest() {
        let t = parse_times(CAPS);
        let f = frame_times(&t);
        assert!(f.len() >= 10 && f.len() <= MAX_FRAMES, "{}", f.len());
        assert_eq!(*f.last().unwrap(), ms("2026-11-29T17:58:00Z"));
        assert!(f.windows(2).all(|w| w[0] < w[1]), "oldest first");
        for w in f.windows(2) {
            let gap = w[1] - w[0];
            assert!((120_000..=480_000).contains(&gap), "frames are about five minutes apart: {gap}");
        }
        assert!(f[0] >= ms("2026-11-29T17:58:00Z") - SPAN_MS - STEP_MS / 2, "within the hour");
        assert!(frame_times(&[]).is_empty());
        assert_eq!(frame_times(&[ms("2026-11-29T17:58:00Z")]).len(), 1);
    }

    #[test]
    fn the_map_url_asks_for_the_box_the_size_and_the_instant_in_lon_lat_order() {
        let u = frame_url((-79.5, 42.5, -78.2, 43.3), 640, 360, ms("2026-11-29T17:58:00Z"));
        assert!(u.starts_with(WMS) && u.contains("layers=conus_bref_qcd") && u.contains("crs=CRS:84"));
        assert!(u.contains("bbox=-79.50000,42.50000,-78.20000,43.30000") && u.contains("width=640&height=360"));
        assert!(u.contains("time=2026-11-29T17:58:00.000Z") && u.contains("transparent=true"));
        assert!(caps_url().contains("GetCapabilities"));
    }

    #[test]
    fn the_view_box_is_what_the_window_shows_and_a_frame_lands_back_on_the_window() {
        let s = Scope::new(1280.0, 720.0, 25.0);
        let b = view_bbox(&s, 0.0);
        // The window is 2*25 miles tall: about 0.72 degrees of latitude, centred on Buffalo.
        assert!(((b.3 - b.1) - 50.0 / 69.0).abs() < 0.01, "{b:?}");
        assert!(((b.1 + b.3) / 2.0 - 42.8864).abs() < 0.01 && b.0 < -78.8784 && b.2 > -78.8784);
        let (x, y, w, h) = bbox_rect(&s, b);
        assert!(x.abs() < 0.5 && y.abs() < 0.5 && (w - 1280.0).abs() < 1.0 && (h - 720.0).abs() < 1.0, "{x} {y} {w} {h}");
        // Zoom out after fetching: the same frame is smaller and still centred, so it keeps lining up.
        let far = Scope::new(1280.0, 720.0, 50.0);
        let (fx, fy, fw, fh) = bbox_rect(&far, b);
        assert!((fw - 640.0).abs() < 1.0 && (fh - 360.0).abs() < 1.0);
        assert!((fx + fw / 2.0 - 640.0).abs() < 1.0 && (fy + fh / 2.0 - 360.0).abs() < 1.0);
        // A margin widens the box.
        assert!(view_bbox(&s, 100.0).0 < b.0);
    }

    #[test]
    fn the_request_is_half_the_window_between_256_and_800_wide_keeping_its_shape() {
        assert_eq!(request_size(&Scope::new(1280.0, 720.0, 25.0)), (640, 360));
        assert_eq!(request_size(&Scope::new(3840.0, 2160.0, 25.0)), (800, 450));
        assert_eq!(request_size(&Scope::new(300.0, 300.0, 25.0)).0, 256);
    }

    #[test]
    fn colours_map_back_to_reflectivity_in_noaas_own_order() {
        // Weak (slate blue) < moderate (green) < strong (yellow/orange).
        let weak = dbz_of(83, 106, 164);
        let moderate = dbz_of(0, 150, 0);
        let strong = dbz_of(250, 200, 0);
        assert!(weak < moderate && moderate < strong, "{weak} {moderate} {strong}");
        assert!((-5.0..=15.0).contains(&weak), "light echo: {weak}");
        // Every colour of the ramp maps back to about its own value.
        for (d, r, g, b) in PALETTE.iter().step_by(5) {
            assert!((dbz_of(*r, *g, *b) - d).abs() < 3.0, "{d}");
        }
        // The table is ascending.
        assert!(PALETTE.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn recolouring_keeps_transparent_drops_clear_air_and_brightens_with_intensity() {
        let px = |dbz: f64| ramp_colour(dbz);
        let src: Vec<u8> = [[0, 0, 0, 0], px(-20.0), px(5.0), px(25.0), px(40.0), px(48.0)].concat();
        let out = recolour(&src);
        assert_eq!(out.len(), src.len());
        let a = |i: usize| out[i * 4 + 3];
        assert_eq!(a(0), 0, "transparent stays transparent");
        assert_eq!(a(1), 0, "clear-air returns vanish");
        assert_eq!(a(2), 0, "under 6 dBZ vanishes");
        let feathered = recolour(&px(8.0));
        assert!(feathered[3] > 0 && (feathered[3] as f64) < 0.45 * 255.0, "between 6 and 10 it fades in: {}", feathered[3]);
        assert!(a(3) > 100, "a real echo shows");
        assert!(a(5) >= a(4) && a(4) > a(3), "stronger is more opaque: {} {} {}", a(3), a(4), a(5));
        // Premultiplied: no channel exceeds its alpha.
        for i in 0..6 {
            assert!(out[i * 4] <= out[i * 4 + 3] && out[i * 4 + 1] <= out[i * 4 + 3] && out[i * 4 + 2] <= out[i * 4 + 3], "pixel {i}");
        }
        // Strong echoes are the console's near-white, weak ones its teal.
        let (weak, strong) = (&out[3 * 4..3 * 4 + 3], &out[5 * 4..5 * 4 + 3]);
        assert!(strong[0] as u32 + strong[1] as u32 + strong[2] as u32 > weak[0] as u32 + weak[1] as u32 + weak[2] as u32);
    }

    #[test]
    fn the_loop_steps_through_the_frames_fades_between_them_and_holds_on_the_latest() {
        let c = LoopClock::new(5);
        assert_eq!(c.cycle_ms(), 450 * 4 + 1800);
        assert_eq!(c.at(0), LoopPos { from: 0, to: 1, blend: 0.0 });
        assert_eq!(c.at(100).from, 0);
        let mid_fade = c.at(450 - 150);
        assert_eq!((mid_fade.from, mid_fade.to), (0, 1));
        assert!((mid_fade.blend - 0.5).abs() < 1e-9, "{}", mid_fade.blend);
        assert_eq!(c.at(450).from, 1, "the next step");
        // After the last step it holds on the latest frame with no fade...
        assert_eq!(c.at(450 * 4 + 10), LoopPos { from: 4, to: 4, blend: 0.0 });
        assert_eq!(c.at(450 * 4 + 1799).from, 4);
        // ...and then wraps to the start.
        assert_eq!(c.at(c.cycle_ms()).from, 0);
        // One frame is just that frame.
        assert_eq!(LoopClock::new(1).at(12345), LoopPos { from: 0, to: 0, blend: 0.0 });
        assert_eq!(LoopClock::new(0).at(5).blend, 0.0);
        // The blend never leaves 0..1 and the frames stay in range.
        for t in (0..c.cycle_ms() * 2).step_by(37) {
            let p = c.at(t);
            assert!((0.0..=1.0).contains(&p.blend) && p.to < 5 && p.from <= p.to);
        }
    }

    #[test]
    fn synthetic_storm_frames_are_deterministic_drift_east_and_recolour_to_visible_echoes() {
        let cells = [(0.5, 0.5, 0.25, 50.0)];
        let f = synthetic_frames(64, 36, &cells, 0.02, 6, ms("2026-11-29T17:58:00Z"));
        assert_eq!(f.len(), 6);
        assert_eq!(f, synthetic_frames(64, 36, &cells, 0.02, 6, ms("2026-11-29T17:58:00Z")));
        assert!(f.windows(2).all(|w| w[0].time_ms + STEP_MS == w[1].time_ms), "five minutes apart");
        let centre_x = |fr: &Frame| {
            let (mut sum, mut n) = (0.0, 0.0);
            for y in 0..fr.h {
                for x in 0..fr.w {
                    if fr.rgba[((y * fr.w + x) * 4 + 3) as usize] > 0 {
                        sum += x as f64;
                        n += 1.0;
                    }
                }
            }
            sum / n
        };
        assert!(centre_x(&f[5]) > centre_x(&f[0]) + 3.0, "the cell moves east over time");
        let shown = recolour(&f[5].rgba).chunks_exact(4).filter(|p| p[3] > 100).count();
        assert!(shown > 50, "the storm core shows after recolouring: {shown}");
    }

    #[test]
    #[ignore = "live NOAA/NCEP request"]
    fn live_radar_has_a_recent_hour_of_frames() {
        let times = fetch_times().expect("NCEP answered");
        let frames = frame_times(&times);
        assert!(frames.len() >= 6, "{} frames", frames.len());
        let s = Scope::new(1280.0, 720.0, 25.0);
        let (w, h) = request_size(&s);
        let f = fetch_frame(view_bbox(&s, 0.0), w, h, *frames.last().unwrap()).expect("a frame");
        assert_eq!((f.w, f.h), (w, h));
    }
}
