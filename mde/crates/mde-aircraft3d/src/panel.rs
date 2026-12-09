//! The spinning-aircraft panel (W1082, shared by WNY Now and the Music Visual Stage): when the tour (or a click) focuses an aircraft, a GL panel beside the flight card shows its
//! 3D model as a hologram: the real heading and climb, the carrier's colour, red for an emergency. The models are downloaded on
//! first use and cached; a type with no model shows nothing (never a wrong aircraft). Only the focused aircraft is shown.

use crate::{cache, catalog, edges, gltf1, guard::LoadGuard, logos, pose, render::Hologram, specs, tint};
use gtk::prelude::*;
use gtk4 as gtk;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;

/// An aircraft in focus, as the panel needs it (the apps convert their own aircraft records into this).
#[derive(Debug, Clone, Default)]
pub struct Focus {
    /// A stable id (the hex code), so a refresh of the same aircraft does not restart anything.
    pub id: String,
    /// ICAO type designator ("B738").
    pub kind: Option<String>,
    pub callsign: String,
    pub registration: Option<String>,
    pub description: Option<String>,
    pub operator: Option<String>,
    pub track_deg: Option<f64>,
    pub vertical_rate_fpm: Option<f64>,
    pub ground_speed_kt: Option<f64>,
    pub squawk: Option<String>,
    pub emergency: bool,
}

/// The hologram's colour under the high-contrast look.
pub const HIGH_CONTRAST_RGB: [f32; 3] = [1.0, 0.83, 0.0];

/// True when the desktop's animations are switched off (reduced motion): the hologram is then a still picture at its real heading.
fn reduced_motion() -> bool {
    !gtk::Settings::default().map(|s| s.is_gtk_enable_animations()).unwrap_or(true)
}

/// What the panel needs to draw one aircraft.
#[derive(Clone)]
struct Pose {
    heading: f32,
    climb: f32,
    rgb: [f32; 3],
}

struct Mesh {
    model: gltf1::Model,
    lines: Vec<[u32; 2]>,
    centre: crate::glam::Vec3,
    radius: f32,
}

#[derive(Default)]
struct St {
    mesh: Option<Rc<Mesh>>,
    /// The GL objects for the mesh currently uploaded (built lazily inside the render, with the context current).
    holo: Option<(Hologram, usize)>,
    pose: Option<Pose>,
    /// Which aircraft is shown (its hex), so a refresh of the same one does not restart anything.
    hex: Option<String>,
    mesh_id: usize,
    /// The 'nearest family model' note for the aircraft shown, restored when a first-use download finishes.
    family_note: String,
    /// Dropped to a still picture because frames were too slow (the guard); the sway stops.
    frozen: bool,
    guard: LoadGuard,
    /// The high-contrast look: the hologram is drawn in bright yellow (an emergency stays red).
    high_contrast: bool,
    /// Logos being downloaded in the background (carrier, maker), each with the owner's name for the credit line.
    logo_rx: Vec<(String, mpsc::Receiver<Result<logos::Logo, String>>)>,
    /// The credit lines of the logos on show.
    logo_credits: Vec<(String, String, bool)>,
    rx: Option<mpsc::Receiver<Result<std::path::PathBuf, String>>>,
}

pub struct ModelPanel {
    pub widget: gtk::Box,
    area: gtk::GLArea,
    caption: gtk::Label,
    note: gtk::Label,
    facts: gtk::Label,
    logos: gtk::Box,
    credit: gtk::Label,
    st: Rc<RefCell<St>>,
    t0: std::time::Instant,
}

