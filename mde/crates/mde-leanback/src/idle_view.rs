//! GTK views for idle behaviour (W843, W844): the "Still watching?" prompt and the fanart
//! screensaver. Timing lives in [`crate::idle`]; these only draw.

use crate::idle::StillWatchingResult;
use gtk4 as gtk;
use gtk::prelude::*;

pub struct StillWatchingView {
    root: gtk::Box,
    countdown: gtk::Label,
}

impl StillWatchingView {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 18);
        root.add_css_class("lb-osd");
        root.set_halign(gtk::Align::Center);
        root.set_valign(gtk::Align::Center);
        let title = gtk::Label::new(Some("Still watching?"));
        title.add_css_class("lb-title");
        let hint = gtk::Label::new(Some("Press any key to keep playing"));
        hint.add_css_class("lb-dim");
        let countdown = gtk::Label::new(None);
        countdown.add_css_class("lb-heading");
        root.append(&title);
        root.append(&hint);
        root.append(&countdown);
        root.set_visible(false);
        Self { root, countdown }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Update from the countdown. Returns true while the prompt should stay up.
    pub fn render(&self, r: StillWatchingResult) -> bool {
        match r {
            StillWatchingResult::Waiting { seconds_left } => {
                self.countdown.set_text(&format!("Pausing in {seconds_left} s"));
                self.root.set_visible(true);
                true
            }
            StillWatchingResult::TimedOut => {
                self.root.set_visible(false);
                false
            }
        }
    }

    pub fn dismiss(&self) {
        self.root.set_visible(false);
    }
}

impl Default for StillWatchingView {
    fn default() -> Self {
        Self::new()
    }
}

/// A slow, dim fanart slideshow shown after 10 minutes on a menu. The host feeds it picture paths.
pub struct Screensaver {
    root: gtk::Overlay,
    picture: gtk::Picture,
    clock: gtk::Label,
}

impl Screensaver {
    pub fn new() -> Self {
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.add_css_class("lb-root");
        let root = gtk::Overlay::new();
        root.set_child(Some(&picture));
        let clock = gtk::Label::new(None);
        clock.add_css_class("lb-title");
        clock.set_halign(gtk::Align::End);
        clock.set_valign(gtk::Align::End);
        clock.set_margin_end(96);
        clock.set_margin_bottom(54);
        root.add_overlay(&clock);
        root.set_visible(false);
        Self { root, picture, clock }
    }

    pub fn widget(&self) -> &gtk::Overlay {
        &self.root
    }

    pub fn show(&self, picture: Option<&std::path::Path>, hhmm: &str) {
        match picture {
            Some(p) => self.picture.set_filename(Some(p)),
            None => self.picture.set_paintable(gtk::gdk::Paintable::NONE),
        }
        self.clock.set_text(hhmm);
        self.root.set_visible(true);
    }

    pub fn hide(&self) {
        self.root.set_visible(false);
    }
}

impl Default for Screensaver {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_counts_down_then_hides_and_screensaver_shows_and_hides() {
        // Merged from `prompt_counts_down_then_hides` and `screensaver_shows_and_hides`; each runs in its own closure.
        (|| {
        let _ = crate::view::on_gtk(|| {
            let v = StillWatchingView::new();
            assert!(v.render(StillWatchingResult::Waiting { seconds_left: 42 }));
            assert!(v.widget().is_visible());
            assert!(!v.render(StillWatchingResult::TimedOut));
            assert!(!v.widget().is_visible());
        });
    })();
        (|| {
        let _ = crate::view::on_gtk(|| {
            let s = Screensaver::new();
            s.show(None, "21:05");
            assert!(s.widget().is_visible());
            s.hide();
            assert!(!s.widget().is_visible());
        });
    })();
    }
}
