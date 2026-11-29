//! The Cameras map view (W912): the offline map (water, distance rings), crowded pins as numbered
//! clusters, a focus ring, and room for the radar layer underneath the pins. Draws the headless
//! `MapScreen` model; all behaviour lives in the model.

use gtk4 as gtk;
use libadwaita as adw;
use gtk::cairo;
use gtk::prelude::*;
use nv::cameras::aircraft::{altitude_label, trend, Aircraft};
use nv::cameras::geo::{LatLon, RADIUS_MILES};
use leanback::screen::Screen;
use nv::cameras::map_screen::{Extra, MapScreen, EXTRA_BASE};
use nv::cameras::labels::place_in;
use nv::cameras::mapdata::{pin, radar_rect, ring_radii, to_screen, water};
use nv::cameras::model::CameraKind;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const BG: (f64, f64, f64) = (0.043, 0.051, 0.063);
const WATER: (f64, f64, f64) = (0.07, 0.17, 0.27);
const SHORE: (f64, f64, f64) = (0.20, 0.38, 0.55);
const ACCENT: (f64, f64, f64) = (0.898, 0.282, 0.302);

fn kind_colour(k: CameraKind) -> (f64, f64, f64) {
    match k {
        CameraKind::Traffic => (0.95, 0.75, 0.20),
        CameraKind::Weather => (0.40, 0.75, 0.95),
        CameraKind::Scenic => (0.45, 0.85, 0.55),
        CameraKind::Harbour => (0.55, 0.60, 0.95),
        CameraKind::City => (0.85, 0.55, 0.85),
    }
}

pub struct MapView {
    root: gtk::Overlay,
    radar: gtk::Picture,
    fixed: gtk::Fixed,
    base: gtk::DrawingArea,
    air: gtk::DrawingArea,
    planes: Rc<RefCell<Vec<(Aircraft, LatLon)>>>,
    pins: gtk::DrawingArea,
    screen: Rc<RefCell<MapScreen>>,
    weather: gtk::Label,
    banner: gtk::Label,
    panel: gtk::Label,
    viewer: gtk::Box,
    viewer_pic: gtk::Picture,
    viewer_info: gtk::Label,
    status: Rc<RefCell<nv::cameras::status::LayerStatus>>,
    /// The view radius in miles (10, 25 or 50): the first ring by default.
    zoom: Rc<std::cell::Cell<f64>>,
    title: gtk::Label,
}

/// How bright the Dashboard is at a local hour: dimmed from 22:00 to 06:00 so a TV in a dark room is not a lamp.
pub(crate) fn night_opacity(hour: u32) -> f64 {
    if hour >= 22 || hour < 6 { 0.55 } else { 1.0 }
}

/// The map's frame for a window `w`×`h` showing `zoom` miles each way from the centre on its short side:
/// the 50-mile square's top-left corner and its side in pixels. At 50 miles that is the old fitted square;
/// at 10 miles (the first ring) it is five times larger and the window shows its middle. The map fills the
/// whole window either way, and Buffalo is at the window's centre.
fn geo(w: i32, h: i32, zoom: f64) -> (f64, f64, f64) {
    let short = w.min(h) as f64;
    let side = nv::cameras::mapdata::side_for(short, zoom);
    (w as f64 / 2.0 - side / 2.0, h as f64 / 2.0 - side / 2.0, side)
}

/// Match the map screen's pin layout and the radar image to the window and zoom.
fn sync_free(screen: &Rc<RefCell<MapScreen>>, zoom: f64, w: i32, h: i32, radar: &gtk::Picture, fixed: &gtk::Fixed) {
    if w <= 0 || h <= 0 {
        return;
    }
    let (left, top, side) = geo(w, h, zoom);
    screen.borrow_mut().resize(side, w as f64, h as f64);
    let (x, y, rw, rh) = radar_rect(side);
    fixed.move_(radar, left + x, top + y);
    radar.set_size_request(rw as i32, rh as i32);
}