/// The facts line for the aircraft: type, registration, operator.
pub fn caption_for(ac: &Focus) -> String {
    let mut parts: Vec<String> = vec![];
    if let Some(d) = ac.description.as_deref().filter(|d| !d.is_empty()) {
        parts.push(d.to_string());
    } else if let Some(k) = ac.kind.as_deref() {
        parts.push(catalog::model_for(k).map(|c| catalog::display_name(c.model).to_string()).unwrap_or_else(|| k.to_string()));
    }
    if let Some(r) = ac.registration.as_deref() {
        parts.push(r.to_string());
    }
    let carrier = tint::carrier(&ac.callsign).map(|(n, _)| n.to_string()).or_else(|| ac.operator.clone());
    if let Some(c) = carrier {
        parts.push(c);
    }
    parts.join(" \u{b7} ")
}

impl ModelPanel {
    /// The panel for WNY Now's map: model above its text, on a card background.
    pub fn new() -> Rc<Self> {
        Self::build(false)
    }

    /// The compact panel for the Music stage: the model on the left and the text on the right, on no background, so it fits the
    /// picture area and lets the scene's weather show through.
    pub fn new_compact() -> Rc<Self> {
        Self::build(true)
    }

    /// Just the hologram, `width` x `height` pixels, with no text beside it: for a card that carries its own words (Home's
    /// aircraft update). Use [`ModelPanel::show`] as usual; the caption and logos are kept but not drawn.
    pub fn new_art(width: i32, height: i32) -> Rc<Self> {
        let this = Self::build(true);
        if let Some(text) = this.widget.last_child() {
            this.widget.remove(&text);
        }
        this.area.set_size_request(width, height);
        this.widget.set_margin_end(0);
        this.widget.set_margin_bottom(0);
        this.widget.set_halign(gtk::Align::Center);
        this.widget.set_valign(gtk::Align::Center);
        this
    }

