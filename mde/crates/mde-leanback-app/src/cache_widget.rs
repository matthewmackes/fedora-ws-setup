//! The caching widget (EPIC-CACHE C3): disk space and what is being cached, in the upper right of every screen. It slides in when
//! there is activity and out again when there is not. The rules are in [`Slide`] (no widgets, all tested); [`CacheWidget`] draws it.

use crate::icons::{self, Icon};
use gtk::prelude::*;
use gtk4 as gtk;
use mde_media_core::cachejobs::{Job, State};

/// How long it stays after the last change.
pub const STAY_MS: u64 = 6_000;
/// Free space under this share of the disk, or under this many bytes, counts as low.
pub const LOW_SHARE: u64 = 10;
pub const LOW_BYTES: u64 = 5 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Inputs {
    /// Jobs running or waiting.
    pub active: usize,
    /// Changes whenever a job starts, finishes, fails or is cancelled.
    pub signature: u64,
    pub low_disk: bool,
    pub failed: usize,
    /// A full-screen video, a break or the buffering cover is on screen.
    pub over_video: bool,
    /// The viewer called it in.
    pub called: bool,
}

#[derive(Debug, Default)]
pub struct Slide {
    seen_signature: Option<u64>,
    seen_failed: usize,
    show_until: u64,
    /// A failure showed up since the last time it was seen over video.
    failure_pending_until: u64,
}

impl Slide {
    /// Whether the widget should be in, given what is going on now.
    pub fn visible(&mut self, now_ms: u64, i: Inputs) -> bool {
        // A change in what the jobs are doing is activity (the very first look only records the state).
        if self.seen_signature.is_some_and(|s| s != i.signature) {
            self.show_until = self.show_until.max(now_ms + STAY_MS);
        }
        if i.failed > self.seen_failed {
            self.failure_pending_until = now_ms + STAY_MS;
            self.show_until = self.show_until.max(now_ms + STAY_MS);
        }
        self.seen_failed = i.failed;
        self.seen_signature = Some(i.signature);
        if i.called {
            self.show_until = self.show_until.max(now_ms + STAY_MS);
        }
        let critical = i.low_disk || now_ms < self.failure_pending_until;
        if i.over_video {
            return critical;
        }
        i.active > 0 || i.low_disk || now_ms < self.show_until
    }
}

/// A number that changes when any job's state changes (progress does not count).
pub fn signature(jobs: &[Job]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for j in jobs {
        j.id.hash(&mut h);
        std::mem::discriminant(&j.state).hash(&mut h);
    }
    h.finish()
}

pub fn low_disk(total: u64, free: u64) -> bool {
    total > 0 && (free < LOW_BYTES || free * 100 / total < LOW_SHARE)
}

pub fn human(bytes: u64) -> String {
    const G: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= G {
        format!("{:.0} GB", b / G)
    } else {
        format!("{:.0} MB", b / (1024.0 * 1024.0))
    }
}

/// The text of one job line: "Title  42 %  3.1 MB/s".
pub fn job_line(j: &Job) -> String {
    let mut t: String = j.title.chars().take(28).collect();
    match (&j.state, j.percent()) {
        (State::Running, Some(p)) => t.push_str(&format!("  {p} %")),
        (State::Running, None) => t.push_str(&format!("  {}", human(j.bytes_done))),
        (State::Queued, _) => t.push_str("  waiting"),
        (State::Paused, _) => t.push_str("  paused"),
        (State::Failed(_), _) => t.push_str("  failed"),
        _ => {}
    }
    if j.state == State::Running && j.speed_bps > 0 {
        t.push_str(&format!("  {:.1} MB/s", j.speed_bps as f64 / 1_048_576.0));
    }
    t
}

const CSS: &str = "\
.lb-cw { background: rgba(8,10,13,0.96); border-radius: 16px; border: 2px solid rgba(255,255,255,0.16); padding: 12px 16px; margin: 40px 56px 0 0; } \
.lb-cw-title { font-size: 24px; font-weight: 700; color: #ffffff; } \
.lb-cw-line { font-size: 22px; color: #ffb347; } \
.lb-cw-dim { font-size: 22px; color: rgba(255,255,255,0.6); } \
.lb-cw-red { color: #ff5c5c; font-size: 22px; font-weight: 700; } \
.lb-cw-seg-media { background: #5b8def; } .lb-cw-seg-cache { background: #ff9a1f; } .lb-cw-seg-other { background: #7a7f87; } .lb-cw-seg-free { background: rgba(255,255,255,0.14); }";

