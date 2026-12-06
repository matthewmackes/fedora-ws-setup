//! The Bluetooth screen, drawn in the approved panel look: a near-black rounded panel with a 2 px light edge, amber Carbon icons,
//! white bold titles, an amber second line, and an amber bar on the focused row. It only paints a `leanback` `View`; every
//! decision is in the headless model. The rows are rebuilt only when the view changed.

use crate::hints;
use crate::icons::{self, Icon};
use gtk::prelude::*;
use gtk4 as gtk;
use leanback::host::btscreen::{BtIcon, View};
use std::cell::{Cell, RefCell};

const CSS: &str = "\
.lb-bt-scrim { background: rgba(0,0,0,0.72); } \
.lb-bt { background: rgba(8,10,13,0.96); border: 2px solid rgba(255,255,255,0.16); border-radius: 16px; padding: 36px 48px; } \
.lb-bt-title { font-size: 40px; font-weight: 700; color: #ffffff; } \
.lb-bt-sub { font-size: 26px; color: #ffb347; } \
.lb-bt-body { font-size: 24px; color: #b8bec6; } \
.lb-bt-big { font-size: 112px; font-weight: 800; color: #ff9a1f; letter-spacing: 14px; } \
.lb-bt-step { font-size: 22px; color: #6d737b; padding: 6px 16px; border-radius: 999px; background: rgba(255,255,255,0.06); } \
.lb-bt-step-done { color: #ff9a1f; } \
.lb-bt-step-now { color: #0b0d10; background: #ff9a1f; font-weight: 700; } \
.lb-bt-row { padding: 12px 22px; border-radius: 12px; background: rgba(255,255,255,0.07); } \
.lb-bt-row-focus { background: #ff9a1f; } \
.lb-bt-row-title { font-size: 28px; font-weight: 700; color: #ffffff; } \
.lb-bt-row-detail { font-size: 21px; color: #b8bec6; } \
.lb-bt-row-focus .lb-bt-row-title, .lb-bt-row-focus .lb-bt-row-detail { color: #0b0d10; } \
.lb-bt-badge { font-size: 20px; font-weight: 700; color: #ffb347; padding: 4px 14px; border-radius: 999px; border: 2px solid rgba(255,179,71,0.55); } \
.lb-bt-row-focus .lb-bt-badge { color: #0b0d10; border-color: rgba(11,13,16,0.55); } \
.lb-bt-busy { color: #ff9a1f; } \
.lb-bt-more { font-size: 20px; color: #6d737b; }";

const VISIBLE_ROWS: usize = 6;
const PANEL_W: i32 = 1240;

pub struct BtView {
    scrim: gtk::Box,
    panel: gtk::Box,
    last: RefCell<Option<View>>,
    start: Cell<usize>,
}

fn icon_of(i: BtIcon) -> Icon {
    match i {
        BtIcon::Bluetooth | BtIcon::Other => Icon::Bluetooth,
        BtIcon::BluetoothOff => Icon::BluetoothOff,
        BtIcon::Speaker => Icon::Speaker,
        BtIcon::Headphones => Icon::Headphones,
        BtIcon::Remote => Icon::RemoteControl,
        BtIcon::Controller => Icon::Gamepad,
        BtIcon::Keyboard => Icon::Keyboard,
        BtIcon::Mouse => Icon::Mouse,
        BtIcon::Phone => Icon::Phone,
        BtIcon::Computer => Icon::Laptop,
        BtIcon::Add => Icon::Add,
        BtIcon::Check => Icon::Watched,
        BtIcon::Warning => Icon::Warning,
        BtIcon::Renew => Icon::Renew,
        BtIcon::Trash => Icon::Trash,
        BtIcon::Back => Icon::Back,
    }
}

fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

fn label(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class(class);
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_max_width_chars(70);
    l
}

