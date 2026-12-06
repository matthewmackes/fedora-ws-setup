//! The desktop buffering cover (animated bars, named steps, fade in / hold / fade out) on the set-top.
//! Timing and copy live in `nv::bufscreen`; this only draws them.

use gtk::prelude::*;
use gtk4 as gtk;
use nv::bufscreen::{self, BufferScreen, Signals, Step};
use std::cell::{Cell, RefCell};

pub struct Face {
    pub waiting: bool,
    pub signals: Signals,
    pub host: String,
    pub percent: Option<i32>,
    /// The stream was playing and is being reconnected: wait longer before giving up.
    pub patient: bool,
}

pub struct BufCover {
    root: gtk::Box,
    bars: gtk::DrawingArea,
    step: gtk::Label,
    detail: gtk::Label,
    countdown: gtk::Label,
    info: gtk::Label,
    model: RefCell<BufferScreen>,
    show_info: Cell<bool>,
    last_draw: Cell<u64>,
    reduce: Cell<bool>,
    t0: std::time::Instant,
}

impl BufCover {
    pub fn new() -> Self {
        let css = gtk::CssProvider::new();
        css.load_from_string(
            ".lb-buf { background: #000; } \
             .lb-buf-step { color: #fff; font-size: 42px; font-weight: 700; } \
             .lb-buf-detail { color: alpha(white, 0.72); font-size: 22px; } \
             .lb-buf-count { color: #ffb347; font-size: 26px; font-weight: 600; } \
             .lb-buf-hint { color: alpha(white, 0.7); font-size: 24px; } \
             .lb-buf-info { color: alpha(white, 0.7); font-size: 22px; }",
        );
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 30);
        }
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("lb-buf");
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_opacity(0.0);
        root.set_visible(false);
        root.set_can_target(false);

        let top = gtk::Box::new(gtk::Orientation::Vertical, 0);
        top.set_vexpand(true);
        root.append(&top);

        let bars = gtk::DrawingArea::new();
        bars.set_content_width(300);
        bars.set_content_height(110);
        bars.set_halign(gtk::Align::Center);
        root.append(&bars);

        let step = gtk::Label::new(None);
        step.add_css_class("lb-buf-step");
        step.set_margin_top(28);
        root.append(&step);
        let detail = gtk::Label::new(None);
        detail.add_css_class("lb-buf-detail");
        detail.set_margin_top(8);
        detail.set_wrap(true);
        detail.set_justify(gtk::Justification::Center);
        detail.set_halign(gtk::Align::Center);
        root.append(&detail);
        let countdown = gtk::Label::new(None);
        countdown.add_css_class("lb-buf-count");
        countdown.set_margin_top(26);
        root.append(&countdown);
        let info = gtk::Label::new(None);
        info.add_css_class("lb-buf-info");
        info.set_margin_top(18);
        info.set_visible(false);
        root.append(&info);

        let bottom = gtk::Box::new(gtk::Orientation::Vertical, 0);
        bottom.set_vexpand(true);
        root.append(&bottom);
        let hint = gtk::Label::new(None);
        let k = |t: &str| format!("<span foreground=\"#ff9a1f\" weight=\"bold\">{t}</span>");
        hint.set_markup(&format!("{}  cancel      {}  retry      {}  switch      {}  details", k("Back"), k("OK"), k("Channel up / down"), k("Info")));
        hint.add_css_class("lb-buf-hint");
        hint.set_margin_bottom(36);
        root.append(&hint);

        let reduce = Cell::new(false);
        let t0 = std::time::Instant::now();
        let reduce_draw = reduce.clone();
        let t0_draw = t0;
        bars.set_draw_func(move |_, cr, w, h| {
            let still = reduce_draw.get();
            let t = t0_draw.elapsed().as_secs_f64();
            let (n, bw, gap) = (5.0, 26.0, 20.0);
            let total = n * bw + (n - 1.0) * gap;
            let x0 = (w as f64 - total) / 2.0;
            for i in 0..5 {
                let phase = if still { 0.5 } else { 0.5 + 0.5 * (std::f64::consts::TAU * (t / 1.1 - i as f64 * 0.11)).sin() };
                let bh = 22.0 + (h as f64 - 22.0) * phase;
                let x = x0 + i as f64 * (bw + gap);
                let y = (h as f64 - bh) / 2.0;
                let r = bw / 2.0;
                cr.new_sub_path();
                cr.arc(x + r, y + r, r, std::f64::consts::PI, 0.0);
                cr.arc(x + r, y + bh - r, r, 0.0, std::f64::consts::PI);
                cr.close_path();
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.55 + 0.45 * phase);
                let _ = cr.fill();
            }
        });

        Self {
            root,
            bars,
            step,
            detail,
            countdown,
            info,
            model: RefCell::new(BufferScreen::default()),
            show_info: Cell::new(false),
            last_draw: Cell::new(0),
            reduce,
            t0,
        }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn is_active(&self) -> bool {
        self.model.borrow().is_active()
    }

    pub fn retry(&self) {
        self.model.borrow_mut().retry(self.now());
    }

    pub fn cancel(&self) {
        self.model.borrow_mut().cancel();
    }

    pub fn toggle_info(&self) {
        self.show_info.set(!self.show_info.get());
    }

    /// Advance the fade. `timeout` is true once, when the 12 s give-up is due.
    pub fn frame(&self, face: &Face) -> (f64, bool) {
        let now = self.now();
        let reduce = gtk::Settings::default().map(|s| !s.is_gtk_enable_animations()).unwrap_or(false);
        self.model.borrow_mut().reduce_motion = reduce;
        self.reduce.set(reduce);
        let step = bufscreen::pick_step(&face.signals);
        let (opacity, active, timeout, countdown, gain) = {
            let mut m = self.model.borrow_mut();
            m.set_patient(face.patient);
            m.update(now, face.waiting, step);
            if let Some(p) = face.percent {
                m.note_progress(p, now);
            }
            let timeout = m.take_timeout(now);
            (m.opacity(), m.is_active(), timeout, m.countdown_secs(now), m.audio_gain())
        };
        if (self.root.opacity() - opacity).abs() > 0.002 {
            self.root.set_opacity(opacity);
        }
        if self.root.is_visible() != active {
            self.root.set_visible(active);
        }
        if active {
            self.set_text(&self.step, step.label());
            self.set_text(&self.detail, &detail_line(step, face));
            match countdown {
                Some(s) => self.set_text(&self.countdown, &bufscreen::countdown_text(s, None)),
                None => self.set_text(&self.countdown, ""),
            }
            self.info.set_visible(self.show_info.get());
            if self.show_info.get() {
                let pct = face.percent.map(|p| format!("{p}%")).unwrap_or_else(|| "—".into());
                self.set_text(&self.info, &format!("{}\nBuffer {pct}", face.host));
            }
            if now.saturating_sub(self.last_draw.get()) >= 32 {
                self.last_draw.set(now);
                self.bars.queue_draw();
            }
        }
        (gain, timeout)
    }

    fn now(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64
    }

    fn set_text(&self, label: &gtk::Label, text: &str) {
        if label.text().as_str() != text {
            label.set_text(text);
        }
    }
}

fn detail_line(step: Step, face: &Face) -> String {
    if step == Step::CapturingBuffer {
        if let Some(p) = face.percent {
            return format!("Filling the buffer: {p}%");
        }
    }
    bufscreen::detail(step, &face.host, face.signals.buffered, None, face.signals.reconnect)
}
