//! GTK rendering of the OSD models (W865, W842, W836): the bottom info bar, volume bar, channel
//! banner, channel-number entry, toasts and the leave prompt. Logic stays in [`crate::osd`].

use crate::osd::{percent, InfoBar, Osd, OsdModel};
use gtk4 as gtk;
use gtk::prelude::*;

pub struct OsdView {
    root: gtk::Box,
    title: gtk::Label,
    subtitle: gtk::Label,
    now_next: gtk::Label,
    number: gtk::Label,
    progress: gtk::ProgressBar,
    big: gtk::Label,
    state: std::cell::RefCell<Osd>,
}

impl OsdView {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        root.add_css_class("lb-osd");
        root.set_valign(gtk::Align::End);
        root.set_hexpand(true);
        root.set_can_target(false);

        let big = gtk::Label::new(None);
        big.add_css_class("lb-title");
        big.set_halign(gtk::Align::Center);
        big.set_margin_bottom(12);

        let top = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        let number = gtk::Label::new(None);
        number.add_css_class("lb-title");
        let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let title = gtk::Label::builder().xalign(0.0).build();
        title.add_css_class("lb-heading");
        let subtitle = gtk::Label::builder().xalign(0.0).build();
        subtitle.add_css_class("lb-dim");
        let now_next = gtk::Label::builder().xalign(0.0).build();
        now_next.add_css_class("lb-small");
        col.append(&title);
        col.append(&subtitle);
        col.append(&now_next);
        top.append(&number);
        top.append(&col);

        let progress = gtk::ProgressBar::new();
        progress.add_css_class("lb-progress");

        root.append(&big);
        root.append(&top);
        root.append(&progress);
        root.set_visible(false);
        Self { root, title, subtitle, now_next, number, progress, big, state: Default::default() }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Show a model now.
    pub fn show(&self, model: OsdModel, now_ms: u64) {
        self.state.borrow_mut().show(model, now_ms);
        self.refresh(now_ms);
    }

    /// Call from a timer (about 4 Hz) to hide the OSD when it expires.
    pub fn refresh(&self, now_ms: u64) {
        let st = self.state.borrow();
        let Some(m) = st.visible(now_ms) else {
            self.root.set_visible(false);
            return;
        };
        self.root.set_opacity(st.opacity(now_ms) as f64);
        self.big.set_visible(false);
        self.progress.set_visible(false);
        for l in [&self.number, &self.title, &self.subtitle, &self.now_next] {
            l.set_visible(false);
        }
        match m {
            OsdModel::Info(i) => self.info(i),
            OsdModel::Volume { level, muted } => {
                self.title.set_text(&if *muted { "Muted".to_string() } else { format!("Volume {}%", percent(*level)) });
                self.title.set_visible(true);
                self.progress.set_fraction((*level as f64).clamp(0.0, 1.0));
                self.progress.set_visible(true);
            }
            OsdModel::Seek { position_secs, delta_secs, duration_secs } => {
                self.title.set_text(&format!("{} ({}{})", fmt_time(*position_secs), if *delta_secs >= 0 { "+" } else { "-" }, fmt_time(delta_secs.abs())));
                self.title.set_visible(true);
                if let Some(d) = duration_secs.filter(|d| *d > 0) {
                    self.progress.set_fraction((*position_secs as f64 / d as f64).clamp(0.0, 1.0));
                    self.progress.set_visible(true);
                }
            }
            OsdModel::ChannelEntry(text) => {
                self.big.set_text(text);
                self.big.set_visible(true);
            }
            OsdModel::ChannelBanner { number, name } => {
                if let Some(n) = number {
                    self.number.set_text(&n.to_string());
                    self.number.set_visible(true);
                }
                self.title.set_text(name);
                self.title.set_visible(true);
            }
            OsdModel::Toast(t) => {
                self.title.set_text(t);
                self.title.set_visible(true);
            }
            OsdModel::LeavePrompt => {
                self.title.set_text("Press Back again to leave Lean Back");
                self.title.set_visible(true);
            }
        }
        self.root.set_visible(true);
    }

    fn info(&self, i: &InfoBar) {
        if let Some(n) = i.number {
            self.number.set_text(&n.to_string());
            self.number.set_visible(true);
        }
        self.title.set_text(&i.title);
        self.title.set_visible(true);
        if let Some(s) = &i.subtitle {
            self.subtitle.set_text(s);
            self.subtitle.set_visible(true);
        }
        let nn = match (&i.now, &i.next) {
            (Some(n), Some(x)) => Some(format!("Now: {n}   ·   Next: {x}")),
            (Some(n), None) => Some(format!("Now: {n}")),
            (None, Some(x)) => Some(format!("Next: {x}")),
            _ => None,
        };
        if let Some(t) = nn {
            self.now_next.set_text(&t);
            self.now_next.set_visible(true);
        }
        if let Some(p) = i.progress {
            self.progress.set_fraction(p as f64);
            self.progress.set_visible(true);
        }
    }
}

impl Default for OsdView {
    fn default() -> Self {
        Self::new()
    }
}

/// `1:05:09` or `5:09`.
pub fn fmt_time(secs: i64) -> String {
    let s = secs.max(0);
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m}:{sec:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_format_and_the_osd_shows_and_expires() {
        // Merged from `times_format` and `the_osd_shows_and_expires`; each runs in its own closure.
        (|| {
        assert_eq!(fmt_time(309), "5:09");
        assert_eq!(fmt_time(3909), "1:05:09");
        assert_eq!(fmt_time(-4), "0:00");
    })();
        (|| {
        let _ = crate::view::on_gtk(|| {
            let v = OsdView::new();
            v.show(OsdModel::Volume { level: 0.55, muted: false }, 0);
            assert!(v.widget().is_visible());
            v.refresh(10_000);
            assert!(!v.widget().is_visible());
            v.show(OsdModel::ChannelBanner { number: Some(12), name: "News".into() }, 20_000);
            assert!(v.widget().is_visible());
        });
    })();
    }
}