impl BtView {
    pub fn new() -> Self {
        let css = gtk::CssProvider::new();
        css.load_from_string(CSS);
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 26);
        }
        let scrim = gtk::Box::new(gtk::Orientation::Vertical, 0);
        scrim.add_css_class("lb-bt-scrim");
        scrim.set_hexpand(true);
        scrim.set_vexpand(true);
        scrim.set_visible(false);
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 18);
        panel.add_css_class("lb-bt");
        panel.set_halign(gtk::Align::Center);
        panel.set_valign(gtk::Align::Center);
        panel.set_vexpand(true);
        panel.set_size_request(PANEL_W, -1);
        scrim.append(&panel);
        Self { scrim, panel, last: RefCell::new(None), start: Cell::new(0) }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.scrim
    }

    pub fn hide(&self) {
        if self.scrim.is_visible() {
            self.scrim.set_visible(false);
            *self.last.borrow_mut() = None;
        }
    }

    pub fn show(&self, v: &View) {
        if self.last.borrow().as_ref() == Some(v) && self.scrim.is_visible() {
            return;
        }
        self.scrim.set_visible(true);
        clear(&self.panel);

        // Heading: icon, title and second line, with activity at the right while something is happening.
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 22);
        head.append(&icons::picture(icon_of(v.icon), 64, icons::ACCENT));
        let titles = gtk::Box::new(gtk::Orientation::Vertical, 4);
        titles.set_hexpand(true);
        titles.append(&label(&v.title, "lb-bt-title"));
        if !v.subtitle.is_empty() {
            titles.append(&label(&v.subtitle, "lb-bt-sub"));
        }
        head.append(&titles);
        if v.busy {
            let sp = gtk::Spinner::new();
            sp.add_css_class("lb-bt-busy");
            sp.set_size_request(44, 44);
            sp.start();
            head.append(&sp);
        }
        self.panel.append(&head);

        if let Some((names, cur)) = &v.steps {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            for (i, n) in names.iter().enumerate() {
                let (mark, class) = if i < *cur { ("\u{2713} ", "lb-bt-step-done") } else if i == *cur { ("", "lb-bt-step-now") } else { ("", "") };
                let l = gtk::Label::new(Some(&format!("{mark}{n}")));
                l.add_css_class("lb-bt-step");
                if !class.is_empty() {
                    l.add_css_class(class);
                }
                row.append(&l);
            }
            self.panel.append(&row);
        }
        if let Some(code) = &v.big {
            let l = gtk::Label::new(Some(code));
            l.add_css_class("lb-bt-big");
            l.set_xalign(0.5);
            self.panel.append(&l);
        }
        for p in &v.body {
            self.panel.append(&label(p, "lb-bt-body"));
        }

        // Rows, scrolled by the least that keeps the focused one in view.
        let n = v.rows.len();
        let mut start = self.start.get().min(n.saturating_sub(1));
        if v.focus < start {
            start = v.focus;
        } else if v.focus >= start + VISIBLE_ROWS {
            start = v.focus + 1 - VISIBLE_ROWS;
        }
        self.start.set(start);
        let end = (start + VISIBLE_ROWS).min(n);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 10);
        if start > 0 {
            list.append(&label("\u{25b2} more above", "lb-bt-more"));
        }
        for (i, r) in v.rows.iter().enumerate().skip(start).take(end - start) {
            let focused = i == v.focus;
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 20);
            row.add_css_class("lb-bt-row");
            if focused {
                row.add_css_class("lb-bt-row-focus");
            }
            if r.dim {
                row.set_opacity(0.28);
            }
            row.append(&icons::picture(icon_of(r.icon), 34, if focused { "#0b0d10" } else { icons::ACCENT }));
            let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
            text.set_hexpand(true);
            text.append(&label(&r.title, "lb-bt-row-title"));
            if !r.detail.is_empty() {
                text.append(&label(&r.detail, "lb-bt-row-detail"));
            }
            row.append(&text);
            if let Some(b) = &r.badge {
                let bl = gtk::Label::new(Some(b));
                bl.add_css_class("lb-bt-badge");
                bl.set_valign(gtk::Align::Center);
                row.append(&bl);
            }
            list.append(&row);
        }
        if end < n {
            list.append(&label("\u{25bc} more below", "lb-bt-more"));
        }
        self.panel.append(&list);

        let keys = hints::label(&v.keys);
        keys.set_xalign(0.0);
        self.panel.append(&keys);
        *self.last.borrow_mut() = Some(v.clone());
    }
}

#[cfg(test)]
mod preview {
    //! Pictures of the screen for review: `gtk4-broadwayd :7 &` then
    //! `GDK_BACKEND=broadway BROADWAY_DISPLAY=:7 cargo test --bin mde-leanback bt_view::preview -- --ignored --nocapture`.
    //! Writes `$BT_PREVIEW_DIR/bt-<scene>.png`.
    use super::*;
    use leanback::action::Action;
    use leanback::host::bluetooth::{Adapter, Device, Event, Kind};
    use leanback::host::btscreen::BtScreen;
    use leanback::Screen;

