//! The WNY Now canvas (W963): one GTK widget that draws the whole scope with GSK (the GPU scene
//! graph) instead of cairo. Layers are drawn in a fixed order; the static ones (land, scope circle,
//! rings, corner brackets) are recorded once into a render node and replayed each frame, rebuilt
//! only when the window size, zoom or tint changes. A frame clock drives redraws while anything
//! animates (and only then, so a still screen idles) and feeds the frame-time meter.
//!
//! Zoom (W966): `+`/`-`/`Z` and the mouse wheel step through 5/10/25/50 miles with a 600 ms ease;
//! the owner is told the step to save through `connect_zoom_changed`.

use super::hud::{self, HudData};
use super::keycard as keycardview;
use super::cards as cardview;
use super::camview as camviewdraw;
use super::sheet as sheetview;
use super::takeover as takeoverview;
use super::ticker::{self, TickerView};
use super::weatherlayer::{self, RadarLayer, Tiles};
use nv::cameras::precip::Sky;
use super::{icons, rgba};
use gtk4 as gtk;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk, prelude::*};
use nv::cameras::motion;
use nv::cameras::perf::FrameMeter;
use nv::cameras::pins::{self, Cluster, Dir, Kind, Pin};
use nv::cameras::radar;
use nv::cameras::aircraft::{self, Aircraft, Tracker};
use nv::cameras::alert_areas::{self, Shade};
use nv::cameras::alerts::{Event as AlertEvent, Round, Takeover};
use nv::cameras::keycard::{self, Fader, HintState};
use nv::cameras::border::Crossing;
use nv::cameras::cards::{self, Focus};
use nv::cameras::console::{self, Console};
use nv::cameras::chyron::Item as NewsItem;
use nv::cameras::model::Camera;
use nv::cameras::motion::{Ease, Tween};
use nv::cameras::sheet::{self, Action, Sheet, Tab};
use nv::cameras::tour::{Inputs as TourInputs, Stop, Tour};
use nv::cameras::weather::Conditions;
use nv::cameras::sheet_rows::{self, Row};
use nv::cameras::weather::Alert;
use nv::cameras::flow::{self, Flow};
use nv::cameras::geo::LatLon;
use nv::cameras::trails::Trails;
use nv::cameras::highways;
use nv::cameras::labels::{Rect, LABEL_PAD};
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
#[allow(dead_code)] // living spec checklist until every layer is drawn from this list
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
    /// Which set of pins the labels were placed around.
    pins_generation: u32,
    /// The 10 fps step of the planes the labels sit beside (0 when nothing flies).
    plane_bucket: u64,
    /// Where the view is centred (the tour pans).
    pan_bits: (u64, u64),
}

