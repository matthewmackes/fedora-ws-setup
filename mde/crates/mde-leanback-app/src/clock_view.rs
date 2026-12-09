//! The clock: huge, thin and white on Home (lower right, with the date under it, in the style of a lock-screen clock), and a small
//! version of the same thing in the corner everywhere else. It follows the TV's clock preferences (`clock_24h`, `clock_seconds`).
//! On Home it steps left of the picture-in-picture box when that is open. The wording and sizing rules are plain functions so they
//! are tested without a window.

use gtk::prelude::*;
use gtk4 as gtk;

/// How the time is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fmt {
    pub h24: bool,
    pub seconds: bool,
}

impl Default for Fmt {
    fn default() -> Self {
        Fmt { h24: true, seconds: false }
    }
}

/// Read the TV's clock preferences (24-hour and no seconds unless the owner turned them on or off).
pub fn fmt_from_prefs(p: &leanback::prefs::Prefs) -> Fmt {
    let flag = |k: &str, d: bool| p.extra.get(k).and_then(|v| v.as_bool()).unwrap_or(d);
    Fmt { h24: flag("clock_24h", true), seconds: flag("clock_seconds", false) }
}

/// "08:12", "08:12:01", "8:12 am" or "8:12:01 pm".
pub fn time_text(f: Fmt, hour: u32, min: u32, sec: u32) -> String {
    let (h, suffix) = if f.h24 { (format!("{hour:02}"), "") } else { (format!("{}", if hour % 12 == 0 { 12 } else { hour % 12 }), if hour < 12 { " am" } else { " pm" }) };
    if f.seconds {
        format!("{h}:{min:02}:{sec:02}{suffix}")
    } else {
        format!("{h}:{min:02}{suffix}")
    }
}

/// "Tuesday 4 August".
pub fn date_text(weekday: &str, day: u32, month: &str) -> String {
    format!("{weekday} {day} {month}")
}

pub const PIP_WIDTH: i32 = crate::nav_view::MINI_W;
const EDGE: i32 = 72;
const GAP: i32 = 24;

/// Distance of the big clock from the right edge: at the edge, or just left of the picture-in-picture box while it is open.
pub fn big_clock_end_margin(pip_open: bool) -> i32 {
    if pip_open {
        EDGE + PIP_WIDTH + GAP
    } else {
        EDGE
    }
}

const CSS: &str = "\
.lb-bigclock { padding: 120px 28px 40px 220px; background-image: radial-gradient(closest-side at 55% 50%, rgba(8,10,13,0.7) 0%, rgba(8,10,13,0.4) 60%, rgba(8,10,13,0) 100%); } \
.lb-bigclock-time { font-family: 'IBM Plex Sans', 'Noto Sans', sans-serif; font-weight: 200; font-size: 190px; color: #ffffff; text-shadow: 0 2px 10px rgba(0,0,0,0.55); } \
.lb-bigclock-date { font-family: 'IBM Plex Sans', 'Noto Sans', sans-serif; font-weight: 300; font-size: 46px; color: #ffffff; text-shadow: 0 2px 8px rgba(0,0,0,0.6); } \
.lb-smallclock { font-family: 'IBM Plex Sans', 'Noto Sans', sans-serif; font-weight: 300; font-size: 24px; color: #ffffff; }";

/// The open part of Home the clock may fill, in window pixels: x, y, width, height.
pub type Field = (i32, i32, i32, i32);

/// Rough width of `text` in em for the thin clock face (digits are tabular, about 0.58 em; a colon 0.3; a space 0.25).
pub fn text_em(text: &str) -> f64 {
    text.chars()
        .map(|c| match c {
            '0'..='9' => 0.58,
            ':' => 0.3,
            ' ' => 0.25,
            _ => 0.55,
        })
        .sum()
}

/// The time's font size (px) that fills a field `w` by `h` with the date under it, with a margin all round. The date is a
/// quarter of the time's size; the two lines together are about 1.6 times the time's size high.
pub fn fit_px(w: i32, h: i32, time: &str) -> i32 {
    let em = text_em(time).max(1.0);
    let by_width = w as f64 * 0.86 / em;
    let by_height = h as f64 * 0.86 / 1.6;
    by_width.min(by_height).clamp(48.0, 900.0).floor() as i32
}

pub struct ClockView {
    root: gtk::Box,
    time: gtk::Label,
    date: gtk::Label,
    size_css: gtk::CssProvider,
    shown_px: std::cell::Cell<i32>,
}

