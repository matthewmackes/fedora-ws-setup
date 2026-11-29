//! The map-first Cameras screen model (Q15 B, Q16 B, Q17 A): pins on the offline map, crowded pins
//! collapse into numbered clusters, the D-pad moves to the nearest pin or cluster in the direction
//! pressed, OK opens a camera (or a cluster's list), Channel Up/Down steps cameras by distance.
//! Pure model, driven by `Action` (rule R5); the view only draws it.

use super::geo::{miles_from_buffalo, LatLon};
use super::mapdata::pin;
use super::model::{keep, Camera};
use leanback::focus::{Dir, FocusGraph, Rect};
use leanback::screen::{Effect, Legend, Route, Screen};
use leanback::Action;

/// Pins closer than this many pixels merge into a cluster.
pub const CLUSTER_PX: f64 = 40.0;
/// Hit box of a pin or cluster, for the spatial navigation.
const HIT: i32 = 36;

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Indices into the camera list.
    pub members: Vec<usize>,
    pub x: f64,
    pub y: f64,
}

impl Node {
    pub fn is_cluster(&self) -> bool {
        self.members.len() > 1
    }
}

/// Greedy single-pass clustering by pixel distance, nearest-to-Buffalo first so downtown (the
/// densest area) gets a stable cluster centre. Cameras outside the map are left out.
pub fn cluster(cams: &[Camera], size: f64) -> Vec<Node> {
    let mut order: Vec<usize> = (0..cams.len()).filter(|&i| keep(&cams[i])).collect();
    order.sort_by(|&a, &b| cams[a].miles().partial_cmp(&cams[b].miles()).unwrap_or(std::cmp::Ordering::Equal).then_with(|| cams[a].id.cmp(&cams[b].id)));
    let mut nodes: Vec<Node> = Vec::new();
    for i in order {
        let Some(ll) = cams[i].pos() else { continue };
        let Some((x, y)) = pin(ll, size) else { continue };
        match nodes.iter_mut().find(|n| ((n.x - x).powi(2) + (n.y - y).powi(2)).sqrt() <= CLUSTER_PX) {
            Some(n) => {
                // Move the centre to the mean so a growing cluster stays centred on its members.
                let k = n.members.len() as f64;
                n.x = (n.x * k + x) / (k + 1.0);
                n.y = (n.y * k + y) / (k + 1.0);
                n.members.push(i);
            }
            None => nodes.push(Node { members: vec![i], x, y }),
        }
    }
    nodes
}

