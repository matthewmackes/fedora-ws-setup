//! `mde-tv`: the set-top Lean Back host window (W1124a). The GTK layer is thin: it shows the startup
//! wordmark and sends keys into the model. Apps are embedded by W1124c; the Plymouth hand-off and
//! session start are W1124b.
//!
//!   mde-tv --selftest    headless checks, prints JSON, exit 0 when ok
//!   mde-tv --windowed    a normal window instead of fullscreen (development)

use gtk4 as gtk;
use gtk::prelude::*;
use leanback::identity;
use leanback::metrics::Metrics;
use mde_tv::startup::{brand_dirs, missing_tiers, wordmark_path};
use mde_tv::{StartupScreen, Tv};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

fn selftest() -> i32 {
    let tv = Tv::new(leanback::app::Host::new(), Box::new(StartupScreen));
    let model_ok = tv.depth() == 1 && tv.active() == leanback::app::AppId::Home;
    // Assets are optional on a development tree: report them, but only the model decides ok.
    let dirs = brand_dirs();
    let missing = missing_tiers(&dirs);
    let out = serde_json::json!({
        "ok": model_ok,
        "name": identity::NAME,
        "model": model_ok,
        "brand_dirs": dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>(),
        "wordmark_missing_tiers": missing,
    });
    println!("{out}");
    if model_ok { 0 } else { 1 }
}

fn main() -> gtk::glib::ExitCode {
    if std::env::args().any(|a| a == "--selftest") {
        std::process::exit(selftest());
    }
    let windowed = std::env::args().any(|a| a == "--windowed");
    let app = gtk::Application::builder().application_id("org.mde.Tv").build();
    app.connect_activate(move |app| {
        let display = gtk::gdk::Display::default().expect("a display");
        let metrics = leanback::view::metrics_for_display(&display);
        leanback::view::install_theme(&display, &metrics);
        leanback::view::install_motion(&display);
        let win = gtk::ApplicationWindow::builder().application(app).title(identity::NAME).build();
        if !windowed {
            win.fullscreen();
        }
        win.add_css_class("lb-root");
        let center = gtk::Box::new(gtk::Orientation::Vertical, 0);
        center.set_halign(gtk::Align::Center);
        center.set_valign(gtk::Align::Center);
        if let Some(p) = wordmark_path(metrics_height(&metrics), &brand_dirs()) {
            let pic = gtk::Picture::for_filename(p);
            pic.set_can_shrink(false);
            center.append(&pic);
        } else {
            let l = gtk::Label::new(Some(identity::NAME));
            l.add_css_class("lb-title");
            center.append(&l);
        }
        win.set_child(Some(&center));

        let tv = Rc::new(RefCell::new(Tv::new(leanback::app::Host::new(), Box::new(StartupScreen))));
        let started = Instant::now();
        let keys = gtk::EventControllerKey::new();
        let tv2 = tv.clone();
        let win2 = win.clone();
        keys.connect_key_pressed(move |_, key, _, state| {
            if let Some(action) = leanback::view::key_to_action(key, state.contains(gtk::gdk::ModifierType::CONTROL_MASK), false) {
                let now = started.elapsed().as_millis() as u64;
                for e in tv2.borrow_mut().handle(action, now) {
                    if e == leanback::screen::Effect::LeaveLeanBack {
                        win2.close();
                    }
                }
                return gtk::glib::Propagation::Stop;
            }
            gtk::glib::Propagation::Proceed
        });
        win.add_controller(keys);
        win.present();
        // First frame drawn: hand the screen over from the boot splash (W1124b). One idle tick lets the
        // window map before Plymouth lets go.
        gtk::glib::idle_add_local_once(|| {
            mde_tv::handoff::quit_splash_if_enabled();
        });
    });
    app.run_with_args::<&str>(&[])
}

/// The output height Metrics were built for (scale is height / 1080).
fn metrics_height(m: &Metrics) -> u32 {
    (m.scale * 1080.0).round() as u32
}
