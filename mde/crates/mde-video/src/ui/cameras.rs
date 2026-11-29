//! The Cameras map view (W912): the offline map (water, distance rings), crowded pins as numbered
//! clusters, a focus ring, and room for the radar layer underneath the pins. Draws the headless
//! `MapScreen` model; all behaviour lives in the model.

use gtk4 as gtk;
use gtk::cairo;
use gtk::prelude::*;
use nv::cameras::geo::RADIUS_MILES;
use leanback::screen::Screen;
use nv::cameras::map_screen::{Extra, MapScreen, EXTRA_BASE};
use nv::cameras::mapdata::{radar_rect, ring_radii, to_screen, water};
use nv::cameras::model::CameraKind;
use std::cell::RefCell;
use std::rc::Rc;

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
    pins: gtk::DrawingArea,
    screen: Rc<RefCell<MapScreen>>,
}

/// The square the map is drawn in, centred in the widget: (left, top, side).
fn square(w: i32, h: i32) -> (f64, f64, f64) {
    let side = w.min(h) as f64;
    ((w as f64 - side) / 2.0, (h as f64 - side) / 2.0, side)
}

impl MapView {
    pub fn new(screen: Rc<RefCell<MapScreen>>) -> Self {
        let water = Rc::new(water());
        let base = gtk::DrawingArea::new();
        base.set_hexpand(true);
        base.set_vexpand(true);
        {
            let water = water.clone();
            base.set_draw_func(move |_, cr, w, h| {
                let (left, top, side) = square(w, h);
                cr.set_source_rgb(BG.0, BG.1, BG.2);
                let _ = cr.paint();
                cr.save().ok();
                cr.translate(left, top);
                // Only the 50-mile square is drawn: water outside it is clipped away.
                cr.rectangle(0.0, 0.0, side, side);
                cr.clip();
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
                // Distance rings, faint and dashed, centred on Buffalo.
                cr.set_dash(&[6.0, 6.0], 0.0);
                cr.set_line_width(1.0);
                for (r, label) in ring_radii(side).iter().zip(["10 mi", "25 mi", &format!("{RADIUS_MILES:.0} mi")]) {
                    cr.new_path(); // text leaves a current point; without this the arc starts with a stray line
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.18);
                    cr.arc(side / 2.0, side / 2.0, *r, 0.0, std::f64::consts::TAU);
                    let _ = cr.stroke();
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.35);
                    cr.select_font_face("IBM Plex Mono", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
                    cr.set_font_size(12.0);
                    cr.move_to(side / 2.0 + 4.0, side / 2.0 - r + 14.0);
                    let _ = cr.show_text(label);
                }
                cr.restore().ok();
            });
        }

        // The radar image sits between the map and the pins; the caller sets its texture.
        let radar = gtk::Picture::new();
        radar.set_can_target(false);
        radar.set_content_fit(gtk::ContentFit::Fill);
        radar.set_visible(false);

        let pins = gtk::DrawingArea::new();
        pins.set_hexpand(true);
        pins.set_vexpand(true);
        {
            let screen = screen.clone();
            pins.set_draw_func(move |_, cr, w, h| {
                let (left, top, _) = square(w, h);
                let s = screen.borrow();
                let side = s.size();
                // The model is built for `side` px; scale to the widget's square.
                let k = square(w, h).2 / side;
                cr.save().ok();
                cr.translate(left, top);
                cr.scale(k, k);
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
                            cr.move_to(x, y - r);
                            cr.line_to(x + r, y);
                            cr.line_to(x, y + r);
                            cr.line_to(x - r, y);
                            cr.close_path();
                            let _ = cr.fill();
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
                        Extra::Feed { police, .. } => {
                            if *police { cr.set_source_rgb(0.35, 0.60, 0.98) } else { cr.set_source_rgb(0.93, 0.33, 0.30) }
                            cr.move_to(x, y - r);
                            cr.line_to(x + r, y + r * 0.8);
                            cr.line_to(x - r, y + r * 0.8);
                            cr.close_path();
                            let _ = cr.fill();
                        }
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
        root.add_overlay(&fixed);
        root.add_overlay(&pins);
        root.add_css_class("lb-root");
        // The technical face for the whole Cameras interface (user request).
        root.add_css_class("lb-tech");
        Self { root, radar, fixed, base, pins, screen }
    }

    pub fn widget(&self) -> &gtk::Overlay {
        &self.root
    }

    /// Redraw after the model changed.
    pub fn update(&self) {
        self.pins.queue_draw();
    }

    /// Show a radar image placed by the same projection as the pins, or hide it.
    pub fn set_radar(&self, texture: Option<&gtk::gdk::Texture>) {
        self.radar.set_paintable(texture);
        self.radar.set_visible(texture.is_some());
        self.relayout_radar();
    }

    fn relayout_radar(&self) {
        let (w, h) = (self.base.width(), self.base.height());
        if w <= 0 || h <= 0 {
            return;
        }
        let (left, top, side) = square(w, h);
        let (x, y, rw, rh) = radar_rect(side);
        // A Fixed child can sit at a negative offset (the image is a little larger than the map).
        self.fixed.move_(&self.radar, left + x, top + y);
        self.radar.set_size_request(rw as i32, rh as i32);
    }

    pub fn screen(&self) -> &Rc<RefCell<MapScreen>> {
        &self.screen
    }
}
