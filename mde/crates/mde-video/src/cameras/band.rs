//! The lake-effect band (W993), INFERRED from the radar: the echo inside the lake-effect alert's area, when it is long
//! and thin, is described as a band with a length, a width and the direction it runs. Radar shows precipitation, not
//! the cause, so the card labels it "inferred from radar" (R-W1). Pure and deterministic.

use super::geo::{project, LatLon};
use super::radar::{dbz_of, Frame};

/// Weakest echo that counts (light snow shows from about 15 dBZ).
pub const MIN_DBZ: f64 = 18.0;
/// A band is at least this much longer than wide; anything rounder is a patch of snow, not a band.
pub const MIN_ELONGATION: f64 = 2.0;
/// Fewest echo pixels worth describing.
pub const MIN_PIXELS: usize = 40;

#[derive(Debug, Clone, PartialEq)]
pub struct Band {
    pub centre: LatLon,
    pub length_mi: f64,
    pub width_mi: f64,
    /// The direction the long axis runs, 0 to 180 degrees clockwise from north (a line has no head or tail).
    pub axis_deg: f64,
    pub pixels: usize,
}

fn inside(rings: &[Vec<[f64; 2]>], lon: f64, lat: f64) -> bool {
    let mut hit = false;
    for ring in rings {
        let mut j = ring.len().wrapping_sub(1);
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[j]);
            if (a[1] > lat) != (b[1] > lat) && lon < (b[0] - a[0]) * (lat - a[1]) / (b[1] - a[1]) + a[0] {
                hit = !hit;
            }
            j = i;
        }
    }
    hit
}

/// The band in `frame` (drawn for `bbox` = west, south, east, north) inside `rings` (`[lon, lat]` rings of the alert's area).
pub fn infer(frame: &Frame, bbox: (f64, f64, f64, f64), rings: &[Vec<[f64; 2]>]) -> Option<Band> {
    if frame.w < 2 || frame.h < 2 || rings.is_empty() || frame.rgba.len() < (frame.w * frame.h * 4) as usize {
        return None;
    }
    let (west, south, east, north) = bbox;
    // Miles per pixel, east-west and north-south, at the middle of the box.
    let mid = LatLon { lat: (south + north) / 2.0, lon: (west + east) / 2.0 };
    let (x0, _) = project(LatLon { lat: mid.lat, lon: west });
    let (x1, _) = project(LatLon { lat: mid.lat, lon: east });
    let (_, y0) = project(LatLon { lat: north, lon: mid.lon });
    let (_, y1) = project(LatLon { lat: south, lon: mid.lon });
    let (mx, my) = ((x1 - x0) / frame.w as f64, (y1 - y0) / frame.h as f64);
    let mut pts: Vec<(f64, f64, f64, f64)> = Vec::new(); // (east mi, south mi, lon, lat)
    for py in 0..frame.h {
        for px in 0..frame.w {
            let i = ((py * frame.w + px) * 4) as usize;
            let (r, g, b, a) = (frame.rgba[i], frame.rgba[i + 1], frame.rgba[i + 2], frame.rgba[i + 3]);
            if a < 128 || dbz_of(r, g, b) < MIN_DBZ {
                continue;
            }
            let lon = west + (px as f64 + 0.5) / frame.w as f64 * (east - west);
            let lat = north - (py as f64 + 0.5) / frame.h as f64 * (north - south);
            if inside(rings, lon, lat) {
                pts.push((px as f64 * mx, py as f64 * my, lon, lat));
            }
        }
    }
    if pts.len() < MIN_PIXELS {
        return None;
    }
    let n = pts.len() as f64;
    let (cx, cy) = (pts.iter().map(|p| p.0).sum::<f64>() / n, pts.iter().map(|p| p.1).sum::<f64>() / n);
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for p in &pts {
        let (dx, dy) = (p.0 - cx, p.1 - cy);
        sxx += dx * dx;
        syy += dy * dy;
        sxy += dx * dy;
    }
    let (sxx, syy, sxy) = (sxx / n, syy / n, sxy / n);
    let tr = sxx + syy;
    let disc = ((sxx - syy) / 2.0).powi(2) + sxy * sxy;
    let (l1, l2) = (tr / 2.0 + disc.sqrt(), (tr / 2.0 - disc.sqrt()).max(0.0));
    // A uniform strip of length L has standard deviation L / sqrt(12) along it.
    let (length, width) = (l1.sqrt() * 12f64.sqrt(), l2.sqrt() * 12f64.sqrt());
    if width < 1e-6 || length / width.max(1.0) < MIN_ELONGATION {
        return None;
    }
    // The major axis angle from the x (east) axis towards y (south); a bearing is clockwise from north.
    let theta = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    let (ex, ey) = (theta.cos(), theta.sin());
    let axis_deg = ex.atan2(-ey).to_degrees().rem_euclid(180.0);
    let (clon, clat) = (pts.iter().map(|p| p.2).sum::<f64>() / n, pts.iter().map(|p| p.3).sum::<f64>() / n);
    Some(Band { centre: LatLon { lat: clat, lon: clon }, length_mi: length, width_mi: width, axis_deg, pixels: pts.len() })
}