    fn dev(mac: &str, name: &str, kind: Kind, paired: bool, connected: bool, rssi: Option<i32>, battery: Option<u8>) -> Device {
        Device { mac: mac.into(), name: name.into(), kind, paired, trusted: paired, connected, rssi, battery }
    }

    fn render(view: &BtView, win: &gtk::Window, path: &std::path::Path) {
        let ctx = gtk::glib::MainContext::default();
        for _ in 0..80 {
            while ctx.iteration(false) {}
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let (w, h) = (1920.0f32, 1080.0f32);
        let paintable = gtk::WidgetPaintable::new(win.child().as_ref());
        let snap = gtk::Snapshot::new();
        snap.append_color(&gtk::gdk::RGBA::new(0.043, 0.051, 0.063, 1.0), &gtk::graphene::Rect::new(0.0, 0.0, w, h));
        paintable.snapshot(&snap, w as f64, h as f64);
        let node = snap.to_node().expect("drawn");
        let tex = win.native().and_then(|n| n.renderer()).expect("renderer").render_texture(node, None);
        tex.save_to_png(path).expect("png");
        let _ = view;
    }

    #[test]
    #[ignore]
    fn pictures() {
        gtk::init().expect("a display (broadway)");
        let dir = std::path::PathBuf::from(std::env::var("BT_PREVIEW_DIR").unwrap_or_else(|_| "/tmp".into()));
        let win = gtk::Window::new();
        win.set_default_size(1920, 1080);
        let view = BtView::new();
        let base = gtk::Box::new(gtk::Orientation::Vertical, 0);
        base.set_size_request(1920, 1080);
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&base));
        overlay.add_overlay(view.widget());
        win.set_child(Some(&overlay));
        win.present();

        let on = Adapter { present: true, name: "Living room TV".into(), powered: true, discovering: false };
        let mine = vec![
            dev("AA:00:00:00:00:01", "Sony WH-1000XM5", Kind::Headphones, true, true, None, Some(80)),
            dev("AA:00:00:00:00:02", "Xbox Wireless Controller", Kind::Controller, true, false, None, Some(12)),
            dev("AA:00:00:00:00:03", "Living room remote", Kind::Remote, true, true, None, Some(70)),
        ];
        let near = vec![
            dev("BB:00:00:00:00:01", "DualSense Wireless Controller", Kind::Controller, false, false, Some(-48), Some(90)),
            dev("BB:00:00:00:00:02", "JBL Flip 6", Kind::Speaker, false, false, Some(-62), None),
            dev("BB:00:00:00:00:03", "Logitech K380", Kind::Keyboard, false, false, Some(-78), None),
            dev("BB:00:00:00:00:04", "Voice Remote", Kind::Remote, false, false, Some(-90), None),
        ];
        let mut all = mine.clone();
        all.extend(near.clone());

        let mut s = BtScreen::new();
        s.apply(Event::Snapshot(on.clone(), all.clone()));
        s.handle(Action::Down, 1);
        view.show(&s.view());
        render(&view, &win, &dir.join("bt-1-home.png"));

        s.handle(Action::Up, 2);
        s.handle(Action::Ok, 3);
        view.show(&s.view());
        render(&view, &win, &dir.join("bt-2-scan.png"));

        s.handle(Action::Ok, 4);
        s.take_cmds();
        view.show(&s.view());
        render(&view, &win, &dir.join("bt-3-pairing.png"));

        s.apply(Event::Confirm("482913".into()));
        view.show(&s.view());
        render(&view, &win, &dir.join("bt-4-confirm.png"));

        s.handle(Action::Ok, 5);
        s.apply(Event::PairOk);
        s.apply(Event::TrustOk);
        s.apply(Event::ConnectOk);
        view.show(&s.view());
        render(&view, &win, &dir.join("bt-5-done-controller.png"));

        s.handle(Action::Ok, 6);
        s.handle(Action::Ok, 7);
        s.handle(Action::Down, 8);
        s.handle(Action::Ok, 9);
        s.take_cmds();
        s.apply(Event::PairFail("org.bluez.Error.AuthenticationFailed".into()));
        view.show(&s.view());
        render(&view, &win, &dir.join("bt-6-failed.png"));
        eprintln!("pictures in {}", dir.display());
    }
}
