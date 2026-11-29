//! The WNY Now canvas (W963): one GTK widget that draws the whole scope with GSK (the GPU scene
//! graph) instead of cairo. Layers are drawn in a fixed order; the static ones (land, scope circle,
//! rings, corner brackets) are recorded once into a render node and replayed each frame, rebuilt
//! only when the window size, zoom or tint changes. A frame clock drives redraws while anything
//! animates (and only then, so a still screen idles) and feeds the frame-time meter.
//!
//! Zoom (W966): `+`/`-`/`Z` and the mouse wheel step through 5/10/25/50 miles with a 600 ms ease;
//! the owner is told the step to save through `connect_zoom_changed`.

use super::rgba;
use gtk4 as gtk;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk, prelude::*};
use nv::cameras::perf::FrameMeter;
use nv::cameras::geo::LatLon;
use nv::cameras::scope::{Scope, StaticCache};
use nv::cameras::terrain;
use nv::cameras::text;
use nv::cameras::theme::{self, c, Tint, Type};
use nv::cameras::zoom::Zoom;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The layers, bottom to top (spec section 6.2). Only the ones with a drawing routine below exist yet;
/// the rest are added by their items (radar W972, pins W973, aircraft W974, sweep W975, ...).
pub const LAYER_ORDER: &[&str] = &[
    "land", "water", "counties", "alert-shading", "highways", "radar", "wind", "furniture", "trails", "sweep", "pins", "aircraft", "labels", "focus",
];

/// What invalidates the static layers.
#[derive(Debug, Clone, PartialEq)]
struct StaticKey {
    w: i32,
    h: i32,
    miles_bits: u64,
    /// Tint quantised to 1/50 so a slow dusk ease does not rebuild every frame.
    night_q: u32,
    generation: u32,
}

struct State {
    /// The radius being drawn this frame (the eased zoom).
    miles: f64,
    zoom: Zoom,
    tint: Tint,
    cache: StaticCache<StaticKey, gsk::RenderNode>,
    meter: FrameMeter,
    show_perf: bool,
    /// Shown before the frame rate in the perf overlay (the scenario and state being demonstrated).
    label: String,
    /// Bumped by callers when static data (terrain, roads) changes.
    generation: u32,
    on_zoom: Option<Rc<dyn Fn(f64)>>,
}

impl Default for State {
    fn default() -> Self {
        State {
            miles: 10.0,
            zoom: Zoom::new(None, None),
            tint: Tint { night: 0.0 },
            cache: StaticCache::new(),
            meter: FrameMeter::new(),
            show_perf: false,
            label: String::new(),
            generation: 0,
            on_zoom: None,
        }
    }
}