/// "30 × 8 mi, WSW to ENE": length by width, then the way it runs. The card labels the line "Band (inferred)".
pub fn describe(b: &Band) -> String {
    let compass = |deg: f64| super::hud::cardinal(deg.rem_euclid(360.0));
    let round5 = |v: f64| ((v / 5.0).round() * 5.0).max(5.0) as i64;
    format!("{} × {} mi, {} to {}", round5(b.length_mi), round5(b.width_mi), compass(b.axis_deg + 180.0), compass(b.axis_deg))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: u32, h: u32, on: impl Fn(u32, u32) -> bool) -> Frame {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                if on(x, y) {
                    let i = ((y * w + x) * 4) as usize;
                    // A strong echo colour from NOAA's ramp (dark green to red range reads well above 18 dBZ).
                    rgba[i..i + 4].copy_from_slice(&[250, 150, 0, 255]);
                }
            }
        }
        Frame { time_ms: 0, w, h, rgba }
    }

    /// A box 1 degree of longitude and latitude around Buffalo, and a ring that covers all of it.
    fn world() -> ((f64, f64, f64, f64), Vec<Vec<[f64; 2]>>) {
        let (w, s, e, n) = (-79.4, 42.4, -78.4, 43.4);
        ((w, s, e, n), vec![vec![[w, s], [e, s], [e, n], [w, n]]])
    }

    #[test]
    fn a_long_thin_strip_running_east_west_is_a_band_that_runs_that_way() {
        let (bbox, rings) = world();
        let f = frame(200, 200, |x, y| (90..=105).contains(&y) && (20..180).contains(&x));
        let b = infer(&f, bbox, &rings).expect("a band");
        assert!(b.length_mi > 4.0 * b.width_mi, "{b:?}");
        assert!((b.axis_deg - 90.0).abs() < 8.0, "east-west is 90 degrees, got {}", b.axis_deg);
        let d = describe(&b);
        assert!(d.contains(" × ") && d.contains(" mi, ") && d.contains(" to "), "{d}");
        assert!(d.contains("W to E") || d.contains("E to W"), "an east-west band runs W to E: {d}");
    }

    #[test]
    fn a_strip_along_a_diagonal_runs_south_west_to_north_east() {
        let (bbox, rings) = world();
        // Up and to the right: x grows as y shrinks, so it runs from the south-west to the north-east.
        let f = frame(200, 200, |x, y| (x as i32 + y as i32 - 200).abs() <= 6 && (30..170).contains(&x));
        let b = infer(&f, bbox, &rings).expect("a band");
        assert!((b.axis_deg - 45.0).abs() < 10.0, "got {}", b.axis_deg);
    }

    #[test]
    fn a_round_patch_a_few_specks_nothing_or_echo_outside_the_alert_area_is_no_band() {
        let (bbox, rings) = world();
        assert!(infer(&frame(200, 200, |x, y| (x as i32 - 100).pow(2) + (y as i32 - 100).pow(2) < 40 * 40), bbox, &rings).is_none(), "a blob is not a band");
        assert!(infer(&frame(200, 200, |x, y| x == 10 && y < 5), bbox, &rings).is_none(), "too few pixels");
        assert!(infer(&frame(200, 200, |_, _| false), bbox, &rings).is_none());
        let far = vec![vec![[-70.0, 40.0], [-69.0, 40.0], [-69.0, 41.0], [-70.0, 41.0]]];
        assert!(infer(&frame(200, 200, |x, y| (90..=105).contains(&y) && (20..180).contains(&x)), bbox, &far).is_none(), "outside the alert's area");
        assert!(infer(&frame(200, 200, |_, _| true), bbox, &[]).is_none(), "no area, no band");
    }
}
