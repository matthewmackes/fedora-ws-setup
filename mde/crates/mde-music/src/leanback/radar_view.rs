//! The radar picture for the Visual Stage's Radar scene (W1047): the latest NWS frame over Western New York centred on Buffalo,
//! recoloured with the same ramp WNY Now uses (nv::cameras::radar), and the pixel conversion cairo needs.

use nv::cameras::radar;
use nv::cameras::scope::Scope;

/// A 50-mile view centred on Buffalo, 16:9.
pub const VIEW: (f64, f64, f64) = (800.0, 450.0, 50.0);

/// One picture: width, height, premultiplied BGRA bytes for a cairo ARGB32 surface.
pub type Picture = (u32, u32, Vec<u8>);

/// Fetch the radar loop (the last hour or so in five-minute steps, oldest first, ending on the latest), or `None` when NOAA did not
/// answer at all; frames that fail are left out. NV_RADAR_DEMO=1 gives synthetic storm cells drifting east instead.
pub fn fetch_loop() -> Option<Vec<Picture>> {
    let scope = Scope::new(VIEW.0, VIEW.1, VIEW.2);
    let (w, h) = radar::request_size(&scope);
    if std::env::var("NV_RADAR_DEMO").is_ok() {
        let cells = [(0.3, 0.4, 0.25, 50.0), (0.65, 0.6, 0.2, 38.0), (0.8, 0.3, 0.12, 28.0)];
        return Some(radar::synthetic_frames(w, h, &cells, 0.04, 8, 0).into_iter().map(|f| (f.w, f.h, to_cairo(&radar::recolour(&f.rgba)))).collect());
    }
    let bbox = radar::view_bbox(&scope, 0.0);
    let times = radar::fetch_times()?;
    let frames: Vec<Picture> = radar::frame_times(&times)
        .into_iter()
        .filter_map(|t| radar::fetch_frame(bbox, w, h, t))
        .map(|f| (f.w, f.h, to_cairo(&radar::recolour(&f.rgba))))
        .collect();
    (!frames.is_empty()).then_some(frames)
}

/// Premultiplied RGBA bytes to cairo's ARGB32 byte order on a little-endian machine (B, G, R, A).
pub fn to_cairo(premultiplied_rgba: &[u8]) -> Vec<u8> {
    premultiplied_rgba.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect()
}

/// Drop points closer than `min_miles` to the previous kept one (always keeping the last), so a long road is a few hundred segments.
pub fn simplify(pts: &[(f32, f32)], min_miles: f32) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    for (i, p) in pts.iter().enumerate() {
        let last = i + 1 == pts.len();
        if out.last().map(|q| (q.0 - p.0).hypot(q.1 - p.1) >= min_miles).unwrap_or(true) || last {
            out.push(*p);
        }
    }
    out
}

/// The bundled public-domain map (lakes, the Niagara River, named highways) as polylines in miles east/south of Buffalo.
pub fn map_lines() -> Vec<stage::MapLine> {
    use nv::cameras::{geo::{project, LatLon}, mapdata};
    let proj = |p: &[f64; 2]| {
        let (e, s) = project(LatLon { lat: p[1], lon: p[0] });
        (e as f32, s as f32)
    };
    let mut out = Vec::new();
    let w = mapdata::water();
    for lake in &w.lakes {
        out.push(stage::MapLine { kind: stage::MapKind::Shore, pts: simplify(&lake.ring.iter().map(proj).collect::<Vec<_>>(), 0.4) });
    }
    for river in &w.rivers {
        out.push(stage::MapLine { kind: stage::MapKind::River, pts: simplify(&river.line.iter().map(proj).collect::<Vec<_>>(), 0.4) });
    }
    for road in mapdata::roads() {
        for line in &road.lines {
            out.push(stage::MapLine { kind: stage::MapKind::Road, pts: simplify(&line.iter().map(proj).collect::<Vec<_>>(), 0.4) });
        }
    }
    out
}

/// The town names within 55 miles of Buffalo (the bundled towns list), biggest first.
pub fn town_labels() -> Vec<stage::MapLabel> {
    use nv::cameras::{geo::project, towns};
    let mut v: Vec<&towns::Town> = towns::all().iter().filter(|t| nv::cameras::geo::miles_between(nv::cameras::geo::BUFFALO, t.pos()) <= 55.0).collect();
    v.sort_by_key(|t| std::cmp::Reverse(towns::rank(t)));
    v.into_iter().map(|t| {
        let (e, s) = project(t.pos());
        stage::MapLabel { name: t.name.clone(), east: e as f32, south: s as f32, tier: t.tier }
    }).collect()
}

/// The verified web cameras inside the area (the bundled list), as miles east/south of Buffalo.
pub fn camera_pins() -> Vec<(f32, f32)> {
    use nv::cameras::{geo::{project, LatLon}, web};
    web::cameras().iter().map(|c| {
        let (e, s) = project(LatLon { lat: c.lat, lon: c.lon });
        (e as f32, s as f32)
    }).collect()
}

/// Recent positions of each aircraft (miles east and south of Buffalo), kept across the 30-second refreshes so the radar scene can
/// draw tails.
#[derive(Debug, Default)]
pub struct Trails {
    map: std::collections::HashMap<String, std::collections::VecDeque<(f32, f32)>>,
}

