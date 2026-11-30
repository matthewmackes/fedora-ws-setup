//! The W1080 spike: does GTK's GL area draw a Flightradar24 model as a hologram on this machine?
//! Usage: cargo run -p mde-aircraft3d --features gtk --example spike -- <model.glb> [heading] [climb] [seconds-to-run]
//! Prints the GL renderer and what it loaded; the window spins the model slowly. Quits after the given seconds (default: stay).

use aircraft3d::{edges, gltf1, pose, render::Hologram};
use gtk4 as gtk;
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).cloned().unwrap_or_else(|| format!("{}/.cache/neighbourhood-music/models/b736.glb", std::env::var("HOME").unwrap_or_default()));
    let heading: f32 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(40.0);
    let climb: f32 = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(6.0);
    let run_secs: Option<u64> = args.get(4).and_then(|v| v.parse().ok());
    let started = std::time::Instant::now();
    let bytes = std::fs::read(&path).expect("read the model file");
    let model = gltf1::parse(&bytes).expect("parse the glTF 1.0 model");
    let (centre, radius) = pose::fit(&model);
    let lines = edges::feature_edges(&model, 28.0);
    println!("loaded {path}: {} vertices, {} triangles, {} feature edges, parsed+edges in {:?}", model.positions.len(), model.triangle_count(), lines.len(), started.elapsed());

    let app = gtk::Application::builder().application_id("org.mde.aircraft3d.spike").build();
    let (model, lines) = (Rc::new(model), Rc::new(lines));
    app.connect_activate(move |app| {
        let win = gtk::ApplicationWindow::builder().application(app).title("aircraft3d spike").default_width(960).default_height(540).build();
        let area = gtk::GLArea::new();
        area.set_required_version(3, 3);
        area.set_has_depth_buffer(true);
        let holo: Rc<RefCell<Option<Hologram>>> = Rc::default();
        {
            let (holo, model, lines) = (holo.clone(), model.clone(), lines.clone());
            area.connect_realize(move |a| {
                a.make_current();
                if let Some(e) = a.error() {
                    println!("GL error on realize: {e}");
                    return;
                }
                let loader = aircraft3d::render::epoxy_loader().expect("libepoxy");
                let gl = unsafe { glow::Context::from_loader_function(|s| loader(s)) };
                match Hologram::new(gl, &model, &lines) {
                    Ok(h) => {
                        println!("GL OK: {}", h.renderer_name());
                        *holo.borrow_mut() = Some(h);
                    }
                    Err(e) => println!("hologram setup failed: {e}"),
                }
            });
        }
        {
            let holo = holo.clone();
            let t0 = std::time::Instant::now();
            area.connect_render(move |a, _ctx| {
                let (w, h) = (a.width() * a.scale_factor(), a.height() * a.scale_factor());
                if let Some(hg) = holo.borrow().as_ref() {
                    let spin = (t0.elapsed().as_secs_f32() * 25.0) % 360.0;
                    let m = pose::orientation(heading + spin, climb, 0.0) * glam::Mat4::from_translation(-centre);
                    hg.draw(pose::camera(w as f32 / h.max(1) as f32, radius) * m, [0.20, 0.85, 0.95], w, h);
                }
                gtk::glib::Propagation::Stop
            });
        }
        area.add_tick_callback(|a, _| {
            a.queue_render();
            gtk::glib::ControlFlow::Continue
        });
        win.set_child(Some(&area));
        win.present();
        if let Some(s) = run_secs {
            let app = app.clone();
            gtk::glib::timeout_add_seconds_local_once(s as u32, move || app.quit());
        }
    });
    app.run_with_args(&["spike"]);
}