impl MapView {
    pub fn new(screen: Rc<RefCell<MapScreen>>) -> Self {
        let water = Rc::new(water());
        let base = gtk::DrawingArea::new();
        base.set_hexpand(true);
        base.set_vexpand(true);
        let zoom: Rc<std::cell::Cell<f64>> = Rc::new(std::cell::Cell::new(nv::cameras::mapdata::ZOOM_LEVELS[0]));
        let roads = Rc::new(nv::cameras::mapdata::roads());
        {
            let (water, roads, zoom, screen_b) = (water.clone(), roads.clone(), zoom.clone(), screen.clone());
            base.set_draw_func(move |_, cr, w, h| {
                let (left, top, side) = geo(w, h, zoom.get());
                cr.set_source_rgb(BG.0, BG.1, BG.2);
                let _ = cr.paint();
                cr.save().ok();
                cr.translate(left, top);
                for lake in &water.lakes {
                    let pts = to_screen(&lake.ring, side);
                    if pts.len() < 3 {
                        continue;
                    }
                    cr.move_to(pts[0].0, pts[0].1);
                    for p in &pts[1..] {
                        cr.line_to(p.0, p.1);
                    }
                    cr.close_path();
                    cr.set_source_rgb(WATER.0, WATER.1, WATER.2);
                    let _ = cr.fill_preserve();
                    cr.set_source_rgb(SHORE.0, SHORE.1, SHORE.2);
                    cr.set_line_width(1.5);
                    let _ = cr.stroke();
                }
                for river in &water.rivers {
                    let pts = to_screen(&river.line, side);
                    if let Some(first) = pts.first() {
                        cr.move_to(first.0, first.1);
                        for p in &pts[1..] {
                            cr.line_to(p.0, p.1);
                        }
                        cr.set_source_rgb(SHORE.0, SHORE.1, SHORE.2);
                        cr.set_line_width(2.0);
                        let _ = cr.stroke();
                    }
                }
                // The four named roads (OpenStreetMap), under the pins: pale lines, each named once near the middle.
                cr.set_line_cap(cairo::LineCap::Round);
                cr.set_line_join(cairo::LineJoin::Round);
                for road in roads.iter() {
                    cr.set_source_rgba(0.76, 0.79, 0.86, 0.55);
                    cr.set_line_width(2.4);
                    for line in &road.lines {
                        let pts = to_screen(line, side);
                        if let Some(first) = pts.first() {
                            cr.move_to(first.0, first.1);
                            for p in &pts[1..] {
                                cr.line_to(p.0, p.1);
                            }
                        }
                    }
                    let _ = cr.stroke();
                }
                cr.select_font_face("IBM Plex Mono", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
                cr.set_font_size(12.0);
                {
                    use nv::cameras::labels::{mono_width, Rect, Want};
                    // Name each road once, near the middle, inside the window, never on a pin or another label.
                    let k = side / screen_b.borrow().size();
                    let reserved: Vec<Rect> = {
                        let sc = screen_b.borrow();
                        sc.nodes().iter().map(|n| (n.x, n.y)).chain(sc.extras().iter().map(|e| (e.x, e.y))).map(|(x, y)| Rect { x: x * k - 14.0, y: y * k - 14.0, w: 28.0, h: 28.0 }).collect()
                    };
                    let spots: Vec<(String, (f64, f64))> = roads
                        .iter()
                        .filter_map(|road| nv::cameras::mapdata::nearest_point(road, nv::cameras::geo::BUFFALO).and_then(|ll| pin(ll, side)).map(|p| (nv::cameras::mapdata::road_label(&road.name), p)))
                        .collect();
                    let wants: Vec<Want> = spots.iter().map(|(t, (x, y))| Want { x: *x, y: *y, w: mono_width(t, 12.0) + 4.0, h: 16.0, priority: 0 }).collect();
                    // Keep clear of the status text at the top of the window.
                    let bounds = (-left, 90.0 - top, w as f64, h as f64 - 90.0);
                    let placed = nv::cameras::labels::place_in(&wants, bounds, &reserved);
                    for ((text, _), r) in spots.iter().zip(placed) {
                        let Some(r) = r else { continue };
                        cr.move_to(r.x, r.y + r.h - 3.0);
                        cr.text_path(text);
                        cr.set_source_rgba(0.0, 0.0, 0.0, 0.85);
                        cr.set_line_width(3.5);
                        let _ = cr.stroke_preserve();
                        cr.set_source_rgba(0.92, 0.94, 0.98, 0.95);
                        let _ = cr.fill();
                    }
                }
                // Distance rings, faint and dashed, centred on Buffalo.
                cr.set_dash(&[6.0, 6.0], 0.0);
                cr.set_line_width(1.0);
                for (r, label) in ring_radii(side).iter().zip(["10 mi", "25 mi", &format!("{RADIUS_MILES:.0} mi")]) {
                    cr.new_path(); // text leaves a current point; without this the arc starts with a stray line
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.18);
                    cr.arc(side / 2.0, side / 2.0, *r, 0.0, std::f64::consts::TAU);
                    let _ = cr.stroke();
                    cr.select_font_face("IBM Plex Mono", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
                    cr.set_font_size(12.0);
                    // On the ring's upper-right, so it is on screen at every zoom (a label at the very top would
                    // be above the window when zoomed in); skipped when that spot is off the window.
                    let (lx, ly) = (side / 2.0 + r * 0.7071 + 4.0, side / 2.0 - r * 0.7071 + 14.0);
                    if lx + left < 8.0 || lx + left > w as f64 - 70.0 || ly + top < 100.0 || ly + top > h as f64 - 10.0 {
                        continue;
                    }
                    cr.move_to(lx, ly);
                    // Outlined so the distance reads over water and radar.
                    cr.text_path(label);
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.8);
                    cr.set_line_width(3.0);
                    let _ = cr.stroke_preserve();
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.62);
                    let _ = cr.fill();
                }
                cr.restore().ok();
                // A compass in the window's corner (Font-GIS), north is up.
                cr.select_font_face(nv::cameras::icons::FAMILY, cairo::FontSlant::Normal, cairo::FontWeight::Normal);
                cr.set_font_size(34.0);
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.55);
                cr.move_to(w as f64 - 52.0, 48.0);
                let _ = cr.show_text(&nv::cameras::icons::COMPASS_ROSE_N.to_string());
            });
        }

        // The radar image sits between the map and the pins; the caller sets its texture.
        let radar = gtk::Picture::new();
        radar.set_can_target(false);
        radar.set_content_fit(gtk::ContentFit::Fill);
        radar.set_visible(false);
        // A little see-through so shorelines and rings stay visible under the echoes.
        radar.set_opacity(0.85);

        // Aircraft: above the radar, below the pins (so a pin is never hidden by a plane).
        let planes: Rc<RefCell<Vec<(Aircraft, LatLon)>>> = Rc::default();
        let air = gtk::DrawingArea::new();
        air.set_hexpand(true);
        air.set_vexpand(true);
        air.set_can_target(false);
        {
            let planes = planes.clone();
            let screen2 = screen.clone();
            let zoom = zoom.clone();
            air.set_draw_func(move |_, cr, w, h| {
                let (left, top, side) = geo(w, h, zoom.get());
                cr.save().ok();
                cr.translate(left, top);
                // Labels are placed inside the window, not the 50-mile square.
                cr.rectangle(-left, -top, w as f64, h as f64);
                cr.clip();
                cr.select_font_face("IBM Plex Mono", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
                use nv::cameras::labels::{mono_width, Rect, Want};
                let list = planes.borrow();
                // Marker positions, then label placement: emergencies first, flipping at the edge, no overlaps,
                // and never on top of a camera or border pin.
                let airborne: Vec<(&Aircraft, (f64, f64))> = list.iter().filter(|(a, _)| !a.on_ground).filter_map(|(a, ll)| pin(*ll, side).map(|p| (a, p))).collect();
                let texts: Vec<(String, String)> = airborne.iter().map(|(a, _)| (a.callsign.clone(), format!("{}{}", altitude_label(a), trend(a)))).collect();
                let wants: Vec<Want> = airborne.iter().zip(&texts).map(|((a, (x, y)), (c, alt))| Want { x: *x, y: *y, w: mono_width(c, 11.0).max(mono_width(alt, 11.0)) + 4.0, h: 26.0, priority: if a.emergency { 100 } else { 0 } }).collect();
                let k = side / screen2.borrow().size();
                let reserved: Vec<Rect> = {
                    let s = screen2.borrow();
                    s.nodes().iter().map(|n| (n.x, n.y)).chain(s.extras().iter().map(|e| (e.x, e.y))).map(|(x, y)| Rect { x: x * k - 14.0, y: y * k - 14.0, w: 28.0, h: 28.0 }).collect()
                };
                let placed = place_in(&wants, (-left, -top, w as f64, h as f64), &reserved);
                // Ground traffic: a faint dot, no label.
                for (a, ll) in list.iter().filter(|(a, _)| a.on_ground) {
                    if let Some((x, y)) = pin(*ll, side) {
                        let _ = a;
                        cr.set_source_rgba(0.8, 0.8, 0.8, 0.7);
                        cr.arc(x, y, 2.5, 0.0, std::f64::consts::TAU);
                        let _ = cr.fill();
                    }
                }
                // Draw ordinary planes first and emergencies last so an emergency is never hidden.
                let mut order: Vec<usize> = (0..airborne.len()).collect();
                order.sort_by_key(|&i| airborne[i].0.emergency);
                for i in order {
                    let (a, (x, y)) = airborne[i];
                    // Colour by altitude (warm low, cool high); an emergency is always red.
                    let (r, g, b) = if a.emergency { (1.0, 0.25, 0.25) } else { nv::cameras::layers::altitude_rgb(a.altitude_ft) };
                    // Font Awesome's plane (it points east), turned to the heading and centred on the fix.
                    cr.save().ok();
                    cr.translate(x, y);
                    cr.rotate(nv::cameras::icons::plane_rotation(a.track_deg.unwrap_or(90.0)));
                    cr.select_font_face(nv::cameras::icons::FA_FAMILY, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
                    cr.set_font_size(22.0);
                    let glyph = nv::cameras::icons::PLANE.to_string();
                    let ext = cr.text_extents(&glyph).unwrap_or(cairo::TextExtents::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0));
                    cr.move_to(-ext.width() / 2.0 - ext.x_bearing(), -ext.height() / 2.0 - ext.y_bearing());
                    cr.text_path(&glyph);
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.75);
                    cr.set_line_width(3.0);
                    let _ = cr.stroke_preserve();
                    cr.set_source_rgb(r, g, b);
                    let _ = cr.fill();
                    cr.restore().ok();
                    if let Some(lab) = placed[i] {
                        cr.select_font_face("IBM Plex Mono", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
                        cr.set_font_size(11.0);
                        cr.move_to(lab.x, lab.y + 11.0);
                        cr.text_path(&texts[i].0);
                        cr.move_to(lab.x, lab.y + 23.0);
                        cr.text_path(&texts[i].1);
                        cr.set_source_rgba(0.0, 0.0, 0.0, 0.85);
                        cr.set_line_width(3.0);
                        let _ = cr.stroke_preserve();
                        cr.set_source_rgb(r, g, b);
                        let _ = cr.fill();
                    }
                }
                cr.restore().ok();
            });
        }

        let pins = gtk::DrawingArea::new();
        pins.set_hexpand(true);
        pins.set_vexpand(true);
        {
            let screen = screen.clone();
            let zoom = zoom.clone();
            pins.set_draw_func(move |_, cr, w, h| {
                let (left, top, side_px) = geo(w, h, zoom.get());
                let s = screen.borrow();
                let side = s.size();
                // The model is laid out for `side` px (kept equal to the frame by `sync_geometry`); scale if it lags.
                let k = side_px / side;
                cr.save().ok();
                cr.translate(left, top);
                cr.scale(k, k);
                // The centre of the map: the city (Font Awesome "city"), Buffalo's Niagara Square, not a stop.
                {
                    let (cx, cy) = (side / 2.0, side / 2.0);
                    cr.select_font_face(nv::cameras::icons::FA_FAMILY, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
                    cr.set_font_size(30.0);
                    let glyph = nv::cameras::icons::CITY.to_string();
                    let ext = cr.text_extents(&glyph).unwrap_or(cairo::TextExtents::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0));
                    cr.move_to(cx - ext.width() / 2.0 - ext.x_bearing(), cy - ext.height() / 2.0 - ext.y_bearing());
                    cr.text_path(&glyph);
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.8);
                    cr.set_line_width(4.0);
                    let _ = cr.stroke_preserve();
                    cr.set_source_rgba(0.96, 0.85, 0.55, 0.95);
                    let _ = cr.fill();
                    cr.select_font_face("IBM Plex Mono", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
                    cr.set_font_size(12.0);
                    cr.move_to(cx - 22.0, cy + 30.0);
                    cr.text_path("BUFFALO");
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.85);
                    cr.set_line_width(3.0);
                    let _ = cr.stroke_preserve();
                    cr.set_source_rgba(0.96, 0.85, 0.55, 0.95);
                    let _ = cr.fill();
                }
                let focused = s.focused().map(|f| f as usize);
                for (i, n) in s.nodes().iter().enumerate() {
                    let first = &s.cameras()[n.members[0]];
                    let (r, g, b) = kind_colour(first.kind);
                    let rad = if n.is_cluster() { 16.0 } else { 9.0 };
                    if focused == Some(i) {
                        cr.set_source_rgba(0.0, 0.0, 0.0, 0.7);
                        cr.arc(n.x, n.y, rad + 9.0, 0.0, std::f64::consts::TAU);
                        let _ = cr.fill();
                        cr.set_source_rgb(ACCENT.0, ACCENT.1, ACCENT.2);
                        cr.set_line_width(4.0);
                        cr.arc(n.x, n.y, rad + 6.0, 0.0, std::f64::consts::TAU);
                        let _ = cr.stroke();
                    }
                    cr.set_source_rgb(r, g, b);
                    cr.arc(n.x, n.y, rad, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                    if n.is_cluster() {
                        cr.set_source_rgb(0.04, 0.05, 0.06);
                        cr.select_font_face("IBM Plex Mono", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
                        cr.set_font_size(15.0);
                        let t = n.members.len().to_string();
                        let ext = cr.text_extents(&t).unwrap_or(cairo::TextExtents::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0));
                        cr.move_to(n.x - ext.width() / 2.0 - ext.x_bearing(), n.y + ext.height() / 2.0);
                        let _ = cr.show_text(&t);
                    }
                }
                // Border crossings (diamond, with the wait) and scanner feeds (triangle: blue police, red fire).
                for (i, e) in s.extras().iter().enumerate() {
                    let is_focus = s.focused().is_some_and(|f| f == EXTRA_BASE + i as u32);
                    let (x, y) = (e.x, e.y);
                    let r = 10.0;
                    if is_focus {
                        cr.set_source_rgb(ACCENT.0, ACCENT.1, ACCENT.2);
                        cr.set_line_width(4.0);
                        cr.arc(x, y, r + 8.0, 0.0, std::f64::consts::TAU);
                        let _ = cr.stroke();
                    }
                    match &e.extra {
                        Extra::Border { label, .. } => {
                            cr.set_source_rgb(0.98, 0.98, 0.98);
                            let show_wait = label != "—" && !is_focus;
                            cr.move_to(x, y - r);
                            cr.line_to(x + r, y);
                            cr.line_to(x, y + r);
                            cr.line_to(x - r, y);
                            cr.close_path();
                            let _ = cr.fill();
                            if show_wait {
                                cr.select_font_face("IBM Plex Mono", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
                                cr.set_font_size(13.0);
                                cr.move_to(x + r + 4.0, y + 5.0);
                                // A dark outline keeps the text readable over radar and water.
                                cr.text_path(label);
                                cr.set_source_rgba(0.0, 0.0, 0.0, 0.85);
                                cr.set_line_width(4.0);
                                let _ = cr.stroke_preserve();
                                cr.set_source_rgb(1.0, 1.0, 1.0);
                                let _ = cr.fill();
                            }
                        }
                        Extra::Home { label } => {
                            // The user's home: Font-GIS's home pin, warm and larger than the other markers.
                            cr.select_font_face(nv::cameras::icons::FAMILY, cairo::FontSlant::Normal, cairo::FontWeight::Normal);
                            cr.set_font_size(34.0);
                            let glyph = nv::cameras::icons::POI_HOME.to_string();
                            let ext = cr.text_extents(&glyph).unwrap_or(cairo::TextExtents::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0));
                            // The pin's point is at the place: draw it so its bottom centre sits on (x, y).
                            cr.move_to(x - ext.width() / 2.0 - ext.x_bearing(), y - ext.height() - ext.y_bearing());
                            cr.text_path(&glyph);
                            cr.set_source_rgba(0.0, 0.0, 0.0, 0.85);
                            cr.set_line_width(4.0);
                            let _ = cr.stroke_preserve();
                            cr.set_source_rgb(1.0, 0.70, 0.28);
                            let _ = cr.fill();
                            cr.select_font_face("IBM Plex Mono", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
                            cr.set_font_size(13.0);
                            // Flip to the left of the pin when the name would run off the window's right edge.
                            let text_w = label.chars().count() as f64 * 13.0 * 0.6;
                            let on_screen_x = left + x * k;
                            let lx = if on_screen_x + (16.0 + text_w) * k > w as f64 { x - 16.0 - text_w } else { x + 16.0 };
                            cr.move_to(lx, y - 14.0);
                            cr.text_path(label);
                            cr.set_source_rgba(0.0, 0.0, 0.0, 0.9);
                            cr.set_line_width(4.0);
                            let _ = cr.stroke_preserve();
                            cr.set_source_rgb(1.0, 0.86, 0.60);
                            let _ = cr.fill();
                        }
                        Extra::Feed { service, .. } => {
                            // Scanner feeds are many and sit together downtown: smaller and a little dim so cameras and
                            // crossings stay the stars.
                            let r = 7.0;
                            match service {
                                nv::cameras::model::Service::Police => cr.set_source_rgba(0.35, 0.60, 0.98, 0.85),
                                nv::cameras::model::Service::Fire => cr.set_source_rgba(0.93, 0.33, 0.30, 0.85),
                                nv::cameras::model::Service::Combined => cr.set_source_rgba(0.72, 0.50, 0.95, 0.85),
                            }
                            cr.move_to(x, y - r);
                            cr.line_to(x + r, y + r * 0.8);
                            cr.line_to(x - r, y + r * 0.8);
                            cr.close_path();
                            let _ = cr.fill();
                        }
                    }
                }
                // The focused pin's name, right on the map (placed clear of the screen edge).
                let focus_label: Option<(f64, f64, String)> = match (s.focused_camera(), s.focused_extra()) {
                    (Some(c), _) => s.focused().and_then(|f| s.nodes().get(f as usize)).map(|n| (n.x, n.y, if n.is_cluster() { format!("{} cameras", n.members.len()) } else { c.name.clone() })),
                    (None, Some(e)) => Some((e.x, e.y, match &e.extra {
                        Extra::Border { name, label, .. } => if label == "—" { name.clone() } else { format!("{name} {label}") },
                        Extra::Feed { name, .. } => name.clone(),
                        Extra::Home { label } => label.clone(),
                    })),
                    _ => None,
                };
                if let Some((fx, fy, text)) = focus_label {
                    cr.select_font_face("IBM Plex Mono", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
                    cr.set_font_size(15.0);
                    let w = nv::cameras::labels::mono_width(&text, 15.0) + 4.0;
                    let want = nv::cameras::labels::Want { x: fx, y: fy - 26.0, w, h: 22.0, priority: 200 };
                    if let Some(r) = nv::cameras::labels::place(&[want], side, &[])[0] {
                        cr.move_to(r.x, r.y + 16.0);
                        cr.text_path(&text);
                        cr.set_source_rgba(0.0, 0.0, 0.0, 0.9);
                        cr.set_line_width(4.0);
                        let _ = cr.stroke_preserve();
                        cr.set_source_rgb(1.0, 1.0, 1.0);
                        let _ = cr.fill();
                    }
                }
                cr.restore().ok();
            });
        }

        let fixed = gtk::Fixed::new();
        fixed.put(&radar, 0.0, 0.0);
        fixed.set_can_target(false);
        let root = gtk::Overlay::new();
        root.set_child(Some(&base));
        // Nothing drawn on the map (the radar image is larger than the area) may spill onto the bars below it.
        root.set_overflow(gtk::Overflow::Hidden);
        root.add_overlay(&fixed);
        root.add_overlay(&air);
        root.add_overlay(&pins);
        // Current conditions, top-left, drawn over everything (Q9).
        let weather = gtk::Label::new(Some("Loading weather…"));
        // The conditions live in the information band under the map (CamerasTab), not over the map.
        weather.set_use_markup(true);
        weather.add_css_class("lb-tech");
        weather.set_halign(gtk::Align::Start);
        weather.set_can_target(false);
        // Layer status under the weather: what is loading, how old each layer is, what is unavailable.
        let status: Rc<RefCell<nv::cameras::status::LayerStatus>> = Rc::default();
        let status_label = gtk::Label::new(None);
        status_label.add_css_class("lb-small");
        status_label.add_css_class("lb-dim");
        status_label.add_css_class("lb-tech");
        status_label.set_halign(gtk::Align::Start);
        status_label.set_valign(gtk::Align::Start);
        status_label.set_margin_start(16);
        status_label.set_margin_top(52);
        status_label.set_can_target(false);
        // The layer status line ("news loading…") is no longer drawn (user request); the model still tracks it.
        {
            let (status, label) = (status.clone(), status_label.clone());
            let t0 = std::time::Instant::now();
            gtk::glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
                use nv::cameras::status::Layer;
                label.set_text(&status.borrow().attention(&[Layer::Radar, Layer::Aircraft, Layer::Weather, Layer::Border, Layer::Alerts, Layer::News, Layer::Conditions], t0.elapsed().as_secs_f64()));
                gtk::glib::ControlFlow::Continue
            });
        }
        // The Dashboard's alert banner, top-centre: red, large, hidden until a serious new alert arrives.
        let banner = gtk::Label::new(None);
        banner.add_css_class("lb-title");
        banner.add_css_class("lb-tech");
        banner.set_halign(gtk::Align::Center);
        banner.set_valign(gtk::Align::Start);
        banner.set_margin_top(18);
        banner.set_can_target(false);
        banner.set_visible(false);
        banner.set_css_classes(&["lb-title", "lb-tech", "lb-alert-banner"]);
        root.add_overlay(&banner);
        // The Scanner panel (Green): a list over the right side of the map.
        let panel = gtk::Label::new(None);
        panel.add_css_class("lb-tech");
        panel.set_halign(gtk::Align::End);
        panel.set_valign(gtk::Align::Center);
        panel.set_margin_end(16);
        panel.set_xalign(0.0);
        panel.set_wrap(true);
        panel.set_max_width_chars(46);
        panel.set_css_classes(&["lb-tech", "lb-scanner-panel"]);
        panel.set_can_target(false);
        panel.set_visible(false);
        root.add_overlay(&panel);
        // The camera viewer (W913): the picture and one line about it, over the left of the map.
        let viewer = gtk::Box::new(gtk::Orientation::Vertical, 6);
        viewer.set_halign(gtk::Align::Start);
        viewer.set_valign(gtk::Align::Center);
        viewer.set_margin_start(16);
        viewer.set_css_classes(&["lb-tech", "lb-scanner-panel"]);
        let viewer_pic = gtk::Picture::new();
        viewer_pic.set_size_request(480, 270);
        viewer_pic.set_content_fit(gtk::ContentFit::Contain);
        let viewer_info = gtk::Label::new(None);
        viewer_info.set_xalign(0.0);
        viewer_info.set_wrap(true);
        viewer_info.set_max_width_chars(48);
        viewer.append(&viewer_pic);
        viewer.append(&viewer_info);
        viewer.set_can_target(false);
        viewer.set_visible(false);
        root.add_overlay(&viewer);
        // Title with the Font-GIS earth icon, bottom-left, with the icon credit (CC BY 4.0).
        let title = gtk::Label::new(None);
        title.set_use_markup(true);
        title.set_markup(&nv::cameras::icons::icon_text(nv::cameras::icons::EARTH, &format!("{:.0} MI VIEW", zoom.get())));
        title.add_css_class("lb-heading");
        title.set_halign(gtk::Align::Start);
        title.set_valign(gtk::Align::End);
        title.set_margin_start(16);
        title.set_margin_bottom(12);
        title.set_can_target(false);
        root.add_overlay(&title);
        // The icon credit the CC BY 4.0 licences require, small and dim, bottom-right.
        let credit = gtk::Label::new(Some(nv::cameras::icons::CREDIT));
        credit.add_css_class("lb-small");
        credit.add_css_class("lb-dim");
        credit.set_halign(gtk::Align::End);
        credit.set_valign(gtk::Align::End);
        credit.set_margin_end(16);
        credit.set_margin_bottom(4);
        credit.set_opacity(0.6);
        credit.set_can_target(false);
        root.add_overlay(&credit);
        root.add_css_class("lb-root");
        // The technical face for the whole Cameras interface (user request).
        root.add_css_class("lb-tech");
        // Re-lay the pins and the radar out whenever the window changes size.
        {
            let (screen, zoom, radar, fixed, pins, air) = (screen.clone(), zoom.clone(), radar.clone(), fixed.clone(), pins.clone(), air.clone());
            base.connect_resize(move |_, w, h| {
                sync_free(&screen, zoom.get(), w, h, &radar, &fixed);
                pins.queue_draw();
                air.queue_draw();
            });
        }
        Self { root, radar, fixed, base, air, planes, pins, screen, weather, banner, panel, viewer, viewer_pic, viewer_info, status, zoom, title }
    }

    pub fn widget(&self) -> &gtk::Overlay {
        &self.root
    }

    /// Redraw after the model changed.
    pub fn update(&self) {
        self.sync_geometry();
        self.pins.queue_draw();
    }

    /// Replace the aircraft on the map (positions already dead-reckoned to now).
    pub fn set_planes(&self, list: Vec<(Aircraft, LatLon)>) {
        *self.planes.borrow_mut() = list;
        self.air.queue_draw();
    }

    /// Show the Scanner panel text (markup), or hide it.
    pub fn set_panel(&self, markup: Option<&str>) {
        match markup {
            Some(m) => {
                self.panel.set_markup(m);
                self.panel.set_visible(true);
            }
            None => self.panel.set_visible(false),
        }
    }

    /// Show or hide the camera viewer; `info` is the line under the picture.
    pub fn set_viewer(&self, visible: bool, markup: &str) {
        if visible {
            // The picture follows the window: about 38 % of the map's width, between 300 and 520 px, 16:9.
            let w = ((self.base.width() as f64) * 0.38).clamp(300.0, 520.0) as i32;
            self.viewer_pic.set_size_request(w, w * 9 / 16);
            self.viewer_info.set_max_width_chars((w / 10).max(28));
        }
        self.viewer.set_visible(visible);
        self.viewer_info.set_markup(markup);
    }

    /// The current-conditions text (e.g. "KBUF 46°F, Cloudy"), empty until it has loaded.
    pub fn weather_text(&self) -> String {
        let t = self.weather.text().to_string();
        if t.starts_with("Loading") { String::new() } else { t }
    }

    pub fn set_viewer_picture(&self, tex: Option<&gtk::gdk::Texture>) {
        self.viewer_pic.set_paintable(tex);
    }

    /// Show or clear the red alert banner.
    pub fn set_banner(&self, text: Option<&str>) {
        match text {
            Some(t) => {
                self.banner.set_text(t);
                self.banner.set_visible(true);
            }
            None => self.banner.set_visible(false),
        }
    }

    /// The current-conditions line (e.g. "KBUF 46°F, Cloudy").
    pub fn set_weather(&self, markup: &str) {
        self.weather.set_markup(markup);
    }

    /// The conditions label, for the information band under the map.
    pub fn weather_widget(&self) -> &gtk::Label {
        &self.weather
    }

    /// Show a radar image placed by the same projection as the pins, or hide it.
    pub fn set_radar(&self, texture: Option<&gtk::gdk::Texture>) {
        self.radar.set_paintable(texture);
        self.radar.set_visible(texture.is_some());
        self.relayout_radar();
    }

    fn relayout_radar(&self) {
        sync_free(&self.screen, self.zoom.get(), self.base.width(), self.base.height(), &self.radar, &self.fixed);
    }

    /// Keep the map screen's pin layout matched to the window and zoom (called on every resize and zoom
    /// change, and cheap when nothing changed).
    pub fn sync_geometry(&self) {
        sync_free(&self.screen, self.zoom.get(), self.base.width(), self.base.height(), &self.radar, &self.fixed);
        self.pins.queue_draw();
        self.base.queue_draw();
        self.air.queue_draw();
    }

    pub fn zoom(&self) -> f64 {
        self.zoom.get()
    }

    /// Set the view radius (miles) and re-lay the map out.
    pub fn set_zoom(&self, miles: f64) {
        self.zoom.set(miles);
        self.title.set_markup(&nv::cameras::icons::icon_text(nv::cameras::icons::EARTH, &format!("{miles:.0} MI VIEW")));
        self.sync_geometry();
    }

    pub fn screen(&self) -> &Rc<RefCell<MapScreen>> {
        &self.screen
    }

    pub fn status(&self) -> Rc<RefCell<nv::cameras::status::LayerStatus>> {
        self.status.clone()
    }
}