impl Trails {
    pub const KEEP: usize = 12;

    /// Note this refresh's positions: a point is added when the aircraft has moved, aircraft not in the list are forgotten.
    pub fn update(&mut self, now: &[(String, f32, f32)]) {
        self.map.retain(|k, _| now.iter().any(|(h, _, _)| h == k));
        for (hex, e, s) in now {
            let q = self.map.entry(hex.clone()).or_default();
            if q.back().map(|(le, ls)| (le - e).abs() + (ls - s).abs() > 0.05).unwrap_or(true) {
                q.push_back((*e, *s));
                while q.len() > Self::KEEP {
                    q.pop_front();
                }
            }
        }
    }

    /// The earlier positions of `hex`, oldest first, without the latest (that is where the aircraft is now).
    pub fn tail(&self, hex: &str) -> Vec<(f32, f32)> {
        self.map.get(hex).map(|q| q.iter().take(q.len().saturating_sub(1)).copied().collect()).unwrap_or_default()
    }
}

/// How a picture of `iw` x `ih` pixels is placed to cover a `w` x `h` area, centred and cropped: (scale, x offset, y offset).
pub fn cover_fit(iw: f64, ih: f64, w: f64, h: f64) -> (f64, f64, f64) {
    let s = (w / iw).max(h / ih);
    (s, (w - iw * s) / 2.0, (h - ih * s) / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplify_keeps_the_ends_and_drops_close_points_and_the_bundled_map_is_around_buffalo() {
        let pts = [(0.0, 0.0), (0.1, 0.0), (0.2, 0.0), (1.0, 0.0), (1.1, 0.0)];
        assert_eq!(simplify(&pts, 0.4), vec![(0.0, 0.0), (1.0, 0.0), (1.1, 0.0)]);
        let m = map_lines();
        assert!(m.iter().any(|l| l.kind == stage::MapKind::Shore) && m.iter().any(|l| l.kind == stage::MapKind::Road));
        assert!(m.iter().flat_map(|l| &l.pts).all(|(e, s)| e.abs() < 120.0 && s.abs() < 120.0), "clipped to the 50-mile area (with some slack)");
        let towns = town_labels();
        assert!(towns.iter().any(|t| t.name == "Buffalo") && towns.iter().all(|t| t.east.abs() < 60.0 && t.south.abs() < 60.0));
        let pins = camera_pins();
        assert!(!pins.is_empty() && pins.iter().all(|(e, s)| e.abs() < 60.0 && s.abs() < 60.0));
        println!("map: {} lines, {} points", m.len(), m.iter().map(|l| l.pts.len()).sum::<usize>());
    }

    #[test]
    fn trails_grow_when_an_aircraft_moves_stay_when_it_does_not_drop_when_it_leaves_and_are_capped() {
        let mut t = Trails::default();
        t.update(&[("a".into(), 0.0, 0.0), ("b".into(), 5.0, 5.0)]);
        assert!(t.tail("a").is_empty(), "one point: no tail yet");
        t.update(&[("a".into(), 1.0, 0.0), ("b".into(), 5.0, 5.0)]);
        assert_eq!(t.tail("a"), vec![(0.0, 0.0)]);
        assert!(t.tail("b").is_empty(), "b did not move");
        t.update(&[("a".into(), 2.0, 0.0)]);
        assert!(t.tail("b").is_empty() && t.map.get("b").is_none(), "b left the list");
        for i in 0..40 {
            t.update(&[("a".into(), 3.0 + i as f32, 0.0)]);
        }
        assert_eq!(t.map["a"].len(), Trails::KEEP);
        assert_eq!(t.tail("a").len(), Trails::KEEP - 1);
    }

    #[test]
    fn pixels_swap_red_and_blue_for_cairo_and_keep_alpha() {
        assert_eq!(to_cairo(&[10, 20, 30, 255, 1, 2, 3, 0]), [30, 20, 10, 255, 3, 2, 1, 0]);
    }

    #[test]
    fn the_picture_covers_a_wide_area_by_cropping_top_and_bottom_and_centres() {
        let (s, x, y) = cover_fit(800.0, 450.0, 1600.0, 450.0);
        assert!((s - 2.0).abs() < 1e-9 && x.abs() < 1e-9 && (y + 225.0).abs() < 1e-9, "{s} {x} {y}");
        let (s, x, y) = cover_fit(800.0, 450.0, 400.0, 400.0);
        assert!((s - 400.0 / 450.0).abs() < 1e-9 && x < 0.0 && y.abs() < 1e-9);
    }

    /// Live: needs the network (NOAA). Run with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_fetch_returns_a_picture_and_reports_how_much_of_it_has_echoes() {
        let frames = fetch_loop().expect("NOAA did not answer");
        for (w, h, px) in &frames {
            let echo = px.chunks_exact(4).filter(|p| p[3] > 0).count();
            println!("radar frame {w}x{h}, {echo} of {} pixels have echoes", (*w * *h) as usize);
            assert_eq!(px.len(), (*w * *h * 4) as usize);
        }
        println!("{} frames in the loop", frames.len());
    }
}
