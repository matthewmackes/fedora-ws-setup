//! Live TV corner preview (W853): muted HLS in the guide's preview slot after focus settles.

use crate::live::LiveSlot;
use gstreamer::prelude::*;
use gtk4 as gtk;
use gtk::prelude::*;
use leanback::preview::{PreviewCommand, PreviewController};
use std::cell::RefCell;
use std::rc::Rc;

/// GTK overlay + muted preview pipeline for the timeline guide.
pub struct LivePreview {
    pub controller: RefCell<PreviewController>,
    pub picture: gtk::Picture,
    pub box_: gtk::ScrolledWindow,
    player: RefCell<Option<Rc<nv::player::Player>>>,
    breaker: RefCell<leanback::guard::Breaker>,
}

impl LivePreview {
    pub fn new() -> Self {
        let picture = gtk::Picture::new();
        picture.add_css_class("lb-preview");
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.set_can_target(false);
        picture.set_visible(false);
        let box_ = gtk::ScrolledWindow::new();
        box_.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
        box_.set_propagate_natural_width(false);
        box_.set_propagate_natural_height(false);
        box_.set_halign(gtk::Align::Start);
        box_.set_valign(gtk::Align::Start);
        box_.set_size_request(384, 216);
        box_.set_can_target(false);
        box_.set_child(Some(&picture));
        Self {
            controller: RefCell::new(PreviewController::new(true)),
            picture,
            box_,
            player: RefCell::new(None),
            breaker: RefCell::new(leanback::guard::Breaker::new(3, 300_000)),
        }
    }

    pub fn set_slot_geometry(&self, pw: i32, ph: i32, margin_x: i32, margin_y: i32) {
        self.box_.set_size_request(pw, ph);
        self.box_.set_margin_start(margin_x);
        self.box_.set_margin_top(margin_y);
    }

    /// Focus moved on the guide (or left it). Apply any immediate Stop.
    pub fn follow_focus(&self, channel: Option<&str>, on_guide: bool, now_ms: u64) {
        let cmd = {
            let mut p = self.controller.borrow_mut();
            if on_guide {
                p.focus(channel, now_ms)
            } else {
                p.close()
            }
        };
        self.apply(cmd, now_ms);
    }

    pub fn tick(&self, now_ms: u64) {
        let cmd = self.controller.borrow_mut().tick(now_ms);
        self.apply(cmd, now_ms);
    }

    /// Full-screen tune claimed the decoder: stop the corner preview.
    pub fn on_full_tune(&self, now_ms: u64) {
        let cmd = {
            let mut p = self.controller.borrow_mut();
            let _ = p.set_decoder_busy(true);
            p.close()
        };
        self.apply(cmd, now_ms);
    }

    /// Back on the guide: allow corner preview again.
    pub fn on_guide_resume(&self) {
        let _ = self.controller.borrow_mut().set_decoder_busy(false);
    }

    fn apply(&self, cmd: Option<PreviewCommand>, now_ms: u64) {
        match cmd {
            Some(PreviewCommand::Stop) => {
                if let Some(p) = self.player.borrow().as_ref() {
                    p.stop();
                }
                self.picture.set_visible(false);
            }
            Some(PreviewCommand::Start(channel)) => {
                if self.breaker.borrow().is_open(now_ms) {
                    return;
                }
                match leanback::guard::run("channel preview", || self.start(&channel)) {
                    Ok(()) => {}
                    Err(f) => {
                        eprintln!("mde-leanback: {f}");
                        if let Some(p) = self.player.borrow().as_ref() {
                            p.stop();
                        }
                        self.picture.set_visible(false);
                        if self.breaker.borrow_mut().record(now_ms) {
                            eprintln!("mde-leanback: previews paused after repeated failures");
                        }
                    }
                }
            }
            None => {}
        }
    }

    fn start(&self, channel: &str) {
        let url = match LiveSlot::with(|s| s.stream_uri(channel)) {
            Some(Ok(u)) => u,
            Some(Err(e)) => {
                eprintln!("mde-leanback: preview uri: {e}");
                return;
            }
            None => return,
        };
        let existing = self.player.borrow().clone();
        let player = existing.or_else(|| {
            let sink = gstreamer::ElementFactory::make("gtk4paintablesink").build().ok()?;
            let paintable = sink.property::<gtk::gdk::Paintable>("paintable");
            let audio = gstreamer::ElementFactory::make("fakesink").build().ok()?;
            let p = Rc::new(nv::player::Player::new(Some(sink), Some(audio)).ok()?);
            p.set_volume(0.0);
            p.set_video_only(true);
            self.picture.set_paintable(Some(&paintable));
            *self.player.borrow_mut() = Some(p.clone());
            Some(p)
        });
        if let Some(p) = player {
            p.set_live(true);
            p.set_uri(&url);
            if let Err(e) = p.play() {
                eprintln!("mde-leanback: preview play: {e}");
                return;
            }
            self.picture.set_visible(true);
        }
    }
}
