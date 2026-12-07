//! Paints a [`leanback::screen::Card`] full screen: artwork on the left; kicker, title, subtitle, facts, progress, notes and lists
//! on the right; the neighbours and the keys along the bottom. Any hosted screen can offer a card (podcast episodes, and the
//! movie and show pages after them); this is the one place that lays it out.

use gtk4 as gtk;
use gtk::prelude::*;
use leanback::screen::Card;

fn label(text: &str, css: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).build();
    if !css.is_empty() {
        l.add_css_class(css);
    }
    l
}

fn markup(text: &str, size: &str, weight: &str, color: &str) -> gtk::Label {
    let l = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).ellipsize(gtk::pango::EllipsizeMode::End).lines(3).build();
    l.set_markup(&format!("<span size=\"{size}\" weight=\"{weight}\" foreground=\"{color}\">{}</span>", gtk::glib::markup_escape_text(text)));
    l
}

fn foot(c: &Card) -> gtk::Box {
    let foot = gtk::Box::new(gtk::Orientation::Vertical, 8);
    foot.set_valign(gtk::Align::End);
    if !c.prev.is_empty() || !c.next.is_empty() {
        let nav = gtk::Box::new(gtk::Orientation::Horizontal, 24);
        let prev = label(&if c.prev.is_empty() { String::new() } else { format!("\u{25C0}  {}", c.prev) }, "lb-dim");
        prev.set_hexpand(true);
        let next = label(&if c.next.is_empty() { String::new() } else { format!("{}  \u{25B6}", c.next) }, "lb-dim");
        next.set_halign(gtk::Align::End);
        // The five navigation icons live at the right edge of this line; end the row before them.
        nav.set_margin_end(580);
        nav.append(&prev);
        nav.append(&next);
        foot.append(&nav);
    }
    if !c.keys.is_empty() {
        // "OK  Play": the key in amber and bold, what it does in the dim text, like the nav icons.
        let markup_keys: Vec<String> = c
            .keys
            .iter()
            .map(|k| match k.split_once("  ") {
                Some((key, what)) => format!("<span foreground=\"#ff9a1f\" weight=\"bold\">{}</span>  {}", gtk::glib::markup_escape_text(key), gtk::glib::markup_escape_text(what.trim())),
                None => gtk::glib::markup_escape_text(k).to_string(),
            })
            .collect();
        let keys = label("", "lb-dim");
        keys.set_markup(&markup_keys.join("      "));
        keys.set_wrap(true);
        foot.append(&keys);
    }
    foot
}

const ART: i32 = 460;