/// Pins that are not cameras (Q11, Q23): border crossings with their wait, and scanner feeds.
#[derive(Debug, Clone, PartialEq)]
pub enum Extra {
    Border { port: String, name: String, label: String },
    Feed { id: String, name: String, service: super::model::Service },
    /// The user's own place (a Home pin), e.g. their address.
    Home { label: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExtraPin {
    pub extra: Extra,
    pub pos: LatLon,
    pub x: f64,
    pub y: f64,
}

/// Focus ids at or above this are extra pins (cameras use their node index).
pub const EXTRA_BASE: u32 = 10_000;

pub struct MapScreen {
    cams: Vec<Camera>,
    extras: Vec<ExtraPin>,
    /// The extras as given (position by lat/lon), so a re-layout can recompute their pixels.
    extras_src: Vec<(Extra, LatLon)>,
    /// The visible window in the same pixel space as `size`: pins outside it are not D-pad stops.
    view: (f64, f64),
    nodes: Vec<Node>,
    graph: FocusGraph,
    /// Cameras in distance order, for Channel Up/Down.
    by_distance: Vec<usize>,
    size: f64,
    list_open: Option<usize>,
    popup_cursor: usize,
    bands_open: bool,
    /// The Menu key's list (R2: every colour-key action is also reachable without colour keys).
    options_open: bool,
    options_cursor: usize,
}

/// What had focus, so a re-layout can put it back.
#[derive(Debug, Clone, PartialEq)]
enum FocusKey {
    Camera(String),
    Extra(Extra),
}

impl MapScreen {
    pub fn new(cams: Vec<Camera>, size: f64) -> Self {
        let mut by_distance: Vec<usize> = (0..cams.len()).filter(|&i| keep(&cams[i])).collect();
        by_distance.sort_by(|&a, &b| cams[a].miles().partial_cmp(&cams[b].miles()).unwrap_or(std::cmp::Ordering::Equal).then_with(|| cams[a].id.cmp(&cams[b].id)));
        let mut s = Self { cams, extras: Vec::new(), extras_src: Vec::new(), view: (size, size), nodes: Vec::new(), graph: FocusGraph::new(), by_distance, size, list_open: None, popup_cursor: 0, bands_open: false, options_open: false, options_cursor: 0 };
        s.relayout();
        s
    }

    /// Recompute every pin's pixel position for `self.size` and rebuild the D-pad graph from the ones inside
    /// the visible window (start on the pin nearest Buffalo, the first node, when nothing is remembered).
    fn relayout(&mut self) {
        self.nodes = cluster(&self.cams, self.size);
        self.extras = self.extras_src.iter().filter_map(|(e, ll)| pin(*ll, self.size).map(|(x, y)| ExtraPin { extra: e.clone(), pos: *ll, x, y })).collect();
        let (cx, cy) = (self.size / 2.0, self.size / 2.0);
        let (hw, hh) = (self.view.0 / 2.0 + HIT as f64, self.view.1 / 2.0 + HIT as f64);
        let visible = |x: f64, y: f64| (x - cx).abs() <= hw && (y - cy).abs() <= hh;
        let mut g = FocusGraph::new();
        for (i, n) in self.nodes.iter().enumerate() {
            if visible(n.x, n.y) {
                g.add(i as u32, Rect::new(n.x as i32 - HIT / 2, n.y as i32 - HIT / 2, HIT, HIT));
            }
        }
        for (i, e) in self.extras.iter().enumerate() {
            if visible(e.x, e.y) {
                g.add(EXTRA_BASE + i as u32, Rect::new(e.x as i32 - HIT / 2, e.y as i32 - HIT / 2, HIT, HIT));
            }
        }
        self.graph = g;
    }

    fn focus_key(&self) -> Option<FocusKey> {
        let f = self.graph.focused()?;
        if f >= EXTRA_BASE {
            self.extras.get((f - EXTRA_BASE) as usize).map(|e| FocusKey::Extra(e.extra.clone()))
        } else {
            self.nodes.get(f as usize).and_then(|n| n.members.first()).map(|&i| FocusKey::Camera(self.cams[i].id.clone()))
        }
    }

    fn restore_focus(&mut self, key: Option<FocusKey>) {
        let target = match key {
            Some(FocusKey::Camera(id)) => self.nodes.iter().position(|n| n.members.iter().any(|&i| self.cams[i].id == id)).map(|i| i as u32),
            Some(FocusKey::Extra(e)) => self.extras.iter().position(|x| x.extra == e).map(|i| EXTRA_BASE + i as u32),
            None => None,
        };
        if let Some(t) = target {
            self.graph.set_focus(t);
        }
    }

    /// The map was zoomed or the window resized: `size` is the side of the 50-mile square in pixels and
    /// `view` the window's size. Pins are re-clustered and re-placed; what had focus keeps it when it is
    /// still on screen.
    pub fn resize(&mut self, size: f64, view_w: f64, view_h: f64) {
        if (size - self.size).abs() < 0.5 && (view_w - self.view.0).abs() < 1.0 && (view_h - self.view.1).abs() < 1.0 {
            return;
        }
        let key = self.focus_key();
        self.size = size;
        self.view = (view_w, view_h);
        self.relayout();
        self.restore_focus(key);
    }

    /// Add border-crossing, feed and home pins. Positions outside the map are left out. Each visible pin is a
    /// stop for the D-pad like any camera.
    pub fn with_extras(mut self, extras: Vec<(Extra, LatLon)>) -> Self {
        self.extras_src = extras;
        self.relayout();
        self
    }

    /// Move focus to the Home pin, if there is one on screen.
    pub fn focus_home(&mut self) -> bool {
        match self.extras.iter().position(|e| matches!(e.extra, Extra::Home { .. })) {
            Some(i) => self.graph.set_focus(EXTRA_BASE + i as u32),
            None => false,
        }
    }

    /// Put the user's Home pin on the map (or take it off with `None`), replacing any earlier one.
    pub fn set_home(&mut self, home: Option<(String, LatLon)>) {
        let key = self.focus_key();
        self.extras_src.retain(|(e, _)| !matches!(e, Extra::Home { .. }));
        if let Some((label, ll)) = home {
            self.extras_src.push((Extra::Home { label }, ll));
        }
        self.relayout();
        self.restore_focus(key);
    }

    /// Update a border pin's wait text (live CBP data arrives after the screen is built).
    pub fn set_border_label(&mut self, port: &str, text: &str) -> bool {
        for e in &mut self.extras {
            if let Extra::Border { port: p, label, .. } = &mut e.extra {
                if p == port {
                    *label = text.to_string();
                    return true;
                }
            }
        }
        false
    }

    pub fn extras(&self) -> &[ExtraPin] {
        &self.extras
    }

    /// Where the focus is on the map: the focused camera, or the focused border/feed pin.
    pub fn focused_point(&self) -> Option<LatLon> {
        self.focused_camera().and_then(|c| c.pos()).or_else(|| self.focused_extra().map(|e| e.pos))
    }

    /// What the focus is on, in words (for titles): a camera's name, "N cameras", a crossing or a feed.
    pub fn focused_name(&self) -> Option<String> {
        match (self.focused_camera(), self.focused_extra()) {
            (Some(c), _) => {
                let n = self.focused_node().and_then(|i| self.nodes.get(i))?;
                Some(if n.is_cluster() { format!("{} cameras", n.members.len()) } else { c.name.clone() })
            }
            (None, Some(e)) => Some(match &e.extra {
                Extra::Border { name, .. } | Extra::Feed { name, .. } => name.clone(),
                Extra::Home { label } => label.clone(),
            }),
            _ => None,
        }
    }

    /// The extra pin that has focus, if any.
    pub fn focused_extra(&self) -> Option<&ExtraPin> {
        let f = self.graph.focused()?;
        f.checked_sub(EXTRA_BASE).and_then(|i| self.extras.get(i as usize))
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn cameras(&self) -> &[Camera] {
        &self.cams
    }

    pub fn size(&self) -> f64 {
        self.size
    }

    /// The cluster whose list is open, if any, and the cursor inside it.
    pub fn open_list(&self) -> Option<(&Node, usize)> {
        self.list_open.and_then(|i| self.nodes.get(i)).map(|n| (n, self.popup_cursor))
    }

    pub fn bands_open(&self) -> bool {
        self.bands_open
    }

    /// The Menu list: (label, effect name). Mirrors the colour keys.
    pub const OPTIONS: [(&'static str, &'static str); 7] = [("Weather layers", "weather"), ("Scanner feeds", "scanner"), ("Dashboard", "dashboard"), ("Distance list", "bands"), ("Go to Home", "home"), ("Zoom (next view)", "zoom"), ("Chyron on/off", "chyron")];

    pub fn options_open(&self) -> Option<usize> {
        self.options_open.then_some(self.options_cursor)
    }

    /// Cameras grouped by distance band, nearest first, as (band label, camera names) for the distance list.
    pub fn band_list(&self) -> Vec<(&'static str, Vec<String>)> {
        super::model::by_band(&self.cams).into_iter().map(|(b, v)| (b.label(), v.iter().map(|c| c.name.clone()).collect())).collect()
    }

    /// The camera the focus is on: the pin itself, or a cluster's nearest member.
    pub fn focused_camera(&self) -> Option<&Camera> {
        let f = self.graph.focused()?;
        if f >= EXTRA_BASE {
            return None;
        }
        let n = self.nodes.get(f as usize)?;
        n.members.first().map(|&i| &self.cams[i])
    }

    fn focused_node(&self) -> Option<usize> {
        self.graph.focused().filter(|f| *f < EXTRA_BASE).map(|f| f as usize)
    }

    /// Cameras of a cluster, nearest first.
    fn members_sorted(&self, node: usize) -> Vec<usize> {
        let mut m = self.nodes[node].members.clone();
        m.sort_by(|&a, &b| self.cams[a].miles().partial_cmp(&self.cams[b].miles()).unwrap_or(std::cmp::Ordering::Equal).then_with(|| self.cams[a].id.cmp(&self.cams[b].id)));
        m
    }

    fn open_camera(&self, cam: usize) -> Vec<Effect> {
        vec![Effect::Custom(format!("camera:{}", self.cams[cam].id))]
    }

    fn step(&mut self, delta: i32) -> Vec<Effect> {
        if self.by_distance.is_empty() {
            return vec![];
        }
        let cur = self.focused_camera().map(|c| c.id.clone());
        let pos = cur.and_then(|id| self.by_distance.iter().position(|&i| self.cams[i].id == id)).unwrap_or(0);
        let next = (pos as i32 + delta).rem_euclid(self.by_distance.len() as i32) as usize;
        let cam = self.by_distance[next];
        if let Some(n) = self.nodes.iter().position(|n| n.members.contains(&cam)) {
            self.graph.set_focus(n as u32);
        }
        self.open_camera(cam)
    }
}

impl Screen for MapScreen {
    fn route(&self) -> Route {
        Route::Other("cameras-map".into())
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        // A cluster's pop-up list takes the keys while it is open.
        if let Some(n) = self.list_open {
            let members = self.members_sorted(n);
            match action {
                Action::Up => self.popup_cursor = self.popup_cursor.saturating_sub(1),
                Action::Down => self.popup_cursor = (self.popup_cursor + 1).min(members.len() - 1),
                Action::Ok => {
                    let cam = members[self.popup_cursor.min(members.len() - 1)];
                    self.list_open = None;
                    return self.open_camera(cam);
                }
                Action::Back => self.list_open = None,
                _ => {}
            }
            return vec![];
        }
        if self.options_open {
            match action {
                Action::Up => self.options_cursor = self.options_cursor.saturating_sub(1),
                Action::Down => self.options_cursor = (self.options_cursor + 1).min(Self::OPTIONS.len() - 1),
                Action::Ok => {
                    self.options_open = false;
                    let (_, name) = Self::OPTIONS[self.options_cursor];
                    if name == "bands" {
                        self.bands_open = true;
                        return vec![];
                    }
                    return vec![Effect::Custom(name.into())];
                }
                Action::Back | Action::Menu => self.options_open = false,
                _ => {}
            }
            return vec![];
        }
        if let Some(d) = Dir::from_action(action) {
            self.graph.move_focus(d);
            return vec![];
        }
        match action {
            // Menu opens the list of everything the colour keys do (rule R2).
            Action::Menu => {
                self.options_open = true;
                self.options_cursor = 0;
                vec![]
            }
            // Number keys jump to the Nth camera by distance (1 = nearest, 0 = the tenth).
            Action::Digit(n) => {
                let idx = if n == 0 { 9 } else { n as usize - 1 };
                if let Some(&cam) = self.by_distance.get(idx) {
                    if let Some(node) = self.nodes.iter().position(|nd| nd.members.contains(&cam)) {
                        self.graph.set_focus(node as u32);
                    }
                }
                vec![]
            }
            Action::Ok if self.focused_extra().is_some() => match &self.focused_extra().unwrap().extra {
                Extra::Border { port, .. } => vec![Effect::Custom(format!("border:{port}"))],
                Extra::Feed { id, .. } => vec![Effect::Custom(format!("feed:{id}"))],
                Extra::Home { label } => vec![Effect::Custom(format!("home:{label}"))],
            },
            Action::Ok => match self.focused_node() {
                Some(i) if self.nodes[i].is_cluster() => {
                    self.list_open = Some(i);
                    self.popup_cursor = 0;
                    vec![]
                }
                Some(i) => self.open_camera(self.nodes[i].members[0]),
                None => vec![],
            },
            Action::ChannelUp => self.step(1),
            Action::ChannelDown => self.step(-1),
            Action::Blue => {
                self.bands_open = !self.bands_open;
                vec![]
            }
            // The colour keys are accelerators (R2): Dashboard, Scanner panel and weather layers.
            Action::Yellow => vec![Effect::Custom("dashboard".into())],
            Action::Green => vec![Effect::Custom("scanner".into())],
            Action::Red => vec![Effect::Custom("weather".into())],
            Action::Back if self.bands_open => {
                self.bands_open = false;
                vec![]
            }
            _ => vec![],
        }
    }

    fn legend(&self) -> Legend {
        Legend { red: Some("Weather".into()), green: Some("Scanner".into()), yellow: Some("Dashboard".into()), blue: Some("Distance list".into()) }
    }

    fn focused(&self) -> Option<u32> {
        self.graph.focused()
    }

    fn captures_back(&self) -> bool {
        self.list_open.is_some() || self.bands_open || self.options_open
    }
}

/// Distance label for a camera ("3.2 mi").
pub fn miles_label(ll: LatLon) -> String {
    format!("{:.1} mi", miles_from_buffalo(ll))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::model::{CameraKind, Media, SourceClass};
    use leanback::testkit::{dpad_reachability_failures, Harness};

    fn cam(id: &str, lat: f64, lon: f64) -> Camera {
        Camera { id: id.into(), name: id.into(), kind: CameraKind::Traffic, source: "s".into(), class: SourceClass::Official, lat, lon, state: "NY".into(), county: None, media: Media::Still { url: "https://x/a.jpg".into(), every_secs: 10 } }
    }

    fn sample() -> Vec<Camera> {
        vec![
            cam("dt1", 42.8864, -78.8784),
            cam("dt2", 42.8890, -78.8760), // downtown: clusters with dt1
            cam("dt3", 42.8840, -78.8800),
            cam("niagara", 43.0962, -79.0377),
            cam("lockport", 43.1706, -78.6903),
            cam("dunkirk", 42.4895, -79.3349),
            cam("canada", 42.9, -78.93),
        ]
    }

    fn screen() -> MapScreen {
        MapScreen::new(sample().into_iter().map(|mut c| { if c.id == "canada" { c.state = "ON".into(); } c }).collect(), 800.0)
    }

    #[test]
    fn crowded_downtown_pins_collapse_and_canada_is_left_out_and_dpad_moves_to_the_nearest_node_in_the_direction() {
        // Merged from `crowded_downtown_pins_collapse_and_canada_is_left_out` and `dpad_moves_to_the_nearest_node_in_the_direction`; each runs in its own closure.
        (|| {
        let s = screen();
        let n: Vec<usize> = s.nodes().iter().map(|n| n.members.len()).collect();
        assert_eq!(n, vec![3, 1, 1, 1], "downtown cluster of 3, then Niagara, Lockport, Dunkirk: {n:?}");
        assert!(s.nodes().iter().all(|n| n.members.iter().all(|&i| s.cameras()[i].id != "canada")), "Q5: US only");
    })();
        (|| {
        let mut h = Harness::new(Box::new(screen()));
        assert_eq!(h.focused(), Some(0), "starts on the downtown cluster");
        h.run("Up");
        let up = h.focused();
        assert_ne!(up, Some(0), "Niagara/Lockport are north of downtown");
        // Every node can be reached by the D-pad alone (R2).
        let s = screen();
        let ids: Vec<u32> = (0..s.nodes().len() as u32).collect();
        assert!(dpad_reachability_failures(&s.graph, &ids).is_empty());
    })();
    }

    #[test]
    fn ok_on_a_single_pin_opens_the_camera_and_on_a_clust_and_back_closes_the_list_before_leaving_the_screen() {
        // Merged from `ok_on_a_single_pin_opens_the_camera_and_on_a_cluster_opens_a_list` and `back_closes_the_list_before_leaving_the_screen`; each runs in its own closure.
        (|| {
        let mut h = Harness::new(Box::new(screen()));
        h.run("Ok");
        assert!(h.effects.is_empty(), "a cluster opens its list, not a camera");
        // The list takes Up/Down/OK; the first entry is the cluster's nearest camera.
        h.run("Down Ok");
        assert_eq!(h.effects.len(), 1);
        let Effect::Custom(c) = &h.effects[0] else { panic!() };
        assert!(c.starts_with("camera:dt"), "{c}");
        // A single pin opens directly.
        let mut h = Harness::new(Box::new(screen()));
        h.run("Up Ok");
        assert!(matches!(&h.effects[0], Effect::Custom(c) if c.starts_with("camera:")), "{:?}", h.effects);
    })();
        (|| {
        let mut h = Harness::new(Box::new(screen()));
        h.run("Ok Back");
        assert!(!h.took(&Effect::AskLeave), "the first Back only closes the list");
        h.run("Back");
        assert!(h.took(&Effect::AskLeave), "the next Back goes on to the navigator");
    })();
    }

    #[test]
    fn channel_up_and_down_step_cameras_nearest_first_and_and_the_distance_list_toggles_with_blue_and_back_close() {
        // Merged from `channel_up_and_down_step_cameras_nearest_first_and_wrap` and `the_distance_list_toggles_with_blue_and_back_closes_it`; each runs in its own closure.
        (|| {
        let mut h = Harness::new(Box::new(screen()));
        h.run("ChannelUp ChannelUp ChannelUp ChannelUp ChannelUp ChannelUp");
        let ids: Vec<String> = h.effects.iter().filter_map(|e| if let Effect::Custom(c) = e { c.strip_prefix("camera:").map(String::from) } else { None }).collect();
        assert_eq!(ids.len(), 6);
        assert_eq!(ids[1], ids[5], "six cameras, so six steps wrap back to the second");
        let miles: Vec<f64> = ids.iter().take(3).map(|id| sample().iter().find(|c| &c.id == id).unwrap().miles().unwrap()).collect();
        assert!(miles.windows(2).all(|w| w[0] <= w[1] + 1e-9), "walks outward from Buffalo: {miles:?}");
        let mut h = Harness::new(Box::new(screen()));
        h.run("ChannelDown");
        assert!(matches!(&h.effects[0], Effect::Custom(c) if c == "camera:dunkirk"), "Down from the first wraps to the farthest: {:?}", h.effects);
    })();
        (|| {
        let mut h = Harness::new(Box::new(screen()));
        h.run("Blue");
        assert!(h.nav.top().captures_back());
        h.run("Back");
        assert!(!h.nav.top().captures_back());
        assert!(!h.took(&Effect::AskLeave));
    })();
    }

    fn extras() -> Vec<(Extra, LatLon)> {
        vec![
            (Extra::Border { port: "090101".into(), name: "Peace Bridge".into(), label: "12 min".into() }, LatLon::new(42.9066, -78.9055).unwrap()),
            (Extra::Feed { id: "bcfy:1775".into(), name: "Buffalo Fire".into(), service: crate::cameras::model::Service::Fire }, LatLon::new(42.80, -78.70).unwrap()),
            (Extra::Feed { id: "far".into(), name: "Out of range".into(), service: crate::cameras::model::Service::Police }, LatLon::new(45.0, -78.0).unwrap()),
        ]
    }

    #[test]
    fn border_and_feed_pins_are_stops_for_the_dpad_and_op_and_the_focused_point_is_the_camera_or_the_pin() {
        // Merged from `border_and_feed_pins_are_stops_for_the_dpad_and_open_their_thing` and `the_focused_point_is_the_camera_or_the_pin`; each runs in its own closure.
        (|| {
        let s = screen().with_extras(extras());
        assert_eq!(s.extras().len(), 2, "the pin outside the map is left out");
        let mut h = Harness::new(Box::new(s));
        // Walk until an extra pin has focus, pressing OK there.
        let mut found = false;
        for dir in ["Left", "Right", "Up", "Down"] {
            for _ in 0..6 {
                h.run(dir);
                if h.focused().is_some_and(|f| f >= EXTRA_BASE) {
                    h.run("Ok");
                    found = true;
                    break;
                }
            }
            if found {
                break;
            }
        }
        assert!(found, "an extra pin can be reached by the D-pad");
        assert!(h.effects.iter().any(|e| matches!(e, Effect::Custom(c) if c.starts_with("border:") || c.starts_with("feed:"))), "{:?}", h.effects);
    })();
        (|| {
        let mut s = screen().with_extras(extras());
        assert!(s.focused_point().is_some(), "starts on the downtown cameras");
        s.graph.set_focus(EXTRA_BASE);
        let p = s.focused_point().unwrap();
        assert!((p.lat - 42.9066).abs() < 1e-9, "the Peace Bridge pin's position");
    })();
    }

    #[test]
    fn a_border_wait_can_be_updated_live_and_all_pins_including_extras_are_reachable_by_dpad_alone() {
        // Merged from `a_border_wait_can_be_updated_live` and `all_pins_including_extras_are_reachable_by_dpad_alone`; each runs in its own closure.
        (|| {
        let mut s = screen().with_extras(extras());
        assert!(s.set_border_label("090101", "2 min"));
        assert!(!s.set_border_label("999999", "x"), "unknown port");
        let label = s.extras().iter().find_map(|e| if let Extra::Border { port, label, .. } = &e.extra { (port == "090101").then(|| label.clone()) } else { None });
        assert_eq!(label.as_deref(), Some("2 min"));
    })();
        (|| {
        let s = screen().with_extras(extras());
        let mut ids: Vec<u32> = (0..s.nodes().len() as u32).collect();
        ids.extend((0..s.extras().len() as u32).map(|i| EXTRA_BASE + i));
        assert!(dpad_reachability_failures(&s.graph, &ids).is_empty());
    })();
    }

    #[test]
    fn focused_camera_is_none_on_an_extra_pin_and_the_colour_keys_open_the_dashboard_scanner_and_weather() {
        // Merged from `focused_camera_is_none_on_an_extra_pin` and `the_colour_keys_open_the_dashboard_scanner_and_weather`; each runs in its own closure.
        (|| {
        let mut s = screen().with_extras(extras());
        s.graph.set_focus(EXTRA_BASE);
        assert!(s.focused_camera().is_none());
        assert_eq!(s.focused_extra().map(|e| matches!(e.extra, Extra::Border { .. })), Some(true));
    })();
        (|| {
        let mut h = Harness::new(Box::new(screen()));
        h.run("Yellow Green Red");
        for want in ["dashboard", "scanner", "weather"] {
            assert!(h.took(&Effect::Custom(want.into())), "{want}");
        }
        let l = screen().legend();
        assert_eq!((l.yellow.as_deref(), l.green.as_deref(), l.red.as_deref(), l.blue.as_deref()), (Some("Dashboard"), Some("Scanner"), Some("Weather"), Some("Distance list")));
    })();
    }

    #[test]
    fn number_keys_jump_to_the_nth_nearest_camera_and_the_menu_reaches_every_colour_key_action_without_colour_keys() {
        // Merged from `number_keys_jump_to_the_nth_nearest_camera` and `the_menu_reaches_every_colour_key_action_without_colour_keys`; each runs in its own closure.
        (|| {
        let mut h = Harness::new(Box::new(screen()));
        h.run("Digit4");
        let c = h.nav.top().focused().unwrap();
        // The 4th nearest of the six US cameras is the one at Lockport/Niagara distance, not downtown.
        assert_ne!(c, 0, "moved off the downtown cluster");
        h.run("Digit1");
        assert_eq!(h.focused(), Some(0), "1 is the nearest (downtown)");
        h.run("Digit9 Digit0");
        assert!(h.focused().is_some(), "out-of-range numbers do nothing and never panic");
    })();
        (|| {
        for (i, (_, effect)) in MapScreen::OPTIONS.iter().enumerate() {
            let mut h = Harness::new(Box::new(screen()));
            h.run("Menu");
            assert!(h.nav.top().captures_back(), "the menu is open");
            for _ in 0..i {
                h.run("Down");
            }
            h.run("Ok");
            if *effect == "bands" {
                assert!(h.nav.top().captures_back(), "the distance list opened");
            } else {
                assert!(h.took(&Effect::Custom((*effect).into())), "{effect} is reachable from the menu: {:?}", h.effects);
            }
        }
    })();
    }

    #[test]
    fn back_closes_the_menu_before_anything_else_and_the_distance_list_groups_cameras_by_band() {
        // Merged from `back_closes_the_menu_before_anything_else` and `the_distance_list_groups_cameras_by_band`; each runs in its own closure.
        (|| {
        let mut h = Harness::new(Box::new(screen()));
        h.run("Menu Back");
        assert!(!h.took(&Effect::AskLeave), "the first Back only closes the menu");
        assert!(!h.nav.top().captures_back());
    })();
        (|| {
        let s = screen();
        let l = s.band_list();
        assert_eq!(l.iter().map(|(b, _)| *b).collect::<Vec<_>>(), vec!["0–10 miles", "10–25 miles", "25–50 miles"]);
        assert_eq!(l[0].1.len(), 3, "the three downtown cameras are in the first band");
    })();
    }

    #[test]
    fn an_empty_map_is_harmless_and_home_can_be_found_and_zooming_out_keeps_it_reachable() {
        // Merged from `an_empty_map_is_harmless` and `home_can_be_found_and_zooming_out_keeps_it_reachable`; each runs in its own closure.
        (|| {
        let mut h = Harness::new(Box::new(MapScreen::new(vec![], 800.0)));
        h.run("Up Ok ChannelUp Blue");
        assert!(h.effects.is_empty());
    })();
        (|| {
        let home = LatLon::new(43.004125, -78.751126).unwrap();
        let mut m = MapScreen::new(vec![], 3500.0);
        assert!(!m.focus_home(), "no home pin yet");
        m.set_home(Some(("145 Old Farm Circle".into(), home)));
        m.resize(3500.0, 1300.0, 700.0);
        assert!(m.focus_home() || m.focused().is_none(), "at the first ring the pin may be off screen; nothing breaks");
        m.resize(700.0, 1300.0, 700.0);
        assert!(m.focus_home());
        assert!(m.focused().is_some_and(|f| f >= EXTRA_BASE));
    })();
    }
}
