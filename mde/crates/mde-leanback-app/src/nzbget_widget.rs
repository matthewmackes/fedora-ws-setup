//! The NZBGet popup: the same pattern as the Ring Cache and Prowlarr popups. It slides in at the upper right when downloads start,
//! finish, pause or resume, and stays while something is downloading; it shows the connection the downloads go through (the news
//! server, its port, whether it is encrypted and how many connections), the queue and the speed. It never takes focus, stays hidden
//! over full-screen video, and waits its turn while another popup is in the corner.

use crate::cache_widget::{Inputs, Slide, WIDTH};
use crate::icons::{self, Icon};
use gtk::prelude::*;
use gtk4 as gtk;
use mde_media_core::arr::{NewsServer, NzbSnapshot};

/// "3.1 MB/s", or "-" when nothing is moving.
pub fn speed_text(bps: u64) -> String {
    if bps == 0 {
        "\u{2013}".into()
    } else if bps >= 1_048_576 {
        format!("{:.1} MB/s", bps as f64 / 1_048_576.0)
    } else {
        format!("{} KB/s", bps / 1024)
    }
}

pub fn size_text(mb: u64) -> String {
    if mb >= 1024 * 1024 {
        format!("{:.1} TB", mb as f64 / (1024.0 * 1024.0))
    } else if mb >= 1024 {
        format!("{:.1} GB", mb as f64 / 1024.0)
    } else {
        format!("{mb} MB")
    }
}

/// The two connection lines: address with port, and the encryption and connection count.
pub fn connection_lines(s: Option<&NewsServer>) -> (String, String) {
    match s {
        Some(s) => (s.address(), s.detail()),
        None => ("No news server".into(), "Set one up in NZBGet".into()),
    }
}

/// How much of the queue is done, 0.0-1.0.
pub fn overall(s: &NzbSnapshot) -> f64 {
    if s.queue.is_empty() {
        return 0.0;
    }
    s.queue.iter().map(|i| i.percent as f64).sum::<f64>() / (100.0 * s.queue.len() as f64)
}

pub struct NzbgetWidget {
    revealer: gtk::Revealer,
    word: gtk::Label,
    fill: gtk::Box,
    address: gtk::Label,
    detail: gtk::Label,
    lines: gtk::Box,
    figures: gtk::Label,
    slide: std::cell::RefCell<Slide>,
    shown_text: std::cell::RefCell<String>,
}

fn kicker(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("lb-cw-kicker");
    l.set_xalign(0.0);
    l
}

impl NzbgetWidget {
    pub fn new() -> Self {
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 4);
        panel.add_css_class("lb-cw");
        panel.set_size_request(WIDTH, -1);

        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(&icons::picture(Icon::Download, 28, icons::ACCENT));
        let title = gtk::Label::new(Some("NZBGet"));
        title.add_css_class("lb-cw-title");
        title.set_hexpand(true);
        title.set_xalign(0.0);
        let word = gtk::Label::new(Some("Idle"));
        word.add_css_class("lb-cw-word");
        head.append(&title);
        head.append(&word);
        panel.append(&head);

        let track = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        track.add_css_class("lb-cw-health-track");
        track.set_size_request(WIDTH - 36, 6);
        let fill = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        fill.add_css_class("lb-cw-health-fill");
        fill.set_halign(gtk::Align::Start);
        fill.set_size_request(0, 6);
        track.append(&fill);
        panel.append(&track);

        panel.append(&kicker("CONNECTION"));
        let address = gtk::Label::new(None);
        address.add_css_class("lb-cw-row");
        address.set_xalign(0.0);
        address.set_ellipsize(gtk::pango::EllipsizeMode::End);
        panel.append(&address);
        let detail = gtk::Label::new(None);
        detail.add_css_class("lb-cw-dim");
        detail.set_xalign(0.0);
        panel.append(&detail);

        panel.append(&kicker("DOWNLOADS"));
        let lines = gtk::Box::new(gtk::Orientation::Vertical, 2);
        panel.append(&lines);
        let figures = gtk::Label::new(None);
        figures.add_css_class("lb-cw-dim");
        figures.set_xalign(0.0);
        figures.set_wrap(true);
        figures.set_max_width_chars(34);
        panel.append(&figures);

