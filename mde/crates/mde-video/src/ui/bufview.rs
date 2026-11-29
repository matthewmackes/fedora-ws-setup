//! The buffering screen's widgets (model and rules live in `crate::bufscreen`): a black full-screen cover with
//! animated loading bars, the step name and a countdown, drawn above the picture and below the network bar.

use super::*;
use nv::bufscreen::{BufferScreen, Signals};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub struct BufView {
    pub root: gtk::Box,
    bars: gtk::DrawingArea,
    step: gtk::Label,
    detail: gtk::Label,
    countdown: gtk::Label,
    hint: gtk::Label,
    info: gtk::Label,
    pub model: RefCell<BufferScreen>,
    pub signals: Cell<Signals>,
    /// The host being contacted, for the "Reaching Source" line.
    pub host: RefCell<String>,
    /// What the countdown says it will go back to ("Movies 24/7"), if anything.
    pub back_to: RefCell<Option<String>>,
    /// Seconds of buffer the player is aiming for (live recording buffer), for "x of y seconds".
    pub goal: Cell<Option<u32>>,
    /// A plain-language network hint ("Weak Wi-Fi signal…"), shown under the step when set.
    pub net_hint: RefCell<Option<String>>,
    pub show_info: Cell<bool>,
    pub info_text: RefCell<String>,
    pub reconnect: Cell<Option<(u32, u32)>>,
    last_draw: Cell<u64>,
    /// The app's "Reduce motion" setting, copied in by the player each tick.
    pub reduce_setting: Cell<bool>,
    reduce: Cell<bool>,
    waiting: Cell<bool>,
    t0: std::time::Instant,
    /// The user's volume, remembered while the sound is faded down.
    fade_base: Cell<Option<f64>>,
}

impl BufView {
    pub fn new() -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("nv-bufscreen");
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_opacity(0.0);
        root.set_visible(false);

        let spacer_top = gtk::Box::new(gtk::Orientation::Vertical, 0);
        spacer_top.set_vexpand(true);
        root.append(&spacer_top);

        let bars = gtk::DrawingArea::new();
        bars.set_content_width(300);
        bars.set_content_height(110);
        bars.set_halign(gtk::Align::Center);
        root.append(&bars);

        let step = gtk::Label::new(None);
        step.add_css_class("nv-buf-step");
        step.set_margin_top(28);
        root.append(&step);
        let detail = gtk::Label::new(None);
        detail.add_css_class("nv-buf-detail");
        detail.set_margin_top(8);
        detail.set_wrap(true);
        detail.set_justify(gtk::Justification::Center);
        root.append(&detail);
        let hint = gtk::Label::new(None);
        hint.add_css_class("nv-buf-hint-net");
        hint.set_margin_top(14);
        hint.set_wrap(true);
        hint.set_justify(gtk::Justification::Center);
        hint.set_visible(false);
        root.append(&hint);
        let countdown = gtk::Label::new(None);
        countdown.add_css_class("nv-buf-count");
        countdown.set_margin_top(26);
        root.append(&countdown);
        let info = gtk::Label::new(None);
        info.add_css_class("nv-stats");
        info.set_margin_top(18);
        info.set_visible(false);
        root.append(&info);

        let spacer_bottom = gtk::Box::new(gtk::Orientation::Vertical, 0);
        spacer_bottom.set_vexpand(true);
        root.append(&spacer_bottom);
        let hint = gtk::Label::new(Some("Back: cancel     OK: retry now     Channel up / down: switch away     Info: details"));
        hint.add_css_class("nv-buf-hint");
        hint.set_margin_bottom(36);
        root.append(&hint);

        let me = Rc::new(Self {
            root, bars, step, detail, countdown, hint, info,
            model: RefCell::new(BufferScreen::default()), signals: Cell::new(Signals::default()), host: RefCell::new(String::new()),
            back_to: RefCell::new(None), goal: Cell::new(None), net_hint: RefCell::new(None), show_info: Cell::new(false), info_text: RefCell::new(String::new()),
            reconnect: Cell::new(None), last_draw: Cell::new(0), reduce_setting: Cell::new(false), reduce: Cell::new(false), waiting: Cell::new(false), t0: std::time::Instant::now(), fade_base: Cell::new(None),
        });

