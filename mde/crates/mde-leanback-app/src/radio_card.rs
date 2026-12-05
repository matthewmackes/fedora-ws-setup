//! The full-screen Radio station card: one card per station, flipped with Channel +/−. Big artwork (the track's cover, else
//! the station's mark), the station and what it is, what is playing now, a little about the artist, the tracks that played
//! before, and the neighbouring stations. The data comes from `leanback::radiocard`; this only lays it out.

use gtk4 as gtk;
use gtk::prelude::*;
use leanback::radiocard::{self, History};
use leanback::screen::Shelf;

/// What the card remembers between paints: the on-disk history and the last stream title seen for the station on air.
pub struct RadioState {
    history: History,
    station: String,
    last_raw: String,
    tuned_at: std::time::Instant,
}

impl RadioState {
    pub fn new() -> Self {
        Self { history: History::load(&History::default_path()), station: String::new(), last_raw: String::new(), tuned_at: std::time::Instant::now() }
    }

    /// How long this station has been on air.
    fn waited(&self) -> std::time::Duration {
        self.tuned_at.elapsed()
    }

    /// Feed what is on air (the station and its current stream title). A new track is added to the station's history.
    pub fn observe(&mut self, station: &str, raw: Option<&str>, now_unix: i64) {
        if self.station != station {
            self.station = station.to_string();
            self.last_raw.clear();
            self.tuned_at = std::time::Instant::now();
        }
        let Some(raw) = raw.filter(|r| *r != self.last_raw) else { return };
        self.last_raw = raw.to_string();
        if let Some((artist, title)) = radiocard::parse_stream_title(raw, station) {
            if self.history.record(station, &artist, &title, now_unix) {
                self.history.save();
            }
        }
    }
}

fn label(text: &str, css: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).build();
    if !css.is_empty() {
        l.add_css_class(css);
    }
    l
}

fn big(text: &str, size: &str, weight: &str, color: &str) -> gtk::Label {
    let l = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).ellipsize(gtk::pango::EllipsizeMode::End).lines(2).build();
    l.set_markup(&format!("<span size=\"{size}\" weight=\"{weight}\" foreground=\"{color}\">{}</span>", gtk::glib::markup_escape_text(text)));
    l
}

/// "12:41" for a unix time, in local time.
fn clock(at: i64) -> String {
    gtk::glib::DateTime::from_unix_local(at).ok().and_then(|d| d.format("%H:%M").ok()).map(|s| s.to_string()).unwrap_or_default()
}

fn host_of(url: &str) -> String {
    url.split("://").nth(1).unwrap_or(url).split(['/', ':', '?']).next().unwrap_or("").trim_start_matches("www.").to_string()
}

