//! The camera view's numbers (W996): where the picture sits in its box without being stretched, the slow drift
//! that keeps a still picture alive, the crossfade between two pictures, and how fresh a picture is. Pure; the
//! view (`ui/wnynow/camview.rs`) draws with them. A picture is never faked: a camera that has not answered says so.

/// The biggest rectangle of the picture's shape that fits the box, centred: (x, y, w, h) inside the box.
pub fn fit(pic_w: f64, pic_h: f64, box_w: f64, box_h: f64) -> (f64, f64, f64, f64) {
    if pic_w <= 0.0 || pic_h <= 0.0 || box_w <= 0.0 || box_h <= 0.0 {
        return (0.0, 0.0, box_w.max(0.0), box_h.max(0.0));
    }
    let k = (box_w / pic_w).min(box_h / pic_h);
    let (w, h) = (pic_w * k, pic_h * k);
    ((box_w - w) / 2.0, (box_h - h) / 2.0, w, h)
}

/// The slow zoom of a still picture: from 1.0 to `1.0 + DRIFT` over `DRIFT_SECS`, then back, forever (a triangle
/// wave, so it never jumps).
pub const DRIFT: f64 = 0.04;
pub const DRIFT_SECS: f64 = 30.0;

pub fn drift(age_ms: u64) -> f64 {
    let phase = (age_ms as f64 / 1000.0 / DRIFT_SECS) % 2.0;
    let t = if phase <= 1.0 { phase } else { 2.0 - phase };
    1.0 + DRIFT * t
}

/// How far the new picture has faded in over the old one, 0.0 to 1.0.
pub fn crossfade(age_ms: u64, duration_ms: u32) -> f64 {
    if duration_ms == 0 { 1.0 } else { (age_ms as f64 / duration_ms as f64).clamp(0.0, 1.0) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    /// Waiting for the first picture.
    Loading,
    Live,
    /// Older than two refresh intervals.
    Stale,
    /// Nothing for five intervals, or the last fetch failed with nothing to show.
    Down,
}

/// How fresh the picture on screen is: `age_secs` since it arrived (None = none yet), `every_secs` the camera's
/// refresh interval, `failures` fetches that failed in a row.
pub fn freshness(age_secs: Option<f64>, every_secs: f64, failures: u32) -> Freshness {
    match age_secs {
        None if failures >= 2 => Freshness::Down,
        None => Freshness::Loading,
        Some(a) if a <= every_secs * 2.0 + 2.0 => Freshness::Live,
        Some(a) if a <= every_secs * 5.0 + 5.0 => Freshness::Stale,
        Some(_) => Freshness::Down,
    }
}

impl Freshness {
    pub fn label(self, age_secs: Option<f64>) -> String {
        match (self, age_secs) {
            (Freshness::Loading, _) => "Loading picture…".to_string(),
            (Freshness::Live, Some(a)) => format!("Live · updated {} ago", span(a)),
            (Freshness::Live, None) => "Live".to_string(),
            (Freshness::Stale, Some(a)) => format!("Stale · last picture {} ago", span(a)),
            (Freshness::Stale, None) => "Stale".to_string(),
            (Freshness::Down, Some(a)) => format!("No new picture for {} · retrying", span(a)),
            (Freshness::Down, None) => "No picture · retrying".to_string(),
        }
    }
}

fn span(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s < 90 { format!("{s} s") } else if s < 5400 { format!("{} min", s / 60) } else { format!("{} h", s / 3600) }
}

/// Where a camera sits in the little scope: x and y in 0.0-1.0 of the square (north up), the 50-mile ring touching
/// the edges. `None` outside the ring.
pub fn scope_dot(pos: super::geo::LatLon) -> Option<(f64, f64)> {
    let (east, south) = super::geo::project(pos);
    let r = 50.0;
    if east.hypot(south) > r {
        return None;
    }
    Some((0.5 + east / (2.0 * r), 0.5 + south / (2.0 * r)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_letterboxed_never_stretched() {
        // 16:9 in a square box: full width, bars above and below.
        let (x, y, w, h) = fit(1600.0, 900.0, 800.0, 800.0);
        assert!((x, w) == (0.0, 800.0) && (h - 450.0).abs() < 1e-9 && (y - 175.0).abs() < 1e-9);
        // A tall picture in a wide box: bars at the sides.
        let (x, _, w, h) = fit(300.0, 600.0, 1000.0, 400.0);
        assert!((h - 400.0).abs() < 1e-9 && (w - 200.0).abs() < 1e-9 && (x - 400.0).abs() < 1e-9);
        assert_eq!(fit(0.0, 10.0, 100.0, 50.0), (0.0, 0.0, 100.0, 50.0), "an unknown size fills the box");
    }

    #[test]
    fn the_drift_is_a_slow_triangle_wave_and_the_crossfade_runs_zero_to_one() {
        assert_eq!(drift(0), 1.0);
        assert!((drift(30_000) - (1.0 + DRIFT)).abs() < 1e-9);
        assert!((drift(60_000) - 1.0).abs() < 1e-9, "and back");
        assert!(drift(10_000) > 1.0 && drift(10_000) < drift(20_000));
        assert_eq!((crossfade(0, 300), crossfade(150, 300), crossfade(900, 300), crossfade(5, 0)), (0.0, 0.5, 1.0, 1.0));
    }

    #[test]
    fn freshness_goes_live_stale_down_and_says_so_in_words() {
        assert_eq!(freshness(None, 10.0, 0), Freshness::Loading);
        assert_eq!(freshness(None, 10.0, 2), Freshness::Down);
        assert_eq!(freshness(Some(15.0), 10.0, 0), Freshness::Live);
        assert_eq!(freshness(Some(40.0), 10.0, 0), Freshness::Stale);
        assert_eq!(freshness(Some(300.0), 10.0, 0), Freshness::Down);
        assert_eq!(Freshness::Live.label(Some(4.0)), "Live · updated 4 s ago");
        assert_eq!(Freshness::Stale.label(Some(120.0)), "Stale · last picture 2 min ago");
        assert_eq!(Freshness::Down.label(None), "No picture · retrying");
        assert_eq!(Freshness::Loading.label(None), "Loading picture…");
    }

    #[test]
    fn the_scope_dot_is_north_up_and_missing_outside_fifty_miles() {
        let (x, y) = scope_dot(super::super::geo::BUFFALO).unwrap();
        assert!((x - 0.5).abs() < 1e-9 && (y - 0.5).abs() < 1e-9);
        let north = super::super::geo::LatLon { lat: super::super::geo::BUFFALO.lat + 0.3, lon: super::super::geo::BUFFALO.lon };
        assert!(scope_dot(north).unwrap().1 < 0.5, "north is up");
        assert!(scope_dot(super::super::geo::LatLon { lat: 44.5, lon: -78.9 }).is_none());
    }
}
