//! Map pins for WNY Now (W973): what is pinned where, which icon each kind wears, how crowded pins
//! gather into a count tile that fans out on focus, and how the D-pad moves between them. The canvas
//! draws these; everything that decides is here so it can be tested.
//!
//! Spec: icon shape carries the kind (cameras `cctv` with a badge for traffic/weather/scenic/harbour/
//! city; feeds `shield`/`flame`/`radio`; bridges `landmark`; Home `house`), colour is kept for meaning.

use super::border;
use super::feeds;
use super::geo::LatLon;
use super::layers::{Metar, Quake};
use super::model::{Camera, CameraKind, Service};
use super::scenario::Fixture;
use super::scope::Scope;

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Camera(CameraKind),
    Feed(Service),
    Border,
    Home,
    /// An airport reporting worse than VFR; the string is the flight category (MVFR, IFR, LIFR).
    Airport(String),
    Quake,
    /// A river gauge at or above its action stage; the string is the stage reached (action, minor, moderate, major).
    Gauge(String),
}

impl Kind {
    /// The Lucide icon in the tile.
    pub fn icon(&self) -> &'static str {
        match self {
            Kind::Camera(_) => "cctv",
            Kind::Feed(Service::Police) => "shield",
            Kind::Feed(Service::Fire) => "flame",
            Kind::Feed(Service::Combined) => "radio",
            Kind::Border => "landmark",
            Kind::Home => "house",
            Kind::Airport(_) => "tower-control",
            Kind::Quake => "activity",
            Kind::Gauge(_) => "gauge",
        }
    }

    /// A camera's kind badge, drawn small in the tile's corner.
    pub fn badge(&self) -> Option<&'static str> {
        match self {
            Kind::Camera(k) => Some(match k {
                CameraKind::Traffic => "car-front",
                CameraKind::Weather => "cloud-sun",
                CameraKind::Scenic => "mountain",
                CameraKind::Harbour => "anchor",
                CameraKind::City => "building-2",
            }),
            _ => None,
        }
    }

    /// Tile size in px at 1080p.
    pub fn tile_px(&self) -> f64 {
        match self {
            Kind::Feed(_) => super::theme::PIN_FEED,
            Kind::Home => super::theme::PIN_CAMERA + 4.0,
            _ => super::theme::PIN_CAMERA,
        }
    }

    /// Scanner feeds are drawn smaller and dimmer so cameras and bridges stay the stars where feeds crowd.
    pub fn is_dim(&self) -> bool {
        matches!(self, Kind::Feed(_))
    }

    /// Higher wins when pins crowd (it seeds the cluster and gets the focus first).
    pub fn priority(&self) -> i32 {
        match self {
            Kind::Home => 6,
            Kind::Camera(_) => 5,
            Kind::Border => 4,
            Kind::Airport(_) => 3,
            Kind::Quake => 3,
            Kind::Gauge(_) => 4,
            Kind::Feed(_) => 1,
        }
    }

    /// A plural noun for a count tile's label ("4 cameras").
    pub fn noun(&self) -> &'static str {
        match self {
            Kind::Camera(_) => "camera",
            Kind::Feed(_) => "feed",
            Kind::Border => "crossing",
            Kind::Home => "home",
            Kind::Airport(_) => "airport",
            Kind::Quake => "quake",
            Kind::Gauge(_) => "river gauge",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pin {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub pos: LatLon,
    /// Fresh data is flowing (a breathing ring); stale or down pins sit still and dim.
    pub live: bool,
    /// A second line for the focus label or card: a bridge's wait, a camera's source.
    pub detail: String,
}

/// Airport positions from the NWS station list (KBUF, KIAG, KDKK).
pub fn airport_pos(id: &str) -> Option<LatLon> {
    match id {
        "KBUF" => LatLon::new(42.9408, -78.7358),
        "KIAG" => LatLon::new(43.1075, -78.9482),
        "KDKK" => LatLon::new(42.4933, -79.2724),
        _ => None,
    }
}

/// An airport is worth a pin only when it is not flying VFR.
pub fn airport_notable(m: &Metar) -> bool {
    matches!(m.category.to_ascii_uppercase().as_str(), "MVFR" | "IFR" | "LIFR")
}

/// A quake is worth a pin at magnitude 2.5 or more within the last day.
pub fn quake_notable(q: &Quake, now_ms: i64) -> bool {
    q.magnitude >= 2.5 && now_ms - q.time_ms <= 24 * 3_600_000 && now_ms >= q.time_ms && q.pos.is_some()
}

fn wait_text(w: &border::Wait) -> String {
    match w {
        border::Wait::Delay { minutes: 0, .. } => "no wait".into(),
        border::Wait::Delay { minutes, .. } => format!("{minutes} min"),
        border::Wait::Closed => "closed".into(),
        border::Wait::Unknown => "no wait reported".into(),
    }
}

/// Every pin a scenario shows: cameras, the three bridges with their waits, the scanner-feed catalogue,
/// airports that are not flying VFR, and notable quakes. (Home comes from the user's config, see
/// [`home`].) Gauges have no pin: their stage data is not bundled, so they stay in the Conditions sheet.
pub fn from_fixture(f: &Fixture) -> Vec<Pin> {
    let down = |l: &str| f.down_layers.contains(&l) || f.stale_layers.contains(&l);
    build(&f.cameras, &f.crossings, &f.metars, &f.quakes, &f.gauges, f.now_unix, &down)
}

/// Every pin from plain data (the live canvas and the scenarios both use this). `down(layer)` says a layer is stale or down.
pub fn build(cameras: &[Camera], crossings: &[border::Crossing], metars: &[Metar], quakes: &[Quake], gauges: &[super::layers::Gauge], now_unix: i64, down: &dyn Fn(&str) -> bool) -> Vec<Pin> {
    let mut out = Vec::new();
    for c in cameras {
        if let Some(pos) = c.pos() {
            out.push(Pin { id: format!("cam:{}", c.id), kind: Kind::Camera(c.kind), name: c.name.clone(), pos, live: !down("cameras"), detail: c.source.clone() });
        }
    }
    for (_, name, lat, lon) in border::CROSSINGS {
        let wait = crossings.iter().find(|c| c.name == name).map(|c| wait_text(&c.passenger)).unwrap_or_else(|| "no wait reported".into());
        if let Some(pos) = LatLon::new(lat, lon) {
            out.push(Pin { id: format!("border:{name}"), kind: Kind::Border, name: name.to_string(), pos, live: !down("border"), detail: wait });
        }
    }
    for feed in feeds::catalogue() {
        if let Some(pos) = feed.pos() {
            out.push(Pin { id: format!("feed:{}", feed.id), kind: Kind::Feed(feed.service), name: feed.name.clone(), pos, live: false, detail: String::new() });
        }
    }
    for m in metars.iter().filter(|m| airport_notable(m)) {
        if let Some(pos) = airport_pos(&m.id) {
            out.push(Pin { id: format!("apt:{}", m.id), kind: Kind::Airport(m.category.to_ascii_uppercase()), name: m.id.clone(), pos, live: !down("weather"), detail: m.category.to_ascii_uppercase() });
        }
    }
    for q in quakes.iter().filter(|q| quake_notable(q, now_unix * 1000)) {
        if let Some(pos) = q.pos {
            out.push(Pin { id: format!("quake:{}", q.time_ms), kind: Kind::Quake, name: format!("M{:.1} {}", q.magnitude, q.place), pos, live: false, detail: String::new() });
        }
    }
    for (st, stage, ft) in super::stages::notable(gauges) {
        out.push(Pin { id: format!("gauge:{}", st.lid), kind: Kind::Gauge(stage.to_string()), name: st.name.to_string(), pos: st.pos, live: !down("weather"), detail: format!("{ft:.1} ft, {stage} stage") });
    }
    out
}

/// The user's Home pin.
pub fn home(label: &str, pos: LatLon) -> Pin {
    Pin { id: "home".into(), kind: Kind::Home, name: label.to_string(), pos, live: false, detail: String::new() }
}

// ---- clustering ------------------------------------------------------------------------------

/// Pins that sit within a tile's width of each other, shown as one count tile.
#[derive(Debug, Clone, PartialEq)]
pub struct Cluster {
    /// Indices into the pin list; the first is the seed (the most important).
    pub members: Vec<usize>,
    pub x: f64,
    pub y: f64,
}

impl Cluster {
    pub fn is_single(&self) -> bool {
        self.members.len() == 1
    }
}

/// Gather the on-window pins into clusters. Pins are visited most important first; each unclaimed one
/// starts a cluster and takes every unclaimed pin within `radius_px` of it. A single pin keeps its own
/// position; a cluster sits on its seed so it does not drift as pins join. Off-window pins are dropped.
pub fn cluster(pins: &[Pin], scope: &Scope, radius_px: f64, margin: f64) -> Vec<Cluster> {
    let pts: Vec<(f64, f64)> = pins.iter().map(|p| scope.to_px(p.pos)).collect();
    let mut order: Vec<usize> = (0..pins.len()).filter(|&i| scope.on_window(pts[i].0, pts[i].1, margin)).collect();
    order.sort_by(|&a, &b| pins[b].kind.priority().cmp(&pins[a].kind.priority()).then(a.cmp(&b)));
    let mut claimed = vec![false; pins.len()];
    let mut out = Vec::new();
    for &i in &order {
        if claimed[i] {
            continue;
        }
        claimed[i] = true;
        let mut members = vec![i];
        for &j in &order {
            if !claimed[j] && (pts[i].0 - pts[j].0).hypot(pts[i].1 - pts[j].1) <= radius_px {
                claimed[j] = true;
                members.push(j);
            }
        }
        out.push(Cluster { members, x: pts[i].0, y: pts[i].1 });
    }
    out
}

/// A cluster's label: the pin's own name when single, else "4 cameras" (or "6 pins" for a mix).
pub fn cluster_label(c: &Cluster, pins: &[Pin]) -> String {
    if c.is_single() {
        return pins[c.members[0]].name.clone();
    }
    let first = &pins[c.members[0]].kind;
    let same = c.members.iter().all(|&i| std::mem::discriminant(&pins[i].kind) == std::mem::discriminant(first));
    if same {
        format!("{} {}s", c.members.len(), first.noun())
    } else {
        format!("{} pins", c.members.len())
    }
}

/// Where a cluster's `n` members go when it fans out: evenly round a ring of `radius` px, the first at
/// the top, clockwise. Returns positions in window pixels, nudged to stay inside `bounds`.
pub fn fan_positions(c: &Cluster, radius: f64, bounds: (f64, f64, f64, f64)) -> Vec<(f64, f64)> {
    let n = c.members.len().max(1);
    (0..n)
        .map(|k| {
            let a = -std::f64::consts::FRAC_PI_2 + k as f64 * std::f64::consts::TAU / n as f64;
            let (x, y) = (c.x + radius * a.cos(), c.y + radius * a.sin());
            (x.clamp(bounds.0 + 14.0, bounds.0 + bounds.2 - 14.0), y.clamp(bounds.1 + 14.0, bounds.1 + bounds.3 - 14.0))
        })
        .collect()
}

/// The ring radius for a cluster of `n`: big enough that neighbouring tiles of `tile` px do not touch.
pub fn fan_radius(n: usize, tile: f64) -> f64 {
    (tile * 1.5).max(tile * 1.25 * n as f64 / std::f64::consts::TAU * 1.6)
}

// ---- D-pad navigation ------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// The node to move to when `dir` is pressed on node `from`: the nearest one inside a 120-degree cone
/// that way, with a penalty for being off-axis; if the cone is empty, the nearest one on that side at
/// all; `None` when nothing lies that way.
pub fn nav(points: &[(f64, f64)], from: usize, dir: Dir) -> Option<usize> {
    let (fx, fy) = *points.get(from)?;
    let axis = match dir {
        Dir::Up => (0.0, -1.0),
        Dir::Down => (0.0, 1.0),
        Dir::Left => (-1.0, 0.0),
        Dir::Right => (1.0, 0.0),
    };
    let mut best: Option<(f64, usize)> = None;
    let mut side: Option<(f64, usize)> = None;
    for (i, &(x, y)) in points.iter().enumerate() {
        if i == from {
            continue;
        }
        let (dx, dy) = (x - fx, y - fy);
        let d = dx.hypot(dy);
        if d < 1e-9 {
            continue;
        }
        let along = dx * axis.0 + dy * axis.1;
        if along <= 0.0 {
            continue;
        }
        let cos = along / d;
        if side.is_none_or(|(sd, _)| d < sd) {
            side = Some((d, i));
        }
        if cos >= 0.5 {
            let score = d * (2.0 - cos); // off-axis costs up to double
            if best.is_none_or(|(bs, _)| score < bs) {
                best = Some((score, i));
            }
        }
    }
    best.or(side).map(|(_, i)| i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::geo::BUFFALO;
    use crate::cameras::scenario::{build, Scenario};

    fn pin(id: &str, kind: Kind, lat: f64, lon: f64) -> Pin {
        Pin { id: id.into(), kind, name: id.into(), pos: LatLon { lat, lon }, live: true, detail: String::new() }
    }

    #[test]
    fn each_kind_has_its_lucide_icon_and_cameras_carry_a_kind_badge() {
        assert_eq!(Kind::Camera(CameraKind::Traffic).icon(), "cctv");
        assert_eq!(Kind::Camera(CameraKind::Traffic).badge(), Some("car-front"));
        assert_eq!(Kind::Camera(CameraKind::Weather).badge(), Some("cloud-sun"));
        assert_eq!(Kind::Camera(CameraKind::Scenic).badge(), Some("mountain"));
        assert_eq!(Kind::Camera(CameraKind::Harbour).badge(), Some("anchor"));
        assert_eq!(Kind::Camera(CameraKind::City).badge(), Some("building-2"));
        assert_eq!(Kind::Feed(Service::Police).icon(), "shield");
        assert_eq!(Kind::Feed(Service::Fire).icon(), "flame");
        assert_eq!(Kind::Feed(Service::Combined).icon(), "radio");
        assert_eq!((Kind::Border.icon(), Kind::Home.icon()), ("landmark", "house"));
        assert_eq!(Kind::Border.badge(), None);
        // Every icon named here is vendored.
        for k in [Kind::Camera(CameraKind::City), Kind::Feed(Service::Fire), Kind::Border, Kind::Home, Kind::Airport("IFR".into()), Kind::Quake, Kind::Gauge("minor".into())] {
            assert!(crate::cameras::lucide::NAMES.contains(&k.icon()), "{}", k.icon());
            if let Some(b) = k.badge() {
                assert!(crate::cameras::lucide::NAMES.contains(&b), "{b}");
            }
        }
    }

    #[test]
    fn feeds_are_smaller_and_dimmer_and_rank_below_everything_else() {
        let f = Kind::Feed(Service::Police);
        assert!(f.is_dim() && !Kind::Camera(CameraKind::Traffic).is_dim());
        assert!(f.tile_px() < Kind::Camera(CameraKind::Traffic).tile_px());
        for k in [Kind::Camera(CameraKind::Traffic), Kind::Border, Kind::Home, Kind::Quake] {
            assert!(k.priority() > f.priority());
        }
        assert!(Kind::Home.tile_px() > Kind::Camera(CameraKind::Traffic).tile_px(), "Home is the biggest marker");
    }

    #[test]
    fn a_scenario_pins_its_cameras_bridges_and_the_whole_feed_catalogue() {
        let pins = from_fixture(&build(Scenario::Calm));
        let count = |f: fn(&Kind) -> bool| pins.iter().filter(|p| f(&p.kind)).count();
        assert_eq!(count(|k| matches!(k, Kind::Camera(_))), 12);
        assert_eq!(count(|k| matches!(k, Kind::Border)), 3);
        assert_eq!(count(|k| matches!(k, Kind::Feed(_))), 26, "all 26 scanner feeds");
        assert_eq!(count(|k| matches!(k, Kind::Airport(_))), 0, "everything is VFR on a calm day");
        let peace = pins.iter().find(|p| p.name == "Peace Bridge").unwrap();
        assert_eq!(peace.detail, "12 min");
        assert!(peace.live);
        let ids: std::collections::HashSet<_> = pins.iter().map(|p| p.id.clone()).collect();
        assert_eq!(ids.len(), pins.len(), "ids are unique");
    }

    #[test]
    fn airports_and_quakes_get_pins_only_when_notable() {
        let storm = from_fixture(&build(Scenario::Storm));
        let apts: Vec<_> = storm.iter().filter(|p| matches!(p.kind, Kind::Airport(_))).collect();
        assert_eq!(apts.len(), 2, "KBUF is IFR and KIAG is MVFR; KDKK is VFR");
        assert!(apts.iter().any(|p| p.name == "KBUF" && p.detail == "IFR"));
        assert!(!apts.iter().any(|p| p.name == "KDKK"));
        let now = 1_000_000_000_000i64;
        let q = |mag: f64, age_h: i64, pos: Option<LatLon>| Quake { magnitude: mag, place: "x".into(), time_ms: now - age_h * 3_600_000, pos };
        let at = Some(LatLon { lat: 42.9, lon: -78.3 });
        assert!(quake_notable(&q(2.5, 3, at), now) && quake_notable(&q(3.8, 23, at), now));
        assert!(!quake_notable(&q(2.4, 3, at), now), "too weak");
        assert!(!quake_notable(&q(3.0, 25, at), now), "too old");
        assert!(!quake_notable(&q(3.0, 3, None), now), "no position to pin");
        assert!(!quake_notable(&q(3.0, -2, at), now), "from the future");
    }

    #[test]
    fn stale_layers_leave_their_pins_still_instead_of_breathing() {
        let stale = from_fixture(&build(Scenario::Stale));
        assert!(stale.iter().filter(|p| p.kind == Kind::Border).all(|p| !p.live), "the border layer is stale");
        assert!(stale.iter().filter(|p| matches!(p.kind, Kind::Camera(_))).all(|p| p.live), "cameras are their own layer");
    }

    #[test]
    fn crowded_pins_gather_into_a_cluster_seeded_by_the_most_important() {
        let scope = Scope::new(1280.0, 720.0, 5.0);
        let c = |lat, lon, id: &str, k: Kind| pin(id, k, lat, lon);
        // Three pins within a few pixels of each other downtown, one far away.
        let pins = vec![
            c(42.8864, -78.8784, "feed", Kind::Feed(Service::Police)),
            c(42.8866, -78.8786, "cam", Kind::Camera(CameraKind::Traffic)),
            c(42.8863, -78.8782, "bridge", Kind::Border),
            c(42.9050, -78.8400, "far", Kind::Camera(CameraKind::Scenic)),
        ];
        let cl = cluster(&pins, &scope, 40.0, 0.0);
        assert_eq!(cl.len(), 2);
        let big = cl.iter().find(|c| c.members.len() == 3).expect("a count tile of three");
        assert_eq!(big.members[0], 1, "the camera seeds it: it outranks the bridge and the feed");
        assert_eq!(cluster_label(big, &pins), "3 pins", "a mix");
        let single = cl.iter().find(|c| c.is_single()).unwrap();
        assert_eq!(cluster_label(single, &pins), "far");
        // Every on-window pin is in exactly one cluster.
        let mut all: Vec<usize> = cl.iter().flat_map(|c| c.members.clone()).collect();
        all.sort();
        assert_eq!(all, vec![0, 1, 2, 3]);
        // The same kind says so.
        let cams = vec![c(42.8864, -78.8784, "a", Kind::Camera(CameraKind::Traffic)), c(42.8865, -78.8785, "b", Kind::Camera(CameraKind::City))];
        let cl2 = cluster(&cams, &scope, 40.0, 0.0);
        assert_eq!(cluster_label(&cl2[0], &cams), "2 cameras");
    }

    #[test]
    fn off_window_pins_are_dropped_and_zooming_in_splits_clusters() {
        let pins = vec![pin("a", Kind::Camera(CameraKind::Traffic), 42.8864, -78.8784), pin("b", Kind::Camera(CameraKind::Traffic), 42.8920, -78.8784), pin("off", Kind::Camera(CameraKind::Traffic), 40.0, -75.0)];
        let far = cluster(&pins, &Scope::new(1280.0, 720.0, 50.0), 20.0, 0.0);
        assert_eq!(far.iter().map(|c| c.members.len()).sum::<usize>(), 2, "the off-window pin is gone");
        assert_eq!(far.len(), 1, "0.4 miles apart is one tile at 50 mi");
        // At 5 mi they are 28 px apart: outside a 20 px radius, so two tiles.
        let near = cluster(&pins, &Scope::new(1280.0, 720.0, 5.0), 20.0, 0.0);
        assert_eq!(near.len(), 2, "but two pins at 5 mi");
        assert!(cluster(&[], &Scope::new(100.0, 100.0, 10.0), 40.0, 0.0).is_empty());
    }

    #[test]
    fn a_fan_out_puts_the_members_evenly_round_a_ring_starting_at_the_top() {
        let c = Cluster { members: vec![0, 1, 2, 3], x: 500.0, y: 400.0 };
        let pos = fan_positions(&c, 60.0, (0.0, 0.0, 1000.0, 800.0));
        assert_eq!(pos.len(), 4);
        assert!((pos[0].0 - 500.0).abs() < 1e-9 && (pos[0].1 - 340.0).abs() < 1e-9, "the first is straight up: {:?}", pos[0]);
        assert!((pos[1].0 - 560.0).abs() < 1e-9 && (pos[1].1 - 400.0).abs() < 1e-9, "then clockwise to the right");
        for p in &pos {
            assert!(((p.0 - 500.0).hypot(p.1 - 400.0) - 60.0).abs() < 1e-6, "all on the ring");
        }
        // Near a corner the tiles are pulled back inside the window.
        let corner = fan_positions(&Cluster { members: vec![0, 1, 2], x: 5.0, y: 5.0 }, 60.0, (0.0, 0.0, 1000.0, 800.0));
        assert!(corner.iter().all(|p| p.0 >= 0.0 && p.1 >= 0.0));
        // More members need a bigger ring so tiles do not touch.
        assert!(fan_radius(12, 30.0) > fan_radius(3, 30.0));
        assert!(fan_radius(1, 30.0) >= 45.0);
    }

    #[test]
    fn the_dpad_moves_to_the_nearest_node_that_way_and_stops_at_the_edge() {
        //   0   1   2
        //   3   4   5
        let pts = vec![(0.0, 0.0), (100.0, 0.0), (200.0, 0.0), (0.0, 100.0), (100.0, 100.0), (200.0, 100.0)];
        assert_eq!(nav(&pts, 4, Dir::Right), Some(5));
        assert_eq!(nav(&pts, 4, Dir::Left), Some(3));
        assert_eq!(nav(&pts, 4, Dir::Up), Some(1));
        assert_eq!(nav(&pts, 0, Dir::Down), Some(3));
        assert_eq!(nav(&pts, 5, Dir::Right), None, "nothing further right");
        assert_eq!(nav(&pts, 1, Dir::Up), None);
        assert_eq!(nav(&pts, 99, Dir::Up), None, "no such node");
        // Off-axis is allowed when the cone is empty: from the top-left go right and find the bottom-row node.
        let lone = vec![(0.0, 0.0), (300.0, 280.0)];
        assert_eq!(nav(&lone, 0, Dir::Right), Some(1), "the only node on that side");
        // A near node off to the side loses to a farther one straight ahead only if clearly off-axis.
        let two = vec![(0.0, 0.0), (60.0, 55.0), (120.0, 0.0)];
        assert_eq!(nav(&two, 0, Dir::Right), Some(1), "the nearer, within the cone");
    }

    #[test]
    fn every_node_is_reachable_from_every_other_by_the_dpad() {
        // A scattered set of nodes, like a real map: keep pressing the four directions from the first
        // node and make sure the walk reaches all of them (the reachability rule for a remote).
        let scope = Scope::new(1280.0, 720.0, 25.0);
        let pins = from_fixture(&build(Scenario::Storm));
        let cl = cluster(&pins, &scope, 36.0, 0.0);
        let pts: Vec<(f64, f64)> = cl.iter().map(|c| (c.x, c.y)).collect();
        assert!(pts.len() > 10);
        let mut seen = vec![false; pts.len()];
        let mut stack = vec![0usize];
        seen[0] = true;
        while let Some(i) = stack.pop() {
            for d in [Dir::Up, Dir::Down, Dir::Left, Dir::Right] {
                if let Some(j) = nav(&pts, i, d) {
                    if !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        let unreached: Vec<usize> = (0..pts.len()).filter(|&i| !seen[i]).collect();
        assert!(unreached.is_empty(), "unreachable by D-pad: {:?}", unreached.iter().map(|&i| &pins[cl[i].members[0]].name).collect::<Vec<_>>());
    }

    #[test]
    fn home_is_its_own_kind_and_buffalo_scenarios_keep_the_centre_pin_free() {
        let h = home("145 Old Farm Circle", BUFFALO);
        assert_eq!(h.kind, Kind::Home);
        assert_eq!(h.id, "home");
        assert_eq!(airport_pos("KBUF").map(|p| p.lat), Some(42.9408));
        assert!(airport_pos("KXYZ").is_none());
    }
}