/// Fetch workers pause while the widget is not on screen: a hidden tab makes no requests.
fn visibility_flag(widget: &gtk::Widget) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let visible = std::sync::Arc::new(AtomicBool::new(true));
    let (flag, w) = (visible.clone(), widget.clone());
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
        flag.store(w.is_mapped(), Ordering::Relaxed);
        gtk::glib::ControlFlow::Continue
    });
    visible
}

/// A worker that waits for the widget to be visible, runs `job`, then sleeps `every`. `fails` counts failures in a row.
fn worker<T: Send + 'static>(visible: std::sync::Arc<std::sync::atomic::AtomicBool>, tx: std::sync::mpsc::Sender<T>, every: std::time::Duration, fails: Arc<std::sync::atomic::AtomicU32>, job: impl Fn() -> Option<T> + Send + 'static) {
    use std::sync::atomic::Ordering;
    std::thread::spawn(move || loop {
        if visible.load(Ordering::Relaxed) {
            match job() {
                Some(v) => {
                    fails.store(0, Ordering::Relaxed);
                    if tx.send(v).is_err() {
                        return;
                    }
                }
                // A job that returns nothing failed: counted so the status line can say so.
                None => {
                    fails.fetch_add(1, Ordering::Relaxed);
                }
            }
            std::thread::sleep(every);
        } else {
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    });
}

/// Start the live layers on a map view: radar (every 5 min), aircraft (every 5 s, gliding), border
/// waits and conditions (every 10 min). Everything fetches off the UI thread and pauses while the
/// map is not on screen (a hidden tab makes no requests). `on_change` redraws captions and pins.
pub fn start_live(view: &Rc<MapView>, screen: &Rc<RefCell<MapScreen>>, on_change: Rc<dyn Fn()>) {
    use nv::cameras::status::Layer;
    use std::io::Read;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    let visible = visibility_flag(view.widget().upcast_ref());
    let status = view.status();
    let now = || gtk::glib::monotonic_time() as f64 / 1_000_000.0;
    let counters: Vec<(Layer, Arc<AtomicU32>)> = [Layer::Radar, Layer::Aircraft, Layer::Weather].into_iter().map(|l| (l, Arc::new(AtomicU32::new(0)))).collect();
    let counter = |l: Layer| counters.iter().find(|(x, _)| *x == l).map(|(_, c)| c.clone()).unwrap();
    // Workers count their failures in a row; the status model reads those once a second.
    {
        let (status, counters) = (status.clone(), counters.clone());
        gtk::glib::timeout_add_local(Duration::from_secs(1), move || {
            for (l, c) in &counters {
                status.borrow_mut().set_fails(*l, c.load(Ordering::Relaxed));
            }
            gtk::glib::ControlFlow::Continue
        });
    }

    // Radar.
    let (rtx, rrx) = mpsc::channel::<Vec<u8>>();
    worker(visible.clone(), rtx, Duration::from_secs(300), counter(Layer::Radar), || {
        let url = nv::cameras::weather::radar_url(nv::cameras::weather::area_bbox(), 900);
        let resp = ureq::get(&url).set("User-Agent", nv::cameras::weather::USER_AGENT).timeout(Duration::from_secs(20)).call().ok()?;
        let mut buf = Vec::new();
        resp.into_reader().take(8_000_000).read_to_end(&mut buf).ok()?;
        Some(buf)
    });
    {
        let (view, status) = (view.clone(), status.clone());
        gtk::glib::timeout_add_local(Duration::from_millis(250), move || {
            while let Ok(bytes) = rrx.try_recv() {
                if let Ok(tex) = gtk::gdk::Texture::from_bytes(&gtk::glib::Bytes::from_owned(bytes)) {
                    view.set_radar(Some(&tex));
                    status.borrow_mut().ok(Layer::Radar, gtk::glib::monotonic_time() as f64 / 1_000_000.0, None);
                }
            }
            gtk::glib::ControlFlow::Continue
        });
    }

    // Border waits and Buffalo's conditions. A round with nothing at all counts as a failed round.
    type Data = (Vec<(String, String)>, Option<String>);
    let (dtx, drx) = mpsc::channel::<Data>();
    worker(visible.clone(), dtx, Duration::from_secs(600), counter(Layer::Weather), || {
        let waits: Vec<(String, String)> = nv::cameras::live::border_waits().into_iter().map(|(port, c)| (port, nv::cameras::border::label(&c.passenger))).collect();
        let stations = nv::cameras::live::stations_near(42.8864, -78.8784);
        let wx = nv::cameras::weather::nearest_station(&stations, nv::cameras::geo::BUFFALO).and_then(|(st, _)| nv::cameras::live::conditions(&st.id).map(|c| {
            let age = nv::cameras::weather::observed_ago(&c, chrono::Utc::now().timestamp());
            nv::cameras::infoband::weather_markup(&c, &st.id, age.as_deref())
        }));
        if waits.is_empty() && wx.is_none() { None } else { Some((waits, wx)) }
    });
    {
        let (screen, view, on_change, status) = (screen.clone(), view.clone(), on_change.clone(), status.clone());
        gtk::glib::timeout_add_local(Duration::from_millis(300), move || {
            while let Ok((waits, wx)) = drx.try_recv() {
                let t = gtk::glib::monotonic_time() as f64 / 1_000_000.0;
                if !waits.is_empty() {
                    status.borrow_mut().ok(Layer::Border, t, None);
                }
                for (port, label) in waits {
                    screen.borrow_mut().set_border_label(&port, &label);
                }
                if let Some(w) = wx {
                    view.set_weather(&w);
                    status.borrow_mut().ok(Layer::Weather, t, None);
                }
                on_change();
            }
            gtk::glib::ControlFlow::Continue
        });
    }

    // Aircraft, glided between polls.
    let (atx, arx) = mpsc::channel::<Vec<nv::cameras::aircraft::Aircraft>>();
    worker(visible, atx, Duration::from_secs_f64(nv::cameras::aircraft::POLL_SECS), counter(Layer::Aircraft), || nv::cameras::aircraft::fetch());
    {
        let (view, status) = (view.clone(), status.clone());
        let tracker = RefCell::new(nv::cameras::aircraft::Tracker::default());
        let t0 = std::time::Instant::now();
        gtk::glib::timeout_add_local(Duration::from_millis(500), move || {
            let t = t0.elapsed().as_secs_f64();
            while let Ok(list) = arx.try_recv() {
                tracker.borrow_mut().update(list, t);
                status.borrow_mut().ok(Layer::Aircraft, gtk::glib::monotonic_time() as f64 / 1_000_000.0, Some(format!("{}", tracker.borrow().len())));
            }
            view.set_planes(tracker.borrow().now(t));
            gtk::glib::ControlFlow::Continue
        });
    }
    let _ = now;
}

/// The Cameras tab (W921): the live map. Until camera sources are connected (W910/W911) it shows
/// no cameras and says so plainly (R-C3); border waits, radar, aircraft and weather are live.
pub struct CamerasTab {
    pub widget: gtk::Widget,
    started: std::cell::Cell<bool>,
    view: Rc<MapView>,
    screen: Rc<RefCell<MapScreen>>,
    caption: gtk::Label,
    chyron: Rc<ChyronBar>,
    notice: gtk::Label,
    keys_btn: gtk::Button,
    hints: gtk::Label,
    dash: RefCell<Option<nv::cameras::dashboard::Dashboard>>,
    legend: gtk::Label,
    /// Cookie of the screen-idle inhibit held while the Dashboard runs (0 = none).
    inhibit: std::cell::Cell<u32>,
    alerts: Rc<RefCell<Vec<nv::cameras::weather::Alert>>>,
    feeds: Vec<nv::cameras::model::AudioFeed>,
    panel: RefCell<Option<nv::cameras::scanner::ScannerPanel>>,
    /// The feed the user started (it keeps playing across cameras, Q20).
    playing: RefCell<Option<String>>,
    /// The camera being viewed (one at a time, R-C5) and the flag that stops its refresh worker.
    viewing: RefCell<Option<(String, std::sync::Arc<std::sync::atomic::AtomicBool>)>>,
    /// The Conditions panel (Red): lake, airports, rivers, earthquakes, sun and moon, and when they were read.
    conditions: Rc<RefCell<(nv::cameras::layers::Panel, Option<f64>)>>,
    conditions_open: std::cell::Cell<bool>,
    watch: RefCell<nv::cameras::dashboard::BannerWatch>,
}

pub fn build_tab() -> Rc<CamerasTab> {
    build_tab_with(Vec::new())
}

/// The tab with a given camera list (the real app passes the connected sources' cameras; the demo passes samples).
pub fn build_tab_with(cameras: Vec<nv::cameras::model::Camera>) -> Rc<CamerasTab> {
    use nv::cameras::border::CROSSINGS;
    use nv::cameras::geo::LatLon;
    let feeds = nv::cameras::feeds::catalogue();
    let mut extras: Vec<(Extra, LatLon)> = CROSSINGS.iter().filter_map(|(port, name, lat, lon)| LatLon::new(*lat, *lon).map(|ll| (Extra::Border { port: port.to_string(), name: name.to_string(), label: "—".into() }, ll))).collect();
    extras.extend(feeds.iter().filter_map(|f| f.pos().map(|ll| (Extra::Feed { id: f.id.clone(), name: f.name.clone(), service: f.service }, ll))));
    let screen = Rc::new(RefCell::new(MapScreen::new(cameras, 900.0).with_extras(extras)));
    let view = Rc::new(MapView::new(screen.clone()));
    let notice = gtk::Label::new(Some("Live now: radar, aircraft, weather, border waits. Traffic cameras need a 511NY key (button below)."));
    notice.add_css_class("lb-small");
    notice.add_css_class("lb-dim");
    notice.add_css_class("lb-tech");
    notice.set_wrap(true);
    notice.set_xalign(0.0);
    notice.set_margin_start(12);
    notice.set_margin_end(12);
    // The "no sources yet" note is only true while there are no cameras.
    let cameras_empty = screen.borrow().cameras().is_empty();
    // The "Live now" explainer was removed (user request): the screen shows what is live by itself.
    let _ = cameras_empty;
    notice.set_visible(false);
    let caption = gtk::Label::new(None);
    caption.add_css_class("lb-heading");
    caption.add_css_class("lb-tech");
    let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
    view.widget().set_vexpand(true);
    col.append(view.widget());
    // What the symbols mean, one dim line (colours match the map).
    let legend = gtk::Label::new(None);
    legend.set_use_markup(true);
    legend.set_markup(&nv::cameras::layers::legend_markup(!screen.borrow().cameras().is_empty()));
    legend.add_css_class("lb-small");
    legend.add_css_class("lb-dim");
    legend.add_css_class("lb-tech");
    legend.set_xalign(0.0);
    legend.set_margin_start(12);
    legend.set_margin_top(2);
    // The information band: conditions on the left, the alert state on the right; then the key; then the chyron.
    let alert_label = gtk::Label::new(None);
    alert_label.set_use_markup(true);
    alert_label.add_css_class("lb-tech");
    alert_label.set_halign(gtk::Align::End);
    alert_label.set_hexpand(true);
    alert_label.set_xalign(1.0);
    alert_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let band = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    band.set_margin_start(12);
    band.set_margin_end(12);
    band.set_margin_top(6);
    band.set_margin_bottom(2);
    band.append(view.weather_widget());
    band.append(&alert_label);
    col.append(&band);
    col.append(&legend);
    let chyron = ChyronBar::new();
    col.append(chyron.widget());
    col.append(&caption);
    col.append(&notice);
    let hints = gtk::Label::new(None);
    hints.add_css_class("lb-small");
    hints.add_css_class("lb-dim");
    hints.add_css_class("lb-tech");
    hints.set_xalign(0.0);
    hints.set_margin_start(12);
    col.append(&hints);
    let has_key = nv::cameras::config::default_path().map(|p| nv::cameras::config::CameraConfig::load(&p).has_511()).unwrap_or(false);
    let keys_btn = gtk::Button::with_label(if has_key { "Replace your 511NY key…" } else { "Add your 511NY key…" });
    keys_btn.set_halign(gtk::Align::Start);
    keys_btn.set_margin_start(12);
    keys_btn.set_margin_bottom(8);
    keys_btn.set_visible(cameras_empty);
    col.append(&keys_btn);
    // Keys: the same actions as Lean Back; the map takes focus when the tab opens.
    view.widget().set_focusable(true);
    let tab = Rc::new(CamerasTab { widget: col.upcast(), started: std::cell::Cell::new(false), view: view.clone(), screen, caption, chyron, notice, keys_btn: keys_btn.clone(), hints: hints.clone(), dash: RefCell::new(None), legend: legend.clone(), inhibit: std::cell::Cell::new(0), alerts: Rc::default(), feeds, panel: RefCell::new(None), playing: RefCell::new(None), viewing: RefCell::new(None), conditions: Rc::default(), conditions_open: std::cell::Cell::new(false), watch: RefCell::new(nv::cameras::dashboard::BannerWatch::new(nv::cameras::weather::Severity::Severe)) });
    // The alert half follows the alerts now in the ticker (each second; cheap).
    {
        let (chyron, label) = (tab.chyron.clone(), alert_label.clone());
        label.set_markup("<span alpha='60%'>Checking alerts…</span>");
        gtk::glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
            // Until anything has loaded, do not claim "No active alerts".
            if chyron.has_items() {
                label.set_markup(&nv::cameras::infoband::alert_markup(&nv::cameras::infoband::alert_summary(&chyron.alerts())));
            }
            gtk::glib::ControlFlow::Continue
        });
    }
    let keys = gtk::EventControllerKey::new();
    {
        let tab = Rc::downgrade(&tab);
        keys.connect_key_pressed(move |_, key, _, _| match tab.upgrade() {
            Some(t) => t.key(key),
            None => gtk::glib::Propagation::Proceed,
        });
    }
    view.widget().add_controller(keys);
    {
        let tab = Rc::downgrade(&tab);
        keys_btn.connect_clicked(move |_| {
            if let Some(t) = tab.upgrade() {
                t.key_dialog();
            }
        });
    }
    tab
}