struct State {
    /// The radius being drawn this frame (the eased zoom).
    miles: f64,
    zoom: Zoom,
    tint: Tint,
    cache: StaticCache<StaticKey, (Layer, Layer, Layer)>,
    /// The radar loop, drawn between the two static nodes.
    radar: Option<RadarLayer>,
    /// What the weather marks show now (the kind of precipitation, the fog), the temperature for the faint wash, and the mark tiles.
    sky: Sky,
    temp_f: Option<f64>,
    tiles: Option<Tiles>,
    /// Layers to leave out, from NV_WNY_SKIP (profiling only): static, labels, radar, flow, hatch, trails, sweep, pins, planes, ticker, hud.
    skip: Vec<String>,
    /// Where the view is centred, in miles east and south of Buffalo: the tour flies the map by easing these.
    pan: (Tween, Tween),
    pan_now: (f64, f64),
    /// The layers as last baked, with the view they were baked for: while the view moves they are drawn
    /// transformed (cheap and smooth) instead of being rebuilt every frame.
    last_baked: Option<(f64, (f64, f64), (Layer, Layer, Layer))>,
    /// The fullscreen console (F3 / Yellow / Menu), and who to tell when it goes up or down.
    console: Console,
    on_console: Option<Rc<dyn Fn(bool)>>,
    /// The alert takeover (one per alert, Severe and above) and whether it chimes.
    takeover: Takeover,
    /// The tour, what it plans from, the planes it may pick, and the card on screen.
    tour: Tour,
    tour_data: TourData,
    tour_aircraft: Vec<Aircraft>,
    card: Option<cardview::CardView>,
    /// The temperature on the HUD: when it last changed and which way (the flash and the arrow).
    temp_watch: nv::cameras::motion::Watched,
    /// The old and new temperature text and when it changed, for the digit roll.
    temp_roll: Option<(String, String, u64)>,
    /// The camera view (W996), when one is open, and what to do when it closes.
    camera: Option<camviewdraw::CameraView>,
    on_camera_closed: Option<Rc<dyn Fn()>>,
    /// Told when the tour arrives at a camera stop (the pin id), so its picture opens in the camera window by itself.
    on_tour_camera: Option<Rc<dyn Fn(&str)>>,
    /// The tour changed stop since the host was last told: `Some(Some(id))` for a camera stop, `Some(None)` for any other.
    tour_camera_event: Option<Option<String>>,
    /// The camera window on screen was opened by the tour (so the tour, not you, closes it when it moves on).
    tour_opened_camera: bool,
    /// Told whenever a stop is shown (the tour's, or one you picked), so the aircraft panel can follow the focus.
    on_stop: Option<Rc<dyn Fn(&Stop)>>,
    stop_event: Option<Stop>,
    /// The key card and hints fade in on input and out after quiet; `keycard_forced` shows them regardless (demo).
    fader: Fader,
    keycard_forced: bool,
    /// The bottom sheet, what each of its tabs lists, and a callback for OK on a list row.
    sheet: Sheet,
    sheet_rows: std::collections::HashMap<Tab, Vec<Row>>,
    on_row: Option<Rc<dyn Fn(Tab, usize)>>,
    ticker_on: bool,
    tour_on: bool,
    /// The ticker along the bottom.
    ticker: TickerView,
    ticker_last_us: i64,
    /// The top HUD's data.
    hud: Option<HudData>,
    /// Where active alerts apply, shaded in their hazard colours.
    shades: Vec<Shade>,
    /// The wind layer: observations, the particles, how many to run (the quality ladder), the last step.
    wind: Vec<flow::Sample>,
    flow: Flow,
    flow_quality: f64,
    /// The adaptive quality ladder and a frame counter for its once-a-second check.
    ladder: nv::cameras::perf::Ladder,
    ladder_frames: u32,
    flow_last_ms: u64,
    /// The planes: latest fixes (dead-reckoned between polls), their trails, and the positions at the
    /// current 10 fps step.
    tracker: Tracker,
    trails: Trails,
    planes: Vec<(Aircraft, LatLon)>,
    plane_bucket: u64,
    /// While frozen, the instant (seconds) the planes are shown at.
    plane_fixed_s: f64,
    /// Everything pinned on the map, and the clusters it forms at this zoom.
    pins: Vec<Pin>,
    pins_generation: u32,
    clusters: StaticCache<(i32, i32, u64, u32), Vec<Cluster>>,
    /// The clusters of the last frame, for the keys that run between frames.
    clusters_last: Vec<Cluster>,
    /// The focused pin (the seed of its cluster) and, once OK is pressed on a cluster, which fanned-out
    /// member is selected.
    focus: Option<String>,
    member: Option<usize>,
    on_pin: Option<Rc<dyn Fn(&Pin)>>,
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
            sky: env_sky().unwrap_or_default(),
            temp_f: None,
            tiles: None,
            skip: std::env::var("NV_WNY_SKIP").map(|v| v.split(',').map(|x| x.trim().to_string()).collect()).unwrap_or_default(),
            pan: (Tween::at_rest(0.0), Tween::at_rest(0.0)),
            pan_now: (0.0, 0.0),
            last_baked: None,
            console: Console::new(),
            on_console: None,
            takeover: Takeover::new(nv::cameras::weather::Severity::Severe, true),
            tour: Tour::new(),
            tour_data: TourData::default(),
            tour_aircraft: Vec::new(),
            card: None,
            temp_watch: nv::cameras::motion::Watched::new(),
            temp_roll: None,
            camera: None,
            on_camera_closed: None,
            on_tour_camera: None,
            tour_camera_event: None,
            tour_opened_camera: false,
            on_stop: None,
            stop_event: None,
            fader: Fader::default(),
            keycard_forced: false,
            sheet: Sheet::new(),
            sheet_rows: std::collections::HashMap::new(),
            on_row: None,
            ticker_on: true,
            tour_on: true,
            ticker: TickerView::default(),
            ticker_last_us: 0,
            hud: None,
            shades: Vec::new(),
            wind: Vec::new(),
            flow: Flow::new(0, 0x5EED),
            flow_quality: 1.0,
            ladder: nv::cameras::perf::Ladder::new(),
            ladder_frames: 0,
            flow_last_ms: 0,
            tracker: Tracker::default(),
            trails: Trails::new(),
            planes: Vec::new(),
            plane_bucket: u64::MAX,
            plane_fixed_s: 0.0,
            pins: Vec::new(),
            pins_generation: 0,
            clusters: StaticCache::new(),
            clusters_last: Vec::new(),
            focus: None,
            member: None,
            on_pin: None,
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
        /// The screen-idle inhibit held while the fullscreen console is up (0 = none).
        pub(super) inhibit: Cell<u32>,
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
                canvas.handle_key(key)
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
            // The pointer: hover moves the focus to the pin under it; a click activates it (a cluster steps in).
            let motion = gtk::EventControllerMotion::new();
            let weak = obj.downgrade();
            motion.connect_motion(move |_, x, y| {
                if let Some(canvas) = weak.upgrade() {
                    canvas.pointer_hover(x, y);
                }
            });
            obj.add_controller(motion);
            let click = gtk::GestureClick::new();
            click.set_button(gdk::BUTTON_PRIMARY);
            let weak = obj.downgrade();
            click.connect_pressed(move |_, _, x, y| {
                if let Some(canvas) = weak.upgrade() {
                    canvas.pointer_click(x, y);
                }
            });
            obj.add_controller(click);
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
            let scope = Scope::new(w as f64, h as f64, st.miles).with_pan(st.pan_now.0, st.pan_now.1);
            let key = StaticKey { w, h, miles_bits: st.miles.to_bits(), night_q: (st.tint.night * 50.0).round() as u32, generation: st.generation, pins_generation: 0, plane_bucket: 0, pan_bits: (st.pan_now.0.to_bits(), st.pan_now.1.to_bits()) };
            let tint = st.tint;
            let skip = st.skip.clone();
            let sk = |n: &str| skip.iter().any(|x| x == n);
            let ctx = obj.pango_context();
            let shades_ref = std::mem::take(&mut st.shades);
            let _renderer = obj.native().and_then(|n| n.renderer());
            let _sf = obj.scale_factor().max(1);
            let frozen_now = self.frozen.get();
            let clock_now = if frozen_now { 0 } else { now_ms() };
            let view_moving = !frozen_now && (st.zoom.animating(clock_now) || !st.pan.0.done(clock_now) || !st.pan.1.done(clock_now));
            // While the view moves the last baked layers are drawn transformed to the new view (no rebuild per frame);
            // at rest they are built (and baked) for exactly this view.
            let (node, xf) = match (&st.last_baked, view_moving) {
                (Some((m0, p0, layers)), true) => {
                    let s0 = Scope::new(w as f64, h as f64, *m0).with_pan(p0.0, p0.1);
                    let r = scope.px_per_mile() / s0.px_per_mile();
                    let ((o0x, o0y), (o1x, o1y)) = (s0.centre(), scope.centre());
                    (layers.clone(), Some((r as f32, (o1x - o0x * r) as f32, (o1y - o0y * r) as f32)))
                }
                _ => {
                    let renderer = obj.native().and_then(|n| n.renderer());
                    let sf = obj.scale_factor().max(1);
                    let layers = st
                        .cache
                        .get_or_build(key, || {
                            let (base, top) = build_static(&scope, ty, tint, &ctx, &shades_ref);
                            let alerts = build_alerts(&scope, ty, tint, &shades_ref);
                            (Layer::bake(renderer.as_ref(), base, w, h, sf), Layer::bake(renderer.as_ref(), top, w, h, sf), Layer::bake(renderer.as_ref(), alerts, w, h, sf))
                        })
                        .clone();
                    st.last_baked = Some((st.miles, st.pan_now, layers.clone()));
                    (layers, None)
                }
            };
            st.shades = shades_ref;
            let draw_layer = |l: &Layer| match xf {
                Some((r, tx, ty_)) => {
                    snapshot.save();
                    snapshot.translate(&graphene::Point::new(tx, ty_));
                    snapshot.scale(r, r);
                    l.draw(snapshot, w, h);
                    snapshot.restore();
                }
                None => l.draw(snapshot, w, h),
            };
            if !sk("static") {
                draw_layer(&node.0);
            }
            if !sk("hatch") && !st.shades.is_empty() {
                // The shaded alert areas breathe very slowly (a baked layer under a changing opacity is nearly free).
                let mut pulse = if self.frozen.get() { 1.0 } else { alert_areas::pulse(now_ms()) };
                // A takeover flashes the shaded area three times.
                if let Some(v) = if self.frozen.get() { st.takeover.view_frozen() } else { st.takeover.view(now_ms() as f64 / 1000.0) } {
                    pulse = pulse.max(v.flash);
                }
                snapshot.push_opacity(pulse);
                draw_layer(&node.2);
                snapshot.pop();
            }
            // The weather, under the roads, towns, pins and aircraft: a faint temperature wash, the radar as the kind's own marks, fog.
            if !sk("radar") {
                let now = if self.frozen.get() { u64::MAX / 2 } else { now_ms() };
                let tiles = Tiles::for_scale(st.tiles.take(), ty.scale);
                weatherlayer::draw_tint(snapshot, w as f64, h as f64, st.temp_f);
                if let Some(radar) = st.radar.as_ref() {
                    // The sweep lights the weather it has just passed (at rest, frozen, there is no sweep to light it).
                    let sweep_now = (!self.frozen.get()).then(|| motion::sweep_deg(now_ms(), (theme::SWEEP_SECS * 1000.0) as u64));
                    radar.draw(snapshot, &scope, now, st.sky, &tiles, sweep_now);
                }
                weatherlayer::draw_fog(snapshot, w as f64, h as f64, st.sky.fog, if self.frozen.get() { 0 } else { now_ms() }, &tiles);
                st.tiles = Some(tiles);
            }
            // The wind: particles drift with the observed wind, between the radar and the scope furniture.
            {
                let want = flow::particle_count(w as f64, h as f64, st.flow_quality);
                if st.flow.particles.len() != want {
                    st.flow.set_count(want);
                }
                if !self.frozen.get() && !st.wind.is_empty() {
                    let now = now_ms();
                    let dt = if st.flow_last_ms == 0 { 0.0 } else { ((now - st.flow_last_ms) as f64 / 1000.0).min(0.1) };
                    st.flow_last_ms = now;
                    let wind = std::mem::take(&mut st.wind);
                    st.flow.step(dt, &wind);
                    st.wind = wind;
                }
                if !sk("flow") {
                    // The owner chose wind arrows (not drifting streaks) for the weather layer.
                    draw_wind_arrows(snapshot, &scope, ty, st.tint, &st.wind);
                }
            }
            if !sk("static") {
                draw_layer(&node.1);
            }
            // Planes advance at 10 fps: the tracker is read once per 100 ms step (or once, frozen).
            let frozen = self.frozen.get();
            let step = if frozen { 0 } else { now_ms() / 100 };
            let plane_s = if frozen { st.plane_fixed_s } else { now_ms() as f64 / 1000.0 };
            if st.plane_bucket != step {
                st.plane_bucket = step;
                st.planes = st.tracker.now(plane_s);
                st.tour_aircraft = st.planes.iter().map(|(a, _)| a.clone()).collect();
                let live: std::collections::HashSet<String> = st.planes.iter().map(|(a, _)| a.hex.clone()).collect();
                let current: Vec<(String, LatLon)> = st.planes.iter().filter(|(a, _)| !a.on_ground).map(|(a, p)| (a.hex.clone(), *p)).collect();
                if !frozen {
                    for (hex, pos) in current {
                        st.trails.record(&hex, pos, plane_s);
                    }
                    st.trails.prune(plane_s, &live);
                }
            }
            let plane_ms = if frozen { st.plane_fixed_s as u64 * 1000 } else { now_ms() };
            if !sk("trails") && st.ladder.trails() {
                draw_trails(snapshot, &scope, ty, st.tint, &st.planes, &st.trails, plane_s);
            }
            // The sweep: one slow turn every 8 s, at rest (a fixed angle) when frozen.
            let sweep = if frozen { SWEEP_REST_DEG } else { motion::sweep_deg(now_ms(), (theme::SWEEP_SECS * 1000.0) as u64) };
            if !sk("sweep") && st.ladder.sweep_glow() {
                draw_sweep(snapshot, &scope, ty, st.tint, sweep);
            }
            // Pins: clustered at this zoom, drawn over the scope furniture and under the labels.
            let pin_key = (w, h, st.miles.to_bits(), st.pins_generation);
            let tile_px = ty.px(nv::cameras::theme::PIN_CAMERA);
            let clusters = {
                let pins_ref = std::mem::take(&mut st.pins);
                let c = st.clusters.get_or_build(pin_key, || pins::cluster(&pins_ref, &scope, tile_px * 1.1, tile_px)).clone();
                st.pins = pins_ref;
                c
            };
            st.clusters_last = clusters.clone();
            let focus_cluster = resolve_focus(&clusters, &st.pins, st.focus.as_deref());
            let pin_ctx = obj.pango_context();
            let pin_measure = st.measure.take().unwrap_or_else(|| CachedMeasure::new(PangoMeasure { ctx: pin_ctx.clone(), face: text::MAP }));
            let anim_now = if self.frozen.get() { 0 } else { now_ms() };
            if !sk("pins") {
                draw_pins(snapshot, &pin_ctx, &pin_measure, &scope, ty, st.tint, &st.pins, &clusters, focus_cluster, st.member, anim_now);
            }
            st.measure = Some(pin_measure);
            if !sk("planes") {
                draw_planes(snapshot, &scope, ty, st.tint, &st.planes, if frozen { 0 } else { plane_ms }, sweep);
            }
            // Labels: towns, road shields and ring distances, all placed by the one placer.
            let measure = st.measure.take().unwrap_or_else(|| CachedMeasure::new(PangoMeasure { ctx: ctx.clone(), face: text::MAP }));
            let lkey = StaticKey { w, h, miles_bits: st.miles.to_bits(), night_q: (st.tint.night * 50.0).round() as u32, generation: st.generation, pins_generation: st.pins_generation, plane_bucket: if st.planes.is_empty() { 0 } else { st.plane_bucket }, pan_bits: (st.pan_now.0.to_bits(), st.pan_now.1.to_bits()) };
            // The pin tiles are reserved, so no town or shield label lands on a pin.
            let reserved: Vec<Rect> = st.clusters_last.iter().map(|c| Rect { x: c.x - tile_px / 2.0, y: c.y - tile_px / 2.0, w: tile_px, h: tile_px }).collect();
            let planes_ref = std::mem::take(&mut st.planes);
            let labels = if sk("labels") || view_moving { None } else { Some(st.label_cache.get_or_build(lkey, || build_labels(&scope, ty, tint, &ctx, &measure, &reserved, &planes_ref)).clone()) };
            st.planes = planes_ref;
            st.measure = Some(measure);
            if let Some(labels) = labels {
                snapshot.append_node(&labels);
            }
            if !sk("radar") {
                if let Some(tiles) = st.tiles.as_ref() {
                    weatherlayer::draw_legend(snapshot, &ctx, w as f64, h as f64, ty, tint, st.sky, tiles);
                }
            }
            // Dynamic layers go here as their items land (radar, trails, sweep, pins, aircraft, labels).
            // The bottom sheet slides up over the map, above the ticker.
            {
                let now = if self.frozen.get() { u64::MAX / 2 } else { now_ms() };
                let empty: Vec<Row> = Vec::new();
                let rows = st.sheet_rows.get(&st.sheet.tab()).unwrap_or(&empty);
                sheetview::draw(snapshot, &obj.pango_context(), &st.sheet, rows, w as f64, h as f64, ty, tint, now);
            }
            // The camera view covers the map between the HUD and the ticker.
            if let Some(cam) = &st.camera {
                let now = if self.frozen.get() { cam.opened_ms + 5_000 } else { now_ms() };
                camviewdraw::draw(snapshot, &obj.pango_context(), cam, w as f64, h as f64, ty, tint, now, chrono::Utc::now().timestamp());
            }
            // The tour's spotlight card.
            if st.camera.is_none() {
            if let Some(cv) = &st.card {
                let now = if self.frozen.get() { cv.started_ms + 5_000 } else { now_ms() };
                // While an alert band is up, the card sits below it.
                let band = if self.frozen.get() { st.takeover.view_frozen() } else { st.takeover.view(now_ms() as f64 / 1000.0) };
                let below = band.map_or(0.0, |v| v.band * ty.px(takeoverview::BAND_PX));
                cardview::draw(snapshot, &obj.pango_context(), cv, w as f64, h as f64, ty, tint, now, below);
            }
            }
            // The key card and hints: on input, naming only the symbols on screen; never over the sheet.
            if !st.sheet.is_open() {
                let now = now_ms();
                let opacity = if st.keycard_forced { 1.0 } else { st.fader.opacity(now) };
                if opacity > 0.01 {
                    let on_window: Vec<&Pin> = st.clusters_last.iter().flat_map(|c| c.members.iter()).filter_map(|&i| st.pins.get(i)).collect();
                    let alert_events: Vec<&str> = st.shades.iter().map(|s| s.event.as_str()).collect();
                    let entries = keycard::entries(&keycard::Visible {
                        pins: &on_window,
                        planes: st.planes.iter().filter(|(a, _)| !a.on_ground).count(),
                        emergency: st.planes.iter().any(|(a, _)| a.emergency),
                        radar: st.radar.is_some(),
                        wind: !st.wind.is_empty(),
                        alerts: &alert_events,
                    });
                    let hint_state = if st.member.is_some() {
                        HintState::ClusterMember
                    } else if st.focus.is_some() {
                        HintState::PinFocused
                    } else {
                        HintState::Map
                    };
                    keycardview::draw(snapshot, &obj.pango_context(), &entries, keycard::hint_line(hint_state), w as f64, h as f64, ty, tint, opacity);
                }
            }
            // The ticker bar along the bottom.
            if st.ticker_on && !sk("ticker") {
                ticker::draw(snapshot, &obj.pango_context(), &st.ticker, w as f64, h as f64, ty, tint);
            }
            // The HUD goes on top of the map.
            if let Some(d) = st.hud.as_ref().filter(|_| !sk("hud")) {
                hud::draw(snapshot, &obj.pango_context(), w as f64, h as f64, ty, tint, d, !st.sheet.is_open(), &hud::TempFx { flash: st.temp_watch.flash_at(now_ms(), theme::DUR_FLASH), arrow: st.temp_watch.arrow_at(now_ms(), theme::TREND_ARROW_SECS as u64 * 1000), roll: st.temp_roll.as_ref().map(|(o, n, t)| (o.clone(), n.clone(), now_ms().saturating_sub(*t))) });
            }
            // The takeover band, over the HUD's lower edge.
            if let Some(v) = if self.frozen.get() { st.takeover.view_frozen() } else { st.takeover.view(now_ms() as f64 / 1000.0) } {
                takeoverview::draw(snapshot, &obj.pango_context(), &v, w as f64, ty, tint);
            }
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
                // About once a second the ladder reads the meter and may drop (or restore) glow, trails and particles.
                st.ladder_frames += 1;
                if st.ladder_frames >= 60 {
                    st.ladder_frames = 0;
                    let meter = st.meter.clone();
                    if st.ladder.check(&meter).is_some() {
                        st.flow_quality = st.ladder.flow_quality();
                    }
                }
                st.miles = st.zoom.shown(now);
                // The ticker scrolls with the frame clock (not while frozen).
                let dt = if st.ticker_last_us == 0 { 0.0 } else { ((clock.frame_time() - st.ticker_last_us) as f64 / 1_000_000.0).clamp(0.0, 0.1) };
                st.ticker_last_us = clock.frame_time();
                if !imp.frozen.get() {
                    let ty = Type::for_output(w.height());
                    st.ticker.tick(&w.pango_context(), ty, dt, now);
                }
                st.pan_now = (st.pan.0.value(now), st.pan.1.value(now));
                if !imp.frozen.get() {
                    st.tour_step(now);
                    for ev in st.takeover.advance(now as f64 / 1000.0) {
                        let _ = ev; // the tour already carries on from the interrupt
                    }
                }
                imp.continuous.get() || st.zoom.animating(now) || st.sheet.animating(now) || st.fader.animating(now) || !st.pan.0.done(now) || !st.pan.1.done(now) || st.takeover.is_active() || st.temp_watch.flash_at(now, theme::DUR_FLASH) > 0.0 || st.temp_roll.as_ref().is_some_and(|r| now.saturating_sub(r.2) < theme::DUR_ROLL as u64)
            };
            w.deliver_tour_camera();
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
        self.recentre();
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

    /// One key press, as the keyboard controller and the demo's scripted keys both deliver it: the fullscreen
    /// console first, then the sheet, then the map. `Stop` means it was used.
    pub fn handle_key(&self, key: gdk::Key) -> glib::Propagation {
        let canvas = self;
        // In the fullscreen console only the tour controls stay; any other key leaves and is consumed.
        let ckey = match key {
            gdk::Key::space | gdk::Key::AudioPlay | gdk::Key::AudioPause => console::Key::PlayPause,
            gdk::Key::Right | gdk::Key::AudioNext => console::Key::Skip,
            _ => console::Key::Other,
        };
        if canvas.console_key(ckey) {
            return glib::Propagation::Stop;
        }
        if canvas.camera_view_open() {
            // The camera view: Back, OK or Menu close it; nothing else reaches the map underneath.
            if matches!(key, gdk::Key::Escape | gdk::Key::BackSpace | gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::m | gdk::Key::M) {
                canvas.hide_camera_view();
            }
            return glib::Propagation::Stop;
        }
        if key == gdk::Key::F3 {
            canvas.console_toggle();
            return glib::Propagation::Stop;
        }
        {
            let mut st = canvas.imp().state.borrow_mut();
            st.ticker.pause(now_ms());
            st.fader.touch(now_ms());
            st.tour.input(now_ms());
            st.card = None;
        }
        if key == gdk::Key::space {
            canvas.tour_toggle();
            return glib::Propagation::Stop;
        }
        canvas.ensure_tick();
        // The bottom sheet gets its keys first: M, the function keys (the colour keys), and every
        // navigation key while it is open.
        let sheet_key = match key {
            gdk::Key::m | gdk::Key::M => Some(sheet::Key::Menu),
            gdk::Key::F1 => Some(sheet::Key::Red),
            gdk::Key::F2 => Some(sheet::Key::Green),
            gdk::Key::F4 => Some(sheet::Key::Blue),
            gdk::Key::Left => Some(sheet::Key::Left),
            gdk::Key::Right => Some(sheet::Key::Right),
            gdk::Key::Up => Some(sheet::Key::Up),
            gdk::Key::Down => Some(sheet::Key::Down),
            gdk::Key::Return | gdk::Key::KP_Enter => Some(sheet::Key::Ok),
            gdk::Key::Escape | gdk::Key::BackSpace => Some(sheet::Key::Back),
            _ => None,
        };
        if let Some(k) = sheet_key {
            if canvas.sheet_key(k) {
                return glib::Propagation::Stop;
            }
        }
        match key {
            gdk::Key::i | gdk::Key::I => {
                canvas.open_story();
            }
            gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => canvas.zoom_step(true),
            gdk::Key::minus | gdk::Key::underscore | gdk::Key::KP_Subtract => canvas.zoom_step(false),
            gdk::Key::z | gdk::Key::Z => canvas.zoom_cycle(),
            gdk::Key::Up => canvas.pin_move(Dir::Up),
            gdk::Key::Down => canvas.pin_move(Dir::Down),
            gdk::Key::Left => canvas.pin_move(Dir::Left),
            gdk::Key::Right => canvas.pin_move(Dir::Right),
            gdk::Key::Return | gdk::Key::KP_Enter => canvas.pin_activate(),
            gdk::Key::Escape if canvas.pin_back() => {}
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }

    // ---- camera view ------------------------------------------------------------------------

    /// Open the camera view for a camera: its facts, where it is, and how often its picture refreshes.
    pub fn show_camera_view(&self, title: &str, lines: Vec<(String, String)>, pos: nv::cameras::geo::LatLon, every_secs: f64) {
        {
            let mut st = self.imp().state.borrow_mut();
            st.camera = Some(camviewdraw::CameraView { title: title.to_string(), lines, pos, every_secs, opened_ms: now_ms(), tex: None, prev: None, tex_ms: 0, tex_unix: None, failures: 0 });
        }
        self.ensure_tick();
        self.set_continuous(true);
        self.queue_draw();
    }

    /// A new picture for the open camera (the old one fades out under it). `None` counts a failed fetch.
    pub fn set_camera_picture(&self, tex: Option<gdk::Texture>) {
        let mut st = self.imp().state.borrow_mut();
        if let Some(cam) = st.camera.as_mut() {
            match tex {
                Some(t) => {
                    cam.prev = cam.tex.take();
                    cam.tex = Some(t);
                    cam.tex_ms = now_ms();
                    cam.tex_unix = Some(chrono::Utc::now().timestamp());
                    cam.failures = 0;
                }
                None => cam.failures += 1,
            }
        }
        drop(st);
        self.queue_draw();
    }

    pub fn camera_view_open(&self) -> bool {
        self.imp().state.borrow().camera.is_some()
    }

    pub fn hide_camera_view(&self) {
        let cb = {
            let mut st = self.imp().state.borrow_mut();
            st.camera.take();
            st.on_camera_closed.clone()
        };
        if let Some(cb) = cb {
            cb();
        }
        self.queue_draw();
    }

    /// Told whenever a stop is shown (the tour moving on, or a pin picked): the aircraft panel follows the focus with it.
    pub fn connect_stop_changed(&self, f: impl Fn(&Stop) + 'static) {
        self.imp().state.borrow_mut().on_stop = Some(Rc::new(f));
    }

    /// Told when the tour arrives at a camera stop: open that camera's picture in the camera window.
    pub fn connect_tour_camera(&self, f: impl Fn(&str) + 'static) {
        self.imp().state.borrow_mut().on_tour_camera = Some(Rc::new(f));
    }

    /// Pass a tour stop change on to the host: a camera stop opens the camera window; moving on to any other stop closes a
    /// window the tour opened (one you opened yourself stays until you close it).
    fn deliver_tour_camera(&self) {
        let (stop_event, stop_cb) = {
            let mut st = self.imp().state.borrow_mut();
            (st.stop_event.take(), st.on_stop.clone())
        };
        if let (Some(stop), Some(cb)) = (stop_event, stop_cb) {
            cb(&stop);
        }
        let (event, cb, opened) = {
            let mut st = self.imp().state.borrow_mut();
            (st.tour_camera_event.take(), st.on_tour_camera.clone(), st.tour_opened_camera)
        };
        match event {
            Some(Some(id)) => {
                if let Some(cb) = cb {
                    cb(&id);
                    self.imp().state.borrow_mut().tour_opened_camera = true;
                }
            }
            Some(None) if opened => {
                self.imp().state.borrow_mut().tour_opened_camera = false;
                self.hide_camera_view();
            }
            _ => {}
        }
    }

    /// Told when the camera view closes (stop fetching its pictures).
    pub fn connect_camera_closed(&self, f: impl Fn() + 'static) {
        self.imp().state.borrow_mut().on_camera_closed = Some(Rc::new(f));
    }

    // ---- fullscreen console ----------------------------------------------------------------

    /// Told when the console goes up (true) or down (false), after the window has been changed.
    pub fn connect_console(&self, f: impl Fn(bool) + 'static) {
        self.imp().state.borrow_mut().on_console = Some(Rc::new(f));
    }

    pub fn is_console(&self) -> bool {
        self.imp().state.borrow().console.is_on()
    }

    /// F3 / Yellow / the Menu tile: up if down, down if up.
    pub fn console_toggle(&self) {
        if self.is_console() {
            self.leave_console();
        } else {
            self.enter_console();
        }
    }

    fn enter_console(&self) {
        if self.imp().state.borrow().sheet.is_open() {
            self.sheet_key(sheet::Key::Back);
        }
        {
            let mut st = self.imp().state.borrow_mut();
            let off = st.tour.is_off();
            if st.console.enter(off).force_tour_on {
                st.tour.start(now_ms());
                st.tour_on = true;
            }
        }
        self.apply_console_window(true);
        self.ensure_tick();
        self.queue_draw();
    }

    fn leave_console(&self) {
        {
            let mut st = self.imp().state.borrow_mut();
            if st.console.leave().restore_tour_off {
                st.tour.stop(now_ms());
                st.tour_on = false;
                st.card = None;
            }
        }
        self.apply_console_window(false);
        self.queue_draw();
    }

    /// A key while the console may be up. True when the console took it (the key is then not the map's).
    fn console_key(&self, k: console::Key) -> bool {
        let outcome = self.imp().state.borrow().console.key(k);
        match outcome {
            console::Outcome::NotOn => false,
            console::Outcome::TourToggle => {
                self.tour_toggle();
                true
            }
            console::Outcome::TourSkip => {
                self.imp().state.borrow_mut().tour_skip(now_ms());
                self.deliver_tour_camera();
                self.ensure_tick();
                self.queue_draw();
                true
            }
            console::Outcome::Leave => {
                self.leave_console();
                true
            }
        }
    }

    /// Fullscreen, no pointer and a kept-awake screen while up; all of it undone on the way down.
    fn apply_console_window(&self, on: bool) {
        let win = self.root().and_then(|r| r.downcast::<gtk::Window>().ok());
        let app = gtk::gio::Application::default().and_then(|a| a.downcast::<gtk::Application>().ok());
        if on {
            if self.imp().inhibit.get() == 0 {
                if let (Some(app), Some(win)) = (&app, &win) {
                    self.imp().inhibit.set(app.inhibit(Some(win), gtk::ApplicationInhibitFlags::IDLE, Some("WNY Now fullscreen console")));
                }
            }
            self.set_cursor_from_name(Some("none"));
            if let Some(win) = &win {
                win.fullscreen();
            }
        } else {
            self.set_cursor(None);
            let cookie = self.imp().inhibit.replace(0);
            if cookie != 0 {
                if let Some(app) = &app {
                    app.uninhibit(cookie);
                }
            }
            if let Some(win) = &win {
                win.unfullscreen();
            }
        }
        let cb = self.imp().state.borrow().on_console.clone();
        if let Some(cb) = cb {
            cb(on);
        }
    }

    // ---- alert pipeline -------------------------------------------------------------------

    /// A fetched alert round (see `cameras::alerts`): shades the map, feeds the tour and the cards, and announces each
    /// new Severe or Extreme alert once (the band, the flashing area, a tour stop on it, and the chime when enabled).
    /// The first round only records what is already in force. Call it only with a round that was fetched.
    pub fn set_alert_round(&self, round: &Round) {
        self.set_alerts(&round.land);
        let chime = {
            let mut st = self.imp().state.borrow_mut();
            st.tour_data.alerts = round.land.clone();
            let now = now_ms();
            let mut chime = false;
            for ev in st.takeover.observe(now as f64 / 1000.0, &round.banners()) {
                if let AlertEvent::Started { banner, chime: c } = ev {
                    chime |= c;
                    // A land alert becomes a tour stop (a lake-effect one gets its own); marine and IPAWS only band.
                    if let Some(id) = banner.alert_id.as_deref().filter(|_| !st.tour.is_off()) {
                        let stop = match round.land.iter().find(|a| a.id == id) {
                            Some(a) if nv::cameras::weather::is_lake_effect(a) => Stop::LakeEffect,
                            Some(_) => Stop::Alert(id.to_string()),
                            None => continue,
                        };
                        st.tour.interrupt(stop.clone(), 18_000, now);
                        st.show_stop(&stop, now, theme::DUR_FLY);
                    }
                }
            }
            chime
        };
        if chime {
            super::chime::play();
        }
        self.ensure_tick();
        self.queue_draw();
    }

    /// The chime on or off (Settings).
    pub fn set_chime_enabled(&self, on: bool) {
        self.imp().state.borrow_mut().takeover.chime_on = on;
    }

    // ---- tour ----------------------------------------------------------------------------

    /// The lake-effect band words for the lake-effect card (None: no band found).
    pub fn set_lake_band(&self, band: Option<String>) {
        self.imp().state.borrow_mut().tour_data.lake_band = band;
    }

    /// What the tour plans from (alerts, bridge waits, cameras, headlines, the summary, the weather).
    pub fn set_tour_data(&self, data: TourData) {
        self.imp().state.borrow_mut().tour_data = data;
    }

    /// Switch the tour off or back on (Space, the Menu's Tour tile). Off, the card goes and the view stays.
    pub fn tour_toggle(&self) {
        {
            let mut st = self.imp().state.borrow_mut();
            st.tour.toggle(now_ms());
            st.tour_on = !st.tour.is_off();
            if st.tour.is_off() {
                st.card = None;
            }
        }
        self.ensure_tick();
        self.queue_draw();
    }

    /// The map was opened: the tour starts again from its first stop (unless it was switched off).
    pub fn tour_restart(&self) {
        {
            let mut st = self.imp().state.borrow_mut();
            st.tour.restart();
            st.tour_on = !st.tour.is_off();
            st.card = None;
        }
        self.ensure_tick();
        self.queue_draw();
    }

    pub fn is_touring(&self) -> bool {
        self.imp().state.borrow().tour.is_touring()
    }

    /// Show a stop now, without waiting for its turn (screenshots; `instant` skips the flight).
    pub fn show_stop(&self, stop: &Stop, instant: bool) {
        {
            let mut st = self.imp().state.borrow_mut();
            st.show_stop(stop, now_ms(), if instant { 0 } else { theme::DUR_FLY });
            st.tour.input(now_ms());
        }
        if !instant {
            self.ensure_tick();
        }
        self.deliver_tour_camera();
        self.queue_draw();
    }

    /// Fly the view back to Buffalo (the user took over and zoomed).
    pub fn recentre(&self) {
        {
            let mut st = self.imp().state.borrow_mut();
            let now = now_ms();
            st.pan.0 = st.pan.0.retarget(0.0, now, theme::DUR_ZOOM, Ease::InOutCubic);
            st.pan.1 = st.pan.1.retarget(0.0, now, theme::DUR_ZOOM, Ease::InOutCubic);
        }
        self.ensure_tick();
    }

    // ---- key card ------------------------------------------------------------------------

    /// Show the key card and hints regardless of input (screenshots).
    pub fn set_keycard_forced(&self, on: bool) {
        self.imp().state.borrow_mut().keycard_forced = on;
        self.queue_draw();
    }

    // ---- bottom sheet --------------------------------------------------------------------

    /// What a tab lists (see `cameras::sheet_rows::rows_for`). The sheet's row count follows.
    pub fn set_sheet_rows(&self, tab: Tab, rows: Vec<Row>) {
        {
            let mut st = self.imp().state.borrow_mut();
            let n = sheet_rows::selectable(&rows).len();
            st.sheet_rows.insert(tab, rows);
            if st.sheet.tab() == tab {
                st.sheet.set_rows(n);
            }
        }
        self.queue_draw();
    }

    /// Called with the tab and row index when OK is pressed on a list row.
    pub fn connect_sheet_row(&self, f: impl Fn(Tab, usize) + 'static) {
        self.imp().state.borrow_mut().on_row = Some(Rc::new(f));
    }

    pub fn show_sheet(&self, tab: Tab) {
        {
            let mut st = self.imp().state.borrow_mut();
            let now = if self.imp().frozen.get() { 0 } else { now_ms() };
            st.sheet.show(tab, now);
            let n = st.sheet_rows.get(&tab).map(|r| sheet_rows::selectable(r).len()).unwrap_or(0);
            st.sheet.set_rows(n);
        }
        self.ensure_tick();
        self.queue_draw();
    }

    pub fn hide_sheet(&self) {
        self.imp().state.borrow_mut().sheet.hide(now_ms());
        self.ensure_tick();
        self.queue_draw();
    }

    pub fn sheet_open(&self) -> bool {
        self.imp().state.borrow().sheet.is_open()
    }

    pub fn sheet_tab(&self) -> Tab {
        self.imp().state.borrow().sheet.tab()
    }

    pub fn set_ticker_visible(&self, on: bool) {
        self.imp().state.borrow_mut().ticker_on = on;
        self.queue_draw();
    }

    pub fn ticker_visible(&self) -> bool {
        self.imp().state.borrow().ticker_on
    }

    pub fn tour_on(&self) -> bool {
        self.imp().state.borrow().tour_on
    }

    /// Feed a key to the sheet. Returns whether the sheet used it (false: it belongs to the map).
    pub fn sheet_key(&self, k: sheet::Key) -> bool {
        let (out, tab_rows, action, row) = {
            let mut st = self.imp().state.borrow_mut();
            let out = st.sheet.key(k, if self.imp().frozen.get() { 0 } else { now_ms() });
            let tab = st.sheet.tab();
            let n = st.sheet_rows.get(&tab).map(|r| sheet_rows::selectable(r).len()).unwrap_or(0);
            if st.sheet.is_open() && tab != Tab::Menu {
                st.sheet.set_rows(n);
            }
            let action = if let sheet::Out::Action(a) = out { Some(a) } else { None };
            let row = if let sheet::Out::Row(r) = out { Some((tab, r, st.on_row.clone())) } else { None };
            (out, n, action, row)
        };
        let _ = tab_rows;
        if let Some(a) = action {
            match a {
                Action::ZoomCycle => self.zoom_cycle(),
                Action::GoHome => self.focus_pin("home"),
                Action::TickerToggle => {
                    let on = !self.imp().state.borrow().ticker_on;
                    self.set_ticker_visible(on);
                }
                Action::TourToggle => self.tour_toggle(),
                Action::Fullscreen => self.console_toggle(),
                Action::OpenTab(_) => {}
            }
        }
        if let Some((tab, r, Some(cb))) = row {
            cb(tab, r);
        }
        self.ensure_tick();
        self.queue_draw();
        out != sheet::Out::Pass
    }

    // ---- ticker --------------------------------------------------------------------------

    /// The alerts and headlines to scroll (ordered: see `chyron::order`). A fresh list replaces the old at the
    /// next wrap of the scroll, never under the reader's eyes.
    pub fn set_ticker_items(&self, items: Vec<nv::cameras::chyron::Item>) {
        self.imp().state.borrow_mut().ticker.set_items(items);
        self.queue_draw();
    }

    /// A publisher's logo, decoded to RGBA, for the ticker's bug.
    pub fn set_ticker_logo(&self, source: &str, w: u32, h: u32, rgba: Vec<u8>) {
        self.imp().state.borrow_mut().ticker.set_logo(source, w, h, rgba);
        self.queue_draw();
    }

    /// The story at the left of the ticker, if it has a web address.
    pub fn current_story_url(&self) -> Option<String> {
        let ty = Type::for_output(self.height());
        self.imp().state.borrow().ticker.current_story_url(self.width() as f64, ty)
    }

    /// Open the current story in the browser (only http(s) addresses are ever opened).
    pub fn open_story(&self) -> bool {
        match self.current_story_url() {
            Some(u) => gtk::gio::AppInfo::launch_default_for_uri(&u, None::<&gtk::gio::AppLaunchContext>).is_ok(),
            None => false,
        }
    }

    // ---- HUD -----------------------------------------------------------------------------

    /// The HUD's current data (the demo's `warm` script action nudges the temperature through it).
    pub fn hud_data(&self) -> Option<HudData> {
        self.imp().state.borrow().hud.clone()
    }

    /// Set what the top HUD shows.
    pub fn set_hud(&self, data: HudData) {
        {
            let mut st = self.imp().state.borrow_mut();
            if let Some(f) = data.conditions.as_ref().and_then(|c| c.temp_f) {
                // Half a degree is sensor noise, not a change.
                if st.temp_watch.observe(f, now_ms(), 0.5) {
                    let old = st.hud.as_ref().and_then(|h| h.conditions.as_ref()).and_then(nv::cameras::hud::temperature).map(|t| t.0);
                    let new = data.conditions.as_ref().and_then(nv::cameras::hud::temperature).map(|t| t.0);
                    st.temp_roll = old.zip(new).filter(|(o, n)| o != n).map(|(o, n)| (o, n, now_ms()));
                    drop(st);
                    self.ensure_tick();
                    st = self.imp().state.borrow_mut();
                }
            }
            st.hud = Some(data);
        }
        self.queue_draw();
    }

    // ---- alerts --------------------------------------------------------------------------

    /// The active alerts to shade on the map (the one alert pipeline's list, W987): each in its NWS hazard
    /// colour over its polygon, or the counties and lake zones it names.
    pub fn set_alerts(&self, alerts: &[Alert]) {
        self.imp().state.borrow_mut().shades = alert_areas::shades(alerts, terrain::get());
        self.invalidate_static();
    }

    /// How many alert areas are shaded.
    pub fn shaded_alerts(&self) -> usize {
        self.imp().state.borrow().shades.len()
    }

    // ---- wind ----------------------------------------------------------------------------

    /// The wind observations the particles follow (see `cameras::flow::samples_from`). When the canvas is
    /// frozen the swarm is advanced a fixed amount at once so a screenshot shows streaks spread over the scope.
    pub fn set_wind(&self, samples: Vec<flow::Sample>) {
        {
            let mut st = self.imp().state.borrow_mut();
            st.wind = samples;
            if self.imp().frozen.get() && !st.wind.is_empty() {
                let want = flow::particle_count(self.width().max(1280) as f64, self.height().max(720) as f64, st.flow_quality);
                st.flow.set_count(want);
                let wind = std::mem::take(&mut st.wind);
                for _ in 0..60 {
                    st.flow.step(0.1, &wind);
                }
                st.wind = wind;
            }
        }
        self.queue_draw();
    }

    /// The share of the full particle count to run, 0.0 to 1.0 (the adaptive quality ladder turns it down).
    pub fn set_flow_quality(&self, q: f64) {
        self.imp().state.borrow_mut().flow_quality = q.clamp(0.0, 1.0);
        self.queue_draw();
    }

    // ---- aircraft ------------------------------------------------------------------------

    /// A fresh poll of the planes (adsb.fi / adsb.lol). `seed_history` fills in each new plane's last
    /// minutes by flying it backwards along its heading, so a trail shows at once (screenshots, a map
    /// that has only just started); live use leaves it off and the trails build as planes are watched.
    pub fn set_aircraft(&self, list: Vec<Aircraft>, seed_history: bool) {
        {
            let mut st = self.imp().state.borrow_mut();
            let now_s = if self.imp().frozen.get() { st.plane_fixed_s } else { now_ms() as f64 / 1000.0 };
            if seed_history {
                for a in &list {
                    st.trails.seed_backwards(a, now_s, 150.0);
                }
            }
            st.tracker.update(list, now_s);
            st.plane_bucket = u64::MAX;
        }
        self.queue_draw();
    }

    /// While frozen, the instant (in seconds) the planes are shown at; set before `set_aircraft`.
    pub fn set_plane_clock(&self, seconds: f64) {
        self.imp().state.borrow_mut().plane_fixed_s = seconds;
    }

    // ---- pins ----------------------------------------------------------------------------

    /// Replace the pins on the map (cameras, bridges, feeds, Home, notable conditions).
    pub fn set_pins(&self, pins: Vec<Pin>) {
        {
            let mut st = self.imp().state.borrow_mut();
            st.pins = pins;
            st.pins_generation = st.pins_generation.wrapping_add(1);
            if st.focus.as_ref().is_some_and(|id| !st.pins.iter().any(|p| &p.id == id)) {
                st.focus = None;
                st.member = None;
            }
        }
        self.queue_draw();
    }

    /// Called with the pin when OK is pressed on it.
    pub fn connect_pin_activated(&self, f: impl Fn(&Pin) + 'static) {
        self.imp().state.borrow_mut().on_pin = Some(Rc::new(f));
    }

    /// The pin the cursor is on (the selected member while a cluster is fanned out).
    pub fn focused_pin(&self) -> Option<Pin> {
        let st = self.imp().state.borrow();
        let clusters = st.clusters_snapshot();
        let ci = resolve_focus(&clusters, &st.pins, st.focus.as_deref())?;
        let c = &clusters[ci];
        let idx = st.member.map(|m| c.members[m % c.members.len()]).unwrap_or(c.members[0]);
        st.pins.get(idx).cloned()
    }

    /// Put the cursor on a pin by id (the tour, the menu's distance list).
    pub fn focus_pin(&self, id: &str) {
        {
            let mut st = self.imp().state.borrow_mut();
            if st.pins.iter().any(|p| p.id == id) {
                st.focus = Some(id.to_string());
                st.member = None;
            }
        }
        self.queue_draw();
    }

    /// Arrow keys: move the cursor to the nearest pin that way; inside a fanned-out cluster, step round it.
    pub fn pin_move(&self, dir: Dir) {
        {
            let mut st = self.imp().state.borrow_mut();
            let clusters = st.clusters_snapshot();
            if clusters.is_empty() {
                return;
            }
            let cur = resolve_focus(&clusters, &st.pins, st.focus.as_deref());
            match (cur, st.member) {
                (Some(ci), Some(m)) => {
                    let n = clusters[ci].members.len();
                    let next = if matches!(dir, Dir::Left | Dir::Up) { (m + n - 1) % n } else { (m + 1) % n };
                    st.member = Some(next);
                }
                (Some(ci), None) => {
                    let pts: Vec<(f64, f64)> = clusters.iter().map(|c| (c.x, c.y)).collect();
                    if let Some(j) = pins::nav(&pts, ci, dir) {
                        st.focus = Some(st.pins[clusters[j].members[0]].id.clone());
                    }
                }
                (None, _) => {
                    // The first press lands on the most important pin nearest the centre.
                    let (cx, cy) = (self.width() as f64 / 2.0, self.height() as f64 / 2.0);
                    let best = clusters.iter().enumerate().min_by(|a, b| {
                        let da = (a.1.x - cx).hypot(a.1.y - cy) - st.pins[a.1.members[0]].kind.priority() as f64 * 40.0;
                        let db = (b.1.x - cx).hypot(b.1.y - cy) - st.pins[b.1.members[0]].kind.priority() as f64 * 40.0;
                        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                    });
                    if let Some((j, _)) = best {
                        st.focus = Some(st.pins[clusters[j].members[0]].id.clone());
                    }
                }
            }
        }
        self.queue_draw();
    }

    /// The cluster under a point, within a tile's reach.
    fn cluster_at(&self, x: f64, y: f64) -> Option<usize> {
        let st = self.imp().state.borrow();
        let reach = Type::for_output(self.height()).px(30.0);
        st.clusters_snapshot()
            .iter()
            .enumerate()
            .map(|(i, c)| (i, (c.x - x).hypot(c.y - y)))
            .filter(|(_, d)| *d <= reach)
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(i, _)| i)
    }

    /// Mouse over a pin: it takes the focus (nothing opens). Off the sheet only; the sheet owns the lower part.
    pub fn pointer_hover(&self, x: f64, y: f64) {
        if self.sheet_open() || self.is_console() {
            return;
        }
        let Some(ci) = self.cluster_at(x, y) else { return };
        {
            let mut st = self.imp().state.borrow_mut();
            let clusters = st.clusters_snapshot();
            let id = st.pins[clusters[ci].members[0]].id.clone();
            if st.focus.as_deref() == Some(id.as_str()) {
                return;
            }
            st.focus = Some(id);
            st.member = None;
        }
        self.queue_draw();
    }

    /// A click: on a pin, the same as OK on it; elsewhere, drop the cursor. In the fullscreen console any click leaves it.
    pub fn pointer_click(&self, x: f64, y: f64) {
        self.grab_focus();
        if self.is_console() {
            self.console_toggle();
            return;
        }
        if self.sheet_open() {
            return;
        }
        match self.cluster_at(x, y) {
            Some(_) => {
                self.pointer_hover(x, y);
                self.pin_activate();
            }
            None => {
                self.pin_back();
            }
        }
    }

    /// OK: on a single pin, activate it; on a cluster, step into it; on a fanned-out member, activate it.
    pub fn pin_activate(&self) {
        let (pin, cb) = {
            let mut st = self.imp().state.borrow_mut();
            let clusters = st.clusters_snapshot();
            let Some(ci) = resolve_focus(&clusters, &st.pins, st.focus.as_deref()) else { return };
            let c = &clusters[ci];
            if c.is_single() {
                (st.pins.get(c.members[0]).cloned(), st.on_pin.clone())
            } else if let Some(m) = st.member {
                (st.pins.get(c.members[m % c.members.len()]).cloned(), st.on_pin.clone())
            } else {
                st.member = Some(0);
                (None, None)
            }
        };
        if let (Some(pin), Some(cb)) = (pin, cb) {
            cb(&pin);
        }
        self.queue_draw();
    }

    /// Back: leave a fanned-out cluster, else drop the cursor. Returns whether it did anything.
    pub fn pin_back(&self) -> bool {
        let changed = {
            let mut st = self.imp().state.borrow_mut();
            if st.member.is_some() {
                st.member = None;
                true
            } else if st.focus.is_some() {
                st.focus = None;
                true
            } else {
                false
            }
        };
        if changed {
            self.queue_draw();
        }
        changed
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

    /// What the weather marks show: the kind of precipitation and the fog from the station's report, and its temperature.
    pub fn set_sky(&self, sky: Sky, temp_f: Option<f64>) {
        {
            let mut st = self.imp().state.borrow_mut();
            st.sky = env_sky().unwrap_or(sky);
            st.temp_f = temp_f;
        }
        self.queue_draw();
    }

    /// How many radar frames are loaded.
    pub fn radar_frames(&self) -> usize {
        self.imp().state.borrow().radar.as_ref().map(|r| r.frames()).unwrap_or(0)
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
fn build_static(scope: &Scope, ty: Type, tint: Tint, ctx: &gtk::pango::Context, _shades: &[Shade]) -> (gsk::RenderNode, gsk::RenderNode) {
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
    // Everything above is the base: the weather is drawn over it, then the rest (the roads, the veil, the rings and
    // the scope furniture) on top, so the radar is dimmed outside the scope like everything else.
    let base = snap.to_node().expect("the base layer draws something");
    let snap = gtk::Snapshot::new();
    // Roads go on the top layer, over the weather.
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
fn build_labels(scope: &Scope, ty: Type, tint: Tint, ctx: &gtk::pango::Context, measure: &CachedMeasure<PangoMeasure>, reserved: &[Rect], planes: &[(Aircraft, LatLon)]) -> gsk::RenderNode {
    let snap = gtk::Snapshot::new();
    let margin = ty.space(1.0);
    let mut items: Vec<placer::Item> = Vec::new();
    // What each item is, to draw it the right way after placement.
    enum Kind {
        Ring,
        Shield,
        Town(u8),
        Plane { emergency: bool, ft: Option<i64> },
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
    for (a, pos) in planes {
        if a.on_ground {
            continue;
        }
        let (x, y) = scope.to_px(*pos);
        if !scope.on_window(x, y, -margin) {
            continue;
        }
        let trend = aircraft::trend(a);
        let label = format!("{} {}{}", a.callsign, aircraft::altitude_label(a), trend);
        let class = if a.emergency { Class::Emergency } else { Class::Aircraft };
        items.push(placer::Item::beside(class, &label, ty.px(theme::SZ_MAP - 3.0), x, y));
        kinds.push(Kind::Plane { emergency: a.emergency, ft: a.altitude_ft });
    }
    let placed = placer::place(&items, (0.0, 0.0, scope.w, scope.h), reserved, measure);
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
            Kind::Plane { emergency, ft } => {
                let col = if *emergency { c(theme::EMERGENCY) } else { theme::altitude_colour(*ft) };
                draw_text(&snap, ctx, &item.text, item.size_px, r.x + pad, r.y, rgba(tint.apply(col), 1.0), halo);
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

/// NV_WNY_SKY=rain|snow|ice|fog forces the kind of weather drawn (to see each look without waiting for it).
fn env_sky() -> Option<Sky> {
    use nv::cameras::precip::Precip;
    let v = std::env::var("NV_WNY_SKY").ok()?;
    Some(match v.as_str() {
        "rain" => Sky { precip: Precip::Rain, fog: 0.0 },
        "snow" => Sky { precip: Precip::Snow, fog: 0.0 },
        "ice" => Sky { precip: Precip::Ice, fog: 0.0 },
        "fog" => Sky { precip: Precip::Rain, fog: 0.9 },
        _ => return None,
    })
}

impl State {
    /// The clusters computed for the last frame (empty before the first draw).
    fn clusters_snapshot(&self) -> Vec<Cluster> {
        self.clusters_last.clone()
    }
}

/// Which cluster holds the focused pin.
fn resolve_focus(clusters: &[Cluster], pins: &[Pin], focus: Option<&str>) -> Option<usize> {
    let id = focus?;
    clusters.iter().position(|c| c.members.iter().any(|&i| pins[i].id == id))
}

// ---- pins ----------------------------------------------------------------------------------------

/// The chamfered tile behind a pin's icon.
fn draw_tile(snap: &gtk::Snapshot, cx: f64, cy: f64, size: f64, ty: Type, fill: gdk::RGBA, edge: gdk::RGBA, edge_w: f64) {
    let path = chamfer_path(cx - size / 2.0, cy - size / 2.0, size, size, ty.chamfer_tile() * 0.7);
    snap.append_fill(&path, gsk::FillRule::Winding, &fill);
    snap.append_stroke(&path, &gsk::Stroke::new(edge_w as f32), &edge);
}

fn draw_pin(snap: &gtk::Snapshot, pin: &Pin, cx: f64, cy: f64, ty: Type, tint: Tint, now_ms: u64) {
    let size = ty.px(pin.kind.tile_px());
    let dim = pin.kind.is_dim();
    let stale = !pin.live && !dim;
    let col = |hex: u32| tint.apply(c(hex));
    // Meaning-bearing colours: flight category for airports, amber for a quake; otherwise the accent.
    let accent = match &pin.kind {
        Kind::Airport(cat) => tint.apply(theme::flight_category(cat).unwrap_or_else(|| c(theme::ACCENT))),
        Kind::Quake => col(theme::STATE_STALE),
        Kind::Gauge(_) => col(theme::STATE_STALE),
        _ => col(theme::ACCENT),
    };
    let body = if dim { 0.7 } else if stale { 0.6 } else { 0.92 };
    // A live pin breathes a ring out from its edge.
    if pin.live && !dim && now_ms > 0 {
        let (grow, a) = motion::breath(now_ms, (theme::BREATH_SECS * 1000.0) as u64);
        let r = size / 2.0 * grow * 1.15;
        snap.append_stroke(&circle_path(cx, cy, r), &gsk::Stroke::new(ty.hairline() as f32), &rgba(accent, a));
    }
    draw_tile(snap, cx, cy, size, ty, rgba(col(theme::BG_PANEL), body), rgba(accent, if dim { 0.35 } else { 0.55 }), ty.hairline());
    let ink = if dim { rgba(col(theme::TEXT_SECONDARY), 0.85) } else { rgba(accent, if stale { 0.7 } else { 1.0 }) };
    let _ = ink;
    let icon_colour = if dim { col(theme::TEXT_SECONDARY) } else if matches!(pin.kind, Kind::Camera(_) | Kind::Border | Kind::Home) { col(theme::TEXT_PRIMARY) } else { accent };
    icons::draw(snap, &Spec::new(pin.kind.icon(), (size * 0.62).round() as u32, icon_colour).alpha(if dim { 0.85 } else if stale { 0.7 } else { 1.0 }), cx, cy, 0.0);
    if let Some(badge) = pin.kind.badge() {
        // The camera's kind, small in the corner on a dark dot.
        let (bx, by, br) = (cx + size / 2.0 - 1.0, cy - size / 2.0 + 1.0, size * 0.27);
        snap.append_fill(&circle_path(bx, by, br), gsk::FillRule::Winding, &rgba(col(theme::BG_BASE), 0.96));
        snap.append_stroke(&circle_path(bx, by, br), &gsk::Stroke::new(ty.hairline() as f32), &rgba(accent, 0.7));
        icons::draw(snap, &Spec::new(badge, (br * 1.4).round().max(8.0) as u32, accent), bx, by, 0.0);
    }
}

/// A count tile for a cluster of pins.
fn draw_count_tile(snap: &gtk::Snapshot, ctx: &gtk::pango::Context, n: usize, cx: f64, cy: f64, ty: Type, tint: Tint) {
    let size = ty.px(theme::PIN_CLUSTER);
    let accent = tint.apply(c(theme::ACCENT));
    draw_tile(snap, cx, cy, size, ty, rgba(tint.apply(c(theme::BG_PANEL)), 0.95), rgba(accent, 0.85), ty.hairline() * 1.5);
    let layout = text::layout(ctx, &n.to_string(), &text::CARD_TITLE, ty.px(theme::SZ_MAP + 1.0));
    let (tw, th) = text::size_px(&layout);
    snap.save();
    snap.translate(&graphene::Point::new((cx - tw / 2.0) as f32, (cy - th / 2.0) as f32));
    snap.append_layout(&layout, &rgba(tint.apply(c(theme::TEXT_PRIMARY)), 1.0));
    snap.restore();
}

#[allow(clippy::too_many_arguments)]
fn draw_pins(
    snap: &gtk::Snapshot,
    ctx: &gtk::pango::Context,
    measure: &CachedMeasure<PangoMeasure>,
    scope: &Scope,
    ty: Type,
    tint: Tint,
    pins: &[Pin],
    clusters: &[Cluster],
    focus: Option<usize>,
    member: Option<usize>,
    now_ms: u64,
) {
    // The cluster list is remembered for the keys, which run between frames.
    // Dim feeds first, the most important last, the focused one on top of everything.
    let mut order: Vec<usize> = (0..clusters.len()).collect();
    order.sort_by_key(|&i| (Some(i) == focus, pins[clusters[i].members[0]].kind.priority()));
    let mut tiles: Vec<Rect> = Vec::new();
    let tile = ty.px(theme::PIN_CAMERA);
    let accent = tint.apply(c(theme::ACCENT));
    for &i in &order {
        let cl = &clusters[i];
        if cl.is_single() {
            draw_pin(snap, &pins[cl.members[0]], cl.x, cl.y, ty, tint, now_ms);
        } else if Some(i) == focus {
            // Fanned out: leader lines from the count tile to each member, the members round a ring.
            let radius = pins::fan_radius(cl.members.len(), tile);
            let spots = pins::fan_positions(cl, radius, (0.0, 0.0, scope.w, scope.h));
            let b = gsk::PathBuilder::new();
            for (x, y) in &spots {
                b.move_to(cl.x as f32, cl.y as f32);
                b.line_to(*x as f32, *y as f32);
            }
            snap.append_stroke(&b.to_path(), &gsk::Stroke::new(ty.hairline() as f32), &rgba(accent, 0.55));
            draw_count_tile(snap, ctx, cl.members.len(), cl.x, cl.y, ty, tint);
            for (k, (&mi, (x, y))) in cl.members.iter().zip(&spots).enumerate() {
                draw_pin(snap, &pins[mi], *x, *y, ty, tint, now_ms);
                if member == Some(k) {
                    draw_focus_brackets(snap, *x, *y, ty.px(pins[mi].kind.tile_px()), ty, accent);
                }
                tiles.push(Rect { x: x - tile / 2.0, y: y - tile / 2.0, w: tile, h: tile });
            }
        } else {
            draw_count_tile(snap, ctx, cl.members.len(), cl.x, cl.y, ty, tint);
        }
        tiles.push(Rect { x: cl.x - tile / 2.0, y: cl.y - tile / 2.0, w: tile, h: tile });
    }
    // The focus: brackets round the tile and its name beside it, placed by the one placer so it stays on the window.
    if let Some(fi) = focus {
        let cl = &clusters[fi];
        let (mx, my, label, kind_size) = match member {
            Some(k) if !cl.is_single() => {
                let radius = pins::fan_radius(cl.members.len(), tile);
                let spots = pins::fan_positions(cl, radius, (0.0, 0.0, scope.w, scope.h));
                let k = k % cl.members.len();
                (spots[k].0, spots[k].1, pins[cl.members[k]].name.clone(), pins[cl.members[k]].kind.tile_px())
            }
            _ => (cl.x, cl.y, pins::cluster_label(cl, pins), if cl.is_single() { pins[cl.members[0]].kind.tile_px() } else { theme::PIN_CLUSTER }),
        };
        if member.is_none() || cl.is_single() {
            draw_focus_brackets(snap, mx, my, ty.px(kind_size), ty, accent);
        }
        let item = placer::Item::beside(Class::Focus, &label, ty.px(theme::SZ_CARD_TITLE - 6.0), mx, my);
        let bounds = (0.0, 0.0, scope.w, scope.h);
        let reserved: Vec<Rect> = tiles.iter().filter(|r| !(r.x < mx && mx < r.x + r.w && r.y < my && my < r.y + r.h)).copied().collect();
        if let Some(r) = placer::place(&[item], bounds, &reserved, measure)[0] {
            snap.append_fill(&chamfer_path(r.x, r.y, r.w, r.h, ty.chamfer_tile() * 0.6), gsk::FillRule::Winding, &rgba(tint.apply(c(theme::BG_PANEL)), 0.96));
            snap.append_stroke(&chamfer_path(r.x, r.y, r.w, r.h, ty.chamfer_tile() * 0.6), &gsk::Stroke::new(ty.hairline() as f32), &rgba(accent, 0.7));
            let layout = text::layout(ctx, &label, &text::MAP, ty.px(theme::SZ_CARD_TITLE - 6.0));
            snap.save();
            snap.translate(&graphene::Point::new((r.x + LABEL_PAD / 2.0) as f32, r.y as f32));
            snap.append_layout(&layout, &rgba(tint.apply(c(theme::TEXT_PRIMARY)), 1.0));
            snap.restore();
        }
    }
}

/// The focus marker: four corner brackets round a tile.
fn draw_focus_brackets(snap: &gtk::Snapshot, cx: f64, cy: f64, size: f64, ty: Type, accent: theme::Rgb) {
    let half = size / 2.0 + 5.0 * ty.scale;
    let arm = (6.0 * ty.scale).max(4.0);
    let b = gsk::PathBuilder::new();
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let (x, y) = (cx + sx * half, cy + sy * half);
        b.move_to((x - sx * arm) as f32, y as f32);
        b.line_to(x as f32, y as f32);
        b.line_to(x as f32, (y - sy * arm) as f32);
    }
    snap.append_stroke(&b.to_path(), &gsk::Stroke::new((2.0 * ty.scale).max(1.5) as f32), &rgba(accent, 1.0));
}

// ---- aircraft ------------------------------------------------------------------------------------

/// Fading trails behind each plane: short segments, brightest at the plane, in its altitude colour.
fn draw_trails(snap: &gtk::Snapshot, scope: &Scope, ty: Type, tint: Tint, planes: &[(Aircraft, LatLon)], trails: &Trails, now_s: f64) {
    for (a, pos) in planes {
        if a.on_ground {
            continue;
        }
        let pts = trails.points(&a.hex, now_s);
        if pts.is_empty() {
            continue;
        }
        let col = tint.apply(if a.emergency { c(theme::EMERGENCY) } else { theme::altitude_colour(a.altitude_ft) });
        let mut xy: Vec<((f64, f64), f64)> = pts.iter().map(|(p, alpha)| (scope.to_px(*p), *alpha)).collect();
        xy.push((scope.to_px(*pos), 1.0));
        let stroke = round_stroke((1.6 * ty.scale).max(1.0));
        for w in xy.windows(2) {
            let (a0, a1) = (w[0], w[1]);
            if !scope.on_window(a0.0 .0, a0.0 .1, 40.0) && !scope.on_window(a1.0 .0, a1.0 .1, 40.0) {
                continue;
            }
            let b = gsk::PathBuilder::new();
            b.move_to(a0.0 .0 as f32, a0.0 .1 as f32);
            b.line_to(a1.0 .0 as f32, a1.0 .1 as f32);
            snap.append_stroke(&b.to_path(), &stroke, &rgba(col, 0.55 * (a0.1 + a1.1) / 2.0));
        }
    }
}

/// The planes themselves: Lucide's plane turned to the heading, in the altitude colour with a light fill.
/// A squawking emergency blinks in the emergency colour and is drawn last so nothing covers it; a plane
/// brightens as the radar sweep passes it.
fn draw_planes(snap: &gtk::Snapshot, scope: &Scope, ty: Type, tint: Tint, planes: &[(Aircraft, LatLon)], now_ms: u64, sweep: f64) {
    let mut order: Vec<usize> = (0..planes.len()).collect();
    order.sort_by_key(|&i| planes[i].0.emergency);
    let (cx, cy) = scope.centre();
    let size = ty.px(24.0);
    for i in order {
        let (a, pos) = &planes[i];
        let (x, y) = scope.to_px(*pos);
        if !scope.on_window(x, y, size) {
            continue;
        }
        if a.on_ground {
            snap.append_fill(&circle_path(x, y, 2.5 * ty.scale), gsk::FillRule::Winding, &rgba(tint.apply(c(theme::ALT_UNKNOWN)), 0.8));
            continue;
        }
        let glow = motion::sweep_glow(motion::bearing_deg(x - cx, y - cy), sweep);
        let base = tint.apply(if a.emergency { c(theme::EMERGENCY) } else { theme::altitude_colour(a.altitude_ft) });
        let alpha = (0.78 + 0.22 * glow) * if a.emergency && now_ms != 0 { motion::blink(now_ms, theme::BLINK_HZ) } else { 1.0 };
        let px = (size * (1.0 + 0.12 * glow)).round() as u32;
        let rot = (a.track_deg.unwrap_or(90.0) - 45.0) as f32;
        let halo = Spec::new("plane", px, c(theme::BG_BASE)).alpha(0.8 * alpha).stroke(4.0);
        icons::draw(snap, &halo, x, y, rot);
        icons::draw(snap, &Spec::new("plane", px, base).alpha(alpha).filled(base, 0.35), x, y, rot);
        if a.emergency {
            snap.append_stroke(&circle_path(x, y, size * 0.9), &gsk::Stroke::new((2.0 * ty.scale) as f32), &rgba(base, 0.8 * alpha));
        }
    }
}

// ---- sweep ---------------------------------------------------------------------------------------

/// Where the sweep rests when everything is frozen for a screenshot (rule R-W2).
const SWEEP_REST_DEG: f64 = 35.0;

/// The radar sweep: a bright hairline from the centre to the scope's edge at `deg` (clockwise from north)
/// and a soft wedge fading out behind it, all inside the 50-mile disc. Very low opacity: it is
/// decoration that gives the scope its life, and a plane brightens as the line passes it.
fn draw_sweep(snap: &gtk::Snapshot, scope: &Scope, ty: Type, tint: Tint, deg: f64) {
    let (cx, cy) = scope.centre();
    let r = scope.scope_radius_px();
    let accent = tint.apply(c(theme::ACCENT));
    let wedge = 50.0; // degrees of afterglow behind the line
    snap.push_fill(&circle_path(cx, cy, r), gsk::FillRule::Winding);
    let side = (r * 2.0) as f32;
    let bounds = graphene::Rect::new((cx - r) as f32, (cy - r) as f32, side, side);
    let head = (wedge / 360.0) as f32;
    let stops = [
        gsk::ColorStop::new(0.0, rgba(accent, 0.0)),
        gsk::ColorStop::new(head, rgba(accent, 0.16)),
        gsk::ColorStop::new(head + 0.0005, rgba(accent, 0.0)),
        gsk::ColorStop::new(1.0, rgba(accent, 0.0)),
    ];
    snap.append_conic_gradient(&bounds, &graphene::Point::new(cx as f32, cy as f32), (deg - wedge) as f32, &stops);
    // The leading line.
    let a = deg.to_radians();
    let b = gsk::PathBuilder::new();
    b.move_to(cx as f32, cy as f32);
    b.line_to((cx + r * a.sin()) as f32, (cy - r * a.cos()) as f32);
    snap.append_stroke(&b.to_path(), &gsk::Stroke::new((1.5 * ty.scale).max(1.0) as f32), &rgba(accent, 0.5));
    snap.pop();
}

// ---- wind ----------------------------------------------------------------------------------------

/// Faint streaks, one per particle, pointing along the wind there; brightness rises and falls with the
/// particle's age so they fade in and out. Length grows with the wind speed.
/// A grid of small faint arrows showing where the wind blows and how hard (longer = stronger), interpolated from the stations.
fn draw_wind_arrows(snap: &gtk::Snapshot, scope: &Scope, ty: Type, tint: Tint, wind: &[flow::Sample]) {
    if wind.is_empty() {
        return;
    }
    let col = tint.apply(c(theme::TEXT_SECONDARY));
    let stroke = round_stroke((1.2 * ty.scale).max(1.0));
    let b = gsk::PathBuilder::new();
    for (x, y) in flow::arrow_grid(scope.w, scope.h, 110.0 * ty.scale) {
        if !scope.inside_scope(x, y) {
            continue;
        }
        let Some((east, north)) = flow::wind_at(wind, scope.from_px(x, y)) else { continue };
        let Some(a) = flow::arrow(x, y, east, north, 12.0 * ty.scale, 34.0 * ty.scale) else { continue };
        b.move_to(a[0].0 as f32, a[0].1 as f32);
        b.line_to(a[1].0 as f32, a[1].1 as f32);
        b.move_to(a[2].0 as f32, a[2].1 as f32);
        b.line_to(a[1].0 as f32, a[1].1 as f32);
        b.line_to(a[3].0 as f32, a[3].1 as f32);
    }
    snap.append_stroke(&b.to_path(), &stroke, &rgba(col, 0.32));
}

#[allow(dead_code)]
fn draw_flow(snap: &gtk::Snapshot, scope: &Scope, ty: Type, tint: Tint, flow: &Flow, wind: &[flow::Sample]) {
    if wind.is_empty() {
        return;
    }
    let col = tint.apply(c(theme::TEXT_SECONDARY));
    let stroke = round_stroke((1.3 * ty.scale).max(1.0));
    for p in &flow.particles {
        let a = p.opacity();
        if a <= 0.02 {
            continue;
        }
        let (x, y) = scope.miles_to_px(p.x, p.y);
        if !scope.on_window(x, y, 0.0) {
            continue;
        }
        let Some((east, north)) = flow::wind_at(wind, flow::unproject(p.x, p.y)) else { continue };
        let mph = east.hypot(north);
        if mph < 0.5 {
            continue;
        }
        // The streak trails behind the particle: against the wind direction, on screen (y runs down).
        let len = (mph * 0.7).clamp(5.0, 18.0) * ty.scale;
        let (ux, uy) = (east / mph, -north / mph);
        let b = gsk::PathBuilder::new();
        b.move_to((x - ux * len) as f32, (y - uy * len) as f32);
        b.line_to(x as f32, y as f32);
        snap.append_stroke(&b.to_path(), &stroke, &rgba(col, 0.22 * a));
    }
}

// ---- alert areas ---------------------------------------------------------------------------------

/// The shaded alert areas as one layer: each alert's footprint as a faint veil in its official hazard colour,
/// outlined so its edge reads, with a diagonal hatch over it. Worst last, so the worst shows on top where they
/// overlap. Baked once; the canvas pulses its opacity slowly rather than redrawing the hatch every frame.
fn build_alerts(scope: &Scope, ty: Type, tint: Tint, shades: &[Shade]) -> gsk::RenderNode {
    let snap = gtk::Snapshot::new();
    let gap = alert_areas::HATCH_GAP * ty.scale;
    let hatch = gsk::Stroke::new(ty.hairline() as f32);
    for shade in shades {
        let path = rings_path(scope, shade.rings.iter());
        let col = tint.apply(shade.colour);
        snap.append_fill(&path, gsk::FillRule::Winding, &rgba(col, alert_areas::fill_alpha(shade.severity)));
        snap.append_stroke(&path, &gsk::Stroke::new((2.0 * ty.scale).max(2.0) as f32), &rgba(col, 0.85));
        // The hatch, clipped to the area.
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in shade.rings.iter().flatten() {
            let (x, y) = scope.to_px(LatLon { lat: p[1], lon: p[0] });
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        if x1 < 0.0 || y1 < 0.0 || x0 > scope.w || y0 > scope.h {
            continue;
        }
        let (x0, y0, x1, y1) = (x0.max(-gap), y0.max(-gap), x1.min(scope.w + gap), y1.min(scope.h + gap));
        let h = y1 - y0;
        let b = gsk::PathBuilder::new();
        let mut t = x0 - h;
        while t < x1 {
            b.move_to(t as f32, y1 as f32);
            b.line_to((t + h) as f32, y0 as f32);
            t += gap;
        }
        snap.push_fill(&path, gsk::FillRule::Winding);
        snap.append_stroke(&b.to_path(), &hatch, &rgba(col, 0.14));
        snap.pop();
    }
    snap.to_node().unwrap_or_else(|| gsk::ContainerNode::new(&[]).upcast())
}

// ---- baked layers --------------------------------------------------------------------------------

/// A static layer, drawn each frame as one textured quad instead of re-tessellating its hundreds of paths.
/// (`GskFillNode` and `GskStrokeNode` are rasterised on the CPU, so redrawing a map's worth of them 60 times
/// a second is what made the first version slow on the T480: 9 fps became 27 once these were baked.) Falls
/// back to the node itself when there is no renderer to bake with.
#[derive(Clone)]
enum Layer {
    Texture(gdk::Texture),
    Node(gsk::RenderNode),
}

impl Layer {
    /// Rasterise `node` (window pixels, `w` by `h`) once, at the output's scale factor.
    fn bake(renderer: Option<&gsk::Renderer>, node: gsk::RenderNode, w: i32, h: i32, scale: i32) -> Layer {
        let Some(r) = renderer else { return Layer::Node(node) };
        let snap = gtk::Snapshot::new();
        snap.scale(scale as f32, scale as f32);
        snap.append_node(&node);
        match snap.to_node() {
            Some(scaled) => Layer::Texture(r.render_texture(&scaled, Some(&graphene::Rect::new(0.0, 0.0, (w * scale) as f32, (h * scale) as f32)))),
            None => Layer::Node(node),
        }
    }

    fn draw(&self, snapshot: &gtk::Snapshot, w: i32, h: i32) {
        match self {
            Layer::Texture(t) => snapshot.append_texture(t, &graphene::Rect::new(0.0, 0.0, w as f32, h as f32)),
            Layer::Node(n) => snapshot.append_node(n),
        }
    }
}

// ---- tour ----------------------------------------------------------------------------------------

/// What the tour plans its stops from and what the cards show.
#[derive(Debug, Default, Clone)]
pub struct TourData {
    pub alerts: Vec<Alert>,
    pub crossings: Vec<Crossing>,
    pub cameras: Vec<Camera>,
    pub headlines: Vec<NewsItem>,
    pub summary: String,
    pub conditions: Option<Conditions>,
    /// Stored series by name (`cameras::history`), for the sparklines on cards.
    pub series: std::collections::HashMap<String, Vec<(i64, f64)>>,
    /// The lake-effect band as words, inferred from the radar (see `cameras::band`).
    pub lake_band: Option<String>,
}

impl State {
    /// The camera that goes with a tour stop: a camera stop's own camera, or, for the crossings' wait times (all crossings, or the
    /// Peace Bridge alone), the Peace Bridge Authority's camera, so the live view opens beside the waits.
    fn camera_for_stop(&self, stop: &Stop) -> Option<String> {
        match stop {
            Stop::Camera(id) => Some(id.clone()),
            Stop::Bridges => self.pins.iter().find(|p| matches!(p.kind, Kind::Camera(_)) && p.id.starts_with("cam:pb-")).map(|p| p.id.clone()),
            Stop::Bridge(name) if name.to_lowercase().contains("peace") => self.pins.iter().find(|p| matches!(p.kind, Kind::Camera(_)) && p.id.starts_with("cam:pb-")).map(|p| p.id.clone()),
            _ => None,
        }
    }

    /// Advance the tour's clock; when its stop changes, show the new one.
    fn tour_step(&mut self, now: u64) {
        let data = std::mem::take(&mut self.tour_data);
        let aircraft = std::mem::take(&mut self.tour_aircraft);
        let cameras: Vec<String> = self.pins.iter().filter(|p| matches!(p.kind, Kind::Camera(_)) && p.live).map(|p| p.id.clone()).collect();
        let inputs = TourInputs { alerts: &data.alerts, aircraft: &aircraft, crossings: &data.crossings, headlines: data.headlines.len(), cameras: &cameras, radar: self.radar.is_some(), have_weather: data.conditions.is_some() };
        let changed = self.tour.tick(now, &inputs);
        self.tour_data = data;
        self.tour_aircraft = aircraft;
        if changed {
            if let Some((p, _)) = self.tour.current(now) {
                let stop = p.stop.clone();
                self.show_stop(&stop, now, theme::DUR_FLY);
                self.tour_camera_event = Some(self.camera_for_stop(&stop));
            }
        }
    }

    /// On to the next stop now (Right in the console).
    fn tour_skip(&mut self, now: u64) {
        let data = std::mem::take(&mut self.tour_data);
        let aircraft = std::mem::take(&mut self.tour_aircraft);
        let cameras: Vec<String> = self.pins.iter().filter(|p| matches!(p.kind, Kind::Camera(_)) && p.live).map(|p| p.id.clone()).collect();
        let inputs = TourInputs { alerts: &data.alerts, aircraft: &aircraft, crossings: &data.crossings, headlines: data.headlines.len(), cameras: &cameras, radar: self.radar.is_some(), have_weather: data.conditions.is_some() };
        self.tour.skip(now, &inputs);
        self.tour_data = data;
        self.tour_aircraft = aircraft;
        if let Some((p, _)) = self.tour.current(now) {
            let stop = p.stop.clone();
            self.show_stop(&stop, now, theme::DUR_FLY);
            self.tour_camera_event = Some(self.camera_for_stop(&stop));
        }
    }

    /// Make `stop` current: build its card and fly the view to its subject over `dur_ms` (0 = at once).
    fn show_stop(&mut self, stop: &Stop, now: u64, dur_ms: u32) {
        self.stop_event = Some(stop.clone());
        let shades = &self.shades;
        let rings = |id: &str| shades.iter().find(|s| s.alert_id == id).map(|s| s.rings.clone()).unwrap_or_default();
        let infer = |a: &Aircraft| nv::cameras::infer::infer(a).map(|i| i.text());
        let d = &self.tour_data;
        let series = |name: &str| d.series.get(name).cloned().unwrap_or_default();
        let card = cards::card_for(
            stop,
            &cards::Data {
                summary: &d.summary,
                conditions: d.conditions.as_ref(),
                alerts: &d.alerts,
                aircraft: &self.tour_aircraft,
                crossings: &d.crossings,
                cameras: &d.cameras,
                headlines: &d.headlines,
                inferred: &infer,
                now_unix: chrono::Utc::now().timestamp(),
                alert_rings: &rings,
                series: &series,
                lake_band: d.lake_band.as_deref(),
            },
        );
        // The overview is the whole scope; a stop with no card yet (a plane that left) just overviews too.
        let focus = card.as_ref().map(|c| c.focus.clone()).unwrap_or(Focus { at: None, miles: 50.0 });
        let (east, south) = focus.at.map(nv::cameras::geo::project).unwrap_or((0.0, 0.0));
        self.zoom.fly_to(focus.miles, now, dur_ms);
        self.pan.0 = self.pan.0.retarget(east, now, dur_ms, Ease::InOutCubic);
        self.pan.1 = self.pan.1.retarget(south, now, dur_ms, Ease::InOutCubic);
        self.card = card.map(|c| cardview::CardView { card: c, started_ms: now });
        if dur_ms == 0 {
            self.miles = self.zoom.shown(now);
            self.pan_now = (east, south);
        }
    }
}