/// Milliseconds on the frame clock's own (monotonic) timeline.
fn now_ms() -> u64 {
    (glib::monotonic_time() / 1000) as u64
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Canvas {
        pub(super) state: RefCell<State>,
        /// Draw every frame (something is always moving: the sweep, planes, ...).
        pub(super) continuous: Cell<bool>,
        /// A frame-clock callback is installed. It removes itself when nothing is animating, so a still
        /// screen asks for no frames and the GPU idles.
        pub(super) ticking: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "WnyNowCanvas";
        type Type = super::Canvas;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Canvas {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_hexpand(true);
            obj.set_vexpand(true);
            obj.set_focusable(true);
            obj.add_css_class("wn-canvas");
            // Keys: +/- step the zoom, Z cycles it.
            let keys = gtk::EventControllerKey::new();
            let weak = obj.downgrade();
            keys.connect_key_pressed(move |_, key, _, _| {
                let Some(canvas) = weak.upgrade() else { return glib::Propagation::Proceed };
                match key {
                    gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => canvas.zoom_step(true),
                    gdk::Key::minus | gdk::Key::underscore | gdk::Key::KP_Subtract => canvas.zoom_step(false),
                    gdk::Key::z | gdk::Key::Z => canvas.zoom_cycle(),
                    _ => return glib::Propagation::Proceed,
                }
                glib::Propagation::Stop
            });
            obj.add_controller(keys);
            // The wheel: one flick is one step.
            let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
            let weak = obj.downgrade();
            wheel.connect_scroll(move |_, _, dy| {
                if let Some(canvas) = weak.upgrade() {
                    canvas.zoom_wheel(dy);
                }
                glib::Propagation::Stop
            });
            obj.add_controller(wheel);
        }
    }

    impl WidgetImpl for Canvas {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let (w, h) = (obj.width(), obj.height());
            if w < 2 || h < 2 {
                return;
            }
            let ty = Type::for_output(h);
            let mut st = self.state.borrow_mut();
            let scope = Scope::new(w as f64, h as f64, st.miles);
            let key = StaticKey { w, h, miles_bits: st.miles.to_bits(), night_q: (st.tint.night * 50.0).round() as u32, generation: st.generation };
            let tint = st.tint;
            let node = st.cache.get_or_build(key, || build_static(&scope, ty, tint)).clone();
            snapshot.append_node(&node);
            // Dynamic layers go here as their items land (radar, trails, sweep, pins, aircraft, labels).
            if st.show_perf {
                let ctx = obj.pango_context();
                let line = if st.label.is_empty() { st.meter.summary() } else { format!("{} · {}", st.label, st.meter.summary()) };
                let line = format!("{line} · {:.0} mi", st.miles);
                let l = text::layout(&ctx, &line, &text::DATA, ty.px(theme::SZ_LABEL));
                snapshot.save();
                snapshot.translate(&graphene::Point::new(ty.space(2.0) as f32, ty.space(2.0) as f32));
                snapshot.append_layout(&l, &rgba(tint.apply(c(theme::TEXT_SECONDARY)), 1.0));
                snapshot.restore();
            }
        }
    }
}

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>) @extends gtk::Widget;
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

impl Canvas {
    pub fn new() -> Self {
        glib::Object::new()
    }

    // ---- frame clock ---------------------------------------------------------------------

    /// Install the frame-clock callback if it is not running. It runs while `continuous` is set or the
    /// zoom is easing, advances the eased zoom and the meter, and removes itself when idle.
    fn ensure_tick(&self) {
        let imp = self.imp();
        if imp.ticking.get() {
            return;
        }
        imp.ticking.set(true);
        self.add_tick_callback(|w, clock| {
            let imp = w.imp();
            let now = now_ms();
            let keep = {
                let mut st = imp.state.borrow_mut();
                st.meter.frame(clock.frame_time());
                st.miles = st.zoom.shown(now);
                imp.continuous.get() || st.zoom.animating(now)
            };
            w.queue_draw();
            if keep {
                glib::ControlFlow::Continue
            } else {
                imp.ticking.set(false);
                glib::ControlFlow::Break
            }
        });
    }

    /// Redraw every frame (needed while anything animates) and measure the frame rate. Off, the canvas
    /// draws only when something asks (`queue_draw`, or a zoom easing).
    pub fn set_continuous(&self, on: bool) {
        self.imp().continuous.set(on);
        if on {
            self.ensure_tick();
        }
        self.queue_draw();
    }

    /// Is the canvas animating (a frame-clock callback is installed)?
    pub fn is_ticking(&self) -> bool {
        self.imp().ticking.get()
    }

    // ---- zoom ----------------------------------------------------------------------------

    /// Jump to any radius at once (demo flags, tests). The saved step is untouched.
    pub fn set_zoom(&self, miles: f64) {
        {
            let mut st = self.imp().state.borrow_mut();
            st.zoom.fly_to(miles, now_ms(), 0);
            st.miles = miles;
        }
        self.queue_draw();
    }

    /// Restore a saved step, keeping `home_miles` (the distance of the user's Home) in view.
    pub fn restore_zoom(&self, saved: Option<f64>, home_miles: Option<f64>) {
        {
            let mut st = self.imp().state.borrow_mut();
            st.zoom = Zoom::new(saved, home_miles);
            st.miles = st.zoom.shown(now_ms());
        }
        self.queue_draw();
    }

    /// The radius being drawn right now.
    pub fn zoom(&self) -> f64 {
        self.imp().state.borrow().miles
    }

