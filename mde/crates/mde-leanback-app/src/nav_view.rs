//! The universal navigation icons and the mini player.
//!
//! * [`NavBar`]: Home, Back, Previous, Play/Pause and Next as Carbon icons along the bottom of every screen, each greyed out when it
//!   does nothing on the screen you are on. They are hints for the remote's own keys; nothing here takes focus.
//! * [`MiniPlayer`]: when something plays and you are not on its own player screen, a small player sits in the lower right: a live
//!   picture-in-picture for video, the cover and song for audio, with Previous, Play/Pause, Next and "return to the player".

use crate::icons::{self, Icon};
use gtk::prelude::*;
use gtk4 as gtk;

/// The panel look at a given screen scale (1.0 is 1080 p high). The mini player and the key row share it.
fn css(scale: f64) -> String {
    let px = |v: f64| (v * scale).round() as i32;
    format!(
        ".lb-nav {{ padding: {}px {}px; background: rgba(8,10,13,0.9); border-radius: {}px; border: 2px solid rgba(255,255,255,0.12); }} \
.lb-nav-item {{ padding: {}px {}px; }} \
.lb-nav-label {{ font-size: {}px; color: #ffffff; }} \
.lb-mini {{ background: rgb(8,10,13); border-radius: {}px; border: 2px solid rgba(255,255,255,0.16); padding: {}px; }} \
.lb-mini-title {{ font-size: {}px; font-weight: 700; color: #ffffff; }} \
.lb-mini-sub {{ font-size: {}px; color: #ffb347; }} \
.lb-mini-bar {{ background: rgba(255,255,255,0.18); border-radius: 3px; }} \
.lb-mini-fill {{ background: #ff9a1f; border-radius: 3px; }} \
.lb-mini-ph {{ background: rgba(255,255,255,0.05); border-radius: {}px; }} \
.lb-mini-big {{ font-size: {}px; font-weight: 800; color: #ffffff; }} \
.lb-mini-badge {{ background: #e5352b; color: #ffffff; font-size: {}px; font-weight: 800; border-radius: 4px; padding: 1px {}px; }} \
.lb-mini-src {{ font-size: {}px; color: rgba(255,255,255,0.7); }} \
.lb-mini-time {{ font-size: {}px; color: #ffffff; font-weight: 600; }} \
.lb-mini-desc {{ font-size: {}px; color: rgba(255,255,255,0.78); }} \
.lb-mini-blur {{ filter: blur(16px); }} \
.lb-eq {{ background: #04070d; border: 2px solid #1d2b3a; border-radius: {}px; }}",
        px(6.0), px(10.0), px(14.0), px(4.0), px(12.0), px(24.0), px(16.0), px(16.0), px(36.0), px(26.0), px(10.0), px(40.0), px(16.0), px(8.0), px(21.0), px(23.0), px(22.0), px(8.0)
    )
}

/// Room left for the corner clock under the key row and the mini player (its top edge, from the bottom of the screen).
const CLOCK_CLEAR: f64 = 96.0;
/// The key row's height (icons, item and bar padding, border) and the gap kept above it.
const NAV_H: f64 = 54.0;
const STACK_GAP: f64 = 14.0;

/// Which of the five are available.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NavState {
    pub home: bool,
    pub back: bool,
    pub previous: bool,
    pub play_pause: bool,
    pub next: bool,
    /// Shown as a pause icon (something is playing) rather than a play icon.
    pub playing: bool,
}

fn install_css(scale: f64) {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&css(scale));
    if let Some(d) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&d, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 30);
    }
}

fn icon_item(icon: Icon, label: &str, px: i32) -> (gtk::Box, gtk::Box) {
    let slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    slot.append(&icons::picture(icon, px, icons::ACCENT));
    let item = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    item.add_css_class("lb-nav-item");
    item.append(&slot);
    if !label.is_empty() {
        let l = gtk::Label::new(Some(label));
        l.add_css_class("lb-nav-label");
        item.append(&l);
    }
    (item, slot)
}

