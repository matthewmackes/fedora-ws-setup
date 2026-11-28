//! Reusable widgets: artwork loading, poster cards, shelves, states.

use super::{bg, App};
use adw::prelude::*;
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;
use mde_media_core::imaging::ImageCache;
use nv::model::{Item, ItemKind};
use std::rc::Rc;

fn art_cache() -> ImageCache {
    ImageCache::new("neighbourhood-video", "NeighbourhoodVideo/2026")
}

/// Fill `picture` with the image at `url`, fetched and cached off the UI thread.
/// A failure leaves the placeholder background in place.
pub fn load_art(url: Option<String>, picture: &gtk::Picture) {
    let Some(url) = url else { return };
    if let Some(p) = art_cache().cached(&url) {
        picture.set_filename(Some(p));
        return;
    }
    let weak = picture.downgrade();
    bg(move || art_cache().fetch(&url).ok(), move |path| {
        if let (Some(pic), Some(path)) = (weak.upgrade(), path) {
            pic.set_filename(Some(path));
        }
    });
}

pub fn art_picture(width: i32, height: i32) -> gtk::Picture {
    let p = gtk::Picture::new();
    p.set_content_fit(gtk::ContentFit::Cover);
    p.set_can_shrink(true);
    p.set_size_request(width, height);
    p.add_css_class("nv-art");
    p
}

pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_halign(gtk::Align::Start);
    l.set_xalign(0.0);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

pub fn chip(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("nv-chip");
    l
}

/// "2013 · PG-13 · 1h 52m" style line.
/// What a screen reader says for a card: "Sintel, 2010, movie, 52% watched".
pub fn accessible_description(it: &Item) -> String {
    let kind = match it.kind {
        ItemKind::Movie => "movie",
        ItemKind::Series => "series",
        ItemKind::Episode => "episode",
        ItemKind::MusicVideo => "music video",
        ItemKind::Channel => "live channel",
        ItemKind::Program => "programme",
        ItemKind::YouTube => "YouTube video",
        ItemKind::Collection => "collection",
        _ => "video",
    };
    let mut parts = vec![it.display_title()];
    if let Some(y) = it.year {
        parts.push(y.to_string());
    }
    parts.push(kind.to_string());
    if it.live {
        parts.push("live now".into());
    }
    if it.played {
        parts.push("watched".into());
    } else if let Some(p) = it.progress() {
        parts.push(format!("{}% watched", (p * 100.0).round() as u32));
    }
    if it.favourite {
        parts.push("in My List".into());
    }
    parts.join(", ")
}

pub fn meta_line(it: &Item) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(y) = it.year {
        parts.push(y.to_string());
    }
    if let Some(r) = &it.rating {
        parts.push(r.clone());
    }
    if let Some(rt) = it.runtime_secs {
        let (h, m) = (rt / 3600, (rt % 3600) / 60);
        parts.push(if h > 0 { format!("{h}h {m:02}m") } else { format!("{m}m") });
    }
    if let Some(c) = it.community_rating {
        parts.push(format!("★ {c:.1}"));
    }
    parts.join("  ·  ")
}