pub fn paint(panel: &gtk::Box, c: &Card) {
    if let Some(b) = &c.banner {
        return paint_discover(panel, c, b);
    }
    let page = gtk::Box::new(gtk::Orientation::Vertical, 20);
    page.set_hexpand(true);
    page.set_vexpand(true);
    page.set_margin_top(8);
    page.set_margin_bottom(112);

    let body = gtk::Box::new(gtk::Orientation::Horizontal, 52);
    body.set_vexpand(true);

    // Artwork on a tinted plate that shows the initials until a picture is there.
    let plate = gtk::Overlay::new();
    let (art_w, art_h) = if c.portrait { (ART * 2 / 3 + 40, ART + 100) } else { (ART, ART) };
    plate.set_size_request(art_w, art_h);
    plate.set_valign(gtk::Align::Start);
    plate.set_overflow(gtk::Overflow::Hidden);
    plate.add_css_class("lb-tuner-plate");
    plate.add_css_class(super::tuner_tint(&c.subtitle));
    plate.add_css_class("lb-tuner-now");
    let mark = gtk::Label::builder().label(&c.art_label).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
    mark.add_css_class("lb-tuner-mark");
    plate.set_child(Some(&mark));
    if c.art_url.as_deref().is_some_and(|u| !u.is_empty()) {
        let pic = gtk::Picture::new();
        pic.set_size_request(art_w, art_h);
        pic.set_hexpand(true);
        pic.set_vexpand(true);
        pic.set_content_fit(gtk::ContentFit::Cover);
        pic.set_can_shrink(true);
        super::load_art(c.art_url.as_deref(), &pic);
        plate.add_overlay(&pic);
    }
    body.append(&plate);

    let words = gtk::Box::new(gtk::Orientation::Vertical, 10);
    words.set_hexpand(true);
    words.set_valign(gtk::Align::Start);
    if !c.kicker.is_empty() {
        words.append(&label(&c.kicker, "lb-tuner-kicker-now"));
    }
    words.append(&markup(&c.title, "x-large", "bold", "#ffffff"));
    if !c.subtitle.is_empty() {
        words.append(&markup(&c.subtitle, "large", "normal", "#ffb347"));
    }
    if !c.facts.is_empty() {
        words.append(&label(&c.facts.join("   \u{b7}   "), "lb-dim"));
    }

    // Progress, with what is happening and the badges beside it.
    if let Some(icon) = crate::icons::for_status(c.mark) {
        let colour = c.mark.colour().unwrap_or(crate::icons::ACCENT);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.set_margin_top(6);
        row.append(&crate::icons::picture(icon, 28, colour));
        let l = gtk::Label::builder().xalign(0.0).build();
        l.set_markup(&format!("<span foreground=\"{colour}\" weight=\"bold\">{}</span>", gtk::glib::markup_escape_text(&c.mark.label())));
        row.append(&l);
        words.append(&row);
    }
    if c.progress.is_some() || !c.status.is_empty() || !c.badges.is_empty() {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 6);
        row.set_margin_top(10);
        if let Some((fraction, text)) = &c.progress {
            let bar = gtk::ProgressBar::new();
            bar.set_fraction(*fraction);
            bar.set_hexpand(true);
            row.append(&bar);
            row.append(&label(text, "lb-mono"));
        }
        let line: Vec<String> = std::iter::once(c.status.clone()).filter(|s| !s.is_empty()).chain(c.badges.iter().cloned()).collect();
        if !line.is_empty() {
            let l = label(&line.join("   \u{b7}   "), "lb-heading");
            row.append(&l);
        }
        words.append(&row);
    }

    if !c.body.is_empty() {
        let notes = gtk::Label::builder().label(&c.body).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(80).build();
        notes.add_css_class("lb-dim");
        notes.add_css_class("lb-serif");
        notes.set_margin_top(6);
        words.append(&notes);
    }
    for section in &c.sections {
        let head = label(&section.title, "lb-tuner-kicker");
        head.set_margin_top(14);
        words.append(&head);
        for (text, current) in &section.rows {
            let l = gtk::Label::builder().label(text).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(80).build();
            if *current {
                l.add_css_class("lb-heading");
            } else {
                l.add_css_class("lb-dim");
            }
            words.append(&l);
        }
    }
    body.append(&words);
    page.append(&body);

    let foot = foot(c);
    page.append(&foot);
    panel.append(&page);
}

// ---------------------------------------------------------------------------------------------------- Discover page ---

const TILE_W: i32 = 190;
const TILE_GAP: i32 = 18;
const SPEED: f64 = 40.0; // pixels a second
static POS: std::sync::Mutex<(f64, bool)> = std::sync::Mutex::new((0.0, false));

