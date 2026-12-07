//! The universal navigation icons and the mini player.
//!
//! * [`NavBar`]: Home, Back, Previous, Play/Pause and Next as Carbon icons along the bottom of every screen, each greyed out when it
//!   does nothing on the screen you are on. They are hints for the remote's own keys; nothing here takes focus.
//! * [`MiniPlayer`]: when something plays and you are not on its own player screen, a small player sits in the lower right: a live
//!   picture-in-picture for video, the cover and song for audio, with Previous, Play/Pause, Next and "return to the player".

use crate::icons::{self, Icon};
use gtk::prelude::*;
use gtk4 as gtk;

const CSS: &str = "\
.lb-nav { padding: 6px 10px; background: rgba(8,10,13,0.9); border-radius: 14px; border: 2px solid rgba(255,255,255,0.12); } \
.lb-nav-item { padding: 4px 12px; } \
.lb-nav-label { font-size: 24px; color: #ffffff; } \
.lb-mini { background: rgba(8,10,13,0.96); border-radius: 16px; border: 2px solid rgba(255,255,255,0.16); padding: 12px; } \
.lb-mini-title { font-size: 26px; font-weight: 700; color: #ffffff; } \
.lb-mini-sub { font-size: 24px; color: #ffb347; } \
.lb-mini-bar { background: rgba(255,255,255,0.18); border-radius: 3px; } \
.lb-mini-fill { background: #ff9a1f; border-radius: 3px; }";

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

fn install_css() {
    let css = gtk::CssProvider::new();
    css.load_from_string(CSS);
    if let Some(d) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 30);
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
    shown_playing: std::cell::Cell<Option<bool>>,
    last: std::cell::Cell<Option<NavState>>,
}

impl NavBar {
    pub fn new() -> Self {
        install_css();
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        root.add_css_class("lb-nav");
        root.set_halign(gtk::Align::End);
        root.set_valign(gtk::Align::End);
        root.set_margin_end(60);
        root.set_margin_bottom(60);
        root.set_can_target(false);
        let (home, _) = icon_item(Icon::Home, "Home", 30);
        let (back, _) = icon_item(Icon::Back, "Back", 30);
        let (prev, _) = icon_item(Icon::SkipBack, "", 30);
        let (play, play_slot) = icon_item(Icon::Pause, "", 30);
        let (next, _) = icon_item(Icon::SkipForward, "", 30);
        // Home and Back live in the back pill, lower left on every screen (home_view::BackPill); this row keeps the media keys.
        for w in [&prev, &play, &next] {
            root.append(w);
        }
        Self { root, items: [home, back, prev, play, next], play_slot, shown_playing: std::cell::Cell::new(None), last: std::cell::Cell::new(None) }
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
            self.play_slot.append(&icons::picture(if s.playing { Icon::Pause } else { Icon::Play }, 30, icons::ACCENT));
        }
    }
}

/// What the mini player shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MiniInfo {
    pub title: String,
    pub subtitle: String,
    pub art_url: Option<String>,
    /// Video: the live picture is shown (the caller sets the paintable); audio: the cover.
    pub video: bool,
    pub playing: bool,
    pub fraction: f32,
    pub can_previous: bool,
    pub can_next: bool,
}

pub struct MiniPlayer {
    root: gtk::Box,
    pic: gtk::Picture,
    art_url: std::cell::RefCell<Option<String>>,
    title: gtk::Label,
    sub: gtk::Label,
    fill: gtk::Box,
    bar: gtk::Box,
    controls: [gtk::Box; 4],
    play_slot: gtk::Box,
    shown_playing: std::cell::Cell<Option<bool>>,
}

pub const MINI_W: i32 = 480;