impl ClockView {
    pub fn new() -> Self {
        let css = gtk::CssProvider::new();
        css.load_from_string(CSS);
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 30);
        }
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("lb-bigclock");
        root.set_halign(gtk::Align::End);
        root.set_valign(gtk::Align::End);
        root.set_margin_end(EDGE);
        root.set_margin_bottom(70);
        root.set_can_target(false);
        root.set_visible(false);
        let time = gtk::Label::new(None);
        time.add_css_class("lb-bigclock-time");
        time.set_xalign(1.0);
        let date = gtk::Label::new(None);
        date.add_css_class("lb-bigclock-date");
        date.set_xalign(1.0);
        root.append(&time);
        root.append(&date);
        // Sizes for the fitted clock (set by `place`), above the fixed sizes in CSS.
        let size_css = gtk::CssProvider::new();
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &size_css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 31);
        }
        Self { root, time, date, size_css, shown_px: std::cell::Cell::new(0) }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn hide(&self) {
        self.root.set_visible(false);
    }

    /// Show or hide the big clock and write the current time. `pip_open` moves it left of the picture-in-picture box.
    pub fn update(&self, show: bool, pip_open: bool, pip_width: i32, f: Fmt, now: &gtk::glib::DateTime) {
        self.root.set_visible(show);
        if !show {
            return;
        }
        let t = time_text(f, now.hour() as u32, now.minute() as u32, now.second() as u32);
        if self.time.text() != t {
            self.time.set_text(&t);
        }
        let weekday = now.format("%A").map(|s| s.to_string()).unwrap_or_default();
        let month = now.format("%B").map(|s| s.to_string()).unwrap_or_default();
        let d = date_text(&weekday, now.day_of_month() as u32, &month);
        if self.date.text() != d {
            self.date.set_text(&d);
        }
        let end = big_clock_end_margin(pip_open).max(if pip_open { EDGE + pip_width + GAP } else { 0 });
        if !self.root.has_css_class("lb-bigclock-fit") && self.root.margin_end() != end {
            self.root.set_margin_end(end);
        }
    }
}

impl ClockView {
    /// Centre the big clock in `field` and size it to fill it (the open part of Home: right of the rail, under the entry's
    /// description, above the bottom strip, left of the picture-in-picture box). `None` keeps the corner placement.
    pub fn place(&self, field: Option<Field>) {
        let Some((x, y, w, h)) = field.filter(|f| f.2 > 200 && f.3 > 150) else { return };
        let px = fit_px(w, h, &self.time.text());
        if self.shown_px.get() != px {
            self.shown_px.set(px);
            let date_px = (px as f64 * 0.25).round().max(24.0) as i32;
            self.size_css.load_from_string(&format!(
                ".lb-bigclock.lb-bigclock-fit {{ padding: 0; }} \
                 .lb-bigclock-fit .lb-bigclock-time {{ font-size: {px}px; }} \
                 .lb-bigclock-fit .lb-bigclock-date {{ font-size: {date_px}px; margin-top: -{lift}px; }}",
                lift = (px as f64 * 0.08).round() as i32
            ));
        }
        self.root.add_css_class("lb-bigclock-fit");
        self.root.set_halign(gtk::Align::Start);
        self.root.set_valign(gtk::Align::Start);
        self.root.set_margin_end(0);
        self.root.set_margin_bottom(0);
        if self.root.margin_start() != x {
            self.root.set_margin_start(x);
        }
        if self.root.margin_top() != y {
            self.root.set_margin_top(y);
        }
        self.root.set_size_request(w, h);
        for l in [&self.time, &self.date] {
            l.set_xalign(0.5);
            l.set_halign(gtk::Align::Center);
        }
        self.time.set_valign(gtk::Align::End);
        self.time.set_vexpand(true);
        self.date.set_valign(gtk::Align::Start);
        self.date.set_vexpand(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fitted_clock_fills_the_field_by_its_tighter_side() {
        // A wide field: the height decides.
        assert_eq!(fit_px(1300, 600, "20:04"), (600.0 * 0.86 / 1.6) as i32);
        // A narrow field (PIP open): the width decides, so the time never runs into the PIP.
        let px = fit_px(700, 700, "20:04");
        assert!(px as f64 * text_em("20:04") <= 700.0 * 0.86 + 1.0, "{px}");
        // Longer text (12-hour with seconds) gets a smaller face in the same field.
        assert!(fit_px(1300, 600, "12:00:09 pm") < fit_px(1300, 600, "20:04"));
        // Never absurd.
        assert_eq!(fit_px(10, 10, "20:04"), 48);
    }

    #[test]
    fn the_time_follows_the_preferences() {
        let h24 = Fmt { h24: true, seconds: false };
        assert_eq!(time_text(h24, 8, 12, 1), "08:12");
        assert_eq!(time_text(Fmt { seconds: true, ..h24 }, 8, 12, 1), "08:12:01");
        let h12 = Fmt { h24: false, seconds: false };
        assert_eq!(time_text(h12, 0, 5, 0), "12:05 am");
        assert_eq!(time_text(h12, 13, 30, 0), "1:30 pm");
        assert_eq!(time_text(Fmt { seconds: true, ..h12 }, 12, 0, 9), "12:00:09 pm");
    }

    #[test]
    fn the_date_reads_like_the_lock_screen() {
        assert_eq!(date_text("Tuesday", 4, "August"), "Tuesday 4 August");
    }

    #[test]
    fn the_big_clock_steps_left_of_the_pip_when_it_is_open() {
        assert_eq!(big_clock_end_margin(false), 72);
        assert_eq!(big_clock_end_margin(true), 72 + crate::nav_view::MINI_W + 24);
    }

    #[test]
    fn the_defaults_match_the_old_corner_clock() {
        assert_eq!(Fmt::default(), Fmt { h24: true, seconds: false });
    }
}