fn refresh_caption(screen: &Rc<RefCell<MapScreen>>, caption: &gtk::Label) {
    let s = screen.borrow();
    let text = match (s.focused_camera(), s.focused_extra()) {
        (Some(c), _) => format!("{}  ·  {}", c.name, nv::cameras::map_screen::miles_label(c.pos().unwrap())),
        (None, Some(e)) => match &e.extra {
            Extra::Home { label } => format!("Home  ·  {label}"),
            Extra::Border { name, label, .. } => if label == "—" { format!("{name} border crossing  ·  no wait time reported") } else { format!("{name} border crossing  ·  wait {label}") },
            Extra::Feed { name, service, .. } => format!("{name}  ·  {} scanner feed", match service { nv::cameras::model::Service::Police => "police", nv::cameras::model::Service::Fire => "fire", nv::cameras::model::Service::Combined => "police and fire" }),
        },
        _ => String::new(),
    };
    caption.set_text(&text);
}

impl CamerasTab {
    fn now() -> f64 {
        gtk::glib::monotonic_time() as f64 / 1_000_000.0
    }

    /// One key press: any key leaves the Dashboard first (and is not also acted on); otherwise it is
    /// mapped to an action for the map, and the map's effects are handled.
    fn key(self: &Rc<Self>, key: gtk::gdk::Key) -> gtk::glib::Propagation {
        if self.dash.borrow_mut().as_mut().is_some_and(|d| d.is_active() && d.key()) {
            self.leave_dashboard();
            return gtk::glib::Propagation::Stop;
        }
        // Zoom: + / = closer, - farther, Z cycles (10, 25, 50 miles). The first ring is the default view.
        {
            use gtk::gdk::Key as K;
            let z = self.view.zoom();
            let next = match key {
                K::plus | K::equal | K::KP_Add => Some(nv::cameras::mapdata::zoom_step(z, true)),
                K::minus | K::KP_Subtract | K::underscore => Some(nv::cameras::mapdata::zoom_step(z, false)),
                K::h | K::H => {
                    let found = self.screen.borrow_mut().focus_home();
                    self.caption.set_text(if found { "Home" } else { "No Home pin on screen" });
                    self.view.update();
                    return gtk::glib::Propagation::Stop;
                }
                K::z | K::Z => Some(if z >= 50.0 { 10.0 } else { nv::cameras::mapdata::zoom_step(z, false) }),
                _ => None,
            };
            if let Some(n) = next {
                if (n - z).abs() > 1e-9 {
                    self.view.set_zoom(n);
                    if let Some(path) = nv::cameras::config::default_path() {
                        let mut c = nv::cameras::config::CameraConfig::load(&path);
                        c.zoom = Some(n);
                        let _ = c.save(&path);
                    }
                    self.caption.set_text(&format!("View: {n:.0} miles"));
                }
                return gtk::glib::Propagation::Stop;
            }
        }
        let Some(a) = leanback::view::key_to_action(key, false, true) else { return gtk::glib::Propagation::Proceed };
        // Back or Red closes the Conditions panel first.
        if self.conditions_open.get() && matches!(a, leanback::Action::Back | leanback::Action::Red) {
            self.conditions_open.set(false);
            self.render_overlay();
            return gtk::glib::Propagation::Stop;
        }
        // Back closes the camera viewer first.
        if matches!(a, leanback::Action::Back) && self.viewing.borrow().is_some() {
            self.stop_viewing();
            return gtk::glib::Propagation::Stop;
        }
        // The Scanner panel takes the keys while it is open; Back and Green close it.
        if self.panel.borrow().is_some() {
            self.panel_key(a);
            return gtk::glib::Propagation::Stop;
        }
        self.chyron.pause_for_input();
        // I (Info) opens the story whose logo is showing in the chyron (Q4: OK/Info opens it in the browser).
        if matches!(a, leanback::Action::Info) {
            let msg = if self.chyron.open_current() { "Opening the story in your browser…" } else { "This item has no story to open." };
            self.caption.set_text(msg);
            return gtk::glib::Propagation::Stop;
        }
        let effects = self.screen.borrow_mut().handle(a, 0);
        for e in effects {
            if let leanback::screen::Effect::Custom(c) = e {
                match c.as_str() {
                    "dashboard" => self.enter_dashboard(),
                    "home" => {
                        let found = self.screen.borrow_mut().focus_home();
                        self.caption.set_text(if found { "Home" } else { "No Home pin on screen" });
                        self.view.update();
                    }
                    "chyron" => {
                        // Q12: on by default; the choice is saved in the private config.
                        let show = !self.chyron.widget().is_visible();
                        self.chyron.widget().set_visible(show);
                        if let Some(path) = nv::cameras::config::default_path() {
                            let mut c = nv::cameras::config::CameraConfig::load(&path);
                            c.chyron_off = !show;
                            let _ = c.save(&path);
                        }
                        self.caption.set_text(if show { "Chyron on" } else { "Chyron off" });
                    }
                    "zoom" => {
                        let z = self.view.zoom();
                        let n = if z >= 50.0 { 10.0 } else { nv::cameras::mapdata::zoom_step(z, false) };
                        self.view.set_zoom(n);
                        self.caption.set_text(&format!("View: {n:.0} miles"));
                    }
                    c if c.starts_with("camera:") => self.view_camera(&c["camera:".len()..]),
                    "scanner" => self.open_panel(),
                    "weather" => {
                        self.conditions_open.set(!self.conditions_open.get());
                    }
                    _ => {}
                }
            }
        }
        if self.dash.borrow().is_none() {
            refresh_caption(&self.screen, &self.caption);
        }
        self.render_overlay();
        self.view.update();
        gtk::glib::Propagation::Stop
    }