        let revealer = gtk::Revealer::new();
        revealer.set_transition_type(gtk::RevealerTransitionType::SlideLeft);
        revealer.set_transition_duration(300);
        revealer.set_halign(gtk::Align::End);
        revealer.set_valign(gtk::Align::Start);
        revealer.set_can_target(false);
        revealer.set_child(Some(&panel));
        revealer.set_reveal_child(false);
        Self { revealer, word, fill, address, detail, lines, figures, slide: Default::default(), shown_text: Default::default() }
    }

    pub fn widget(&self) -> &gtk::Revealer {
        &self.revealer
    }

    pub fn is_shown(&self) -> bool {
        self.revealer.reveals_child()
    }

    /// Decide and draw (about twice a second). `other_shown`: another popup is in the corner, so wait.
    pub fn update(&self, now_ms: u64, over_video: bool, other_shown: bool, snap: Option<&NzbSnapshot>) {
        let Some(snap) = snap else {
            if self.revealer.reveals_child() {
                self.revealer.set_reveal_child(false);
            }
            return;
        };
        let inputs = Inputs { active: snap.active(), signature: snap.signature(), low_disk: false, over_video, called: false };
        let show = self.slide.borrow_mut().visible(now_ms, inputs) && !other_shown;
        if show != self.revealer.reveals_child() {
            self.revealer.set_reveal_child(show);
        }
        if !show {
            return;
        }
        let text = format!("{snap:?}");
        if *self.shown_text.borrow() == text {
            return;
        }
        *self.shown_text.borrow_mut() = text;
        self.word.set_text(snap.word());
        self.fill.set_size_request(((WIDTH - 36) as f64 * overall(snap)).round() as i32, 6);
        let (address, detail) = connection_lines(snap.server.as_ref());
        self.address.set_text(&address);
        self.detail.set_text(&detail);
        while let Some(c) = self.lines.first_child() {
            self.lines.remove(&c);
        }
        for i in snap.queue.iter().take(4) {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let name = gtk::Label::new(Some(&i.name));
            name.add_css_class("lb-cw-row");
            name.set_xalign(0.0);
            name.set_hexpand(true);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let pct = gtk::Label::new(Some(&format!("{} %", i.percent)));
            pct.add_css_class("lb-cw-num");
            row.append(&name);
            row.append(&pct);
            self.lines.append(&row);
        }
        if snap.queue.len() > 4 {
            let more = gtk::Label::new(Some(&format!("and {} more", snap.queue.len() - 4)));
            more.add_css_class("lb-cw-dim");
            more.set_xalign(0.0);
            self.lines.append(&more);
        }
        if snap.queue.is_empty() {
            let l = gtk::Label::new(Some("Nothing queued"));
            l.add_css_class("lb-cw-dim");
            l.set_xalign(0.0);
            self.lines.append(&l);
        }
        let mut f = vec![speed_text(snap.rate_bps)];
        if snap.remaining_mb > 0 {
            f.push(format!("{} left", size_text(snap.remaining_mb)));
        }
        if snap.free_disk_mb > 0 {
            f.push(format!("{} free", size_text(snap.free_disk_mb)));
        }
        self.figures.set_text(&f.join("  \u{b7}  "));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mde_media_core::arr::NzbItem;

    #[test]
    fn the_connection_line_carries_the_port_and_whether_it_is_encrypted() {
        let s = NewsServer { host: "news.eweka.nl".into(), port: 563, ssl: true, connections: 50 };
        assert_eq!(connection_lines(Some(&s)), ("news.eweka.nl : 563".to_string(), "SSL  \u{b7}  50 connections".to_string()));
        assert_eq!(connection_lines(None).0, "No news server");
    }

    #[test]
    fn speed_and_size_read_plainly() {
        assert_eq!(speed_text(0), "\u{2013}");
        assert_eq!(speed_text(3_145_728), "3.0 MB/s");
        assert_eq!(speed_text(512 * 1024), "512 KB/s");
        assert_eq!((size_text(600).as_str(), size_text(2048).as_str(), size_text(1_269_760).as_str()), ("600 MB", "2.0 GB", "1.2 TB"));
    }

    #[test]
    fn the_bar_is_the_average_progress_of_the_queue() {
        let item = |p| NzbItem { name: "x".into(), percent: p, status: String::new() };
        let s = NzbSnapshot { queue: vec![item(20), item(60)], ..Default::default() };
        assert!((overall(&s) - 0.4).abs() < 1e-9);
        assert_eq!(overall(&NzbSnapshot::default()), 0.0);
    }
}
