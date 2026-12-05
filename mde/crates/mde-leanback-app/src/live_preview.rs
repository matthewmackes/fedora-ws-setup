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
    /// (position, when it last moved) so a frozen picture can be told from a moving one.
    last_pos: std::cell::Cell<(f64, u64)>,
    /// The channel a preview is wanted for, when it started trying, and how many times it has had to retry.
    want: RefCell<Option<String>>,
    since_ms: std::cell::Cell<u64>,
    retries: std::cell::Cell<u32>,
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
            last_pos: std::cell::Cell::new((-1.0, 0)),
            want: RefCell::new(None),
            since_ms: std::cell::Cell::new(0),
            retries: std::cell::Cell::new(0),
        }
    }

    /// What to tell the viewer about the corner picture: `None` when it is playing (or none is wanted), else "Tuning…" before the
    /// first picture, "Buffering…" while the player refills or the picture has stopped advancing, "Reconnecting…" on a retry.
    /// Never a silent black box.
    pub fn status(&self, now_ms: u64) -> Option<&'static str> {
        self.want.borrow().as_ref()?;
        let retrying = self.retries.get() > 0;
        let player = self.player.borrow();
        let Some(p) = player.as_ref() else { return Some("Tuning\u{2026}") };
        if !self.picture.is_visible() || p.state() != nv::player::PlayState::Playing {
            return Some(if retrying { "Reconnecting\u{2026}" } else { "Tuning\u{2026}" });
        }
        if p.is_buffering() {
            return Some("Buffering\u{2026}");
        }
        let pos = p.position_secs();
        let (last, at) = self.last_pos.get();
        if (pos - last).abs() > 0.25 {
            self.last_pos.set((pos, now_ms));
            return None;
        }
        (now_ms.saturating_sub(at) > 2_500).then_some("Buffering\u{2026}")
    }

    /// Called often: if a wanted preview has errored, never produced a picture, or stopped moving for too long, start it again
    /// (a fresh Pluto session from the second retry on), waiting a little longer each time.
    fn watchdog(&self, now_ms: u64) {
        let Some(channel) = self.want.borrow().clone() else { return };
        let errored = self.player.borrow().as_ref().is_some_and(|p| p.poll_events().iter().any(|e| matches!(e, nv::player::PlayerEvent::Error(_))));
        if self.status(now_ms).is_none() {
            self.since_ms.set(now_ms);
            self.retries.set(0);
            return;
        }
        let patience = 8_000 + 4_000 * self.retries.get().min(4) as u64;
        if !errored && now_ms.saturating_sub(self.since_ms.get()) < patience {
            return;
        }
        self.retries.set(self.retries.get() + 1);
        self.since_ms.set(now_ms);
        if self.retries.get() >= 2 {
            LiveSlot::with(|s| s.reset_session());
        }
        eprintln!("mde-leanback: preview retry {} for {channel}", self.retries.get());
        let _ = leanback::guard::run("channel preview retry", || self.start(&channel));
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
        self.watchdog(now_ms);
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
                *self.want.borrow_mut() = None;
                self.retries.set(0);
                if let Some(p) = self.player.borrow().as_ref() {
                    p.stop();
                }
                self.picture.set_visible(false);
            }
            Some(PreviewCommand::Start(channel)) => {
                if self.breaker.borrow().is_open(now_ms) {
                    return;
                }
                *self.want.borrow_mut() = Some(channel.clone());
                self.since_ms.set(now_ms);
                self.retries.set(0);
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
