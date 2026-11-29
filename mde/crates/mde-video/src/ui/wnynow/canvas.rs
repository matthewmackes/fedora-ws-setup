//! The WNY Now canvas (W963): one GTK widget that draws the whole scope with GSK (the GPU scene
//! graph) instead of cairo. Layers are drawn in a fixed order; the static ones (land, scope circle,
//! rings, corner brackets) are recorded once into a render node and replayed each frame, rebuilt
//! only when the window size, zoom or tint changes. A frame clock drives redraws and feeds the
//! frame-time meter.

use super::rgba;
use gtk4 as gtk;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene, gsk, prelude::*};
use nv::cameras::perf::FrameMeter;
use nv::cameras::scope::{Scope, StaticCache};
use nv::cameras::text;
use nv::cameras::theme::{self, c, Tint, Type};
use std::cell::RefCell;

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
    miles: f64,
    tint: Tint,
    cache: StaticCache<StaticKey, gsk::RenderNode>,
    meter: FrameMeter,
    show_perf: bool,
    /// Shown before the frame rate in the perf overlay (the scenario and state being demonstrated).
    label: String,
    /// Bumped by callers when static data (terrain, roads) changes.
    generation: u32,
}

impl Default for State {
    fn default() -> Self {
        State { miles: 25.0, tint: Tint { night: 0.0 }, cache: StaticCache::new(), meter: FrameMeter::new(), show_perf: false, label: String::new(), generation: 0 }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Canvas {
        pub(super) state: RefCell<State>,
        /// The frame-clock callback, present only while the canvas animates. A frozen canvas has none,
        /// so it asks for no frames and the GPU idles.
        pub(super) tick: RefCell<Option<gtk::TickCallbackId>>,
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
            obj.add_css_class("wn-canvas");
        }

        fn dispose(&self) {
            if let Some(id) = self.tick.take() {
                id.remove();
            }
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

    /// Visible radius in miles from the centre to the shorter window edge.
    pub fn set_zoom(&self, miles: f64) {
        self.imp().state.borrow_mut().miles = miles;
        self.queue_draw();
    }

    pub fn zoom(&self) -> f64 {
        self.imp().state.borrow().miles
    }

    pub fn set_tint(&self, tint: Tint) {
        self.imp().state.borrow_mut().tint = tint;
        self.queue_draw();
    }

    /// Redraw every frame (needed while anything animates) and measure the frame rate. Off, the frame
    /// clock callback is removed and the canvas draws only when something asks (`queue_draw`).
    pub fn set_continuous(&self, on: bool) {
        let imp = self.imp();
        let mut tick = imp.tick.borrow_mut();
        match (on, tick.is_some()) {
            (true, false) => {
                *tick = Some(self.add_tick_callback(|w, clock| {
                    w.imp().state.borrow_mut().meter.frame(clock.frame_time());
                    w.queue_draw();
                    glib::ControlFlow::Continue
                }));
            }
            (false, true) => {
                if let Some(id) = tick.take() {
                    id.remove();
                }
            }
            _ => {}
        }
        drop(tick);
        self.queue_draw();
    }

    /// Is the canvas animating (a frame-clock callback is installed)?
    pub fn is_continuous(&self) -> bool {
        self.imp().tick.borrow().is_some()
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

fn circle_path(cx: f64, cy: f64, r: f64) -> gsk::Path {
    let b = gsk::PathBuilder::new();
    b.add_circle(&graphene::Point::new(cx as f32, cy as f32), r as f32);
    b.to_path()
}

/// The layers that only change with window size, zoom or tint: the page, the 50-mile scope disc,
/// its range rings and the four corner brackets.
fn build_static(scope: &Scope, ty: Type, tint: Tint) -> gsk::RenderNode {
    let snap = gtk::Snapshot::new();
    let (w, h) = (scope.w as f32, scope.h as f32);
    // Page. Everything outside the scope is the base colour; the land disc sits on it.
    snap.append_color(&rgba(tint.apply(c(theme::BG_BASE)), 1.0), &graphene::Rect::new(0.0, 0.0, w, h));
    let (cx, cy) = scope.centre();
    let scope_r = scope.scope_radius_px();
    snap.append_fill(&circle_path(cx, cy, scope_r), gsk::FillRule::Winding, &rgba(tint.apply(c(theme::BG_LAND)), 1.0));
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