pub const WIDTH: i32 = 460;

pub struct CacheWidget {
    revealer: gtk::Revealer,
    title: gtk::Label,
    bar: gtk::Box,
    figures: gtk::Label,
    lines: gtk::Box,
    more: gtk::Label,
    red: gtk::Label,
    slide: std::cell::RefCell<Slide>,
    last_text: std::cell::RefCell<String>,
}

impl CacheWidget {
    pub fn new() -> Self {
        let css = gtk::CssProvider::new();
        css.load_from_string(CSS);
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 30);
        }
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
        panel.add_css_class("lb-cw");
        panel.set_size_request(WIDTH, -1);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(&icons::picture(Icon::Download, 26, icons::ACCENT));
        let title = gtk::Label::new(Some("Caching"));
        title.add_css_class("lb-cw-title");
        title.set_hexpand(true);
        title.set_xalign(0.0);
        let red = gtk::Label::new(Some("\u{25CF} failed"));
        red.add_css_class("lb-cw-red");
        red.set_visible(false);
        head.append(&title);
        head.append(&red);
        panel.append(&head);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.set_size_request(WIDTH - 32, 10);
        bar.set_overflow(gtk::Overflow::Hidden);
        panel.append(&bar);
        let figures = gtk::Label::new(None);
        figures.add_css_class("lb-cw-dim");
        figures.set_xalign(0.0);
        panel.append(&figures);
        let lines = gtk::Box::new(gtk::Orientation::Vertical, 2);
        panel.append(&lines);
        let more = gtk::Label::new(None);
        more.add_css_class("lb-cw-dim");
        more.set_xalign(0.0);
        panel.append(&more);
        let revealer = gtk::Revealer::new();
        revealer.set_transition_type(gtk::RevealerTransitionType::SlideLeft);
        revealer.set_transition_duration(300);
        revealer.set_halign(gtk::Align::End);
        revealer.set_valign(gtk::Align::Start);
        revealer.set_can_target(false);
        revealer.set_child(Some(&panel));
        revealer.set_reveal_child(false);
        Self { revealer, title, bar, figures, lines, more, red, slide: Default::default(), last_text: Default::default() }
    }

    pub fn widget(&self) -> &gtk::Revealer {
        &self.revealer
    }

    pub fn is_shown(&self) -> bool {
        self.revealer.reveals_child()
    }

    /// Decide and draw. Called about twice a second.
    pub fn update(&self, now_ms: u64, over_video: bool, called: bool, jobs: &[Job], disk: Option<(u64, u64, u64)>) {
        let failed = jobs.iter().filter(|j| matches!(j.state, State::Failed(_))).count();
        let active: Vec<&Job> = jobs.iter().filter(|j| matches!(j.state, State::Running | State::Queued)).collect();
        let low = disk.is_some_and(|(t, f, _)| low_disk(t, f));
        let inputs = Inputs { active: active.len(), signature: signature(jobs), low_disk: low, failed, over_video, called };
        let show = self.slide.borrow_mut().visible(now_ms, inputs);
        if show != self.revealer.reveals_child() {
            self.revealer.set_reveal_child(show);
        }
        if !show {
            return;
        }
        let running = jobs.iter().filter(|j| j.state == State::Running).count();
        let queued = jobs.iter().filter(|j| j.state == State::Queued).count();
        let text = format!("{running}/{queued}/{failed}/{disk:?}/{}", active.iter().map(|j| job_line(j)).collect::<Vec<_>>().join("|"));
        if *self.last_text.borrow() == text {
            return;
        }
        *self.last_text.borrow_mut() = text;
        self.title.set_text(&if running > 0 { format!("Caching  {running} running") } else { "Caching".to_string() });
        self.red.set_visible(failed > 0);
        if let Some((total, free, cached)) = disk {
            self.draw_bar(total, free, cached);
            self.figures.set_text(&format!("{} free of {}  \u{b7}  cache {}", human(free), human(total), human(cached)));
        }
        while let Some(c) = self.lines.first_child() {
            self.lines.remove(&c);
        }
        for j in active.iter().take(3) {
            let l = gtk::Label::new(Some(&job_line(j)));
            l.add_css_class("lb-cw-line");
            l.set_xalign(0.0);
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            self.lines.append(&l);
        }
        self.more.set_text(&if active.len() > 3 { format!("+ {} more queued", active.len() - 3) } else if queued > 0 && running == 0 { format!("{queued} waiting") } else { String::new() });
        self.more.set_visible(!self.more.text().is_empty());
    }

    fn draw_bar(&self, total: u64, free: u64, cached: u64) {
        while let Some(c) = self.bar.first_child() {
            self.bar.remove(&c);
        }
        let width = (WIDTH - 32) as u64;
        let used = total.saturating_sub(free);
        let cache = cached.min(used);
        // The share of the disk that holds the household's media is not known here: it is shown as "other" until the library path is read.
        let other = used - cache;
        for (class, bytes) in [("lb-cw-seg-other", other), ("lb-cw-seg-cache", cache), ("lb-cw-seg-free", free)] {
            let w = if total > 0 { (bytes * width / total) as i32 } else { 0 };
            if w <= 0 {
                continue;
            }
            let seg = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            seg.add_css_class(class);
            seg.set_size_request(w, 10);
            self.bar.append(&seg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Inputs {
        Inputs::default()
    }

    #[test]
    fn idle_is_hidden_and_the_first_look_is_not_a_change() {
        let mut s = Slide::default();
        assert!(!s.visible(0, Inputs { signature: 7, ..base() }));
        assert!(!s.visible(100_000, Inputs { signature: 7, ..base() }));
    }

    #[test]
    fn a_job_change_slides_it_in_for_six_seconds_then_out() {
        let mut s = Slide::default();
        s.visible(0, Inputs { signature: 1, ..base() });
        assert!(s.visible(1_000, Inputs { signature: 2, ..base() }), "a job finished");
        assert!(s.visible(6_999, Inputs { signature: 2, ..base() }));
        assert!(!s.visible(7_001, Inputs { signature: 2, ..base() }));
    }

    #[test]
    fn it_stays_while_anything_is_caching_and_while_the_disk_is_low() {
        let mut s = Slide::default();
        assert!(s.visible(0, Inputs { active: 2, ..base() }));
        assert!(s.visible(500_000, Inputs { active: 1, ..base() }));
        assert!(s.visible(900_000, Inputs { low_disk: true, ..base() }));
        assert!(!s.visible(900_100, base()));
    }

    #[test]
    fn calling_it_in_shows_it_for_the_same_six_seconds() {
        let mut s = Slide::default();
        assert!(s.visible(10_000, Inputs { called: true, ..base() }));
        assert!(s.visible(15_000, base()));
        assert!(!s.visible(16_001, base()));
    }

    #[test]
    fn over_video_only_a_failure_or_low_disk_gets_through() {
        let mut s = Slide::default();
        let v = Inputs { over_video: true, active: 3, ..base() };
        assert!(!s.visible(0, v), "caching in the background stays out of the picture");
        assert!(!s.visible(1_000, Inputs { signature: 9, ..v }), "a job change does not either");
        assert!(s.visible(2_000, Inputs { failed: 1, signature: 10, ..v }), "a failure does");
        assert!(!s.visible(9_000, Inputs { failed: 1, signature: 10, ..v }), "once, for six seconds");
        assert!(s.visible(9_100, Inputs { low_disk: true, ..v }));
    }

    #[test]
    fn low_disk_is_under_five_gigabytes_or_ten_percent() {
        let gb = 1024u64 * 1024 * 1024;
        assert!(low_disk(500 * gb, 4 * gb));
        assert!(low_disk(500 * gb, 40 * gb));
        assert!(!low_disk(500 * gb, 100 * gb));
        assert!(!low_disk(0, 0));
    }

    #[test]
    fn job_lines_show_progress_speed_and_state() {
        use mde_media_core::cachejobs::{Kind, Queue};
        let mut q = Queue::default();
        let a = q.add(Kind::Live, "News at nine", "u://a", None, 0);
        q.start(a);
        q.progress(a, 420, Some(1000), 3_145_728);
        assert_eq!(job_line(q.get(a).unwrap()), "News at nine  42 %  3.0 MB/s");
        let b = q.add(Kind::Youtube, "Clip", "u://b", None, 1);
        assert_eq!(job_line(q.get(b).unwrap()), "Clip  waiting");
    }
}