    fn build(compact: bool) -> Rc<Self> {
        let widget = gtk::Box::new(if compact { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical }, if compact { 12 } else { 2 });
        if !compact {
            widget.add_css_class("lb-guide-panel");
        }
        widget.set_halign(gtk::Align::End);
        widget.set_valign(gtk::Align::End);
        widget.set_margin_end(24);
        widget.set_margin_bottom(70);
        widget.set_visible(false);
        widget.set_can_target(false);
        let area = gtk::GLArea::new();
        area.set_required_version(3, 3);
        area.set_has_depth_buffer(true);
        area.set_size_request(if compact { 300 } else { 440 }, if compact { 140 } else { 260 });
        area.set_can_target(false);
        let caption = gtk::Label::new(None);
        caption.add_css_class("lb-small");
        caption.set_wrap(true);
        caption.set_max_width_chars(46);
        let note = gtk::Label::new(None);
        note.add_css_class("lb-dim");
        note.add_css_class("lb-small");
        let facts = gtk::Label::new(None);
        facts.add_css_class("lb-dim");
        facts.add_css_class("lb-small");
        facts.set_wrap(true);
        facts.set_max_width_chars(52);
        let logos = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        logos.set_halign(gtk::Align::Start);
        logos.set_visible(false);
        let credit = gtk::Label::new(Some(cache::CREDIT));
        credit.add_css_class("lb-dim");
        credit.set_wrap(true);
        credit.set_max_width_chars(60);
        credit.set_opacity(0.55);
        if compact {
            let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
            text.set_valign(gtk::Align::Center);
            text.set_hexpand(false);
            caption.set_xalign(0.0);
            note.set_xalign(0.0);
            facts.set_xalign(0.0);
            credit.set_xalign(0.0);
            caption.set_max_width_chars(40);
            facts.set_max_width_chars(40);
            credit.set_max_width_chars(44);
            for w in [logos.upcast_ref::<gtk::Widget>(), caption.upcast_ref(), note.upcast_ref(), facts.upcast_ref(), credit.upcast_ref()] {
                text.append(w);
            }
            widget.append(&area);
            widget.append(&text);
        } else {
            for w in [area.upcast_ref::<gtk::Widget>(), logos.upcast_ref(), caption.upcast_ref(), note.upcast_ref(), facts.upcast_ref(), credit.upcast_ref()] {
                widget.append(w);
            }
        }
        let st: Rc<RefCell<St>> = Rc::default();
        {
            // When the area is taken out of the window its GL context goes; release our objects with it so a later realize rebuilds them.
            let st = st.clone();
            area.connect_unrealize(move |a| {
                a.make_current();
                st.borrow_mut().holo = None;
            });
        }
        let this = Rc::new(Self { widget, area, caption, note, facts, logos, credit, st, t0: std::time::Instant::now() });
        {
            let me = Rc::downgrade(&this);
            this.area.connect_render(move |a, _| {
                let Some(me) = me.upgrade() else { return gtk::glib::Propagation::Stop };
                me.draw(a);
                gtk::glib::Propagation::Stop
            });
        }
        {
            let a = this.area.clone();
            let me = Rc::downgrade(&this);
            let last: std::cell::Cell<Option<i64>> = std::cell::Cell::new(None);
            this.area.add_tick_callback(move |_, clock| {
                let Some(me) = me.upgrade() else { return gtk::glib::ControlFlow::Break };
                if !a.is_visible() {
                    last.set(None);
                    return gtk::glib::ControlFlow::Continue;
                }
                if reduced_motion() {
                    // Reduced motion: drawn when it changes (show), not every frame.
                    return gtk::glib::ControlFlow::Continue;
                }
                let now_us = clock.frame_time();
                let now_ms = (now_us / 1000).max(0) as u64;
                let mut st = me.st.borrow_mut();
                if st.frozen {
                    // A still picture: no animation until the guard says to try again.
                    if st.guard.retry_due(now_ms) {
                        st.frozen = false;
                        last.set(None);
                        drop(st);
                        a.queue_render();
                    }
                    return gtk::glib::ControlFlow::Continue;
                }
                if let Some(prev) = last.get() {
                    let frame_ms = (now_us - prev) as f64 / 1000.0;
                    if st.guard.observe(frame_ms, now_ms) {
                        st.frozen = true;
                    }
                }
                last.set(Some(now_us));
                drop(st);
                a.queue_render();
                gtk::glib::ControlFlow::Continue
            });
        }
        // Poll for a finished download.
        {
            let me = Rc::downgrade(&this);
            gtk::glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
                let Some(me) = me.upgrade() else { return gtk::glib::ControlFlow::Break };
                me.poll_download();
                gtk::glib::ControlFlow::Continue
            });
        }
        this
    }

    fn draw(&self, a: &gtk::GLArea) {
        let (w, h) = (a.width() * a.scale_factor(), a.height() * a.scale_factor());
        let mut st = self.st.borrow_mut();
        let (Some(mesh), Some(pose_)) = (st.mesh.clone(), st.pose.clone()) else { return };
        if st.holo.as_ref().map(|(_, id)| *id) != Some(st.mesh_id) {
            a.make_current();
            match crate::render::context_from_epoxy().and_then(|gl| Hologram::new(gl, &mesh.model, &mesh.lines)) {
                Ok(hg) => st.holo = Some((hg, st.mesh_id)),
                Err(e) => {
                    eprintln!("aircraft hologram: {e}");
                    return;
                }
            }
        }
        // The real heading and climb, with a slow sway (+-25 degrees) so the form reads in 3D.
        let sway = if st.frozen || reduced_motion() { 0.0 } else { (self.t0.elapsed().as_secs_f32() * 0.5).sin() * 25.0 };
        let m = pose::orientation(pose_.heading + sway, pose_.climb, 0.0) * crate::glam::Mat4::from_translation(-mesh.centre);
        if let Some((hg, _)) = st.holo.as_ref() {
            let rgb = if st.high_contrast && pose_.rgb != tint::EMERGENCY_RGB { HIGH_CONTRAST_RGB } else { pose_.rgb };
            hg.draw(pose::camera(w as f32 / h.max(1) as f32, mesh.radius) * m, rgb, w, h);
        }
    }

    /// Show the model for `ac` (the aircraft in focus), or nothing when its type has no model.
    pub fn show(self: &Rc<Self>, ac: &Focus) {
        let choice = ac.kind.as_deref().and_then(catalog::model_or_stand_in);
        let Some(choice) = choice else {
            self.hide();
            return;
        };
        let rgb = tint::rgb_for(&ac.callsign, ac.emergency);
        let pose_ = Pose { heading: ac.track_deg.unwrap_or(0.0) as f32, climb: pose::climb_angle(ac.vertical_rate_fpm, ac.ground_speed_kt), rgb };
        let mut caption = caption_for(ac);
        if ac.emergency {
            caption = format!("EMERGENCY (squawk {}) \u{b7} {caption}", ac.squawk.as_deref().unwrap_or("?"));
        }
        self.caption.set_text(&caption);
        self.note.set_text(&choice.note);
        self.note.set_visible(!choice.note.is_empty());
        let facts = specs::describe(choice.model).unwrap_or_default();
        self.facts.set_text(&facts);
        self.facts.set_visible(!facts.is_empty());
        self.widget.set_visible(true);
        self.area.queue_render();
        let same = self.st.borrow().hex.as_deref() == Some(ac.id.as_str());
        {
            let mut st = self.st.borrow_mut();
            st.pose = Some(pose_);
            st.hex = Some(ac.id.clone());
            st.family_note = choice.note.clone();
        }
        if !same {
            self.start_logos(ac, choice.model);
        }
        if same && self.st.borrow().mesh.is_some() {
            return;
        }
        match cache::cached(choice.model) {
            Some(p) => self.load(&p),
            None => {
                self.note.set_text(&format!("Downloading the {} model\u{2026}", catalog::display_name(choice.model)));
                self.note.set_visible(true);
                let (tx, rx) = mpsc::channel();
                let stem = choice.model;
                std::thread::spawn(move || {
                    let _ = tx.send(cache::ensure(stem));
                });
                let mut st = self.st.borrow_mut();
                st.mesh = None;
                st.rx = Some(rx);
            }
        }
    }

    /// Show the carrier's and the maker's logos (open-licensed only, from Wikimedia Commons): from the cache at once, else downloaded in
    /// the background. Anything without an acceptable logo simply shows no logo.
    fn start_logos(&self, ac: &Focus, model: &str) {
        while let Some(c) = self.logos.first_child() {
            self.logos.remove(&c);
        }
        self.logos.set_visible(false);
        {
            let mut st = self.st.borrow_mut();
            st.logo_rx.clear();
            st.logo_credits.clear();
        }
        self.credit.set_text(cache::CREDIT);
        let mut wanted: Vec<(String, &'static str)> = vec![];
        let prefix = ac.callsign.trim().to_ascii_uppercase();
        if let (Some((name, _)), Some(title)) = (tint::carrier(&ac.callsign), prefix.get(..3).and_then(logos::carrier_logo_title)) {
            wanted.push((name.to_string(), title));
        }
        if let Some(maker) = logos::maker_of(model) {
            if let (Some(title), Some((_, name, _))) = (logos::maker_logo_title(maker), logos::MAKER_LOGOS.iter().find(|(k, _, _)| *k == maker)) {
                wanted.push((name.to_string(), title));
            }
        }
        for (owner, title) in wanted {
            match logos::cached(title) {
                Some(l) => self.add_logo(&owner, &l),
                None => {
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(logos::ensure(title));
                    });
                    self.st.borrow_mut().logo_rx.push((owner, rx));
                }
            }
        }
    }

    fn add_logo(&self, owner: &str, logo: &logos::Logo) {
        let pic = gtk::Picture::for_filename(&logo.path);
        pic.set_content_fit(gtk::ContentFit::Contain);
        pic.set_can_shrink(true);
        pic.set_size_request(96, 26);
        let plate = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        plate.add_css_class("lb-logo-plate");
        plate.append(&pic);
        plate.set_tooltip_text(Some(owner));
        self.logos.append(&plate);
        self.logos.set_visible(true);
        let mut st = self.st.borrow_mut();
        st.logo_credits.push((owner.to_string(), logo.info.licence.clone(), logo.info.restrictions.to_ascii_lowercase().contains("trademark")));
        self.credit.set_text(&format!("{} \u{b7} {}", cache::CREDIT, logos::combined_credit(&st.logo_credits)));
    }

    fn poll_logos(&self) {
        let ready: Vec<(String, Result<logos::Logo, String>)> = {
            let mut st = self.st.borrow_mut();
            let mut out = vec![];
            st.logo_rx.retain(|(owner, rx)| match rx.try_recv() {
                Ok(r) => {
                    out.push((owner.clone(), r));
                    false
                }
                Err(mpsc::TryRecvError::Empty) => true,
                Err(_) => false,
            });
            out
        };
        for (owner, r) in ready {
            // A logo that is not available (offline, not an accepted licence) just does not appear.
            if let Ok(l) = r {
                self.add_logo(&owner, &l);
            }
        }
    }

    fn poll_download(&self) {
        self.poll_logos();
        let got = self.st.borrow().rx.as_ref().and_then(|rx| rx.try_recv().ok());
        match got {
            Some(Ok(p)) => {
                self.st.borrow_mut().rx = None;
                self.load(&p);
                let note = self.st.borrow().family_note.clone();
                self.note.set_text(&note);
                self.note.set_visible(!note.is_empty());
            }
            Some(Err(e)) => {
                self.st.borrow_mut().rx = None;
                self.note.set_text(&format!("Model not available: {e}"));
            }
            None => {}
        }
    }

    fn load(&self, path: &std::path::Path) {
        let mesh = std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| gltf1::parse(&b)).map(|model| {
            let (centre, radius) = pose::fit(&model);
            let lines = edges::feature_edges(&model, 28.0);
            Rc::new(Mesh { model, lines, centre, radius })
        });
        match mesh {
            Ok(m) => {
                let mut st = self.st.borrow_mut();
                st.mesh = Some(m);
                st.mesh_id += 1;
            }
            Err(e) => {
                self.note.set_text(&format!("Model could not be read: {e}"));
                self.note.set_visible(true);
            }
        }
    }

    /// Switch the high-contrast look on or off (the hologram turns bright yellow; an emergency stays red).
    pub fn set_high_contrast(&self, on: bool) {
        self.st.borrow_mut().high_contrast = on;
        self.area.queue_render();
    }

    pub fn hide(&self) {
        self.widget.set_visible(false);
        let mut st = self.st.borrow_mut();
        st.hex = None;
        st.pose = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ac() -> Focus {
        Focus { id: "a1b2c3".into(), callsign: "DAL1234".into(), registration: Some("N123DL".into()), kind: Some("B738".into()), description: Some("BOEING 737-800".into()), operator: Some("Delta".into()), track_deg: Some(90.0), vertical_rate_fpm: Some(1500.0), ground_speed_kt: Some(280.0), squawk: Some("1200".into()), emergency: false }
    }

    #[test]
    fn the_caption_names_the_type_the_registration_and_the_carrier() {
        assert_eq!(caption_for(&ac()), "BOEING 737-800 \u{b7} N123DL \u{b7} Delta Air Lines");
        let mut a = ac();
        a.description = None;
        a.callsign = "N123DL".into();
        assert_eq!(caption_for(&a), "Boeing 737-800 \u{b7} N123DL \u{b7} Delta", "the operator field when the callsign names no known carrier");
        a.kind = Some("ZZZZ".into());
        a.registration = None;
        a.operator = None;
        assert_eq!(caption_for(&a), "ZZZZ");
    }
}