    /// Dashboard mode (W917): full-screen, hands-off. Hides the captions, goes full-screen, raises a red
    /// banner for serious new alerts. Any key leaves.
    pub(crate) fn enter_dashboard(self: &Rc<Self>) {
        if self.dash.borrow().as_ref().is_some_and(|d| d.is_active()) {
            return;
        }
        let cameras = self.screen.borrow().cameras().len();
        *self.dash.borrow_mut() = Some(nv::cameras::dashboard::Dashboard::new(cameras, Self::now()));
        self.notice.set_visible(false);
        self.caption.set_text("Dashboard — press any key to leave");
        self.update_hints();
        // Hands-off screen: no legend or hints, no pointer, and the screen is kept awake.
        self.legend.set_visible(false);
        self.hints.set_visible(false);
        if self.inhibit.get() == 0 {
            if let (Some(app), Some(win)) = (gtk::gio::Application::default().and_then(|a| a.downcast::<gtk::Application>().ok()), self.widget.root().and_then(|r| r.downcast::<gtk::Window>().ok())) {
                self.inhibit.set(app.inhibit(Some(&win), gtk::ApplicationInhibitFlags::IDLE, Some("Cameras dashboard")));
            }
        }
        self.widget.set_cursor_from_name(Some("none"));
        if let Some(win) = self.widget.root().and_then(|r| r.downcast::<gtk::Window>().ok()) {
            win.fullscreen();
        }
        let this = Rc::downgrade(self);
        gtk::glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
            let Some(t) = this.upgrade() else { return gtk::glib::ControlFlow::Break };
            let now = Self::now();
            let mut guard = t.dash.borrow_mut();
            let Some(d) = guard.as_mut() else { return gtk::glib::ControlFlow::Break };
            if !d.is_active() {
                return gtk::glib::ControlFlow::Break;
            }
            let alerts = t.alerts.borrow().clone();
            let _ = d.tick(now, &alerts);
            t.view.set_banner(d.banner(now));
            // Clock and date in the caption; the whole screen dims at night (22:00-06:00).
            let local = chrono::Local::now();
            t.caption.set_text(&format!("{}  ·  {}  ·  any key leaves", local.format("%-I:%M %p"), local.format("%A, %B %-d")));
            t.widget.set_opacity(night_opacity(chrono::Timelike::hour(&local)));
            gtk::glib::ControlFlow::Continue
        });
    }

    /// The 511NY key dialog (W919): a private entry, saved owner-only; the key is never shown back in full.
    pub(crate) fn key_dialog(self: &Rc<Self>) {
        use adw::prelude::*;
        use nv::cameras::config::{default_path, mask, CameraConfig};
        let Some(path) = default_path() else {
            self.caption.set_text("No config folder was found, so the key cannot be saved.");
            return;
        };
        let current = CameraConfig::load(&path);
        let body = match current.key_511() {
            Some(k) => format!("A key is saved ({}). Paste a new one to replace it, or remove it. The key stays on this computer and is sent only to 511NY.", mask(k)),
            None => "511NY gives traffic cameras to people with a free developer key. Paste it here. It stays on this computer (readable only by you) and is sent only to 511NY.".to_string(),
        };
        let d = adw::AlertDialog::new(Some("511NY developer key"), Some(&body));
        let entry = gtk::PasswordEntry::new();
        entry.set_show_peek_icon(true);
        entry.set_activates_default(true);
        d.set_extra_child(Some(&entry));
        d.add_responses(&[("cancel", "Cancel"), ("remove", "Remove key"), ("save", "Save")]);
        d.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        d.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        d.set_response_enabled("remove", current.has_511());
        d.set_default_response(Some("save"));
        d.set_close_response("cancel");
        let this = self.clone();
        d.connect_response(None, move |_, id| {
            let mut cfg = CameraConfig::load(&path);
            let msg = match id {
                "save" => {
                    let k = entry.text().trim().to_string();
                    if k.is_empty() {
                        "Nothing was entered, so nothing was saved.".to_string()
                    } else {
                        cfg.ny511_key = Some(k);
                        match cfg.save(&path) {
                            Ok(()) => "511NY key saved. Traffic cameras will appear once the 511NY connection is added.".to_string(),
                            Err(e) => format!("The key could not be saved: {e}"),
                        }
                    }
                }
                "remove" => {
                    cfg.ny511_key = None;
                    match cfg.save(&path) {
                        Ok(()) => "511NY key removed.".to_string(),
                        Err(e) => format!("The key could not be removed: {e}"),
                    }
                }
                _ => return,
            };
            this.caption.set_text(&msg);
            this.view.widget().grab_focus();
            this.keys_btn.set_label(if matches!(id, "save") && cfg.has_511() { "Replace your 511NY key…" } else { "Add your 511NY key…" });
        });
        let win = self.widget.root().and_then(|r| r.downcast::<gtk::Window>().ok());
        d.present(win.as_ref());
    }

    /// The Menu list and the distance list share the overlay with the Scanner panel (only one is up at a time).
    /// Put a Home pin on the map (or clear it) and choose a view that holds it (the first ring unless it is farther out).
    pub fn set_home(&self, home: Option<(String, nv::cameras::geo::LatLon)>) {
        let dist = home.as_ref().map(|(_, ll)| nv::cameras::geo::miles_from_buffalo(*ll));
        self.screen.borrow_mut().set_home(home);
        // Never closer than the user's own choice, never so close that Home falls off the screen.
        self.view.set_zoom(nv::cameras::mapdata::zoom_for(dist).max(self.view.zoom()));
        self.view.update();
    }

    /// Demo helpers for screenshots.
    pub(crate) fn demo_conditions(&self) {
        self.conditions_open.set(true);
        self.render_overlay();
    }

    /// Push a made-up severe alert through the real banner watch (so the demo shows the real path and timing).
    pub(crate) fn demo_banner(&self, text: &str) {
        let now = gtk::glib::monotonic_time() as f64 / 1_000_000.0;
        let shown = self.watch.borrow_mut().tick(now, &[(nv::cameras::weather::Severity::Extreme, text.to_string())]).map(String::from);
        self.view.set_banner(shown.as_deref());
    }

    pub(crate) fn render_overlay(&self) {
        if self.panel.borrow().is_some() {
            self.render_panel();
            return;
        }
        let esc = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        if self.conditions_open.get() {
            let now = chrono::Utc::now().timestamp();
            let mono = gtk::glib::monotonic_time() as f64 / 1_000_000.0;
            let (panel, at) = &*self.conditions.borrow();
            self.view.set_panel(Some(&nv::cameras::layers::conditions_markup(panel, &nv::cameras::layers::sun_line(now), at.map(|t| mono - t))));
            let _ = (panel, at);
            self.update_hints();
            return;
        }
        let s = self.screen.borrow();
        if let Some(cur) = s.options_open() {
            let mut m = String::from("<b>MENU</b>  <small>Up/Down choose · Enter · Esc closes</small>\n");
            for (i, (label, _)) in nv::cameras::map_screen::MapScreen::OPTIONS.iter().enumerate() {
                let key = ["F1", "F2", "F3", "F4"][i];
                let line = format!("{}{}  <small>({key})</small>", if i == cur { "▶ " } else { "   " }, label);
                m.push_str(&if i == cur { format!("<b>{line}</b>\n") } else { format!("{line}\n") });
            }
            self.view.set_panel(Some(&m));
        } else if s.bands_open() {
            let mut m = String::from("<b>CAMERAS BY DISTANCE</b>  <small>Esc closes</small>\n");
            let list = s.band_list();
            if list.is_empty() {
                m.push_str("\n<i>No cameras yet. Border crossings and scanner feeds are on the map.</i>");
            }
            for (band, names) in list {
                m.push_str(&format!("\n<b>{band}</b>  <small>({})</small>\n", names.len()));
                for n in names.iter().take(8) {
                    m.push_str(&format!("   {}\n", esc(n)));
                }
            }
            self.view.set_panel(Some(&m));
        } else {
            self.view.set_panel(None);
        }
        drop(s);
        self.update_hints();
    }

    /// The hint line follows what is open, so the keys shown are the keys that work.
    fn update_hints(&self) {
        let s = self.screen.borrow();
        let text = if self.dash.borrow().as_ref().is_some_and(|d| d.is_active()) {
            "Dashboard  ·  any key leaves"
        } else if self.viewing.borrow().is_some() {
            "Page Up/Down other camera  ·  Esc closes the picture"
        } else if self.panel.borrow().is_some() {
            "Up/Down choose  ·  1-9 pick  ·  Enter opens Broadcastify  ·  Esc closes"
        } else if self.conditions_open.get() {
            "Conditions  ·  Esc or F1 closes"
        } else if s.options_open().is_some() || s.bands_open() {
            "Up/Down choose  ·  Enter  ·  Esc closes"
        } else {
            "Arrows move  ·  Enter opens  ·  +/- zoom  ·  M menu for more"
        };
        self.hints.set_text(text);
    }

    /// Green: the police and fire feeds that cover the focused spot (a camera or a pin), nearest first.
    pub(crate) fn open_panel(&self) {
        let Some(at) = self.screen.borrow().focused_point() else {
            self.caption.set_text("Move to a pin first: scanner feeds follow its area.");
            return;
        };
        let panel = nv::cameras::scanner::ScannerPanel::for_point(&self.feeds, at, nv::cameras::scanner::Access { broadcastify_account: nv::cameras::config::default_path().is_some_and(|p| nv::cameras::config::CameraConfig::load(&p).has_broadcastify()) }, self.playing.borrow().clone());
        *self.panel.borrow_mut() = Some(panel);
        self.render_panel();
    }

    fn render_panel(&self) {
        let guard = self.panel.borrow();
        let Some(p) = guard.as_ref() else {
            self.view.set_panel(None);
            return;
        };
        let place = self.screen.borrow().focused_name().unwrap_or_else(|| "here".into());
        self.view.set_panel(Some(&nv::cameras::scanner::panel_markup(p, &place)));
        drop(guard);
        self.update_hints();
    }

    fn panel_key(self: &Rc<Self>, a: leanback::Action) {
        use leanback::screen::{Effect, Screen};
        if matches!(a, leanback::Action::Back | leanback::Action::Green) {
            *self.panel.borrow_mut() = None;
            self.render_overlay();
            return;
        }
        let effects = self.panel.borrow_mut().as_mut().map(|p| p.handle(a, 0)).unwrap_or_default();
        for e in effects {
            match e {
                Effect::Custom(c) => {
                    if let Some(url) = c.strip_prefix("scanner:open:") {
                        // Only Broadcastify's own listen pages are ever opened.
                        let ok = url.strip_prefix("https://www.broadcastify.com/listen/feed/").is_some_and(|id| !id.is_empty() && id.chars().all(|ch| ch.is_ascii_digit()));
                        // Say what happened: opening is a side effect the user should see.
                        let msg = if ok && gtk::gio::AppInfo::launch_default_for_uri(url, None::<&gtk::gio::AppLaunchContext>).is_ok() {
                            "Opening Broadcastify's player in your browser…"
                        } else {
                            "Could not open your browser. The feed page address was not opened."
                        };
                        self.caption.set_text(msg);
                    } else if c == "scanner:stop" {
                        *self.playing.borrow_mut() = None;
                    }
                }
                Effect::Toast(t) => self.caption.set_text(&t),
                _ => {}
            }
        }
        self.render_panel();
    }

    fn stop_viewing(&self) {
        if let Some((_, stop)) = self.viewing.borrow_mut().take() {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.view.set_viewer(false, "");
        self.view.set_viewer_picture(None);
        self.update_hints();
    }

    /// Open a camera (one at a time): a still refreshes at its own interval and never faster than the
    /// source's minimum; failures are reported in plain words after three in a row.
    pub(crate) fn view_camera(self: &Rc<Self>, id: &str) {
        use nv::cameras::model::Media;
        use nv::cameras::still::{self, Fetched};
        use nv::cameras::viewer_text;
        use std::sync::atomic::{AtomicBool, Ordering};
        let Some(cam) = self.screen.borrow().cameras().iter().find(|c| c.id == id).cloned() else { return };
        self.stop_viewing();
        let stop = Arc::new(AtomicBool::new(false));
        *self.viewing.borrow_mut() = Some((cam.id.clone(), stop.clone()));
        let miles = cam.miles().unwrap_or(0.0);
        let (url, every) = match &cam.media {
            Media::Still { url, every_secs } => (url.clone(), (*every_secs).max(2)),
            Media::Stream(_) => {
                self.view.set_viewer(true, &format!("{}\nLive video cameras are not connected yet.", viewer_text::headline(&cam, miles)));
                self.update_hints();
                return;
            }
        };
        let feeds = self.feeds.clone();
        // Seconds (monotonic) when the last picture arrived, and the last error worth showing.
        let last_pic: Rc<std::cell::Cell<Option<f64>>> = Rc::default();
        let last_err: Rc<RefCell<Option<String>>> = Rc::default();
        let text = {
            let (cam, feeds, view, last_pic, last_err) = (cam.clone(), feeds.clone(), self.view.clone(), last_pic.clone(), last_err.clone());
            move || {
                let now = gtk::glib::monotonic_time() as f64 / 1_000_000.0;
                let age = last_pic.get().map(|t| now - t);
                let mut t = viewer_text::info(&cam, miles, age, true, &feeds, Some(&view.weather_text()));
                if let Some(e) = last_err.borrow().as_ref() {
                    t.push_str(&format!("\n<span foreground='#f2a33c'>Not responding: {}. Still trying.</span>", e.replace('&', "&amp;").replace('<', "&lt;")));
                }
                t
            }
        };
        self.view.set_viewer(true, &text());
        self.update_hints();
        enum Msg {
            Picture(Vec<u8>),
            Failed(String),
        }
        let (tx, rx) = std::sync::mpsc::channel::<Msg>();
        std::thread::spawn(move || {
            let (mut etag, mut fails) = (None::<String>, 0u32);
            while !stop.load(Ordering::Relaxed) {
                match still::fetch(&url, etag.as_deref()) {
                    Ok(Fetched::Image { bytes, etag: e }) => {
                        etag = e;
                        fails = 0;
                        if tx.send(Msg::Picture(bytes)).is_err() {
                            return;
                        }
                    }
                    Ok(Fetched::Unchanged) => fails = 0,
                    Err(e) => {
                        fails += 1;
                        if fails >= 3 && tx.send(Msg::Failed(e.to_string())).is_err() {
                            return;
                        }
                    }
                }
                for _ in 0..(every * 4) {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            }
        });
        let this = Rc::downgrade(self);
        let id = cam.id.clone();
        let mut tick = 0u32;
        gtk::glib::timeout_add_local(std::time::Duration::from_millis(300), move || {
            let Some(t) = this.upgrade() else { return gtk::glib::ControlFlow::Break };
            if t.viewing.borrow().as_ref().map(|(v, _)| v != &id).unwrap_or(true) {
                return gtk::glib::ControlFlow::Break;
            }
            let mut changed = false;
            while let Ok(m) = rx.try_recv() {
                match m {
                    Msg::Picture(b) => match gtk::gdk::Texture::from_bytes(&gtk::glib::Bytes::from_owned(b)) {
                        Ok(tex) => {
                            t.view.set_viewer_picture(Some(&tex));
                            last_pic.set(Some(gtk::glib::monotonic_time() as f64 / 1_000_000.0));
                            *last_err.borrow_mut() = None;
                        }
                        // A picture that arrives but cannot be decoded must say so, not sit on "Loading…".
                        Err(e) => *last_err.borrow_mut() = Some(format!("the picture could not be shown ({e})")),
                    },
                    // The last good picture stays on screen, with the warning under it.
                    Msg::Failed(e) => *last_err.borrow_mut() = Some(e),
                }
                changed = true;
            }
            // Refresh the words about once a second so "updated 12 s ago" keeps counting and an old picture is flagged.
            tick += 1;
            if changed || tick % 3 == 0 {
                t.view.set_viewer(true, &text());
            }
            gtk::glib::ControlFlow::Continue
        });
    }

    fn leave_dashboard(&self) {
        *self.dash.borrow_mut() = None;
        self.view.set_banner(None);
        self.widget.set_cursor(None);
        self.widget.set_opacity(1.0);
        self.legend.set_visible(true);
        self.hints.set_visible(true);
        let cookie = self.inhibit.replace(0);
        if cookie != 0 {
            if let Some(app) = gtk::gio::Application::default().and_then(|a| a.downcast::<gtk::Application>().ok()) {
                app.uninhibit(cookie);
            }
        }
        self.caption.set_visible(true);
        self.notice.set_visible(false);
        if let Some(win) = self.widget.root().and_then(|r| r.downcast::<gtk::Window>().ok()) {
            win.unfullscreen();
        }
        refresh_caption(&self.screen, &self.caption);
        self.update_hints();
    }

    pub fn screen(&self) -> Rc<RefCell<MapScreen>> {
        self.screen.clone()
    }

    pub fn map_view(&self) -> Rc<MapView> {
        self.view.clone()
    }

    /// "Peace Bridge: 12 min wait" for a border pin by CBP port number.
    pub fn border_text(&self, port: &str) -> Option<String> {
        self.screen.borrow().extras().iter().find_map(|e| match &e.extra {
            Extra::Border { port: p, name, label } if p == port => Some(if label == "—" { format!("{name}: no wait time reported") } else { format!("{name}: {label} wait") }),
            _ => None,
        })
    }
    /// Called when the tab is first shown: starts the live layers (nothing is fetched before that).
    pub fn ensure_loaded(self: &Rc<Self>) {
        if self.started.replace(true) {
            return;
        }
        let (screen, caption, view) = (self.screen.clone(), self.caption.clone(), self.view.clone());
        start_live(&self.view, &self.screen, Rc::new(move || {
            refresh_caption(&screen, &caption);
            view.update();
        }));
        self.update_hints();
        self.view.sync_geometry();
        // The Home pin, from the private config (looked up once through the Census geocoder, with consent).
        let cfg = nv::cameras::config::default_path().map(|p| nv::cameras::config::CameraConfig::load(&p));
        if cfg.as_ref().is_some_and(|c| c.chyron_off) {
            self.chyron.widget().set_visible(false);
        }
        if let Some(z) = cfg.as_ref().and_then(|c| c.zoom).filter(|z| nv::cameras::mapdata::ZOOM_LEVELS.contains(z)) {
            self.view.set_zoom(z);
        }
        if let Some(h) = cfg.and_then(|c| c.home) {
            if let Some(ll) = nv::cameras::geo::LatLon::new(h.lat, h.lon) {
                self.set_home(Some((h.label, ll)));
            }
        }
        // Lake, airport, river, earthquake readings every 10 minutes (the sun and moon are computed on the spot).
        {
            let (tx, rx) = std::sync::mpsc::channel::<nv::cameras::layers::Panel>();
            let fails: Arc<std::sync::atomic::AtomicU32> = Arc::default();
            worker(visibility_flag(self.widget.upcast_ref()), tx, std::time::Duration::from_secs(600), fails.clone(), || {
                let p = nv::cameras::layers::fetch_all(chrono::Utc::now().timestamp());
                if p.lines.is_empty() { None } else { Some(p) }
            });
            let (store, status) = (self.conditions.clone(), self.view.status());
            gtk::glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
                use nv::cameras::status::Layer;
                let t = gtk::glib::monotonic_time() as f64 / 1_000_000.0;
                status.borrow_mut().set_fails(Layer::Conditions, fails.load(std::sync::atomic::Ordering::Relaxed));
                while let Ok(p) = rx.try_recv() {
                    status.borrow_mut().ok(Layer::Conditions, t, None);
                    *store.borrow_mut() = (p, Some(t));
                }
                gtk::glib::ControlFlow::Continue
            });
        }
        self.chyron.start(self.view.status());
        // The map's red banner for new severe and extreme alerts (NWS, marine and IPAWS, incl. Amber Alerts):
        // 30 seconds, then the chyron's tag carries on. In Dashboard mode the Dashboard's own banner takes over.
        {
            let this = Rc::downgrade(self);
            gtk::glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
                let Some(t) = this.upgrade() else { return gtk::glib::ControlFlow::Break };
                if t.dash.borrow().as_ref().is_some_and(|d| d.is_active()) {
                    return gtk::glib::ControlFlow::Continue;
                }
                let now = gtk::glib::monotonic_time() as f64 / 1_000_000.0;
                let alerts = t.chyron.alerts();
                let mut w = t.watch.borrow_mut();
                let banner = w.tick(now, &alerts).map(String::from);
                t.view.set_banner(banner.as_deref());
                gtk::glib::ControlFlow::Continue
            });
        }
        // Alerts for the Dashboard's banner (the chyron has its own copy for the ticker).
        let (tx, rx) = std::sync::mpsc::channel::<Vec<nv::cameras::weather::Alert>>();
        worker(visibility_flag(self.widget.upcast_ref()), tx, std::time::Duration::from_secs(120), Arc::default(), || Some(nv::cameras::live::alerts()));
        let alerts = self.alerts.clone();
        gtk::glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
            while let Ok(a) = rx.try_recv() {
                *alerts.borrow_mut() = a;
            }
            gtk::glib::ControlFlow::Continue
        });
        self.view.widget().grab_focus();
    }
}