    /// The step the user chose (what is saved).
    pub fn zoom_step_miles(&self) -> f64 {
        self.imp().state.borrow().zoom.step_miles()
    }

    /// Called with the step to save whenever a key, the Menu or the wheel changes the zoom.
    pub fn connect_zoom_changed(&self, f: impl Fn(f64) + 'static) {
        self.imp().state.borrow_mut().on_zoom = Some(Rc::new(f));
    }

    fn after_zoom_change(&self, saved: Option<f64>) {
        let Some(step) = saved else { return };
        let cb = self.imp().state.borrow().on_zoom.clone();
        if let Some(cb) = cb {
            cb(step);
        }
        self.ensure_tick();
        self.queue_draw();
    }

    pub fn zoom_step(&self, closer: bool) {
        let saved = self.imp().state.borrow_mut().zoom.step(closer, now_ms());
        self.after_zoom_change(saved);
    }

    pub fn zoom_cycle(&self) {
        let saved = self.imp().state.borrow_mut().zoom.cycle(now_ms());
        self.after_zoom_change(saved);
    }

    pub fn zoom_wheel(&self, dy: f64) {
        let saved = self.imp().state.borrow_mut().zoom.wheel(dy, now_ms());
        self.after_zoom_change(saved);
    }

    // ---- appearance ----------------------------------------------------------------------

    pub fn set_tint(&self, tint: Tint) {
        self.imp().state.borrow_mut().tint = tint;
        self.queue_draw();
    }

    pub fn set_label(&self, label: &str) {
        self.imp().state.borrow_mut().label = label.to_string();
        self.queue_draw();
    }

    pub fn set_show_perf(&self, on: bool) {
        self.imp().state.borrow_mut().show_perf = on;
        self.queue_draw();
    }

    /// Tell the canvas static data (terrain, roads, counties) changed, so the cached layers rebuild.
    pub fn invalidate_static(&self) {
        let mut st = self.imp().state.borrow_mut();
        st.generation = st.generation.wrapping_add(1);
        drop(st);
        self.queue_draw();
    }

    /// How many times the static layers were actually built (for tests and the perf overlay).
    pub fn static_builds(&self) -> usize {
        self.imp().state.borrow().cache.builds()
    }

    pub fn frame_summary(&self) -> String {
        self.imp().state.borrow().meter.summary()
    }

    pub fn fps(&self) -> Option<f64> {
        self.imp().state.borrow().meter.fps()
    }

    pub fn meter(&self) -> FrameMeter {
        self.imp().state.borrow().meter.clone()
    }
}

// ---- static layers ---------------------------------------------------------------------------

/// Bundled map data, parsed and decoded once (the static layers are rebuilt on every zoom frame).
struct MapData {
    hillshade: Option<gdk::Texture>,
}

thread_local! {
    static MAP_DATA: MapData = MapData {
        hillshade: gdk::Texture::from_bytes(&glib::Bytes::from_static(terrain::HILLSHADE_PNG)).ok(),
    };
}

fn circle_path(cx: f64, cy: f64, r: f64) -> gsk::Path {
    let b = gsk::PathBuilder::new();
    b.add_circle(&graphene::Point::new(cx as f32, cy as f32), r as f32);
    b.to_path()
}

/// A closed path through every ring of (lon, lat) points, in window pixels.
fn rings_path<'a>(scope: &Scope, rings: impl IntoIterator<Item = &'a Vec<[f64; 2]>>) -> gsk::Path {
    let b = gsk::PathBuilder::new();
    for ring in rings {
        let mut first = true;
        for p in ring {
            let (x, y) = scope.to_px(LatLon { lat: p[1], lon: p[0] });
            if first {
                b.move_to(x as f32, y as f32);
                first = false;
            } else {
                b.line_to(x as f32, y as f32);
            }
        }
        if !first {
            b.close();
        }
    }
    b.to_path()
}

fn line_path(scope: &Scope, line: &[[f64; 2]]) -> gsk::Path {
    let b = gsk::PathBuilder::new();
    for (i, p) in line.iter().enumerate() {
        let (x, y) = scope.to_px(LatLon { lat: p[1], lon: p[0] });
        if i == 0 {
            b.move_to(x as f32, y as f32);
        } else {
            b.line_to(x as f32, y as f32);
        }
    }
    b.to_path()
}