pub struct NavBar {
    root: gtk::Box,
    items: [gtk::Box; 5],
    play_slot: gtk::Box,
    icon: i32,
    shown_playing: std::cell::Cell<Option<bool>>,
    last: std::cell::Cell<Option<NavState>>,
}

impl NavBar {
    /// `scale`: 1.0 at 1080 p high. `edge_x`: the safe-area margin at the side of the screen.
    pub fn new(scale: f64, edge_x: i32) -> Self {
        install_css(scale);
        let px = |v: f64| (v * scale).round() as i32;
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        root.add_css_class("lb-nav");
        root.set_halign(gtk::Align::End);
        root.set_valign(gtk::Align::End);
        root.set_margin_end(edge_x);
        // Above the corner clock, not over it.
        root.set_margin_bottom(px(CLOCK_CLEAR));
        root.set_can_target(false);
        let icon = px(30.0);
        let (home, _) = icon_item(Icon::Home, "Home", icon);
        let (back, _) = icon_item(Icon::Back, "Back", icon);
        let (prev, _) = icon_item(Icon::SkipBack, "", icon);
        let (play, play_slot) = icon_item(Icon::Pause, "", icon);
        let (next, _) = icon_item(Icon::SkipForward, "", icon);
        // Home and Back live in the back pill, lower left on every screen (home_view::BackPill); this row keeps the media keys.
        for w in [&prev, &play, &next] {
            root.append(w);
        }
        Self { root, items: [home, back, prev, play, next], play_slot, icon, shown_playing: std::cell::Cell::new(None), last: std::cell::Cell::new(None) }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn set_visible(&self, on: bool) {
        self.root.set_visible(on);
    }

    pub fn update(&self, s: NavState) {
        if self.last.get() == Some(s) {
            return;
        }
        self.last.set(Some(s));
        for (item, on) in self.items.iter().zip([s.home, s.back, s.previous, s.play_pause, s.next]) {
            item.set_opacity(if on { 1.0 } else { 0.28 });
        }
        if self.shown_playing.get() != Some(s.playing) {
            self.shown_playing.set(Some(s.playing));
            while let Some(c) = self.play_slot.first_child() {
                self.play_slot.remove(&c);
            }
            self.play_slot.append(&icons::picture(if s.playing { Icon::Pause } else { Icon::Play }, self.icon, icons::ACCENT));
        }
    }
}

/// What the mini player shows.
#[derive(Debug, Clone, PartialEq)]
pub struct MiniInfo {
    pub title: String,
    pub subtitle: String,
    pub art_url: Option<String>,
    /// Video: the live picture is shown (the caller sets the paintable); audio: the cover.
    pub video: bool,
    /// Audio with no cover (a station with no logo yet, a podcast): this large icon fills the picture instead of a black box.
    pub placeholder: Icon,
    pub playing: bool,
    pub fraction: f32,
    pub can_previous: bool,
    pub can_next: bool,
    /// The full player can be opened from here (not on Home, where Info opens the notifications).
    pub can_return: bool,
    /// Where it comes from ("Jellyfin", "YouTube", "Live TV", "Digital Radio", "Music"...), above the picture.
    pub source: String,
    /// A live stream: the red LIVE badge shows.
    pub live: bool,
    /// "12:04 / 1:45:10 - 1:33:06 left", below the picture.
    pub time_text: String,
    /// A short synopsis, below the controls.
    pub description: String,
    /// "12  Channel name" for sources with channels.
    pub channel: String,
    /// "Posted 3 days ago", "S2 E4", "Liked".
    pub aired: String,
    /// What plays next, when known.
    pub next: String,
    /// A line of advice ("Also on your server...").
    pub note: String,
    /// Under the title: genre, rating and studio; then the picture and sound format.
    pub facts: Vec<String>,
    /// Under the synopsis: director, writer, cast.
    pub credits: Vec<String>,
}

impl Default for MiniInfo {
    fn default() -> Self {
        Self {
            title: String::new(),
            subtitle: String::new(),
            art_url: None,
            video: false,
            placeholder: Icon::Music,
            playing: false,
            fraction: 0.0,
            can_previous: false,
            can_next: false,
            can_return: true,
            source: String::new(),
            live: false,
            time_text: String::new(),
            description: String::new(),
            channel: String::new(),
            aired: String::new(),
            next: String::new(),
            note: String::new(),
            facts: Vec::new(),
            credits: Vec::new(),
        }
    }
}

/// Seconds as `m:ss` or `h:mm:ss`.
pub fn clock_text(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

// ---------------------------------------------------------------------------------------------- the equaliser ---

/// Band centre labels of the ten-band graphic equaliser.
pub const EQ_LABELS: [&str; 10] = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
const EQ_SEGMENTS: usize = 14;
/// The spectrum element reports 32 linear bins; each of the ten bands takes a range of them (lows are narrow, highs wide).
const EQ_BINS: [(usize, usize); 10] = [(0, 1), (1, 2), (2, 3), (3, 4), (4, 6), (6, 8), (8, 11), (11, 15), (15, 21), (21, 32)];

/// Ten band levels 0..1 from spectrum magnitudes in dB (any length; empty gives silence).
pub fn eq_levels(db: &[f32]) -> [f32; 10] {
    let mut out = [0.0f32; 10];
    if db.is_empty() {
        return out;
    }
    for (i, (a, b)) in EQ_BINS.iter().enumerate() {
        let n = db.len();
        let (lo, hi) = ((a * n / 32).min(n - 1), (b * n / 32).max(a * n / 32 + 1).min(n));
        let peak = db[lo..hi.max(lo + 1).min(n)].iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        // -60 dB is the floor of the display, 0 dB the top; a little lift so quiet music still moves the lamps.
        out[i] = ((peak + 60.0) / 60.0).clamp(0.0, 1.0).powf(0.8);
    }
    out
}

/// Fast attack, slow decay for the bars, and a floating peak marker that hangs, then falls slowly.
#[derive(Debug, Clone, Default)]
pub struct EqState {
    pub bars: [f32; 10],
    pub peaks: [f32; 10],
    hold: [u32; 10],
}

impl EqState {
    pub fn step(&mut self, target: &[f32; 10]) {
        for i in 0..10 {
            self.bars[i] = if target[i] > self.bars[i] { target[i] } else { (self.bars[i] - 0.045).max(target[i]) };
            if self.bars[i] >= self.peaks[i] {
                self.peaks[i] = self.bars[i];
                self.hold[i] = 18;
            } else if self.hold[i] > 0 {
                self.hold[i] -= 1;
            } else {
                self.peaks[i] = (self.peaks[i] - 0.012).max(self.bars[i]);
            }
        }
    }
}

/// The spectrum is read before the audio has gone through the buffer and the sink, so the bars would lead the sound. This holds
/// each reading back by `delay_us` before it is drawn.
#[derive(Debug, Default)]
pub struct DelayLine {
    queue: std::collections::VecDeque<(i64, [f32; 10])>,
}

impl DelayLine {
    /// Add the reading taken at `now_us` and return the one that is due (taken at or before `now_us - delay_us`), or the last one
    /// shown while none is old enough yet.
    pub fn push(&mut self, now_us: i64, levels: [f32; 10], delay_us: i64) -> Option<[f32; 10]> {
        self.queue.push_back((now_us, levels));
        let mut due = None;
        while self.queue.front().is_some_and(|(t, _)| *t <= now_us - delay_us) {
            due = self.queue.pop_front().map(|(_, l)| l);
        }
        due
    }
}

/// How far the bars are held back, in milliseconds (`MDE_EQ_DELAY_MS` overrides it, for tuning against a given speaker or sink).
pub fn eq_delay_ms() -> i64 {
    std::env::var("MDE_EQ_DELAY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(180).clamp(0, 1500)
}

/// The blue-fluorescent ten-band display: a near-black faceplate, glowing cyan-blue segments, a floating peak lamp and silver labels.
struct Eq {
    area: gtk::DrawingArea,
    tap: std::rc::Rc<std::cell::RefCell<Option<nm::leanback::spectrum::SpectrumTap>>>,
}

impl Eq {
    fn new(width: i32, height: i32, scale: f64) -> Self {
        let area = gtk::DrawingArea::new();
        area.add_css_class("lb-eq");
        area.set_content_width(width);
        area.set_content_height(height);
        area.set_halign(gtk::Align::Fill);
        area.set_valign(gtk::Align::End);
        let state = std::rc::Rc::new(std::cell::RefCell::new(EqState::default()));
        let tap: std::rc::Rc<std::cell::RefCell<Option<nm::leanback::spectrum::SpectrumTap>>> = Default::default();
        let (st, tp) = (state.clone(), tap.clone());
        let delay = std::rc::Rc::new(std::cell::RefCell::new((DelayLine::default(), [0.0f32; 10])));
        let delay_us = eq_delay_ms() * 1000;
        area.add_tick_callback(move |a, clock| {
            let db = tp.borrow().as_ref().map(|t| t.latest()).unwrap_or_default();
            let mut d = delay.borrow_mut();
            if let Some(due) = d.0.push(clock.frame_time(), eq_levels(&db), delay_us) {
                d.1 = due;
            }
            let shown = d.1;
            drop(d);
            st.borrow_mut().step(&shown);
            a.queue_draw();
            gtk::glib::ControlFlow::Continue
        });
        let st = state;
        area.set_draw_func(move |_, cr, w, h| {
            let (w, h) = (w as f64, h as f64);
            let s = st.borrow();
            let label_h = 22.0 * scale;
            let pad = 14.0 * scale;
            let (gx, gy, gw, gh) = (pad, pad, w - 2.0 * pad, h - 2.0 * pad - label_h);
            let col_w = gw / 10.0;
            let bar_w = col_w * 0.62;
            let seg_gap = 3.0 * scale;
            let seg_h = (gh - seg_gap * (EQ_SEGMENTS as f64 - 1.0)) / EQ_SEGMENTS as f64;
            for b in 0..10 {
                let x = gx + b as f64 * col_w + (col_w - bar_w) / 2.0;
                let lit = (s.bars[b] * EQ_SEGMENTS as f32).round() as usize;
                let peak = ((s.peaks[b] * EQ_SEGMENTS as f32).round() as usize).clamp(1, EQ_SEGMENTS) - 1;
                for k in 0..EQ_SEGMENTS {
                    let y = gy + gh - (k as f64 + 1.0) * seg_h - k as f64 * seg_gap;
                    let top = k as f64 / (EQ_SEGMENTS as f64 - 1.0);
                    if k < lit || (k == peak && s.peaks[b] > 0.02) {
                        // Lit lamp: cyan-blue, whiter toward the top, with a soft glow around it.
                        let (r, g, bl) = (0.25 + 0.55 * top, 0.85 + 0.12 * top, 1.0);
                        cr.set_source_rgba(r * 0.4, g * 0.6, bl, 0.18);
                        cr.rectangle(x - 2.0 * scale, y - 2.0 * scale, bar_w + 4.0 * scale, seg_h + 4.0 * scale);
                        let _ = cr.fill();
                        cr.set_source_rgb(r, g, bl);
                    } else {
                        cr.set_source_rgb(0.04, 0.11, 0.16);
                    }
                    cr.rectangle(x, y, bar_w, seg_h);
                    let _ = cr.fill();
                }
            }
            cr.select_font_face("IBM Plex Mono", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
            cr.set_font_size(13.0 * scale);
            cr.set_source_rgb(0.72, 0.76, 0.80);
            for (b, l) in EQ_LABELS.iter().enumerate() {
                let ext = cr.text_extents(l).ok();
                let tw = ext.map(|e| e.width()).unwrap_or(0.0);
                cr.move_to(gx + b as f64 * col_w + (col_w - tw) / 2.0, h - pad * 0.7);
                let _ = cr.show_text(l);
            }
        });
        Self { area, tap }
    }
}

pub struct MiniPlayer {
    root: gtk::Box,
    pic: gtk::Picture,
    /// The picture, or the placeholder icon when audio has no cover.
    stack: gtk::Stack,
    frame: gtk::ScrolledWindow,
    placeholder: gtk::Box,
    shown_placeholder: std::cell::Cell<Option<Icon>>,
    /// Whether the last picture was video (a change of kind clears the old frame or cover).
    shown_video: std::cell::Cell<Option<bool>>,
    art_url: std::cell::RefCell<Option<String>>,
    title: gtk::Label,
    sub: gtk::Label,
    badge: gtk::Label,
    src: gtk::Label,
    time: gtk::Label,
    desc: gtk::Label,
    next: gtk::Label,
    note: gtk::Label,
    facts: [gtk::Label; 2],
    credits: gtk::Label,
    eq: Eq,
    fill: gtk::Box,
    bar: gtk::Box,
    controls: [gtk::Box; 4],
    play_slot: gtk::Box,
    icon: i32,
    scale: f64,
    inner_w: i32,
    shown_playing: std::cell::Cell<Option<bool>>,
}

/// The column's width at 1080 p: one third of the screen (1920 / 3); it grows and shrinks with the screen.
pub const MINI_W: i32 = 640;

impl MiniPlayer {
    /// `scale`: 1.0 at 1080 p high. `edge_x`: kept for the caller's symmetry; the column runs to the screen's right edge.
    pub fn new(scale: f64, _edge_x: i32) -> Self {
        install_css(scale);
        let px = |v: f64| (v * scale).round() as i32;
        let width = px(MINI_W as f64);
        // Panel padding (16) and border (2) on both sides.
        let inner_w = width - px(16.0) * 2 - 4;
        let inner_h = inner_w * 9 / 16;
        let icon = px(34.0);
        let root = gtk::Box::new(gtk::Orientation::Vertical, px(10.0));
        root.add_css_class("lb-mini");
        root.set_halign(gtk::Align::End);
        root.set_valign(gtk::Align::Fill);
        root.set_vexpand(true);
        root.set_margin_end(0);
        root.set_margin_top(0);
        root.set_margin_bottom(px(CLOCK_CLEAR));
        root.set_size_request(width, -1);
        root.set_hexpand(false);
        root.set_overflow(gtk::Overflow::Hidden);
        root.set_visible(false);
        // Above the picture: what it is and where it comes from.
        let title = gtk::Label::new(None);
        title.add_css_class("lb-mini-title");
        title.set_xalign(0.0);
        title.set_wrap(true);
        title.set_lines(2);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_max_width_chars(26);
        let sub = gtk::Label::new(None);
        sub.add_css_class("lb-mini-sub");
        sub.set_xalign(0.0);
        sub.set_ellipsize(gtk::pango::EllipsizeMode::End);
        sub.set_max_width_chars(30);
        let meta = gtk::Box::new(gtk::Orientation::Horizontal, px(10.0));
        let badge = gtk::Label::new(Some("LIVE"));
        badge.add_css_class("lb-mini-badge");
        badge.set_visible(false);
        let src = gtk::Label::new(None);
        src.add_css_class("lb-mini-src");
        src.set_xalign(0.0);
        src.set_ellipsize(gtk::pango::EllipsizeMode::End);
        src.set_max_width_chars(40);
        meta.append(&badge);
        meta.append(&src);
        root.append(&title);
        root.append(&sub);
        root.append(&meta);
        let mk_fact = |css: &str| {
            let l = gtk::Label::new(None);
            l.add_css_class(css);
            l.set_xalign(0.0);
            l.set_wrap(true);
            l.set_max_width_chars(36);
            l.set_visible(false);
            l
        };
        let facts = [mk_fact("lb-mini-src"), mk_fact("lb-mini-sub")];
        root.append(&facts[0]);
        root.append(&facts[1]);
        let top_gap = gtk::Box::new(gtk::Orientation::Vertical, 0);
        top_gap.set_vexpand(true);
        root.append(&top_gap);
        // The picture: live video in the middle, or the blurred cover with the equaliser over it.
        let pic = gtk::Picture::new();
        pic.set_content_fit(gtk::ContentFit::Cover);
        pic.set_can_shrink(true);
        pic.set_size_request(inner_w, inner_h);
        pic.set_overflow(gtk::Overflow::Hidden);
        let placeholder = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        placeholder.add_css_class("lb-mini-ph");
        placeholder.set_halign(gtk::Align::Fill);
        placeholder.set_valign(gtk::Align::Fill);
        let stack = gtk::Stack::new();
        stack.add_named(&pic, Some("pic"));
        stack.add_named(&placeholder, Some("icon"));
        let frame = gtk::ScrolledWindow::new();
        frame.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
        frame.set_min_content_width(inner_w);
        frame.set_max_content_width(inner_w);
        frame.set_min_content_height(inner_h);
        frame.set_max_content_height(inner_h);
        frame.set_propagate_natural_width(false);
        frame.set_propagate_natural_height(false);
        frame.set_child(Some(&stack));
        let eq = Eq::new(inner_w, (inner_w as f64 * 0.40) as i32, scale);
        eq.area.set_visible(false);
        let media = gtk::Overlay::new();
        media.set_child(Some(&frame));
        media.add_overlay(&eq.area);
        media.set_overflow(gtk::Overflow::Hidden);
        root.append(&media);
        let bottom_gap = gtk::Box::new(gtk::Orientation::Vertical, 0);
        bottom_gap.set_vexpand(true);
        root.append(&bottom_gap);
        // Below it: progress, time, controls and the synopsis.
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.add_css_class("lb-mini-bar");
        bar.set_size_request(-1, 6);
        let fill = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        fill.add_css_class("lb-mini-fill");
        fill.set_size_request(0, 6);
        fill.set_halign(gtk::Align::Start);
        bar.append(&fill);
        root.append(&bar);
        let time = gtk::Label::new(None);
        time.add_css_class("lb-mini-time");
        time.set_xalign(0.0);
        root.append(&time);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, px(26.0));
        row.set_halign(gtk::Align::Center);
        let (prev, _) = icon_item(Icon::SkipBack, "", icon);
        let (play, play_slot) = icon_item(Icon::Pause, "", icon);
        let (next, _) = icon_item(Icon::SkipForward, "", icon);
        let (ret, _) = icon_item(Icon::Maximize, "", icon);
        for w in [&prev, &play, &next, &ret] {
            row.append(w);
        }
        root.append(&row);
        let desc = gtk::Label::new(None);
        desc.add_css_class("lb-mini-desc");
        desc.set_xalign(0.0);
        desc.set_wrap(true);
        desc.set_lines(9);
        desc.set_ellipsize(gtk::pango::EllipsizeMode::End);
        desc.set_max_width_chars(34);
        root.append(&desc);
        let credits = gtk::Label::new(None);
        credits.add_css_class("lb-mini-src");
        credits.set_xalign(0.0);
        credits.set_wrap(true);
        credits.set_lines(4);
        credits.set_ellipsize(gtk::pango::EllipsizeMode::End);
        credits.set_max_width_chars(36);
        root.append(&credits);
        let next_up = gtk::Label::new(None);
        next_up.add_css_class("lb-mini-sub");
        next_up.set_xalign(0.0);
        next_up.set_ellipsize(gtk::pango::EllipsizeMode::End);
        next_up.set_max_width_chars(34);
        root.append(&next_up);
        let note = gtk::Label::new(None);
        note.add_css_class("lb-mini-src");
        note.set_xalign(0.0);
        note.set_wrap(true);
        note.set_max_width_chars(38);
        root.append(&note);
        Self {
            root,
            pic,
            stack,
            frame,
            placeholder,
            shown_placeholder: std::cell::Cell::new(None),
            shown_video: std::cell::Cell::new(None),
            art_url: std::cell::RefCell::new(None),
            title,
            sub,
            badge,
            src,
            time,
            desc,
            next: next_up,
            note,
            facts,
            credits,
            eq,
            fill,
            bar,
            controls: [prev, play, next, ret],
            play_slot,
            icon,
            scale,
            inner_w,
            shown_playing: std::cell::Cell::new(None),
        }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn hide(&self) {
        self.root.set_visible(false);
    }

    /// Stay above the key row when it is showing.
    pub fn set_above_keys(&self, keys_visible: bool) {
        let px = |v: f64| (v * self.scale).round() as i32;
        self.root.set_margin_bottom(px(CLOCK_CLEAR) + if keys_visible { px(NAV_H + STACK_GAP) } else { 0 });
    }

    /// Show a live video picture (the same picture the full player draws, so it moves).
    pub fn set_video_paintable(&self, p: Option<&gtk::gdk::Paintable>) {
        self.art_url.borrow_mut().take();
        // The update runs every tick: only touch the picture when it is a different one.
        if self.pic.paintable().as_ref() != p {
            self.pic.set_paintable(p);
        }
    }

    /// Where the equaliser reads its levels (the music player's spectrum tap); `None` shows silence.
    pub fn set_spectrum(&self, tap: Option<nm::leanback::spectrum::SpectrumTap>) {
        *self.eq.tap.borrow_mut() = tap;
    }

    pub fn update(&self, i: &MiniInfo) {
        self.root.set_visible(true);
        self.title.set_text(&i.title);
        self.title.set_css_classes(&[if i.video { "lb-mini-title" } else { "lb-mini-big" }]);
        self.sub.set_text(&i.subtitle);
        self.sub.set_visible(!i.subtitle.is_empty());
        self.badge.set_visible(i.live);
        let src: Vec<&str> = [i.source.as_str(), i.channel.as_str(), i.aired.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
        self.src.set_text(&src.join("  \u{b7}  "));
        self.next.set_text(&format!("Up next: {}", i.next));
        self.next.set_visible(!i.next.is_empty());
        for (k, l) in self.facts.iter().enumerate() {
            let t = i.facts.get(k).cloned().unwrap_or_default();
            l.set_text(&t);
            l.set_visible(!t.is_empty());
        }
        self.credits.set_text(&i.credits.join("\n"));
        self.credits.set_visible(!i.credits.is_empty());
        self.note.set_text(&i.note);
        self.note.set_visible(!i.note.is_empty());
        self.time.set_text(&i.time_text);
        self.time.set_visible(!i.time_text.is_empty());
        self.desc.set_text(&i.description);
        self.desc.set_visible(!i.description.is_empty());
        // Going from video to audio (or back) must not leave the old frame or cover behind; the picture area changes shape too.
        if self.shown_video.get() != Some(i.video) {
            self.shown_video.set(Some(i.video));
            self.art_url.borrow_mut().take();
            if !i.video {
                self.pic.set_paintable(None::<&gtk::gdk::Paintable>);
            }
            let h = if i.video { self.inner_w * 9 / 16 } else { (self.inner_w as f64 * 0.8) as i32 };
            self.frame.set_min_content_height(h);
            self.frame.set_max_content_height(h);
            self.pic.set_size_request(self.inner_w, h);
            self.eq.area.set_visible(!i.video);
            if i.video {
                self.pic.remove_css_class("lb-mini-blur");
                self.pic.set_opacity(1.0);
            } else {
                self.pic.add_css_class("lb-mini-blur");
                self.pic.set_opacity(0.5);
            }
        }
        if !i.video && *self.art_url.borrow() != i.art_url {
            *self.art_url.borrow_mut() = i.art_url.clone();
            self.pic.set_paintable(None::<&gtk::gdk::Paintable>);
            super::load_art(i.art_url.as_deref(), &self.pic);
        }
        // Audio with no cover shows a big icon, not a black box.
        // Also while the cover is still loading (or could not be loaded): never a black square.
        let icon_page = !i.video && (i.art_url.is_none() || self.pic.paintable().is_none());
        if icon_page && self.shown_placeholder.get() != Some(i.placeholder) {
            self.shown_placeholder.set(Some(i.placeholder));
            while let Some(c) = self.placeholder.first_child() {
                self.placeholder.remove(&c);
            }
            let big = icons::picture(i.placeholder, (self.inner_w as f64 * 0.22).round() as i32, icons::ACCENT);
            big.set_halign(gtk::Align::Center);
            big.set_valign(gtk::Align::Start);
            big.set_margin_top((self.inner_w as f64 * 0.06) as i32);
            big.set_hexpand(true);
            self.placeholder.append(&big);
        }
        self.stack.set_visible_child_name(if icon_page { "icon" } else { "pic" });
        let w = (self.inner_w as f32 * i.fraction.clamp(0.0, 1.0)) as i32;
        self.fill.set_size_request(w, 6);
        // Hidden by opacity, not removed: the column keeps one layout whether or not the length is known.
        self.bar.set_opacity(if i.fraction > 0.0 { 1.0 } else { 0.0 });
        self.controls[0].set_opacity(if i.can_previous { 1.0 } else { 0.28 });
        self.controls[2].set_opacity(if i.can_next { 1.0 } else { 0.28 });
        self.controls[3].set_visible(i.can_return);
        if self.shown_playing.get() != Some(i.playing) {
            self.shown_playing.set(Some(i.playing));
            while let Some(c) = self.play_slot.first_child() {
                self.play_slot.remove(&c);
            }
            self.play_slot.append(&icons::picture(if i.playing { Icon::Pause } else { Icon::Play }, self.icon, icons::ACCENT));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_text_reads_minutes_and_hours() {
        assert_eq!(clock_text(65.0), "1:05");
        assert_eq!(clock_text(3725.0), "1:02:05");
        assert_eq!(clock_text(-3.0), "0:00");
    }

    #[test]
    fn ten_bands_come_from_any_spectrum_and_silence_is_empty() {
        assert_eq!(eq_levels(&[]), [0.0; 10]);
        assert!(eq_levels(&[-80.0; 32]).iter().all(|l| *l == 0.0));
        assert!(eq_levels(&[0.0; 32]).iter().all(|l| (*l - 1.0).abs() < 1e-6));
        let mut loud_low = [-80.0f32; 32];
        loud_low[0] = -5.0;
        let l = eq_levels(&loud_low);
        assert!(l[0] > 0.8 && l[9] == 0.0);
        assert_eq!(eq_levels(&[-10.0; 8]).len(), 10, "another bin count still gives ten bands");
    }

    #[test]
    fn bars_attack_at_once_fall_slowly_and_the_peak_hangs_then_drops() {
        let mut s = EqState::default();
        let mut t = [0.0f32; 10];
        t[3] = 1.0;
        s.step(&t);
        assert_eq!(s.bars[3], 1.0);
        for _ in 0..5 {
            s.step(&[0.0; 10]);
        }
        assert!(s.bars[3] < 1.0 && s.bars[3] > 0.5, "falls slowly");
        assert_eq!(s.peaks[3], 1.0, "the peak is held first");
        for _ in 0..200 {
            s.step(&[0.0; 10]);
        }
        assert!(s.peaks[3] < 0.2, "then falls");
    }

    #[test]
    fn the_delay_line_holds_readings_back_by_the_delay() {
        let mut d = DelayLine::default();
        let (a, b) = ([0.2f32; 10], [0.9f32; 10]);
        assert_eq!(d.push(0, a, 100_000), None, "nothing is old enough yet");
        assert_eq!(d.push(50_000, b, 100_000), None);
        assert_eq!(d.push(100_000, [0.0; 10], 100_000), Some(a));
        assert_eq!(d.push(160_000, [0.0; 10], 100_000), Some(b));
        assert_eq!(d.push(170_000, [0.0; 10], 0), Some([0.0; 10]), "no delay shows the newest");
    }
}