/// The banner's loop: every tile twice, so the row can run on for ever. `value` is where the row is; `pos` and `paused` outlive the widget
/// (the page is redrawn about twice a second), so the drift never restarts.
fn marquee(b: &leanback::screen::Banner) -> gtk::ScrolledWindow {
    let n = b.tiles.len();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, TILE_GAP);
    for copy in 0..2 {
        for (i, t) in b.tiles.iter().enumerate() {
            let tile = gtk::Box::new(gtk::Orientation::Vertical, 4);
            tile.set_size_request(TILE_W, -1);
            let plate = gtk::Overlay::new();
            plate.set_size_request(TILE_W, TILE_W * 3 / 2);
            plate.set_overflow(gtk::Overflow::Hidden);
            plate.add_css_class("lb-tuner-plate");
            if b.focus == Some(i) && copy == 0 {
                plate.add_css_class("lb-hero-focus");
            }
            let mark = gtk::Label::builder().label(super::tuner_mark(&t.title)).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
            mark.add_css_class("lb-tuner-mark");
            plate.set_child(Some(&mark));
            if t.art_url.as_deref().is_some_and(|u| !u.is_empty()) {
                let pic = gtk::Picture::new();
                pic.set_size_request(TILE_W, TILE_W * 3 / 2);
                pic.set_content_fit(gtk::ContentFit::Cover);
                pic.set_can_shrink(true);
                super::load_art(t.art_url.as_deref(), &pic);
                plate.add_overlay(&pic);
            }
            if !t.badge.is_empty() {
                let l = gtk::Label::new(Some(&t.badge));
                l.add_css_class("lb-count-badge");
                l.set_halign(gtk::Align::End);
                l.set_valign(gtk::Align::Start);
                l.set_margin_end(8);
                l.set_margin_top(8);
                plate.add_overlay(&l);
            }
            tile.append(&plate);
            let chars = (TILE_W / 11) as i32;
            let name = gtk::Label::builder().label(&t.title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(chars).width_chars(chars).build();
            tile.append(&name);
            let sub = gtk::Label::builder().label(&t.subtitle).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(chars).width_chars(chars).build();
            sub.add_css_class("lb-dim");
            tile.append(&sub);
            row.append(&tile);
        }
    }
    let sw = gtk::ScrolledWindow::new();
    sw.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
    sw.set_child(Some(&row));
    sw.set_can_focus(false);
    let loop_w = (n as i32 * (TILE_W + TILE_GAP)) as f64;
    let focus = b.focus;
    if let Ok(mut g) = POS.lock() {
        g.1 = focus.is_some();
    }
    let last = std::cell::Cell::new(0i64);
    sw.add_tick_callback(move |w, clock| {
        let now = clock.frame_time();
        let dt = if last.get() == 0 { 0.0 } else { (now - last.get()) as f64 / 1e6 };
        last.set(now);
        let adj = w.hadjustment();
        if loop_w <= 0.0 {
            return gtk::glib::ControlFlow::Continue;
        }
        let value = match focus {
            // A focused tile holds still, in the middle of the screen.
            Some(i) => {
                let target = i as f64 * (TILE_W + TILE_GAP) as f64 - (adj.page_size() - TILE_W as f64) / 2.0;
                if let Ok(mut g) = POS.lock() {
                    g.0 = target.rem_euclid(loop_w);
                }
                target.rem_euclid(loop_w)
            }
            None => {
                let Ok(mut g) = POS.lock() else { return gtk::glib::ControlFlow::Continue };
                g.0 = (g.0 + dt * SPEED).rem_euclid(loop_w);
                g.0
            }
        };
        adj.set_value(value);
        gtk::glib::ControlFlow::Continue
    });
    // Start where the last copy of this widget stopped.
    let start = POS.lock().map(|g| g.0).unwrap_or(0.0);
    let adj = sw.hadjustment();
    gtk::glib::idle_add_local_once(move || adj.set_value(start));
    sw
}

/// The Discover page: the title, the drifting banner (about 40 % of the screen), the film under the cursor, and the keys.
fn paint_discover(panel: &gtk::Box, c: &Card, b: &leanback::screen::Banner) {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 14);
    page.set_hexpand(true);
    page.set_vexpand(true);
    page.set_margin_top(8);
    page.set_margin_bottom(112);
    if !c.kicker.is_empty() {
        page.append(&label(&c.kicker, "lb-tuner-kicker-now"));
    }
    page.append(&markup(&c.title, "xx-large", "bold", "#ffffff"));
    if !b.tiles.is_empty() {
        let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame.add_css_class("lb-hero");
        frame.set_margin_end(24);
        frame.append(&marquee(b));
        page.append(&frame);
    }
    if !c.subtitle.is_empty() {
        page.append(&markup(&c.subtitle, "large", "normal", "#ffb347"));
    }
    if !c.status.is_empty() {
        page.append(&label(&c.status, "lb-heading"));
    }
    if !c.body.is_empty() {
        let notes = gtk::Label::builder().label(&c.body).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(110).build();
        notes.add_css_class("lb-dim");
        notes.add_css_class("lb-serif");
        page.append(&notes);
    }
    let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    spacer.set_vexpand(true);
    page.append(&spacer);
    page.append(&foot(c));
    panel.append(&page);
}
