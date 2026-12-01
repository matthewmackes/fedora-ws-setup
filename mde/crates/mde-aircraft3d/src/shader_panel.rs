//! The widget that shows a GLSL stage scene (feature `gtk`): a GLArea that fills its space and draws the current scene with the latest
//! inputs. Compile errors are kept (and shown by the app); if frames get too slow the scene freezes to a still and retries, like the
//! aircraft hologram (the load guard).

use crate::guard::LoadGuard;
use crate::render::ShaderScene;
use crate::shader::Inputs;
use gtk::prelude::*;
use gtk4 as gtk;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct St {
    /// The scene's source and a counter that changes when it does (so the GL object is rebuilt).
    source: Option<String>,
    version: u64,
    compiled: Option<(ShaderScene, u64)>,
    error: Option<String>,
    inputs: Option<Inputs>,
    frozen: bool,
    guard: LoadGuard,
    /// A source that failed to compile: not tried again until the source changes.
    failed: Option<String>,
    /// The scene's own clock (it starts when the scene is chosen).
    t0: Option<std::time::Instant>,
}

fn reduced_motion() -> bool {
    !gtk::Settings::default().map(|s| s.is_gtk_enable_animations()).unwrap_or(true)
}

pub struct ShaderPanel {
    pub widget: gtk::GLArea,
    st: Rc<RefCell<St>>,
}

impl ShaderPanel {
    pub fn new() -> Rc<Self> {
        let widget = gtk::GLArea::new();
        widget.set_required_version(3, 3);
        widget.set_hexpand(true);
        widget.set_vexpand(true);
        widget.set_can_target(false);
        widget.set_visible(false);
        let st: Rc<RefCell<St>> = Rc::default();
        {
            let st = st.clone();
            widget.connect_unrealize(move |a| {
                a.make_current();
                st.borrow_mut().compiled = None;
            });
        }
        {
            let st = st.clone();
            widget.connect_render(move |a, _| {
                let mut s = st.borrow_mut();
                let (Some(src), Some(inputs)) = (s.source.clone(), s.inputs.clone()) else { return gtk::glib::Propagation::Stop };
                if s.compiled.as_ref().map(|(_, v)| *v) != Some(s.version) {
                    a.make_current();
                    s.compiled = None;
                    match crate::render::context_from_epoxy().and_then(|gl| ShaderScene::new(gl, &src)) {
                        Ok(sc) => {
                            s.compiled = Some((sc, s.version));
                            s.error = None;
                        }
                        Err(e) => {
                            s.error = Some(e);
                            s.failed = Some(src.clone());
                        }
                    }
                }
                if s.compiled.is_none() {
                    crate::render::clear_transparent((a.width() * a.scale_factor()).max(1), (a.height() * a.scale_factor()).max(1));
                }
                if let Some((sc, _)) = s.compiled.as_ref() {
                    // The scene runs on its own clock; with reduced motion it is one still moment with no beat.
                    let calm = reduced_motion();
                    let time = if calm { 3.0 } else { s.t0.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0) };
                    sc.draw(&Inputs { width: (a.width() * a.scale_factor()) as f32, height: (a.height() * a.scale_factor()) as f32, time, beat: if calm { 0.0 } else { inputs.beat }, ..inputs });
                }
                gtk::glib::Propagation::Stop
            });
        }
        {
            let (a, st) = (widget.clone(), st.clone());
            let last: std::cell::Cell<Option<i64>> = std::cell::Cell::new(None);
            widget.add_tick_callback(move |_, clock| {
                if !a.is_visible() || reduced_motion() {
                    last.set(None);
                    return gtk::glib::ControlFlow::Continue;
                }
                let (now_us, mut s) = (clock.frame_time(), st.borrow_mut());
                let now_ms = (now_us / 1000).max(0) as u64;
                if s.frozen {
                    if s.guard.retry_due(now_ms) {
                        s.frozen = false;
                        last.set(None);
                        drop(s);
                        a.queue_render();
                    }
                    return gtk::glib::ControlFlow::Continue;
                }
                if let Some(prev) = last.get() {
                    if s.guard.observe((now_us - prev) as f64 / 1000.0, now_ms) {
                        s.frozen = true;
                    }
                }
                last.set(Some(now_us));
                drop(s);
                a.queue_render();
                gtk::glib::ControlFlow::Continue
            });
        }
        Rc::new(Self { widget, st })
    }

    /// Show this scene (its `mainImage` source).
    pub fn set_scene(&self, source: &str) {
        let mut s = self.st.borrow_mut();
        if s.failed.as_deref() == Some(source) {
            return; // it did not compile: it stays transparent (the stage shows through) until the file changes
        }
        if s.source.as_deref() != Some(source) {
            s.source = Some(source.to_string());
            s.version += 1;
            s.error = None;
            s.failed = None;
            s.frozen = false;
            s.t0 = Some(std::time::Instant::now());
        }
        drop(s);
        self.widget.set_visible(true);
        self.widget.queue_render();
    }

    pub fn set_inputs(&self, inputs: Inputs) {
        self.st.borrow_mut().inputs = Some(inputs);
    }

    pub fn hide(&self) {
        self.widget.set_visible(false);
    }

    /// The compiler's message when the shader did not compile.
    pub fn error(&self) -> Option<String> {
        self.st.borrow().error.clone()
    }
}