// ------------------------------------------------------------------ chyron ---

/// The news chyron (W933): alerts in red then headlines, scrolling along the bottom of the map.
pub struct ChyronBar {
    area: gtk::DrawingArea,
    ticker: Rc<RefCell<nv::cameras::chyron::Ticker>>,
    /// Each key press pauses the ticker; only the newest pause's timer may resume it.
    pause_gen: std::cell::Cell<u64>,
    /// Source name -> its decoded logo (from the publisher's own feed), as a cairo surface.
    logos: Rc<RefCell<std::collections::HashMap<String, cairo::ImageSurface>>>,
}

const CHYRON_FONT_PX: f64 = 18.0;
/// IBM Plex Mono's advance is 0.6 em, so layout needs no font measuring.
const CHYRON_CHAR_PX: f64 = CHYRON_FONT_PX * 0.6;
/// The left-hand bug that shows the logo of the source now on screen.
const BUG_W: f64 = 150.0;

impl ChyronBar {
    pub fn new() -> Rc<Self> {
        use nv::cameras::chyron::Ticker;
        let ticker = Rc::new(RefCell::new(Ticker::new(70.0, CHYRON_CHAR_PX)));
        let logos: Rc<RefCell<std::collections::HashMap<String, cairo::ImageSurface>>> = Rc::default();
        let area = gtk::DrawingArea::new();
        area.set_content_height(40);
        area.set_hexpand(true);
        area.add_css_class("lb-tech");
        {
            let (ticker, logos) = (ticker.clone(), logos.clone());
            area.set_draw_func(move |_, cr, w, h| {
                cr.set_source_rgba(0.03, 0.04, 0.05, 0.94);
                let _ = cr.paint();
                cr.select_font_face("IBM Plex Mono", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
                cr.set_font_size(CHYRON_FONT_PX);
                let baseline = h as f64 / 2.0 + CHYRON_FONT_PX * 0.35;
                let lane = (w as f64 - BUG_W).max(0.0);
                if ticker.borrow().items().is_empty() {
                    cr.set_source_rgba(0.9, 0.93, 0.96, 0.55);
                    cr.move_to(16.0, baseline);
                    let _ = cr.show_text("Loading news and alerts…");
                    return;
                }
                // The headlines scroll in a lane to the right of the bug, clipped so they slide out beneath it.
                cr.save().ok();
                cr.rectangle(BUG_W, 0.0, lane, h as f64);
                cr.clip();
                cr.translate(BUG_W, 0.0);
                for p in ticker.borrow().layout(lane) {
                    let width = p.text.chars().count() as f64 * CHYRON_CHAR_PX;
                    // A small dim diamond in the middle of the gap before each item.
                    {
                        let gap = CHYRON_CHAR_PX * nv::cameras::chyron::SEPARATOR.chars().count() as f64;
                        let (dx, dy, r) = (p.x - gap / 2.0, h as f64 / 2.0, 4.0);
                        cr.new_path();
                        cr.move_to(dx, dy - r);
                        cr.line_to(dx + r, dy);
                        cr.line_to(dx, dy + r);
                        cr.line_to(dx - r, dy);
                        cr.close_path();
                        cr.set_source_rgba(0.55, 0.62, 0.72, 0.7);
                        let _ = cr.fill();
                    }
                    if p.alert.is_some() {
                        // An alert is a red tag with white text; the worse the alert, the redder.
                        let sev = match p.alert { Some(nv::cameras::weather::Severity::Extreme) => (0.80, 0.05, 0.10), Some(nv::cameras::weather::Severity::Severe) => (0.85, 0.15, 0.15), _ => (0.80, 0.45, 0.10) };
                        cr.set_source_rgb(sev.0, sev.1, sev.2);
                        cr.rectangle(p.x - 8.0, 5.0, width + 16.0, h as f64 - 10.0);
                        let _ = cr.fill();
                        cr.set_source_rgb(1.0, 1.0, 1.0);
                    } else if ticker.borrow().is_calm() {
                        // Nothing urgent: headlines are dimmer.
                        cr.set_source_rgba(0.90, 0.93, 0.96, 0.68);
                    } else {
                        cr.set_source_rgb(0.90, 0.93, 0.96);
                    }
                    cr.move_to(p.x, baseline);
                    let _ = cr.show_text(&p.text);
                }
                cr.restore().ok();
                // The bug: the logo of the source whose headline is at the left, or a text badge when it has none.
                let current = ticker.borrow().current(lane);
                if let Some(cur) = current {
                    cr.set_source_rgba(0.03, 0.04, 0.05, 1.0);
                    cr.rectangle(0.0, 0.0, BUG_W, h as f64);
                    let _ = cr.fill();
                    let logos = logos.borrow();
                    if let Some(surf) = logos.get(&cur.source) {
                        let (lw, lh) = nv::cameras::logo::fit_logo(surf.width() as u32, surf.height() as u32, h as f64 - 10.0, BUG_W - 16.0);
                        let (x, y) = (8.0 + (BUG_W - 16.0 - lw) / 2.0, (h as f64 - lh) / 2.0);
                        cr.save().ok();
                        cr.translate(x, y);
                        cr.scale(lw / surf.width() as f64, lh / surf.height() as f64);
                        let _ = cr.set_source_surface(surf, 0.0, 0.0);
                        let _ = cr.paint();
                        cr.restore().ok();
                    } else {
                        let text = nv::cameras::logo::badge_text(&cur.source);
                        let (r, g, b) = nv::cameras::logo::badge_rgb(&cur.source);
                        cr.set_source_rgb(r, g, b);
                        cr.rectangle(6.0, 5.0, BUG_W - 12.0, h as f64 - 10.0);
                        let _ = cr.fill();
                        cr.set_source_rgb(1.0, 1.0, 1.0);
                        cr.set_font_size(14.0);
                        let ext = cr.text_extents(&text).unwrap_or(cairo::TextExtents::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0));
                        cr.move_to(6.0 + (BUG_W - 12.0 - ext.width()) / 2.0 - ext.x_bearing(), h as f64 / 2.0 + 5.0);
                        let _ = cr.show_text(&text);
                    }
                    // A thin edge where the text slides out.
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.18);
                    cr.rectangle(BUG_W - 1.0, 6.0, 1.0, h as f64 - 12.0);
                    let _ = cr.fill();
                }
            });
        }
        // Scroll smoothly with the frame clock; the widget only ticks while it is on screen.
        {
            let (ticker, area2) = (ticker.clone(), area.clone());
            let last = std::cell::Cell::new(None::<i64>);
            area.add_tick_callback(move |_, clock| {
                let now = clock.frame_time();
                if let Some(prev) = last.replace(Some(now)) {
                    ticker.borrow_mut().advance((now - prev) as f64 / 1_000_000.0);
                    area2.queue_draw();
                }
                gtk::glib::ControlFlow::Continue
            });
        }
        Rc::new(Self { area, ticker, pause_gen: std::cell::Cell::new(0), logos })
    }

    /// The story at the left of the bar (the one whose logo is showing): its address, if it has one and
    /// it is a web address. Alerts without one point at the NWS Buffalo page.
    pub fn current_story_url(&self) -> Option<String> {
        let lane = (self.area.width() as f64 - BUG_W).max(0.0);
        let cur = self.ticker.borrow().current(lane)?;
        nv::cameras::chyron::story_url(&cur)
    }

    /// Open the current story in the browser (only http(s) addresses are ever opened).
    pub fn open_current(&self) -> bool {
        match self.current_story_url() {
            Some(u) => gtk::gio::AppInfo::launch_default_for_uri(&u, None::<&gtk::gio::AppLaunchContext>).is_ok(),
            None => false,
        }
    }

    /// Register a source's logo from decoded RGBA pixels (already scaled down).
    pub fn set_logo(&self, source: &str, d: &leanback::art_view::Decoded) {
        let data = nv::cameras::logo::rgba_to_cairo_argb32(&d.rgba);
        if let Ok(surf) = cairo::ImageSurface::create_for_data(data, cairo::Format::ARgb32, d.width as i32, d.height as i32, d.width as i32 * 4) {
            self.logos.borrow_mut().insert(source.to_string(), surf);
        }
    }

    pub fn widget(&self) -> &gtk::DrawingArea {
        &self.area
    }

    /// Hold the ticker still while someone is moving around the map (Q3: it pauses, then resumes at its
    /// calm pace after 4 s without input).
    pub fn pause_for_input(self: &Rc<Self>) {
        let gen = self.pause_gen.get() + 1;
        self.pause_gen.set(gen);
        self.ticker.borrow_mut().set_paused(true);
        let this = Rc::downgrade(self);
        gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(4), move || {
            if let Some(t) = this.upgrade() {
                if t.pause_gen.get() == gen {
                    t.ticker.borrow_mut().set_paused(false);
                }
            }
        });
    }

    /// The alerts now in the ticker as (severity, text), for the map's banner.
    pub fn alerts(&self) -> Vec<(nv::cameras::weather::Severity, String)> {
        self.ticker.borrow().items().iter().filter_map(|i| if let nv::cameras::chyron::Kind::Alert(s) = i.kind { Some((s, i.line())) } else { None }).collect()
    }

    /// Whether the first round of news or alerts has arrived.
    pub fn has_items(&self) -> bool {
        !self.ticker.borrow().items().is_empty()
    }

    pub fn set_items(&self, items: Vec<nv::cameras::chyron::Item>) {
        self.ticker.borrow_mut().set_items(items);
    }

    /// Fetch alerts (every 2 min) and news (every 12 min, with back-off) off the UI thread and keep the
    /// ticker current. Nothing is fetched while the bar is not on screen.
    pub fn start(self: &Rc<Self>, status: Rc<RefCell<nv::cameras::status::LayerStatus>>) {
        use nv::cameras::status::Layer;
        use nv::cameras::{chyron, chyron_feed};
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::mpsc;
        use std::time::Duration;
        let visible = visibility_flag(self.area.upcast_ref());
        let (atx, arx) = mpsc::channel::<Vec<chyron::Item>>();
        worker(visible.clone(), atx, Duration::from_secs(chyron_feed::ALERTS_EVERY_SECS), Arc::default(), || Some(chyron_feed::fetch_alerts(chrono::Utc::now().timestamp())));
        let news_fails: Arc<AtomicU32> = Arc::default();
        let (ntx, nrx) = mpsc::channel::<(Vec<chyron::Item>, Vec<(String, String)>, Vec<String>)>();
        // Logos are fetched once per source, off the UI thread, and decoded small.
        let (ltx, lrx) = mpsc::channel::<(String, leanback::art_view::Decoded)>();
        let known_logos: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>> = Default::default();
        let backoff = std::sync::Mutex::new(chyron_feed::Backoff::default());
        worker(visible, ntx, Duration::from_secs(chyron_feed::NEWS_EVERY_SECS), news_fails.clone(), move || {
            let now = chrono::Utc::now().timestamp();
            let round = chyron_feed::fetch_news(&mut backoff.lock().unwrap(), now as u64);
            // Every source failed this round: a failed round. (All backing off is not a failure.)
            if round.items.is_empty() && !round.failures.is_empty() { None } else { Some((round.items, round.logos, round.down)) }
        });
        let this = self.clone();
        let state: RefCell<(Vec<chyron::Item>, Vec<chyron::Item>)> = RefCell::new((vec![], vec![]));
        gtk::glib::timeout_add_local(Duration::from_secs(1), move || {
            let mut changed = false;
            let t = gtk::glib::monotonic_time() as f64 / 1_000_000.0;
            status.borrow_mut().set_fails(Layer::News, news_fails.load(Ordering::Relaxed));
            while let Ok((source, d)) = lrx.try_recv() {
                this.set_logo(&source, &d);
            }
            while let Ok(a) = arx.try_recv() {
                state.borrow_mut().0 = a;
                status.borrow_mut().ok(Layer::Alerts, t, Some(format!("{}", state.borrow().0.len())));
                changed = true;
            }
            while let Ok((n, logo_urls, down)) = nrx.try_recv() {
                for (source, url) in logo_urls {
                    if known_logos.lock().unwrap().insert(source.clone()) {
                        let ltx = ltx.clone();
                        std::thread::spawn(move || {
                            if let Ok(nv::cameras::still::Fetched::Image { bytes, .. }) = nv::cameras::still::fetch(&url, None) {
                                if let Some(d) = leanback::art_view::decode_scaled(&bytes, 160, 60) {
                                    let _ = ltx.send((source, d));
                                }
                            }
                        });
                    }
                }
                // A news round where every source was backing off returns nothing: keep what we have.
                // A source that is down gets a short note in the scroll until it recovers (Q11 B).
                if !n.is_empty() || !down.is_empty() {
                    status.borrow_mut().ok(Layer::News, t, Some(format!("{}", n.len())));
                    let mut all = n;
                    all.extend(down.iter().map(|d| chyron::down_item(d)));
                    state.borrow_mut().1 = all;
                }
                changed = true;
            }
            if changed || chrono::Utc::now().timestamp() % 60 == 0 {
                let st = state.borrow();
                let all: Vec<chyron::Item> = st.0.iter().chain(st.1.iter()).cloned().collect();
                this.set_items(chyron::order(all, chrono::Utc::now().timestamp()));
            }
            gtk::glib::ControlFlow::Continue
        });
    }
}

#[cfg(test)]
mod night_tests {
    use super::night_opacity;

    #[test]
    fn the_dashboard_dims_only_at_night() {
        assert_eq!(night_opacity(12), 1.0);
        assert_eq!(night_opacity(6), 1.0);
        assert_eq!(night_opacity(21), 1.0);
        assert!(night_opacity(22) < 1.0 && night_opacity(3) < 1.0);
    }
}