fn round_stroke(width: f64) -> gsk::Stroke {
    let st = gsk::Stroke::new(width as f32);
    st.set_line_cap(gsk::LineCap::Round);
    st.set_line_join(gsk::LineJoin::Round);
    st
}

/// The river as short segments, each with its own pixel width, so the stroke can narrow into the gorge.
/// Never thinner than 3 px, so it still reads at the widest zoom.
fn river_segments(scope: &Scope, ty: Type) -> Vec<(gsk::Path, f64)> {
    let mut out = Vec::new();
    for river in &terrain::get().rivers {
        for pair in river.line.windows(2) {
            let mid_lat = (pair[0][1] + pair[1][1]) / 2.0;
            let width = (terrain::River::width_miles(mid_lat) * scope.px_per_mile()).max(3.0 * ty.scale);
            out.push((line_path(scope, pair), width));
        }
    }
    out
}

/// The layers that only change with window size, zoom or tint (spec 6.2, bottom up): the page, US land
/// with its terrain shading (Canada is left blank), the lakes and river, county lines, the dimming
/// outside the 50-mile scope, the range rings and the four corner brackets.
fn build_static(scope: &Scope, ty: Type, tint: Tint) -> gsk::RenderNode {
    let snap = gtk::Snapshot::new();
    let (w, h) = (scope.w as f32, scope.h as f32);
    let page = rgba(tint.apply(c(theme::BG_BASE)), 1.0);
    snap.append_color(&page, &graphene::Rect::new(0.0, 0.0, w, h));
    let (cx, cy) = scope.centre();
    let t = terrain::get();
    MAP_DATA.with(|data| {
        // Land: the US counties only (their edges follow the real shoreline and the Niagara River; the
        // Natural Earth border is too coarse for that). Canada stays the page colour (spec Q79).
        let us = rings_path(scope, t.counties.iter().flat_map(|c| c.rings.iter()));
        snap.append_fill(&us, gsk::FillRule::Winding, &rgba(tint.apply(c(theme::BG_LAND)), 1.0));
        // Terrain shading, clipped to US land and laid over it.
        if let Some(tex) = &data.hillshade {
            let (x, y, side, _) = terrain::hillshade_rect(scope);
            snap.push_fill(&us, gsk::FillRule::Winding);
            // The relief image is about 160 m a pixel, which turns to soft blotches when zoomed in close:
            // full strength from 25 miles out, fading to a third by the 5-mile view.
            let near = ((scope.miles - 5.0) / 20.0).clamp(0.0, 1.0);
            snap.push_opacity(0.22 + 0.43 * near);
            snap.append_texture(tex, &graphene::Rect::new(x as f32, y as f32, side as f32, side as f32));
            snap.pop();
            snap.pop();
        }
        // Water: the lakes fill over the land (and hide the lake-bottom shading); the Niagara River is a line.
        let water = rgba(tint.apply(c(theme::BG_WATER)), 1.0);
        for lake in &t.lakes {
            // Even-odd, so the islands (extra rings) stay land.
            snap.append_fill(&rings_path(scope, lake.rings.iter()), gsk::FillRule::EvenOdd, &water);
        }
        // The Niagara River: a wide water-coloured stroke whose width follows the river (a half mile above
        // the Falls, a gorge below), cased with the same glowing edge as the lakes.
        let coast = tint.apply(c(theme::ACCENT));
        let segments = river_segments(scope, ty);
        snap.push_blur(4.0 * ty.scale);
        for (path, width) in &segments {
            snap.append_stroke(path, &round_stroke(width + 5.0 * ty.scale), &rgba(coast, theme::COAST_GLOW_ALPHA));
        }
        snap.pop();
        for (path, width) in &segments {
            snap.append_stroke(path, &round_stroke(width + 2.5 * ty.hairline()), &rgba(coast, theme::COAST_ALPHA));
        }
        for (path, width) in &segments {
            snap.append_stroke(path, &round_stroke(*width), &water);
        }
        // The coast: a crisp accent line with a soft glow behind it (spec Q31, Q38). The glow is the same
        // stroke, wider and blurred; it is drawn first so the line sits on top.
        let shores: Vec<gsk::Path> = t.lakes.iter().map(|l| rings_path(scope, l.rings.iter())).collect();
        snap.push_blur(4.0 * ty.scale);
        let wide = gsk::Stroke::new((5.0 * ty.scale) as f32);
        for path in &shores {
            snap.append_stroke(path, &wide, &rgba(coast, theme::COAST_GLOW_ALPHA));
        }
        snap.pop();
        let thin = gsk::Stroke::new((ty.hairline() * 1.25) as f32);
        for path in &shores {
            snap.append_stroke(path, &thin, &rgba(coast, theme::COAST_ALPHA));
        }
    });
    // County lines (faint, dashed), for orientation and so alerts can be seen to cover them.
    {
        let stroke = gsk::Stroke::new(ty.hairline() as f32);
        stroke.set_dash(&[4.0 * ty.scale as f32, 6.0 * ty.scale as f32]);
        let col = rgba(tint.apply(c(theme::COUNTY)), theme::COUNTY_ALPHA);
        for county in &t.counties {
            for ring in &county.rings {
                snap.append_stroke(&rings_path(scope, std::iter::once(ring)), &stroke, &col);
            }
        }
    }
    // Outside the 50-mile scope everything is dimmed to 45 %, then fades into the page by 60 miles: that
    // hides where the bundled data ends (about 60 miles out), which a wide window shows at the widest zoom.
    {
        let base = tint.apply(c(theme::BG_BASE));
        let reach = scope.radius_px(66.0) as f32; // gradient radius: 66 miles
        let at = |miles: f64| (miles / 66.0) as f32;
        let stops = [
            gsk::ColorStop::new(0.0, rgba(base, 0.0)),
            gsk::ColorStop::new(at(50.0), rgba(base, 0.0)),
            gsk::ColorStop::new(at(50.0) + 0.0005, rgba(base, 1.0 - theme::OUTSIDE_SCOPE)),
            gsk::ColorStop::new(at(60.0), rgba(base, 1.0)),
            gsk::ColorStop::new(1.0, rgba(base, 1.0)),
        ];
        snap.append_radial_gradient(&graphene::Rect::new(0.0, 0.0, w, h), &graphene::Point::new(cx as f32, cy as f32), reach, reach, 0.0, 1.0, &stops);
    }
    // Range rings: the 50-mile edge is solid, the inner rings dashed and fainter.
    let hair = ty.hairline() as f32;
    let accent = tint.apply(c(theme::ACCENT));
    for (miles, solid) in [(5.0, false), (10.0, false), (25.0, false), (50.0, true)] {
        let r = scope.radius_px(miles);
        // A ring far outside the window is not drawn.
        if r > scope.w.hypot(scope.h) {
            continue;
        }
        let stroke = gsk::Stroke::new(if solid { hair * 1.5 } else { hair });
        if !solid {
            stroke.set_dash(&[6.0 * ty.scale as f32, 6.0 * ty.scale as f32]);
        }
        let alpha = if solid { 0.55 } else { 0.22 };
        snap.append_stroke(&circle_path(cx, cy, r), &stroke, &rgba(accent, alpha));
    }
    // Corner brackets (spec 6.1): 14 px arms in the accent colour.
    let arm = (theme::BRACKET_ARM * ty.scale) as f32;
    let inset = ty.space(1.0) as f32;
    let b = gsk::PathBuilder::new();
    for (x, y, dx, dy) in [(inset, inset, 1.0, 1.0), (w - inset, inset, -1.0, 1.0), (inset, h - inset, 1.0, -1.0), (w - inset, h - inset, -1.0, -1.0)] {
        b.move_to(x + dx * arm, y);
        b.line_to(x, y);
        b.line_to(x, y + dy * arm);
    }
    let bracket = gsk::Stroke::new(theme::LUCIDE_STROKE as f32 * ty.scale as f32);
    snap.append_stroke(&b.to_path(), &bracket, &rgba(accent, 0.9));
    snap.to_node().expect("the static layer draws something")
}