/// Paint the card for the focused station in `shelf` into `panel`. `raw_title` is the stream's current title tag.
/// `status` is what the sound is doing ("ON AIR", "BUFFERING 42%", "PAUSED") and `listening` how long it has been playing.
pub fn paint(panel: &gtk::Box, shelf: &Shelf, raw_title: Option<&str>, state: &RadioState, status: &str, listening: u64) {
    if shelf.cards.is_empty() {
        let t = label(if shelf.title.is_empty() { "Finding stations" } else { &shelf.title }, "lb-title");
        panel.append(&t);
        return;
    }
    let n = shelf.cards.len();
    let focus = shelf.focus.unwrap_or(0) % n;
    let card = &shelf.cards[focus];
    let station = card.title.as_str();
    let now = raw_title.and_then(|r| radiocard::parse_stream_title(r, station));
    let info = now.as_ref().and_then(|(a, t)| radiocard::info_for(a, t));

    let page = gtk::Box::new(gtk::Orientation::Vertical, 22);
    page.set_hexpand(true);
    page.set_vexpand(true);
    page.set_margin_top(8);
    page.set_margin_bottom(112);

    let body = gtk::Box::new(gtk::Orientation::Horizontal, 56);
    body.set_vexpand(true);

    // Left: the artwork. The station's mark sits under it, and shows alone until a cover is found.
    let art_col = gtk::Box::new(gtk::Orientation::Vertical, 14);
    art_col.set_valign(gtk::Align::Start);
    let plate = gtk::Overlay::new();
    const ART: i32 = 500;
    plate.set_size_request(ART, ART);
    plate.set_overflow(gtk::Overflow::Hidden);
    plate.add_css_class("lb-tuner-plate");
    plate.add_css_class(super::tuner_tint(station));
    plate.add_css_class("lb-tuner-now");
    let mark = gtk::Label::builder().label(super::tuner_mark(station)).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
    mark.add_css_class("lb-tuner-mark");
    plate.set_child(Some(&mark));
    let cover = info.as_ref().and_then(|i| i.art_url.clone());
    // The station's logo: the one the list came with, else what the platform's artwork resolver has found (it keeps looking in
    // the background; the tuned station is moved to the front of its queue).
    mde_media_core::stationart::prioritise(station);
    let logo = card.art_url.clone().filter(|u| !u.is_empty()).or_else(|| mde_media_core::stationart::lookup(station));
    let pic_url = cover.clone().or(logo);
    if pic_url.as_deref().is_some_and(|u| !u.is_empty()) {
        let pic = gtk::Picture::new();
        pic.set_size_request(ART, ART);
        pic.set_hexpand(true);
        pic.set_vexpand(true);
        pic.set_content_fit(if cover.is_some() { gtk::ContentFit::Cover } else { gtk::ContentFit::Contain });
        pic.set_can_shrink(true);
        super::load_art(pic_url.as_deref(), &pic);
        plate.add_overlay(&pic);
    }
    let bug = gtk::Label::builder().label(format!("{:02}", focus + 1)).halign(gtk::Align::Start).valign(gtk::Align::End).build();
    bug.add_css_class("lb-tuner-bug");
    plate.add_overlay(&bug);
    art_col.append(&plate);
    body.append(&art_col);

    // Right: the words.
    let words = gtk::Box::new(gtk::Orientation::Vertical, 10);
    words.set_hexpand(true);
    words.set_valign(gtk::Align::Start);
    words.append(&label(&format!("{status}    CHANNEL {:02} OF {n}", focus + 1), "lb-tuner-kicker-now"));
    words.append(&big(station, "xx-large", "bold", "#ffffff"));
    let mut facts: Vec<String> = Vec::new();
    if !card.subtitle.is_empty() {
        facts.push(card.subtitle.clone());
    }
    if card.play.as_deref().is_some_and(|u| u.starts_with(crate::live_music::SCHEME)) {
        facts.push("Sound only".to_string());
    } else if let Some(url) = card.play.as_deref() {
        let host = host_of(url);
        if !host.is_empty() {
            facts.push(host);
        }
        if let Some(ext) = url.split('?').next().and_then(|u| u.rsplit('.').next()).filter(|e| matches!(e.to_lowercase().as_str(), "mp3" | "aac" | "ogg" | "opus" | "flac" | "m3u8")) {
            facts.push(ext.to_uppercase());
        }
    }
    if !facts.is_empty() {
        words.append(&label(&facts.join("   \u{b7}   "), "lb-dim"));
    }
    // Something that moves, so a station that is playing never looks frozen.
    if listening > 0 {
        words.append(&label(&format!("Listening  {}:{:02}", listening / 60, listening % 60), "lb-mono"));
    }

    let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
    sep.set_margin_top(10);
    sep.set_margin_bottom(6);
    words.append(&sep);

    words.append(&label("NOW PLAYING", "lb-tuner-kicker"));
    match &now {
        Some((artist, title)) => {
            words.append(&big(title, "x-large", "bold", "#ffffff"));
            if !artist.is_empty() {
                words.append(&big(artist, "large", "normal", "#ffb347"));
            }
            if let Some(i) = &info {
                let line: Vec<&str> = [i.album.as_str(), i.year.as_str(), i.genre.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
                if !line.is_empty() {
                    words.append(&label(&line.join("   \u{b7}   "), "lb-dim"));
                }
                if !i.bio.is_empty() {
                    let bio = gtk::Label::builder().label(&i.bio).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(4).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(70).build();
                    bio.add_css_class("lb-dim");
                    bio.add_css_class("lb-serif");
                    bio.set_margin_top(8);
                    words.append(&bio);
                }
            }
        }
        // A Live TV music channel has no song titles: it is simply on air (the guide's programme is often just its own name).
        None if card.play.as_deref().is_some_and(|u| u.starts_with(crate::live_music::SCHEME)) => {
            words.append(&big("Live music", "large", "normal", "#9aa3ad"));
            words.append(&label("Music videos, playing here as sound only.", "lb-dim"));
        }
        None if raw_title.is_some() => words.append(&big("Between songs", "large", "normal", "#9aa3ad")),
        None if state.waited() > std::time::Duration::from_secs(12) => {
            words.append(&big("On air", "large", "normal", "#9aa3ad"));
            words.append(&label("This station does not send song titles.", "lb-dim"));
        }
        None => words.append(&big("Tuning in\u{2026}", "large", "normal", "#9aa3ad")),
    }

    let played = state.history.recent(station, now.as_ref().map(|(a, t)| (a.as_str(), t.as_str())), 6);
    let head = label("RECENTLY PLAYED", "lb-tuner-kicker");
    head.set_margin_top(18);
    words.append(&head);
    if played.is_empty() {
        words.append(&label("Songs are listed here as they play on this station.", "lb-dim"));
    }
    for p in &played {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        let when = label(&clock(p.at), "lb-mono");
        when.set_width_request(64);
        row.append(&when);
        let text = if p.artist.is_empty() { p.title.clone() } else { format!("{}  \u{2014}  {}", p.artist, p.title) };
        let l = gtk::Label::builder().label(&text).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(60).build();
        row.append(&l);
        words.append(&row);
    }
    body.append(&words);
    page.append(&body);

    // Bottom: the neighbours on the dial and the keys.
    let nav = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    nav.set_valign(gtk::Align::End);
    let name_of = |i: usize| format!("{:02}  {}", i + 1, shelf.cards[i].title);
    if n > 1 {
        let prev = label(&format!("\u{25C0}  {}", name_of((focus + n - 1) % n)), "lb-dim");
        prev.set_ellipsize(gtk::pango::EllipsizeMode::End);
        prev.set_max_width_chars(30);
        nav.append(&prev);
        let mid = label("Channel +  next      Channel \u{2212}  last      Back  stations", "lb-dim");
        mid.set_hexpand(true);
        mid.set_halign(gtk::Align::Center);
        nav.append(&mid);
        let next = label(&format!("{}  \u{25B6}", name_of((focus + 1) % n)), "lb-dim");
        next.set_ellipsize(gtk::pango::EllipsizeMode::End);
        next.set_max_width_chars(30);
        nav.append(&next);
    }
    page.append(&nav);
    panel.append(&page);
}