/// Poster (2:3) or thumbnail (16:9) card. Clicking opens the title.
pub fn card(app: &Rc<App>, it: &Item) -> gtk::Button {
    let landscape = it.kind.is_landscape();
    let (w, h) = if landscape { (256, 144) } else { (160, 240) };
    let art = art_picture(w, h);
    if it.kind == ItemKind::YouTube {
        if let Some(id) = nv::youtube::video_id(&it.id) {
            load_art(Some(nv::youtube::thumbnail_url(id)), &art);
        }
    } else if let Some(a) = app.backend() {
        // Episodes of a series without their own still fall back to the series art server-side.
        load_art(a.be.image_url_for(it, "Primary", if landscape { 288 } else { 360 }), &art);
    }
    // A Picture's natural width is the image's pixel width, which would size every cell of a grid by
    // the widest image. A fixed spacer sets the card size; the picture sits on top of it.
    let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    spacer.set_size_request(w, h);
    spacer.add_css_class("nv-art");
    art.set_size_request(1, 1);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&spacer));
    overlay.add_overlay(&art);
    if it.played && it.kind == ItemKind::YouTube {
        let badge = chip("✓ Watched");
        badge.set_halign(gtk::Align::End);
        badge.set_valign(gtk::Align::Start);
        badge.set_margin_end(6);
        badge.set_margin_top(6);
        overlay.add_overlay(&badge);
    }
    if it.live {
        let badge = chip("● LIVE");
        badge.add_css_class("nv-live-badge");
        badge.set_halign(gtk::Align::Start);
        badge.set_valign(gtk::Align::Start);
        badge.set_margin_start(6);
        badge.set_margin_top(6);
        overlay.add_overlay(&badge);
    }
    if let Some(p) = it.progress() {
        let bar = gtk::ProgressBar::new();
        bar.set_fraction(p as f64);
        bar.add_css_class("nv-progress");
        bar.set_valign(gtk::Align::End);
        overlay.add_overlay(&bar);
    }
    let title = label(&it.display_title(), &["nv-card-title"]);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_max_width_chars(if landscape { 30 } else { 18 });
    title.set_margin_top(6);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&overlay);
    col.append(&title);
    let btn = gtk::Button::new();
    btn.set_child(Some(&col));
    btn.add_css_class("flat");
    btn.add_css_class("nv-card");
    btn.set_tooltip_text(Some(&it.display_title()));
    btn.update_property(&[gtk::accessible::Property::Label(&accessible_description(it))]);
    let (app2, it2) = (app.clone(), it.clone());
    btn.connect_clicked(move |_| {
        // YouTube has no detail page: it plays straight away.
        if it2.kind == ItemKind::YouTube {
            super::player_page::start_youtube(&app2, &it2);
        } else {
            super::detail::push_detail(&app2, &it2);
        }
    });
    btn
}

/// A titled horizontal shelf of cards.
pub fn shelf(app: &Rc<App>, title: &str, items: &[Item]) -> Option<gtk::Box> {
    if items.is_empty() {
        return None;
    }
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.set_margin_start(48);
    row.set_margin_end(48);
    for it in items {
        row.append(&card(app, it));
    }
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
    scroller.set_child(Some(&row));
    scroller.set_propagate_natural_height(true);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
    col.append(&label(title, &["nv-shelf-title"]));
    col.append(&scroller);
    Some(col)
}

/// Loading / empty / error states (W727).
pub fn state_view(icon: &str, title: &str, body: &str, action: Option<(&str, Box<dyn Fn() + 'static>)>) -> adw::StatusPage {
    let page = adw::StatusPage::new();
    page.set_icon_name(Some(icon));
    page.set_title(title);
    page.set_description(Some(body));
    if let Some((text, f)) = action {
        let b = gtk::Button::with_label(text);
        b.add_css_class("suggested-action");
        b.add_css_class("pill");
        b.set_halign(gtk::Align::Center);
        b.connect_clicked(move |_| f());
        page.set_child(Some(&b));
    }
    page
}

pub fn spinner_page(text: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 12);
    b.set_valign(gtk::Align::Center);
    b.set_halign(gtk::Align::Center);
    let s = gtk::Spinner::new();
    s.set_spinning(true);
    s.set_size_request(40, 40);
    b.append(&s);
    b.append(&label(text, &["nv-dim"]));
    b
}

#[allow(dead_code)]
pub fn idle(f: impl FnOnce() + 'static) {
    glib::idle_add_local_once(f);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_are_described_for_screen_readers() {
        let mut it = Item { title: "Sintel".into(), kind: ItemKind::Movie, year: Some(2010), runtime_secs: Some(200), resume_secs: 104, ..Default::default() };
        assert_eq!(accessible_description(&it), "Sintel, 2010, movie, 52% watched");
        it.played = true;
        it.favourite = true;
        assert_eq!(accessible_description(&it), "Sintel, 2010, movie, watched, in My List");
        let ch = Item { title: "Movies 24/7".into(), kind: ItemKind::Channel, live: true, ..Default::default() };
        assert_eq!(accessible_description(&ch), "Movies 24/7, live channel, live now");
        let ep = Item { title: "Pilot".into(), kind: ItemKind::Episode, series_name: Some("Show".into()), season_number: Some(1), episode_number: Some(2), ..Default::default() };
        assert_eq!(accessible_description(&ep), "Show — S1E2 · Pilot, episode");
    }
}
