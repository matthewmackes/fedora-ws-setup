//! Draws the playback bar (see `leanback::playbar`): the bottom third of the screen over a dark gradient, the same for every kind of
//! playback. Left: picture, source, channel, status. Middle: title, subtitle, description, time. Right: network, buffer, clock.
//! Below: the seek bar, the control row and what plays next.

use crate::icons::{self, Icon};
use gtk::prelude::*;
use gtk4 as gtk;
use leanback::playbar::{self, BarState, PlayInfo};
use std::cell::RefCell;

const CSS: &str = "\
.lb-playbar { background-image: linear-gradient(to top, rgba(8,10,13,0.97) 0%, rgba(8,10,13,0.93) 70%, rgba(8,10,13,0) 100%); padding: 28px 72px 28px 72px; } \
.lb-playbar-title { font-size: 34px; font-weight: 700; color: #ffffff; } \
.lb-playbar-sub { font-size: 24px; color: #ffb347; } \
.lb-playbar-desc { font-size: 24px; color: #c6c6c6; } \
.lb-playbar-time { font-size: 24px; color: #e8e8e8; } \
.lb-playbar-btn { padding: 6px 16px; border-radius: 12px; border: 2px solid rgba(255,255,255,0.16); background: rgba(8,10,13,0.96); } \
.lb-playbar-btn-focus { background: rgba(255,154,31,0.24); border-color: #ff9a1f; } \
.lb-playbar-next { padding: 6px 14px; border-radius: 12px; border: 2px solid rgba(255,255,255,0.16); background: rgba(8,10,13,0.96); } \
.lb-skip { background: #ff9a1f; color: #0b0d10; font-size: 28px; font-weight: 700; padding: 10px 28px; border-radius: 40px; margin: 48px 72px 0 0; } \
.lb-playbar-chip { padding: 2px 12px; border-radius: 8px; font-size: 24px; font-weight: 700; color: #0b0d10; }";

pub struct PlayBarView {
    root: gtk::Box,
    poster: gtk::Picture,
    poster_url: RefCell<Option<String>>,
    source: gtk::Label,
    source_icon: gtk::Image,
    channel: gtk::Label,
    status: gtk::Label,
    chip_css: gtk::CssProvider,
    title: gtk::Label,
    subtitle: gtk::Label,
    desc: gtk::Label,
    time: gtk::Label,
    net: gtk::Box,
    net_key: RefCell<(u8, bool)>,
    buffer: gtk::Label,
    clock: gtk::Label,
    seek: gtk::DrawingArea,
    seek_state: std::rc::Rc<RefCell<(f32, f32, String)>>,
    buttons: Vec<gtk::Box>,
    play_icon: RefCell<bool>,
    play_slot: gtk::Box,
    next_art: gtk::Picture,
    next_art_url: RefCell<Option<String>>,
    next_text: gtk::Label,
    next_box: gtk::Box,
    skip: gtk::Label,
}

/// A picture held to exactly `w` x `h`, whatever size the image is (a picture's own natural size otherwise wins).
fn fixed_frame(pic: &gtk::Picture, w: i32, h: i32) -> gtk::ScrolledWindow {
    pic.set_can_shrink(true);
    pic.set_content_fit(gtk::ContentFit::Cover);
    let f = gtk::ScrolledWindow::new();
    f.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
    f.set_min_content_width(w);
    f.set_max_content_width(w);
    f.set_min_content_height(h);
    f.set_max_content_height(h);
    f.set_propagate_natural_width(false);
    f.set_propagate_natural_height(false);
    f.set_hexpand(false);
    f.set_vexpand(false);
    f.set_halign(gtk::Align::Start);
    f.set_valign(gtk::Align::Center);
    f.set_child(Some(pic));
    f.set_can_target(false);
    f
}

fn text(css: &str) -> gtk::Label {
    let l = gtk::Label::builder().xalign(0.0).build();
    l.add_css_class(css);
    l
}