impl MiniPlayer {
    pub fn new() -> Self {
        install_css();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.add_css_class("lb-mini");
        root.set_halign(gtk::Align::End);
        root.set_valign(gtk::Align::End);
        root.set_margin_end(72);
        root.set_margin_bottom(116);
        root.set_size_request(MINI_W, -1);
        root.set_visible(false);
        let pic = gtk::Picture::new();
        pic.set_content_fit(gtk::ContentFit::Cover);
        pic.set_can_shrink(true);
        pic.set_size_request(MINI_W - 28, (MINI_W - 28) * 9 / 16);
        pic.set_overflow(gtk::Overflow::Hidden);
        let frame = gtk::ScrolledWindow::new();
        frame.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
        frame.set_min_content_width(MINI_W - 28);
        frame.set_max_content_width(MINI_W - 28);
        frame.set_min_content_height((MINI_W - 28) * 9 / 16);
        frame.set_max_content_height((MINI_W - 28) * 9 / 16);
        frame.set_propagate_natural_width(false);
        frame.set_propagate_natural_height(false);
        frame.set_child(Some(&pic));
        root.append(&frame);
        let title = gtk::Label::new(None);
        title.add_css_class("lb-mini-title");
        title.set_xalign(0.0);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        // Long titles and host names are cut short: the box stays exactly as wide as the screens (and the clock) expect.
        title.set_max_width_chars(30);
        let sub = gtk::Label::new(None);
        sub.add_css_class("lb-mini-sub");
        sub.set_xalign(0.0);
        sub.set_ellipsize(gtk::pango::EllipsizeMode::End);
        sub.set_max_width_chars(30);
        root.append(&title);
        root.append(&sub);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.add_css_class("lb-mini-bar");
        bar.set_size_request(-1, 6);
        let fill = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        fill.add_css_class("lb-mini-fill");
        fill.set_size_request(0, 6);
        fill.set_halign(gtk::Align::Start);
        bar.append(&fill);
        root.append(&bar);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 22);
        row.set_halign(gtk::Align::Center);
        let (prev, _) = icon_item(Icon::SkipBack, "", 34);
        let (play, play_slot) = icon_item(Icon::Pause, "", 34);
        let (next, _) = icon_item(Icon::SkipForward, "", 34);
        let (ret, _) = icon_item(Icon::Maximize, "", 34);
        for w in [&prev, &play, &next, &ret] {
            row.append(w);
        }
        root.append(&row);
        Self { root, pic, art_url: std::cell::RefCell::new(None), title, sub, fill, bar, controls: [prev, play, next, ret], play_slot, shown_playing: std::cell::Cell::new(None) }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn hide(&self) {
        self.root.set_visible(false);
    }

    /// Show a live video picture (the same picture the full player draws, so it moves).
    pub fn set_video_paintable(&self, p: Option<&gtk::gdk::Paintable>) {
        self.art_url.borrow_mut().take();
        self.pic.set_paintable(p);
    }

    pub fn update(&self, i: &MiniInfo) {
        self.root.set_visible(true);
        self.title.set_text(&i.title);
        self.sub.set_text(&i.subtitle);
        self.sub.set_visible(!i.subtitle.is_empty());
        if !i.video && *self.art_url.borrow() != i.art_url {
            *self.art_url.borrow_mut() = i.art_url.clone();
            self.pic.set_paintable(None::<&gtk::gdk::Paintable>);
            super::load_art(i.art_url.as_deref(), &self.pic);
        }
        let w = ((MINI_W - 28) as f32 * i.fraction.clamp(0.0, 1.0)) as i32;
        self.fill.set_size_request(w, 6);
        self.bar.set_visible(i.fraction > 0.0);
        self.controls[0].set_opacity(if i.can_previous { 1.0 } else { 0.28 });
        self.controls[2].set_opacity(if i.can_next { 1.0 } else { 0.28 });
        if self.shown_playing.get() != Some(i.playing) {
            self.shown_playing.set(Some(i.playing));
            while let Some(c) = self.play_slot.first_child() {
                self.play_slot.remove(&c);
            }
            self.play_slot.append(&icons::picture(if i.playing { Icon::Pause } else { Icon::Play }, 34, icons::ACCENT));
        }
    }
}
