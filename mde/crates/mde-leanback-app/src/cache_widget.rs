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
    /// A full-screen video, a break or the buffering cover is on screen.
    pub over_video: bool,
    /// The viewer called it in.
    pub called: bool,
}

#[derive(Debug, Default)]
pub struct Slide {
    seen_signature: Option<u64>,
    show_until: u64,
}

impl Slide {
    /// Whether the widget should be in, given what is going on now.
    pub fn visible(&mut self, now_ms: u64, i: Inputs) -> bool {
        // A change in what the jobs are doing is activity (the very first look only records the state).
        if self.seen_signature.is_some_and(|s| s != i.signature) {
            self.show_until = self.show_until.max(now_ms + STAY_MS);
        }
        self.seen_signature = Some(i.signature);
        if i.called {
            self.show_until = self.show_until.max(now_ms + STAY_MS);
        }
        if i.over_video {
            return i.low_disk;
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

/// What is ready for instant playback, by kind: finished jobs whose file is on disk. Returns (live recordings, YouTube, on demand).
pub fn ready_counts(jobs: &[Job]) -> (usize, usize, usize) {
    use mde_media_core::cachejobs::Kind;
    let n = |k: Kind| jobs.iter().filter(|j| j.state == State::Done && j.kind == k).count();
    (n(Kind::Live), n(Kind::Youtube), n(Kind::OnDemand))
}

/// Failed jobs: counted among the stats as "retried", never shown as a warning.
pub fn retried(jobs: &[Job]) -> usize {
    jobs.iter().filter(|j| matches!(j.state, State::Failed(_))).count()
}

/// Combined speed of the running jobs, bytes per second.
pub fn total_speed(jobs: &[Job]) -> u64 {
    jobs.iter().filter(|j| j.state == State::Running).map(|j| j.speed_bps).sum()
}

/// Seconds left for the running and waiting jobs with a known size, at the current combined speed. None when there is no speed or nothing to wait for.
pub fn eta_secs(jobs: &[Job]) -> Option<u64> {
    let speed = total_speed(jobs);
    if speed == 0 {
        return None;
    }
    let left: u64 = jobs.iter().filter(|j| matches!(j.state, State::Running | State::Queued)).filter_map(|j| j.bytes_total.map(|t| t.saturating_sub(j.bytes_done))).sum();
    (left > 0).then(|| left / speed)
}

pub fn eta_text(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min", secs.div_ceil(60)),
        _ => format!("{} h {} min", secs / 3600, (secs % 3600).div_ceil(60) % 60),
    }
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
        _ => {}
    }
    if j.state == State::Running && j.speed_bps > 0 {
        t.push_str(&format!("  {:.1} MB/s", j.speed_bps as f64 / 1_048_576.0));
    }
    t
}

const CSS: &str = "\
.lb-cw { background: rgba(8,10,13,0.96); border-radius: 16px; border: 2px solid rgba(255,255,255,0.16); padding: 14px 18px; margin: 40px 72px 0 0; } \
.lb-cw-title { font-size: 26px; font-weight: 700; color: #ffffff; } \
.lb-cw-kicker { font-size: 20px; font-weight: 700; letter-spacing: 2px; color: rgba(255,255,255,0.55); margin-top: 8px; } \
.lb-cw-word { font-size: 24px; font-weight: 700; color: #ffb347; } \
.lb-cw-row { font-size: 22px; color: #ffffff; } \
.lb-cw-rowdim { font-size: 22px; color: rgba(255,255,255,0.6); } \
.lb-cw-num { font-size: 22px; font-weight: 700; color: #ffb347; } \
.lb-cw-line { font-size: 22px; color: #ffb347; } \
.lb-cw-dim { font-size: 22px; color: rgba(255,255,255,0.6); } \
.lb-cw-seg-media { background: #5b8def; } .lb-cw-seg-cache { background: #ff9a1f; } .lb-cw-seg-other { background: #7a7f87; } .lb-cw-seg-free { background: rgba(255,255,255,0.14); } \
.lb-cw-health-track { background: rgba(255,255,255,0.14); border-radius: 3px; } .lb-cw-health-fill { background: #ff9a1f; border-radius: 3px; }";

/// Same width as the picture-in-picture box, so the two line up as one column on the right.
pub const WIDTH: i32 = crate::nav_view::MINI_W;
/// The panel runs from the top margin down to just above the picture-in-picture box (which is about 375 px tall, 116 px off the bottom).
pub const HEIGHT: i32 = 520;
/// The dial: a ring of up to this many channel arcs.
pub const DIAL_SLOTS: usize = 5;
const DIAL_SIZE: i32 = 150;

/// The start and end angle (radians, 12 o'clock first, clockwise) of the filled part of one channel's arc. `slot` counts from 0 of `slots`;
/// `fill` is 0.0-1.0. A small gap separates the arcs.
pub fn arc_span(slot: usize, slots: usize, fill: f64) -> (f64, f64) {
    let whole = std::f64::consts::TAU / slots.max(1) as f64;
    let gap = 0.12_f64.min(whole / 4.0);
    let start = -std::f64::consts::FRAC_PI_2 + whole * slot as f64 + gap / 2.0;
    let end = start + (whole - gap) * fill.clamp(0.0, 1.0);
    (start, end)
}

/// One step of easing: the shown value moves a share of the way to the target, so the arcs fill smoothly as video arrives.
pub fn ease(shown: f64, target: f64) -> f64 {
    let d = target - shown;
    if d.abs() < 0.002 {
        target
    } else {
        shown + d * 0.12
    }
}

#[derive(Debug, Default)]
struct DialState {
    /// What the arcs are heading for and what they show now, per slot (on-air channel first).
    target: [f64; DIAL_SLOTS],
    shown: [f64; DIAL_SLOTS],
    /// Whether each slot holds a channel at all, and whether it is the one on air.
    used: [bool; DIAL_SLOTS],
    on_air: [bool; DIAL_SLOTS],
    /// The text in the middle: the channel number on air and the status word.
    number: String,
    word: String,
}

pub struct CacheWidget {
    revealer: gtk::Revealer,
    title: gtk::Label,
    word: gtk::Label,
    health_fill: gtk::Box,
    dial: gtk::DrawingArea,
    dial_state: std::rc::Rc<std::cell::RefCell<DialState>>,
    legend: gtk::Box,
    quality: gtk::Label,
    hits: gtk::Label,
    starts: gtk::Label,
    bar: gtk::Box,
    figures: gtk::Label,
    lines: gtk::Box,
    queue: gtk::Label,
    speed: gtk::Label,
    slide: std::cell::RefCell<Slide>,
    last_text: std::cell::RefCell<String>,
    last_speed: std::cell::Cell<u64>,
    logged_failures: std::cell::Cell<usize>,
}

fn kicker(text: &str) -> gtk::Label {
    let k = gtk::Label::new(Some(text));
    k.add_css_class("lb-cw-kicker");
    k.set_xalign(0.0);
    k
}

fn dim_label(class: &str) -> gtk::Label {
    let l = gtk::Label::new(None);
    l.add_css_class(class);
    l.set_xalign(0.0);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l
}

impl CacheWidget {
    pub fn new() -> Self {
        let css = gtk::CssProvider::new();
        css.load_from_string(CSS);
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 30);
        }
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 4);
        panel.add_css_class("lb-cw");
        panel.set_size_request(WIDTH, HEIGHT);

        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(&icons::picture(Icon::Download, 28, icons::ACCENT));
        let title = gtk::Label::new(Some("Ring Cache"));
        title.add_css_class("lb-cw-title");
        title.set_hexpand(true);
        title.set_xalign(0.0);
        let word = gtk::Label::new(Some("Resting"));
        word.add_css_class("lb-cw-word");
        head.append(&title);
        head.append(&word);
        panel.append(&head);

        // How full the buffers are: one thin bar under the heading.
        let health_track = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        health_track.add_css_class("lb-cw-health-track");
        health_track.set_size_request(WIDTH - 36, 6);
        let health_fill = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        health_fill.add_css_class("lb-cw-health-fill");
        health_fill.set_halign(gtk::Align::Start);
        health_fill.set_size_request(0, 6);
        health_track.append(&health_fill);
        panel.append(&health_track);

        // The dial on the left, the channels it stands for on the right.
        let dial_state = std::rc::Rc::new(std::cell::RefCell::new(DialState::default()));
        let dial = gtk::DrawingArea::new();
        dial.set_size_request(DIAL_SIZE, DIAL_SIZE);
        dial.set_valign(gtk::Align::Center);
        {
            let st = dial_state.clone();
            dial.set_draw_func(move |_, cr, w, h| {
                let st = st.borrow();
                let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
                let r = (w.min(h) as f64) / 2.0 - 9.0;
                cr.set_line_cap(gtk::cairo::LineCap::Round);
                for slot in 0..DIAL_SLOTS {
                    // The empty track of every slot, then what each channel holds.
                    let (t0, t1) = arc_span(slot, DIAL_SLOTS, 1.0);
                    cr.set_line_width(10.0);
                    cr.set_source_rgba(1.0, 1.0, 1.0, if st.used[slot] { 0.16 } else { 0.07 });
                    cr.new_path();
                    cr.arc(cx, cy, r, t0, t1);
                    let _ = cr.stroke();
                    if st.used[slot] && st.shown[slot] > 0.004 {
                        let (s0, s1) = arc_span(slot, DIAL_SLOTS, st.shown[slot]);
                        let (red, green, blue, alpha) = if st.on_air[slot] { (1.0, 0.604, 0.122, 1.0) } else { (1.0, 0.702, 0.278, 0.78) };
                        cr.set_source_rgba(red, green, blue, alpha);
                        cr.set_line_width(if st.on_air[slot] { 12.0 } else { 9.0 });
                        cr.new_path();
                        cr.arc(cx, cy, r, s0, s1);
                        let _ = cr.stroke();
                    }
                }
                // The channel on air in the middle, thin and large like the clock, with the status word under it.
                cr.select_font_face("IBM Plex Sans", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Normal);
                cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
                cr.set_font_size(44.0);
                if let Ok(e) = cr.text_extents(&st.number) {
                    cr.move_to(cx - e.width() / 2.0 - e.x_bearing(), cy + 6.0);
                    let _ = cr.show_text(&st.number);
                }
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.6);
                cr.set_font_size(17.0);
                if let Ok(e) = cr.text_extents(&st.word) {
                    cr.move_to(cx - e.width() / 2.0 - e.x_bearing(), cy + 30.0);
                    let _ = cr.show_text(&st.word);
                }
            });
            // Ease the arcs toward their targets a frame at a time while the popup is up.
            let st = dial_state.clone();
            dial.add_tick_callback(move |w, _| {
                let mut changed = false;
                {
                    let mut s = st.borrow_mut();
                    for i in 0..DIAL_SLOTS {
                        let next = ease(s.shown[i], s.target[i]);
                        if (next - s.shown[i]).abs() > f64::EPSILON {
                            s.shown[i] = next;
                            changed = true;
                        }
                    }
                }
                if changed {
                    w.queue_draw();
                }
                gtk::glib::ControlFlow::Continue
            });
        }
        let legend = gtk::Box::new(gtk::Orientation::Vertical, 2);
        legend.set_hexpand(true);
        legend.set_valign(gtk::Align::Center);
        let ring_row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        ring_row.append(&dial);
        ring_row.append(&legend);
        panel.append(&ring_row);
        let quality = dim_label("lb-cw-dim");
        panel.append(&quality);
        let hits = dim_label("lb-cw-row");
        panel.append(&hits);
        let starts = dim_label("lb-cw-dim");
        panel.append(&starts);

        panel.append(&kicker("DOWNLOADS AND STORAGE"));
        let lines = gtk::Box::new(gtk::Orientation::Vertical, 2);
        panel.append(&lines);
        let queue = dim_label("lb-cw-dim");
        panel.append(&queue);
        let speed = dim_label("lb-cw-dim");
        speed.add_css_class("lb-mono");
        panel.append(&speed);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.set_size_request(WIDTH - 36, 10);
        bar.set_overflow(gtk::Overflow::Hidden);
        bar.set_margin_top(4);
        panel.append(&bar);
        let figures = dim_label("lb-cw-dim");
        panel.append(&figures);

        let revealer = gtk::Revealer::new();
        revealer.set_transition_type(gtk::RevealerTransitionType::SlideLeft);
        revealer.set_transition_duration(300);
        revealer.set_halign(gtk::Align::End);
        revealer.set_valign(gtk::Align::Start);
        revealer.set_can_target(false);
        revealer.set_child(Some(&panel));
        revealer.set_reveal_child(false);
        Self {
            revealer,
            title,
            word,
            health_fill,
            dial,
            dial_state,
            legend,
            quality,
            hits,
            starts,
            bar,
            figures,
            lines,
            queue,
            speed,
            slide: Default::default(),
            last_text: Default::default(),
            last_speed: Default::default(),
            logged_failures: Default::default(),
        }
    }

    pub fn widget(&self) -> &gtk::Revealer {
        &self.revealer
    }

    pub fn is_shown(&self) -> bool {
        self.revealer.reveals_child()
    }

    /// Decide and draw. Called about twice a second; the text is only rewritten when a figure changed (the arcs ease on their own).
    pub fn update(&self, now_ms: u64, over_video: bool, called: bool, jobs: &[Job], disk: Option<(u64, u64, u64)>) {
        let ring = crate::warmring::snapshot();
        let failed = retried(jobs);
        // A failure is not shown as a warning; it is written to the log once.
        if failed > self.logged_failures.get() {
            eprintln!("cache: {} job(s) failed and will be retried", failed - self.logged_failures.get());
        }
        self.logged_failures.set(failed);
        let active: Vec<&Job> = jobs.iter().filter(|j| matches!(j.state, State::Running | State::Queued)).collect();
        let low = disk.is_some_and(|(t, f, _)| low_disk(t, f));
        // A change in which channels are buffered counts as activity too (the popup shows when the ring changes).
        let ring_sig = ring.rings.iter().fold(0u64, |h, r| h.wrapping_mul(31).wrapping_add(r.number as u64 + 1));
        let inputs = Inputs { active: active.len(), signature: signature(jobs) ^ ring_sig.rotate_left(17), low_disk: low, over_video, called };
        let show = self.slide.borrow_mut().visible(now_ms, inputs);
        if show != self.revealer.reveals_child() {
            self.revealer.set_reveal_child(show);
        }
        if !show {
            return;
        }
        // The dial's targets are set every time so the arcs follow the buffers; they ease toward them frame by frame.
        let (word, fill) = crate::warmring::health(&ring.rings);
        {
            let mut d = self.dial_state.borrow_mut();
            for i in 0..DIAL_SLOTS {
                match ring.rings.get(i) {
                    Some(r) => {
                        d.used[i] = true;
                        d.on_air[i] = r.on_air;
                        d.target[i] = (r.stats.secs / crate::warmring::TARGET_SECS).clamp(0.0, 1.0);
                    }
                    None => {
                        d.used[i] = false;
                        d.on_air[i] = false;
                        d.target[i] = 0.0;
                        d.shown[i] = 0.0;
                    }
                }
            }
            d.number = ring.rings.iter().find(|r| r.on_air).filter(|r| r.number > 0).map(|r| r.number.to_string()).unwrap_or_else(|| "\u{2014}".into());
            d.word = word.to_string();
        }
        self.dial.queue_draw();
        let health_w = ((WIDTH - 36) as f64 * fill) as i32;
        if self.health_fill.width_request() != health_w {
            self.health_fill.set_size_request(health_w, 6);
        }

        let running = jobs.iter().filter(|j| j.state == State::Running).count();
        let queued = jobs.iter().filter(|j| j.state == State::Queued).count();
        let speed = total_speed(jobs);
        if speed > 0 {
            self.last_speed.set(speed);
        }
        let ring_text: String = ring.rings.iter().map(|r| format!("{}:{}:{:.0}:{}:{}", r.number, r.label, r.stats.secs, r.stats.height, r.stats.bandwidth)).collect::<Vec<_>>().join("|");
        let text = format!("{word}/{ring_text}/{:?}/{running}/{queued}/{disk:?}/{speed}/{}", ring.tally, active.iter().map(|j| job_line(j)).collect::<Vec<_>>().join("|"));
        if *self.last_text.borrow() == text {
            return;
        }
        *self.last_text.borrow_mut() = text;
        self.word.set_text(word);
        self.title.set_text("Ring Cache");

        // The channels the dial stands for: number, name, and how much of the minute each holds.
        while let Some(c) = self.legend.first_child() {
            self.legend.remove(&c);
        }
        for r in ring.rings.iter().take(DIAL_SLOTS) {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let name = dim_label(if r.on_air { "lb-cw-row" } else { "lb-cw-rowdim" });
            name.set_hexpand(true);
            name.set_max_width_chars(16);
            name.set_text(&if r.number > 0 { format!("{}  {}", r.number, r.label) } else { r.label.clone() });
            let secs = gtk::Label::new(Some(&format!("{:.0} s", r.stats.secs.max(0.0))));
            secs.add_css_class("lb-cw-num");
            secs.add_css_class("lb-mono");
            secs.set_xalign(1.0);
            row.append(&name);
            row.append(&secs);
            self.legend.append(&row);
        }
        if ring.rings.is_empty() {
            let l = dim_label("lb-cw-rowdim");
            l.set_text("No channels buffered");
            self.legend.append(&l);
        }
        // What the buffers are made of (the channel on air is the one to read it from).
        let q = ring.rings.iter().find(|r| r.on_air).or(ring.rings.first()).map(|r| &r.stats);
        self.quality.set_text(&match q {
            Some(s) if s.height > 0 => format!("{}p \u{b7} {:.1} Mb/s per channel \u{b7} {} buffered", s.height, s.bandwidth as f64 / 1_000_000.0, ring.rings.len()),
            Some(_) => format!("{} buffered", ring.rings.len()),
            None => String::new(),
        });
        self.quality.set_visible(q.is_some());
        let t = &ring.tally;
        self.hits.set_text(&match t.hit_percent() {
            Some(p) => format!("Instant starts today  {p}%  ({} of {})", t.hits, t.hits + t.misses),
            None => "Instant starts today  \u{2014}".to_string(),
        });
        let (from_buffer, from_service) = t.average_ms();
        let secs = |ms: u64| format!("{:.1} s", ms as f64 / 1000.0);
        self.starts.set_text(&match (from_buffer, from_service) {
            (Some(b), Some(s)) => format!("Start {} from a buffer, {} from the service", secs(b), secs(s)),
            (Some(b), None) => format!("Start {} from a buffer", secs(b)),
            (None, Some(s)) => format!("Start {} from the service", secs(s)),
            (None, None) => String::new(),
        });
        self.starts.set_visible(!self.starts.text().is_empty());

        while let Some(c) = self.lines.first_child() {
            self.lines.remove(&c);
        }
        for j in active.iter().filter(|j| j.state == State::Running).take(2) {
            let l = dim_label("lb-cw-line");
            l.set_text(&job_line(j));
            self.lines.append(&l);
        }
        self.queue.set_text(&if queued > 0 { format!("{queued} waiting") } else { String::new() });
        self.queue.set_visible(queued > 0);
        let mb = |b: u64| format!("{:.1} MB/s", b as f64 / 1_048_576.0);
        self.speed.set_text(&if speed > 0 {
            match eta_secs(jobs) {
                Some(s) => format!("{}  \u{b7}  {} left", mb(speed), eta_text(s)),
                None => mb(speed),
            }
        } else if self.last_speed.get() > 0 {
            format!("idle  \u{b7}  last {}", mb(self.last_speed.get()))
        } else {
            "idle".to_string()
        });
        if let Some((total, free, cached)) = disk {
            self.draw_bar(total, free, cached);
            let retry = if failed > 0 { format!("  \u{b7}  retried {failed}") } else { String::new() };
            self.figures.set_text(&format!("{} free of {}  \u{b7}  cache {}{retry}", human(free), human(total), human(cached)));
        }
    }

    fn draw_bar(&self, total: u64, free: u64, cached: u64) {
        while let Some(c) = self.bar.first_child() {
            self.bar.remove(&c);
        }
        let width = (WIDTH - 36) as u64;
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
    fn over_video_only_low_disk_gets_through() {
        let mut s = Slide::default();
        let v = Inputs { over_video: true, active: 3, ..base() };
        assert!(!s.visible(0, v), "caching in the background stays out of the picture");
        assert!(!s.visible(1_000, Inputs { signature: 9, ..v }), "a job change does not either");
        assert!(!s.visible(2_000, Inputs { signature: 10, ..v }), "a failure shows nothing any more");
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

    #[test]
    fn dial_arcs_start_at_twelve_and_fill_clockwise_with_a_gap() {
        let (s0, e0) = arc_span(0, 5, 1.0);
        assert!((s0 - (-std::f64::consts::FRAC_PI_2 + 0.06)).abs() < 1e-9, "starts just after 12 o'clock");
        let whole = std::f64::consts::TAU / 5.0;
        assert!((e0 - s0 - (whole - 0.12)).abs() < 1e-9);
        let (s1, _) = arc_span(1, 5, 0.5);
        assert!(s1 > e0, "the next arc starts after the first one ends");
        let (hs, he) = arc_span(2, 5, 0.5);
        let (fs, fe) = arc_span(2, 5, 1.0);
        assert_eq!(hs, fs);
        assert!(((he - hs) * 2.0 - (fe - fs)).abs() < 1e-9, "half full is half as long");
        assert_eq!(arc_span(0, 5, 7.0), arc_span(0, 5, 1.0), "over-full is full");
    }

    #[test]
    fn the_arcs_ease_toward_their_targets_and_settle() {
        let mut v = 0.0;
        for _ in 0..200 {
            v = ease(v, 0.8);
        }
        assert_eq!(v, 0.8, "settles exactly on the target");
        assert!(ease(0.0, 1.0) > 0.0 && ease(0.0, 1.0) < 1.0, "a step moves part of the way");
        assert_eq!(ease(0.5, 0.5), 0.5);
    }

    #[test]
    fn stats_count_ready_by_kind_retries_speed_and_time_left() {
        use mde_media_core::cachejobs::{Kind, Queue};
        let mut q = Queue::default();
        let a = q.add(Kind::OnDemand, "Film", "u://a", None, 0);
        q.start(a);
        q.progress(a, 100, Some(1000), 100);
        let b = q.add(Kind::Youtube, "Clip", "u://b", None, 1);
        q.start(b);
        q.progress(b, 500, Some(1000), 100);
        let jobs = q.jobs().to_vec();
        assert_eq!(total_speed(&jobs), 200);
        assert_eq!(eta_secs(&jobs), Some(7), "1400 bytes left at 200 B/s");
        assert_eq!(ready_counts(&jobs), (0, 0, 0));
        assert_eq!(retried(&jobs), 0);
        assert_eq!(eta_text(45), "45 s");
        assert_eq!(eta_text(600), "10 min");
        assert_eq!(eta_text(3 * 3600 + 120), "3 h 2 min");
    }
}
