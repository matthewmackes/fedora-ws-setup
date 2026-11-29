//! The WNY Now canvas (W963): one GTK widget that draws the whole scope with GSK (the GPU scene
//! graph) instead of cairo. Layers are drawn in a fixed order; the static ones (land, scope circle,
//! rings, corner brackets) are recorded once into a render node and replayed each frame, rebuilt
//! only when the window size, zoom or tint changes. A frame clock drives redraws while anything
//! animates (and only then, so a still screen idles) and feeds the frame-time meter.
//!
//! Zoom (W966): `+`/`-`/`Z` and the mouse wheel step through 5/10/25/50 miles with a 600 ms ease;
//! the owner is told the step to save through `connect_zoom_changed`.

use super::{icons, rgba};
use gtk4 as gtk;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk, prelude::*};
use nv::cameras::perf::FrameMeter;
use nv::cameras::radar::{self, LoopClock};
use nv::cameras::geo::LatLon;
use nv::cameras::highways;
use nv::cameras::labels::LABEL_PAD;
use nv::cameras::lucide::Spec;
use nv::cameras::placer::{self, Class};
use nv::cameras::towns;
use nv::cameras::scope::{Scope, StaticCache};
use nv::cameras::terrain;
use nv::cameras::text::{self, CachedMeasure, PangoMeasure};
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
    cache: StaticCache<StaticKey, (gsk::RenderNode, gsk::RenderNode)>,
    /// The radar loop, drawn between the two static nodes.
    radar: Option<RadarLayer>,
    /// The labels layer (towns, shields, ring distances): placed and drawn once per key.
    label_cache: StaticCache<StaticKey, gsk::RenderNode>,
    measure: Option<CachedMeasure<PangoMeasure>>,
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
            radar: None,
            label_cache: StaticCache::new(),
            measure: None,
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
        /// Show every animation at its rest state (the radar on its latest frame).
        pub(super) frozen: Cell<bool>,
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
            let ctx = obj.pango_context();
            let node = st.cache.get_or_build(key, || build_static(&scope, ty, tint, &ctx)).clone();
            snapshot.append_node(&node.0);
            if let Some(radar) = &st.radar {
                let now = if self.frozen.get() { u64::MAX / 2 } else { now_ms() };
                radar.draw(snapshot, &scope, now);
            }
            snapshot.append_node(&node.1);
            // Labels: towns, road shields and ring distances, all placed by the one placer.
            let measure = st.measure.take().unwrap_or_else(|| CachedMeasure::new(PangoMeasure { ctx: ctx.clone(), face: text::MAP }));
            let lkey = StaticKey { w, h, miles_bits: st.miles.to_bits(), night_q: (st.tint.night * 50.0).round() as u32, generation: st.generation };
            let labels = st.label_cache.get_or_build(lkey, || build_labels(&scope, ty, tint, &ctx, &measure)).clone();
            st.measure = Some(measure);
            snapshot.append_node(&labels);
            // Dynamic layers go here as their items land (radar, trails, sweep, pins, aircraft, labels).
            if st.show_perf {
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

    // ---- radar ---------------------------------------------------------------------------

    /// Give the canvas the radar loop to show: frames oldest first, each decoded for `bbox`
    /// (west, south, east, north). They are recoloured into the console ramp here. Starts the loop.
    pub fn set_radar(&self, frames: &[radar::Frame], bbox: (f64, f64, f64, f64)) {
        let layer = RadarLayer::new(frames, bbox);
        let animate = layer.is_some() && !self.imp().frozen.get();
        self.imp().state.borrow_mut().radar = layer;
        if animate {
            self.set_continuous(true);
        }
        self.queue_draw();
    }

    /// How many radar frames are loaded.
    pub fn radar_frames(&self) -> usize {
        self.imp().state.borrow().radar.as_ref().map(|r| r.frames.len()).unwrap_or(0)
    }

    /// Freeze every animation at its rest state (screenshots, rule R-W2).
    pub fn set_frozen(&self, on: bool) {
        self.imp().frozen.set(on);
        self.queue_draw();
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

#[allow(dead_code)]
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

/// The layers that only change with window size, zoom or tint (spec 6.2, bottom up): the page, US land
/// with its terrain shading (Canada is left blank), the lakes and river, county lines, the dimming
/// outside the 50-mile scope, the range rings and the four corner brackets.
fn build_static(scope: &Scope, ty: Type, tint: Tint, ctx: &gtk::pango::Context) -> (gsk::RenderNode, gsk::RenderNode) {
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
        // The Niagara River: its real outline filled like the lakes (Grand Island and the others stay land).
        for area in &t.river_areas {
            snap.append_fill(&rings_path(scope, area.rings.iter()), gsk::FillRule::EvenOdd, &water);
        }
        let coast = tint.apply(c(theme::ACCENT));
        // The coast: a crisp accent line with a soft glow behind it (spec Q31, Q38). The glow is the same
        // stroke, wider and blurred; it is drawn first so the line sits on top.
        let shores: Vec<gsk::Path> = t.lakes.iter().map(|l| rings_path(scope, l.rings.iter())).chain(t.river_areas.iter().map(|r| rings_path(scope, r.rings.iter()))).collect();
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
    // The highway skeleton: motorways at every zoom, trunk routes only once zoomed in to 25 miles or closer.
    for road in highways::all() {
        if !road.is_motorway() && scope.miles > 25.0 {
            continue;
        }
        let (width, alpha) = highways::line_style(road.is_motorway(), scope.miles);
        let b = gsk::PathBuilder::new();
        for line in &road.lines {
            for (i, pt) in line.iter().enumerate() {
                let (x, y) = scope.to_px(LatLon { lat: pt[1], lon: pt[0] });
                if i == 0 {
                    b.move_to(x as f32, y as f32);
                } else {
                    b.line_to(x as f32, y as f32);
                }
            }
        }
        let col = tint.apply(c(if road.is_motorway() { theme::ROAD_HWY } else { theme::ROAD_MINOR }));
        snap.append_stroke(&b.to_path(), &round_stroke(width * ty.scale), &rgba(col, alpha));
    }
    // Everything above is the base: the radar loop is drawn over it, then the rest (the veil, the rings and
    // the scope furniture) on top, so the radar is dimmed outside the scope like everything else.
    let base = snap.to_node().expect("the base layer draws something");
    let snap = gtk::Snapshot::new();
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
    // Bearing ticks every 10 degrees on the 50-mile ring (a longer one every 30), with N/E/S/W and the
    // bearing numbers just inside it: the look of a real scope. Only while the ring is on the window.
    {
        let minor = (theme::BRACKET_ARM * 0.45 * ty.scale).round();
        let major = (theme::BRACKET_ARM * 0.9 * ty.scale).round();
        let ticks = scope.bearing_ticks(minor, major);
        let (minor_path, major_path) = (gsk::PathBuilder::new(), gsk::PathBuilder::new());
        for t in &ticks {
            let b = if t.major { &major_path } else { &minor_path };
            b.move_to(t.outer.0 as f32, t.outer.1 as f32);
            b.line_to(t.inner.0 as f32, t.inner.1 as f32);
        }
        if !ticks.is_empty() {
            snap.append_stroke(&minor_path.to_path(), &gsk::Stroke::new(hair), &rgba(accent, 0.35));
            snap.append_stroke(&major_path.to_path(), &gsk::Stroke::new(hair * 1.5), &rgba(accent, 0.7));
        }
        let dim = rgba(tint.apply(c(theme::ACCENT_DIM)), 1.0);
        let bright = rgba(accent, 0.95);
        let halo = rgba(tint.apply(c(theme::BG_BASE)), 0.9);
        for (label, x, y) in scope.bearing_labels(major + ty.space(1.5)) {
            let size = ty.px(theme::SZ_MAP - 2.0);
            let layout = text::layout(ctx, &label, &text::LABEL, size);
            let (tw, th) = text::size_px(&layout);
            let cardinal = matches!(label.as_str(), "N" | "E" | "S" | "W");
            snap.save();
            snap.translate(&graphene::Point::new((x - tw / 2.0) as f32, (y - th / 2.0) as f32));
            snap.append_layout(&layout, if cardinal { &bright } else { &dim });
            snap.restore();
            let _ = halo; // the labels sit on the dim scope disc, which needs no halo
        }
    }
    // The crosshair at Buffalo, the origin of the scope.
    icons::draw(&snap, &Spec::new("crosshair", ty.px(30.0) as u32, tint.apply(c(theme::ACCENT))).alpha(0.9), cx, cy, 0.0);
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
    (base, snap.to_node().expect("the top layer draws something"))
}

// ---- labels ----------------------------------------------------------------------------------

/// A rectangle with its four corners cut at 45 degrees (the chamfered tile of spec Q19).
fn chamfer_path(x: f64, y: f64, w: f64, h: f64, c: f64) -> gsk::Path {
    let c = c.min(w / 2.0).min(h / 2.0);
    let b = gsk::PathBuilder::new();
    let (x0, y0, x1, y1) = (x as f32, y as f32, (x + w) as f32, (y + h) as f32);
    let c = c as f32;
    b.move_to(x0 + c, y0);
    b.line_to(x1 - c, y0);
    b.line_to(x1, y0 + c);
    b.line_to(x1, y1 - c);
    b.line_to(x1 - c, y1);
    b.line_to(x0 + c, y1);
    b.line_to(x0, y1 - c);
    b.line_to(x0, y0 + c);
    b.close();
    b.to_path()
}

/// Draw text with a dark halo so it reads over terrain and lines.
fn draw_text(snap: &gtk::Snapshot, ctx: &gtk::pango::Context, s: &str, size: f64, x: f64, y: f64, ink: gdk::RGBA, halo: gdk::RGBA) {
    let layout = text::layout(ctx, s, &text::MAP, size);
    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
        snap.save();
        snap.translate(&graphene::Point::new((x + dx) as f32, (y + dy) as f32));
        snap.append_layout(&layout, &halo);
        snap.restore();
    }
    snap.save();
    snap.translate(&graphene::Point::new(x as f32, y as f32));
    snap.append_layout(&layout, &ink);
    snap.restore();
}

/// Place and draw the map labels for this window and zoom: ring distances, road shields and towns.
/// Pins, aircraft and the focus label join the same placement as their layers land (W973, W974).
fn build_labels(scope: &Scope, ty: Type, tint: Tint, ctx: &gtk::pango::Context, measure: &CachedMeasure<PangoMeasure>) -> gsk::RenderNode {
    let snap = gtk::Snapshot::new();
    let margin = ty.space(1.0);
    let mut items: Vec<placer::Item> = Vec::new();
    // What each item is, to draw it the right way after placement.
    enum Kind {
        Ring,
        Shield,
        Town(u8),
    }
    let mut kinds: Vec<Kind> = Vec::new();
    for (miles, x, y) in scope.ring_label_points(margin) {
        items.push(placer::Item::centred(Class::Ring, &format!("{miles:.0} MI"), ty.px(theme::SZ_MAP - 3.0), x, y));
        kinds.push(Kind::Ring);
    }
    for road in highways::all() {
        if !road.is_motorway() && scope.miles > 25.0 {
            continue;
        }
        let spacing = 320.0 * ty.scale;
        for (x, y) in highways::shield_positions(scope, road, spacing, margin).into_iter().take(6) {
            items.push(placer::Item::centred(Class::Road, road.shield(), ty.px(theme::SZ_MAP - 2.0), x, y));
            kinds.push(Kind::Shield);
        }
    }
    for t in towns::visible(scope, margin) {
        let (x, y) = scope.to_px(t.pos());
        items.push(placer::Item::beside(Class::Town, &t.name, ty.px(towns::font_px(t.tier)), x, y).ranked(towns::rank(t)));
        kinds.push(Kind::Town(t.tier));
    }
    let placed = placer::place(&items, (0.0, 0.0, scope.w, scope.h), &[], measure);
    let ink = |hex: u32, a: f64| rgba(tint.apply(c(hex)), a);
    let halo = rgba(tint.apply(c(theme::BG_BASE)), 0.9);
    for ((item, rect), kind) in items.iter().zip(&placed).zip(&kinds) {
        let Some(r) = rect else { continue };
        let pad = LABEL_PAD / 2.0;
        match kind {
            Kind::Ring => draw_text(&snap, ctx, &item.text, item.size_px, r.x + pad, r.y, ink(theme::ACCENT_DIM, 1.0), halo),
            Kind::Shield => {
                // A small chamfered tile with the route number in it.
                snap.append_fill(&chamfer_path(r.x, r.y, r.w, r.h, ty.chamfer_tile() * 0.6), gsk::FillRule::Winding, &ink(theme::BG_PANEL, 0.92));
                let edge = gsk::Stroke::new(ty.hairline() as f32);
                snap.append_stroke(&chamfer_path(r.x, r.y, r.w, r.h, ty.chamfer_tile() * 0.6), &edge, &ink(theme::ACCENT, theme::LINE_HAIR_ALPHA + 0.15));
                draw_text(&snap, ctx, &item.text, item.size_px, r.x + pad, r.y, ink(theme::TEXT_SECONDARY, 1.0), rgba(tint.apply(c(theme::BG_PANEL)), 0.0));
            }
            Kind::Town(tier) => {
                // A small dot at the place, and the name beside it.
                let dot = if *tier <= 2 { 2.5 } else { 1.8 } * ty.scale;
                snap.append_fill(&circle_path(item.x, item.y, dot), gsk::FillRule::Winding, &ink(theme::TEXT_PRIMARY, 0.9));
                let strength = if *tier <= 2 { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY };
                draw_text(&snap, ctx, &item.text, item.size_px, r.x + pad, r.y, ink(strength, if *tier <= 3 { 1.0 } else { 0.85 }), halo);
            }
        }
    }
    // A window too small for any label has nothing to draw: an empty container, not a panic.
    snap.to_node().unwrap_or_else(|| gsk::ContainerNode::new(&[]).upcast())
}

// ---- radar layer -------------------------------------------------------------------------------

/// The decoded, recoloured radar frames as textures, with the box they cover.
struct RadarLayer {
    frames: Vec<gdk::Texture>,
    bbox: (f64, f64, f64, f64),
    clock: LoopClock,
}

impl RadarLayer {
    fn new(frames: &[radar::Frame], bbox: (f64, f64, f64, f64)) -> Option<Self> {
        let textures: Vec<gdk::Texture> = frames
            .iter()
            .filter(|f| f.w > 0 && f.h > 0 && f.rgba.len() == (f.w * f.h * 4) as usize)
            .map(|f| {
                let px = radar::recolour(&f.rgba);
                let bytes = glib::Bytes::from_owned(px);
                gdk::MemoryTexture::new(f.w as i32, f.h as i32, gdk::MemoryFormat::R8g8b8a8Premultiplied, &bytes, f.w as usize * 4).upcast()
            })
            .collect();
        (!textures.is_empty()).then(|| RadarLayer { clock: LoopClock::new(textures.len()), frames: textures, bbox })
    }

    /// Draw the current frame (and the next, fading in) over the window. `now_ms` far in the future
    /// (frozen) lands on the hold, which is the latest frame.
    fn draw(&self, snap: &gtk::Snapshot, scope: &Scope, now_ms: u64) {
        let pos = self.clock.at(now_ms);
        let (x, y, w, h) = radar::bbox_rect(scope, self.bbox);
        let rect = graphene::Rect::new(x as f32, y as f32, w as f32, h as f32);
        // Linear filtering: the radar is 1 km pixels, which would show as squares when magnified.
        snap.append_scaled_texture(&self.frames[pos.from], gsk::ScalingFilter::Linear, &rect);
        if pos.to != pos.from && pos.blend > 0.0 {
            snap.push_opacity(pos.blend);
            snap.append_scaled_texture(&self.frames[pos.to], gsk::ScalingFilter::Linear, &rect);
            snap.pop();
        }
    }
}