        // The bars: five rounded columns rising and falling in sequence. Still when animations are off.
        let m = me.clone();
        me.bars.set_draw_func(move |_, cr, w, h| {
            let still = m.reduce.get();
            let t = m.t0.elapsed().as_secs_f64();
            let (n, bw, gap) = (5, 26.0, 20.0);
            let total = n as f64 * bw + (n as f64 - 1.0) * gap;
            let x0 = (w as f64 - total) / 2.0;
            for i in 0..n {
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
        me
    }

    /// Per frame: advance the model, fade the widgets, keep the texts current. Returns (opacity, give-up due).
    pub fn frame(&self, now_ms: u64, waiting: bool) -> (f64, bool) {
        // Reduce motion (the app setting or the desktop's animations switch): cuts instead of fades, still bars.
        let reduce = self.reduce_setting.get() || gtk::Settings::default().map(|s| !s.is_gtk_enable_animations()).unwrap_or(false);
        self.model.borrow_mut().reduce_motion = reduce;
        self.reduce.set(reduce);
        let sig = self.signals.get();
        let step = nv::bufscreen::pick_step(&sig);
        let (opacity, active, timeout, countdown) = {
            let mut m = self.model.borrow_mut();
            m.update(now_ms, waiting, step);
            let timeout = m.take_timeout(now_ms);
            (m.opacity(), m.is_active(), timeout, m.countdown_secs(now_ms))
        };
        self.waiting.set(waiting);
        if (self.root.opacity() - opacity).abs() > 0.002 {
            self.root.set_opacity(opacity);
        }
        if self.root.is_visible() != active {
            self.root.set_visible(active);
            // The cover takes the clicks while it is up; otherwise the picture underneath does.
            self.root.set_can_target(active);
        }
        if active {
            // Labels only change when their text does (this runs every frame).
            // Screen readers: the cover announces the current step.
            if self.step.text() != step.label() {
                self.root.update_property(&[gtk::accessible::Property::Label(&format!("Buffering. {}", step.label()))]);
            }
            let set = |l: &gtk::Label, t: &str| {
                if l.text() != t {
                    l.set_text(t);
                }
            };
            set(&self.step, step.label());
            let host = self.host.borrow().clone();
            set(&self.detail, &nv::bufscreen::detail(step, &host, sig.buffered, self.goal.get(), sig.reconnect));
            match countdown {
                Some(s) => set(&self.countdown, &nv::bufscreen::countdown_text(s, self.back_to.borrow().as_deref())),
                None => set(&self.countdown, ""),
            }
            let hint = self.net_hint.borrow().clone();
            self.hint.set_visible(hint.is_some());
            self.hint.set_text(hint.as_deref().unwrap_or(""));
            self.info.set_visible(self.show_info.get());
            if self.show_info.get() {
                self.info.set_text(&self.info_text.borrow());
            }
            // The bars move slowly: 30 frames a second looks the same as 60 and costs half the CPU.
            if now_ms.saturating_sub(self.last_draw.get()) >= 32 {
                self.last_draw.set(now_ms);
                self.bars.queue_draw();
            }
        }
        (opacity, timeout)
    }

    /// Milliseconds on the cover's own clock (for countdown restarts from key presses).
    pub fn model_now(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64
    }

    pub fn is_active(&self) -> bool {
        self.model.borrow().is_active()
    }


    /// Fade the sound with the picture. `current` is the player's volume now; returns the volume to set, if it
    /// should change. The user's own volume is restored exactly when the screen is gone.
    pub fn gain(&self) -> f64 {
        self.model.borrow().audio_gain()
    }

    #[allow(dead_code)]
    pub fn audio(&self, current: f64) -> Option<f64> {
        let gain = self.model.borrow().audio_gain();
        match (self.fade_base.get(), gain < 1.0) {
            (None, true) => {
                self.fade_base.set(Some(current));
                Some(current * gain)
            }
            (Some(base), true) => Some(base * gain),
            (Some(base), false) => {
                self.fade_base.set(None);
                Some(base)
            }
            (None, false) => None,
        }
    }
}