impl PlayBarView {
    pub fn new(screen_h: i32) -> Self {
        let css = gtk::CssProvider::new();
        css.load_from_string(CSS);
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 20);
        }
        let root = gtk::Box::new(gtk::Orientation::Vertical, 14);
        root.add_css_class("lb-playbar");
        root.set_valign(gtk::Align::End);
        root.set_halign(gtk::Align::Fill);
        root.set_height_request(screen_h / 3);
        root.set_vexpand(false);
        root.set_can_target(false);
        root.set_visible(false);

        // Top: picture | words | network.
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 28);
        top.set_vexpand(true);
        let left = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let poster = gtk::Picture::new();
        poster.set_size_request(224, 126);
        poster.set_halign(gtk::Align::Start);
        poster.set_valign(gtk::Align::Start);
        poster.set_content_fit(gtk::ContentFit::Cover);
        poster.set_can_shrink(true);
        poster.set_overflow(gtk::Overflow::Hidden);
        left.append(&fixed_frame(&poster, 224, 126));
        let tags = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let source = text("lb-badge");
        let status = text("lb-playbar-chip");
        tags.append(&source);
        let source_icon = gtk::Image::new();
        source_icon.set_valign(gtk::Align::Center);
        source_icon.set_visible(false);
        tags.append(&source_icon);
        tags.append(&status);
        left.append(&tags);
        let chip_css = gtk::CssProvider::new();
        status.style_context().add_provider(&chip_css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 5);
        let channel = text("lb-dim");
        left.append(&channel);
        top.append(&left);

        let words = gtk::Box::new(gtk::Orientation::Vertical, 6);
        words.set_hexpand(true);
        let title = text("lb-playbar-title");
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let subtitle = text("lb-playbar-sub");
        subtitle.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let desc = text("lb-playbar-desc");
        desc.set_wrap(true);
        desc.set_lines(2);
        desc.set_ellipsize(gtk::pango::EllipsizeMode::End);
        desc.set_max_width_chars(90);
        let time = text("lb-playbar-time");
        time.add_css_class("lb-mono");
        for w in [&title, &subtitle, &desc, &time] {
            words.append(w);
        }
        top.append(&words);

        let right = gtk::Box::new(gtk::Orientation::Vertical, 8);
        right.set_halign(gtk::Align::End);
        let clock = text("lb-playbar-time");
        clock.add_css_class("lb-mono");
        clock.set_xalign(1.0);
        let net = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        net.set_halign(gtk::Align::End);
        net.set_valign(gtk::Align::End);
        let buffer = text("lb-dim");
        buffer.set_xalign(1.0);
        right.append(&clock);
        right.append(&net);
        right.append(&buffer);
        top.append(&right);
        root.append(&top);

        // The seek bar: track, buffered range, played part in the status colour.
        let seek = gtk::DrawingArea::new();
        seek.set_content_height(12);
        seek.set_hexpand(true);
        let seek_state: std::rc::Rc<RefCell<(f32, f32, String)>> = std::rc::Rc::new(RefCell::new((0.0, 0.0, "#ff9a1f".into())));
        {
            let st = seek_state.clone();
            seek.set_draw_func(move |_, cr, w, h| {
                let (played, buffered, colour) = st.borrow().clone();
                let (w, h) = (w as f64, h as f64);
                let rgba = |hex: &str, a: f64| {
                    let c = gtk::gdk::RGBA::parse(hex).unwrap_or(gtk::gdk::RGBA::new(1.0, 0.6, 0.1, 1.0));
                    (c.red() as f64, c.green() as f64, c.blue() as f64, a)
                };
                let bar = |cr: &gtk::cairo::Context, x: f64, rgba: (f64, f64, f64, f64)| {
                    cr.set_source_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
                    cr.rectangle(0.0, h / 2.0 - 3.0, x, 6.0);
                    let _ = cr.fill();
                };
                bar(cr, w, (1.0, 1.0, 1.0, 0.18));
                bar(cr, w * buffered as f64, (1.0, 1.0, 1.0, 0.38));
                bar(cr, w * played as f64, rgba(&colour, 1.0));
            });
        }
        root.append(&seek);

        // Controls and what is next.
        let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        bottom.set_vexpand(false);
        bottom.set_valign(gtk::Align::End);
        let icons_for = [Icon::SkipBack, Icon::Rewind, Icon::Pause, Icon::Forward, Icon::SkipForward];
        let mut buttons = Vec::new();
        let mut play_slot = None;
        for (i, ic) in icons_for.iter().enumerate() {
            let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            b.add_css_class("lb-playbar-btn");
            b.set_valign(gtk::Align::Center);
            b.set_vexpand(false);
            b.append(&icons::picture(*ic, 28, "#ff9a1f"));
            if i == 2 {
                play_slot = Some(b.clone());
            }
            bottom.append(&b);
            buttons.push(b);
        }
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        bottom.append(&spacer);
        let next_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        next_box.add_css_class("lb-playbar-next");
        next_box.set_valign(gtk::Align::Center);
        next_box.set_vexpand(false);
        let next_art = gtk::Picture::new();
        next_art.set_size_request(96, 54);
        next_art.set_valign(gtk::Align::Center);
        next_art.set_halign(gtk::Align::Start);
        next_art.set_vexpand(false);
        next_art.set_hexpand(false);
        next_art.set_content_fit(gtk::ContentFit::Cover);
        next_art.set_can_shrink(true);
        let next_text = text("lb-playbar-time");
        next_text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        next_text.set_max_width_chars(48);
        next_box.append(&fixed_frame(&next_art, 96, 54));
        next_box.append(&next_text);
        next_box.set_visible(false);
        bottom.append(&next_box);
        root.append(&bottom);

        let skip = gtk::Label::new(Some("Skip \u{25B6}"));
        skip.add_css_class("lb-skip");
        skip.set_halign(gtk::Align::End);
        skip.set_valign(gtk::Align::Start);
        skip.set_can_target(false);
        skip.set_visible(false);
        Self {
            skip,
            root,
            poster,
            poster_url: RefCell::new(None),
            source,
            source_icon,
            channel,
            status,
            chip_css,
            title,
            subtitle,
            desc,
            time,
            net,
            net_key: RefCell::new((255, false)),
            buffer,
            clock,
            seek,
            seek_state,
            buttons,
            play_icon: RefCell::new(false),
            play_slot: play_slot.unwrap_or_else(|| gtk::Box::new(gtk::Orientation::Horizontal, 0)),
            next_art,
            next_art_url: RefCell::new(None),
            next_text,
            next_box,
        }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn skip_widget(&self) -> &gtk::Label {
        &self.skip
    }

    pub fn set_skip(&self, on: bool) {
        self.skip.set_visible(on);
    }

    pub fn hide(&self) {
        self.root.set_visible(false);
    }

    /// `now_hm` is the local time of day in seconds.
    pub fn update(&self, i: &PlayInfo, bar: &BarState, now_hm: u32) {
        self.root.set_visible(true);
        // Left block.
        if *self.poster_url.borrow() != i.art_url {
            *self.poster_url.borrow_mut() = i.art_url.clone();
            self.poster.set_paintable(None::<&gtk::gdk::Paintable>);
            super::load_art(i.art_url.as_deref(), &self.poster);
        }
        self.poster.set_visible(i.art_url.is_some());
        self.source.set_text(&i.source);
        let icon = leanback::sourceicon::set(&self.source_icon, &i.source, 34, icons::ACCENT);
        self.source.set_visible(!i.source.is_empty() && !icon);
        let colour = i.status.colour();
        self.status.set_visible(colour.is_some());
        if let Some(c) = colour {
            self.status.set_text(&i.status.label());
            self.status.set_css_classes(&["lb-playbar-chip"]);
            self.apply_chip_colour(c);
        }
        self.channel.set_text(&i.channel);
        self.channel.set_visible(!i.channel.is_empty());
        // Words.
        self.title.set_text(&i.display_title());
        self.subtitle.set_text(&i.subtitle);
        self.subtitle.set_visible(!i.subtitle.is_empty());
        let desc = if i.cover { "A classic commercial while it loads.".to_string() } else if let Some(n) = &i.local_note { n.clone() } else { i.description.clone() };
        self.desc.set_text(&desc);
        self.desc.set_visible(!desc.is_empty());
        let mut line: Vec<String> = Vec::new();
        if i.cover {
            // The numbers belong to the commercial, not the video.
        } else if i.live && !i.scheduled {
            line.push(playbar::behind_live_text(i.behind_live));
        } else if i.duration.is_some() {
            line.push(format!("{} / {}", playbar::clock_text(i.position), playbar::clock_text(i.duration.unwrap_or(0.0))));
            line.push(playbar::remaining_text(i.position, i.duration, false));
            if i.live {
                line.push(playbar::behind_live_text(i.behind_live));
            }
            line.push(playbar::ends_at_text(now_hm, i.position, i.duration, false));
        }
        if !i.aired.is_empty() && !i.cover {
            line.push(i.aired.clone());
        }
        let line: Vec<String> = line.into_iter().filter(|s| !s.is_empty()).collect();
        self.time.set_text(&line.join("   \u{b7}   "));
        // Right block.
        self.clock.set_text(&format!("{:02}:{:02}", now_hm / 3600, now_hm % 3600 / 60));
        let q = i.quality();
        if *self.net_key.borrow() != (q.bars(), true) {
            *self.net_key.borrow_mut() = (q.bars(), true);
            while let Some(c) = self.net.first_child() {
                self.net.remove(&c);
            }
            let colour = match q.bars() {
                3 => "#42be65",
                2 => "#f1c21b",
                1 => "#fa4d56",
                _ => "#8d8d8d",
            };
            for n in 1..=3u8 {
                let bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
                bar.set_size_request(10, 8 + n as i32 * 8);
                bar.set_valign(gtk::Align::End);
                let on = n <= q.bars();
                let css = gtk::CssProvider::new();
                css.load_from_string(&format!("box {{ background: {}; border-radius: 2px; }}", if on { colour } else { "rgba(255,255,255,0.25)" }));
                bar.style_context().add_provider(&css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
                self.net.append(&bar);
            }
        }
        self.buffer.set_text(&match i.buffered {
            Some(b) if !i.audio_only || b > 0.0 => format!("{}  \u{b7}  Buffer {}s", q.label(), b.round() as u64),
            _ => q.label().to_string(),
        });
        // Seek bar.
        {
            let mut s = self.seek_state.borrow_mut();
            *s = (i.fraction(), i.buffered_fraction(), i.status.colour().unwrap_or(icons::ACCENT).to_string());
        }
        self.seek.set_visible(!i.live || i.scheduled);
        self.seek.queue_draw();
        // Controls.
        if *self.play_icon.borrow() != i.paused || self.play_slot.first_child().is_none() {
            *self.play_icon.borrow_mut() = i.paused;
            while let Some(c) = self.play_slot.first_child() {
                self.play_slot.remove(&c);
            }
            self.play_slot.append(&icons::picture(if i.paused { Icon::Play } else { Icon::Pause }, 28, "#ff9a1f"));
        }
        for (n, b) in self.buttons.iter().enumerate() {
            if bar.in_controls && bar.focus == n {
                b.add_css_class("lb-playbar-btn-focus");
            } else {
                b.remove_css_class("lb-playbar-btn-focus");
            }
        }
        // Up next.
        match i.next_line() {
            Some(l) => {
                self.next_text.set_text(&l);
                let url = i.next.as_ref().and_then(|n| n.art_url.clone());
                if *self.next_art_url.borrow() != url {
                    *self.next_art_url.borrow_mut() = url.clone();
                    self.next_art.set_paintable(None::<&gtk::gdk::Paintable>);
                    super::load_art(url.as_deref(), &self.next_art);
                }
                self.next_box.set_visible(true);
            }
            None => self.next_box.set_visible(false),
        }
    }

    fn apply_chip_colour(&self, colour: &str) {
        self.chip_css.load_from_string(&format!("label {{ background: {colour}; }}"));
    }
}
