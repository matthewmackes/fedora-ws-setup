//! Paints a [`leanback::series::SeriesPage`] (EPIC-SERIES): the hero (full-bleed backdrop, show title, meta, overview, buttons) or, once
//! Down is pressed, the shrunk title strip over one vertical episode list under season tabs. Missing episodes are dimmed (greyed, not
//! removed); upcoming ones are dimmed with an amber chip. Panel look per `leanback-ui-look`: dark rounded panels, amber accents.

use gtk4 as gtk;
use gtk::prelude::*;
use leanback::series::{EpRow, EpState, Mode, SeriesPage};

fn label(text: &str, css: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).build();
    for c in css.split_whitespace() {
        l.add_css_class(c);
    }
    l
}

fn wrapped(text: &str, lines: i32, width: i32, css: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).ellipsize(gtk::pango::EllipsizeMode::End).lines(lines).max_width_chars(width).build();
    for c in css.split_whitespace() {
        l.add_css_class(c);
    }
    l
}

fn backdrop(url: Option<&str>) -> gtk::Picture {
    let pic = gtk::Picture::new();
    pic.set_hexpand(true);
    pic.set_vexpand(true);
    pic.set_content_fit(gtk::ContentFit::Cover);
    pic.set_can_shrink(true);
    super::load_art(url, &pic);
    pic
}

/// The hero's backdrop, a little larger than the screen and drifting slowly (Ken Burns, Q19): about 0.6 px a second at 15 frames a second, then
/// it holds still. It stops by itself when the page is repainted.
fn drifting_backdrop(url: Option<&str>) -> gtk::Widget {
    let pic = gtk::Picture::new();
    pic.set_content_fit(gtk::ContentFit::Cover);
    pic.set_can_shrink(false);
    pic.set_size_request(2100, 1180);
    pic.set_halign(gtk::Align::Start);
    pic.set_valign(gtk::Align::Start);
    super::load_art(url, &pic);
    let sw = gtk::ScrolledWindow::new();
    sw.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
    sw.set_hexpand(true);
    sw.set_vexpand(true);
    sw.set_can_target(false);
    sw.set_child(Some(&pic));
    let weak = sw.downgrade();
    let start = std::time::Instant::now();
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(66), move || {
        let Some(sw) = weak.upgrade() else { return gtk::glib::ControlFlow::Break };
        if sw.root().is_none() {
            return gtk::glib::ControlFlow::Break;
        }
        let t = start.elapsed().as_secs_f64();
        if t > 150.0 {
            return gtk::glib::ControlFlow::Break;
        }
        sw.hadjustment().set_value(t * 0.6);
        sw.vadjustment().set_value(t * 0.3);
        gtk::glib::ControlFlow::Continue
    });
    sw.upcast()
}

fn keys_line(keys: &[String]) -> gtk::Label {
    let markup: Vec<String> = keys
        .iter()
        .map(|k| match k.split_once("  ") {
            Some((key, what)) => format!("<span foreground=\"#ff9a1f\" weight=\"bold\">{}</span>  {}", gtk::glib::markup_escape_text(key), gtk::glib::markup_escape_text(what.trim())),
            None => gtk::glib::markup_escape_text(k).to_string(),
        })
        .collect();
    let l = label("", "lb-dim");
    l.set_markup(&markup.join("      "));
    l.set_wrap(true);
    l
}

fn buttons(p: &SeriesPage) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    for b in &p.buttons {
        row.append(&label(&b.label, if b.focused { "lb-series-btn lb-series-btn-focus" } else { "lb-series-btn" }));
    }
    row
}

fn hero(p: &SeriesPage) -> gtk::Widget {
    let root = gtk::Overlay::new();
    root.set_hexpand(true);
    root.set_vexpand(true);
    root.add_css_class("lb-series-base");
    root.set_child(Some(&drifting_backdrop(p.info.backdrop.as_deref())));
    let scrim = gtk::Box::new(gtk::Orientation::Vertical, 0);
    scrim.add_css_class("lb-series-scrim");
    root.add_overlay(&scrim);

    let col = gtk::Box::new(gtk::Orientation::Vertical, 14);
    col.set_halign(gtk::Align::Start);
    col.set_valign(gtk::Align::End);
    col.set_margin_start(72);
    col.set_margin_bottom(120);
    col.set_size_request(900, -1);
    match p.info.logo.as_deref() {
        Some(logo) => {
            let pic = gtk::Picture::new();
            // The server sends it 220 px tall; draw it at that size, never stretched to fill the column.
            pic.set_can_shrink(true);
            pic.set_hexpand(false);
            pic.set_vexpand(false);
            pic.set_halign(gtk::Align::Start);
            pic.set_valign(gtk::Align::Start);
            pic.set_content_fit(gtk::ContentFit::ScaleDown);
            pic.set_size_request(-1, LOGO_H);
            load_logo(logo, &pic);
            col.append(&pic);
        }
        None => col.append(&wrapped(&p.info.title, 2, 28, "lb-series-title")),
    }
    if !p.info.meta.is_empty() {
        col.append(&label(&p.info.meta, "lb-series-meta"));
    }
    if !p.info.credits.is_empty() {
        col.append(&wrapped(&p.info.credits, 1, 90, "lb-dim"));
    }
    if !p.info.overview.is_empty() {
        let o = wrapped(&p.info.overview, 4, 70, "lb-dim lb-serif");
        o.set_margin_top(4);
        col.append(&o);
    }
    if !p.progress.is_empty() {
        col.append(&label(&p.progress, "lb-series-row-title"));
    }
    let b = buttons(p);
    b.set_margin_top(10);
    col.append(&b);
    if !p.status.is_empty() {
        col.append(&label(&p.status, "lb-series-meta"));
    }
    root.add_overlay(&col);

    let keys = keys_line(&p.keys);
    keys.set_halign(gtk::Align::Start);
    keys.set_valign(gtk::Align::End);
    keys.set_margin_start(72);
    keys.set_margin_bottom(40);
    root.add_overlay(&keys);
    root.upcast()
}

fn row_widget(r: &EpRow, focused: bool, logo: Option<&str>, show: &str) -> gtk::Widget {
    let card = gtk::Box::new(gtk::Orientation::Horizontal, 18);
    card.add_css_class("lb-series-row");
    // A row is one fixed height wherever it sits, so a season with a single episode does not blow its thumbnail up.
    card.set_height_request(162);
    card.set_vexpand(false);
    card.set_valign(gtk::Align::Start);
    if focused {
        card.add_css_class("lb-series-row-focus");
    }
    let thumb = gtk::Overlay::new();
    thumb.set_size_request(152, 86);
    thumb.set_overflow(gtk::Overflow::Hidden);
    thumb.add_css_class("lb-series-thumb");
    // The show's own logo, never a frame from the episode. No logo: the show's name on the plate.
    match logo {
        Some(url) => {
            let pic = gtk::Picture::new();
            pic.set_size_request(152, 86);
            pic.set_content_fit(gtk::ContentFit::Contain);
            pic.set_can_shrink(true);
            pic.set_margin_top(6);
            pic.set_margin_bottom(6);
            pic.set_margin_start(8);
            pic.set_margin_end(8);
            super::load_art(Some(url), &pic);
            thumb.set_child(Some(&pic));
        }
        None => {
            let name = wrapped(show, 2, 14, "lb-series-meta");
            name.set_halign(gtk::Align::Center);
            name.set_valign(gtk::Align::Center);
            thumb.set_child(Some(&name));
        }
    }
    card.append(&thumb);

    let words = gtk::Box::new(gtk::Orientation::Vertical, 4);
    words.set_hexpand(true);
    words.set_valign(gtk::Align::Center);
    let title = if r.title.is_empty() { format!("Episode {}", r.number) } else { r.title.clone() };
    words.append(&wrapped(&format!("{}   {title}", r.code()), 1, 60, "lb-series-row-title"));
    if !r.overview.is_empty() {
        words.append(&wrapped(&r.overview, 1, 90, "lb-dim"));
    }
    card.append(&words);

    let right = gtk::Box::new(gtk::Orientation::Vertical, 6);
    right.set_valign(gtk::Align::Center);
    right.set_halign(gtk::Align::End);
    let mut facts = Vec::new();
    if r.runtime_min > 0 {
        facts.push(format!("{} min", r.runtime_min));
    }
    if !r.air_date.is_empty() {
        facts.push(r.air_date.clone());
    }
    if !facts.is_empty() {
        let f = label(&facts.join("   \u{b7}   "), "lb-dim");
        f.set_halign(gtk::Align::End);
        right.append(&f);
    }
    match &r.state {
        EpState::Present { played: true, .. } => right.append(&label("\u{2713} Watched", "lb-series-meta")),
        EpState::Present { resume_secs, .. } if *resume_secs > 0 && r.runtime_min > 0 => {
            // Drawn by hand: the theme paints GTK's own progress bar blue.
            let frac = (*resume_secs as f64 / (r.runtime_min as f64 * 60.0)).clamp(0.0, 1.0);
            let trough = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            trough.set_size_request(160, 8);
            trough.set_halign(gtk::Align::End);
            trough.add_css_class("lb-series-trough");
            let fill = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            fill.set_size_request((160.0 * frac) as i32, 8);
            fill.add_css_class("lb-series-fill");
            trough.append(&fill);
            right.append(&trough);
            right.append(&label(&format!("{} min left", (r.runtime_min as u64).saturating_sub(resume_secs / 60)), "lb-dim"));
        }
        EpState::Present { .. } => {}
        EpState::Missing(chip) => right.append(&label(chip, "lb-series-chip")),
        EpState::Upcoming(chip) => right.append(&label(chip, "lb-series-chip lb-series-chip-up")),
    }
    card.append(&right);
    // Greyed, not removed: an episode the server lacks stays in the list, dimmed.
    if !r.present() {
        card.set_opacity(0.42);
    }
    card.upcast()
}

fn list(p: &SeriesPage) -> gtk::Widget {
    let root = gtk::Overlay::new();
    root.set_hexpand(true);
    root.set_vexpand(true);
    root.add_css_class("lb-series-base");
    root.set_child(Some(&backdrop(p.info.backdrop.as_deref())));
    let scrim = gtk::Box::new(gtk::Orientation::Vertical, 0);
    scrim.add_css_class("lb-series-scrim-list");
    root.add_overlay(&scrim);

    let page = gtk::Box::new(gtk::Orientation::Vertical, 14);
    page.set_margin_start(72);
    page.set_margin_end(72);
    page.set_margin_top(32);
    page.set_margin_bottom(120);

    // The hero shrunk to a strip.
    let strip = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    strip.append(&label(&p.info.title, "lb-series-meta"));
    strip.append(&label(&p.info.meta, "lb-dim"));
    page.append(&strip);

    let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    if p.tabs_before > 0 {
        tabs.append(&label("\u{2039}", "lb-series-tab"));
    }
    for t in &p.tabs {
        tabs.append(&label(&t.label, if t.selected { "lb-series-tab lb-series-tab-on" } else { "lb-series-tab" }));
    }
    if p.tabs_after > 0 {
        tabs.append(&label("\u{203a}", "lb-series-tab"));
    }
    page.append(&tabs);

    if p.more_above {
        page.append(&label("\u{25B2}  earlier episodes", "lb-dim"));
    }
    let rows = gtk::Box::new(gtk::Orientation::Vertical, 10);
    rows.set_vexpand(true);
    for r in &p.rows {
        rows.append(&row_widget(&r.row, r.focused, p.info.logo.as_deref(), &p.info.title));
    }
    page.append(&rows);
    if p.more_below {
        page.append(&label("\u{25BC}  more episodes", "lb-dim"));
    }
    if !p.status.is_empty() {
        page.append(&label(&p.status, "lb-series-meta"));
    }
    root.add_overlay(&page);

    let keys = keys_line(&p.keys);
    keys.set_halign(gtk::Align::Start);
    keys.set_valign(gtk::Align::End);
    keys.set_margin_start(72);
    keys.set_margin_bottom(40);
    root.add_overlay(&keys);
    root.upcast()
}

/// How tall the title logo is drawn.
const LOGO_H: i32 = 150;

/// Show a title logo at LOGO_H tall, as wide as its own proportions make it (at most the column), never at its natural size.
fn load_logo(url: &str, pic: &gtk::Picture) {
    fn fit(pic: &gtk::Picture, path: &std::path::Path) {
        // Scaled here, so the picture's natural size is the drawn size (a size request only sets a minimum).
        match gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(path, 860, LOGO_H, true) {
            Ok(pb) => {
                pic.set_paintable(Some(&gtk::gdk::Texture::for_pixbuf(&pb)));
                pic.set_size_request(pb.width(), pb.height());
            }
            Err(_) => pic.set_filename(Some(path)),
        }
    }
    let cache = mde_media_core::imaging::ImageCache::shared("mde-leanback", "MDELeanback/2026");
    if let Some(path) = cache.cached(url) {
        fit(pic, std::path::Path::new(&path));
        return;
    }
    let url = url.to_string();
    let weak = pic.downgrade();
    nv::ui::bg(
        move || mde_media_core::imaging::ImageCache::shared("mde-leanback", "MDELeanback/2026").fetch(&url).ok(),
        move |path| {
            if let (Some(pic), Some(path)) = (weak.upgrade(), path) {
                fit(&pic, std::path::Path::new(&path));
            }
        },
    );
}

pub fn paint(panel: &gtk::Box, p: &SeriesPage) {
    let w = if p.mode == Mode::Hero { hero(p) } else { list(p) };
    panel.append(&w);
}

#[cfg(test)]
mod tests {
    use super::*;
    use leanback::action::Action;
    use leanback::series::{EpRow, EpState, SeriesInfo, SeriesModel};

    fn row(season: u32, number: u32, title: &str, state: EpState) -> EpRow {
        EpRow { season, number, title: title.into(), overview: "A short synopsis of what happens in this episode, kept to one line.".into(), runtime_min: 44, air_date: format!("2021-0{}-1{}", season, number % 9), thumb: None, state, item_id: None, sonarr_id: Some(number as u64) }
    }

    /// Paints a hero and a list into PNGs so the layout can be looked at: `SERIES_SHOTS=/some/dir cargo test -p mde-leanback-app --bin mde-leanback render_fixture -- --ignored`.
    #[test]
    #[ignore = "needs a display; writes PNGs to $SERIES_SHOTS"]
    fn render_fixture_pages() {
        let Some(dir) = std::env::var_os("SERIES_SHOTS") else { return };
        gtk::init().expect("a display");
        let display = gtk::gdk::Display::default().unwrap();
        let metrics = leanback::view::metrics_for_display(&display);
        leanback::view::install_theme(&display, &metrics);
        let mut m = SeriesModel::new(SeriesInfo {
            title: "The Example Show".into(),
            overview: "A chemistry teacher turns to a life of crime, and the people around him pay for it. Five seasons of slow-burn consequences in a desert town.".into(),
            meta: "2008\u{2013}2013  \u{b7}  Ended  \u{b7}  5 seasons  \u{b7}  TV-MA  \u{b7}  Drama, Crime".into(),
            credits: "AMC  \u{b7}  Bryan Cranston, Aaron Paul, Anna Gunn".into(),
            ..Default::default()
        });
        m.set_rows(vec![
            row(1, 1, "Pilot", EpState::Present { played: true, resume_secs: 0 }),
            row(1, 2, "Cat's in the Bag", EpState::Present { played: false, resume_secs: 1200 }),
            row(1, 3, "...And the Bag's in the River", EpState::Present { played: false, resume_secs: 0 }),
            row(1, 4, "Cancer Man", EpState::Missing("Downloading 42%".into())),
            row(1, 5, "Gray Matter", EpState::Missing("Wanted".into())),
            row(1, 6, "Crazy Handful of Nothin'", EpState::Missing("Not in library".into())),
            row(1, 7, "A No-Rough-Stuff-Type Deal", EpState::Upcoming("Airs 2027-03-01".into())),
            row(2, 1, "Seven Thirty-Seven", EpState::Missing("Not in library".into())),
        ]);
        let win = gtk::Window::builder().default_width(1920).default_height(1080).build();
        win.present();
        for (name, mode_down) in [("hero", false), ("list", true)] {
            if mode_down {
                m.handle(Action::Down);
            }
            let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
            paint(&panel, &m.page());
            win.set_child(Some(&panel));
            let ctx = gtk::glib::MainContext::default();
            let until = std::time::Instant::now() + std::time::Duration::from_millis(700);
            while std::time::Instant::now() < until {
                ctx.iteration(false);
            }
            let paintable = gtk::WidgetPaintable::new(Some(&panel));
            let snap = gtk::Snapshot::new();
            paintable.snapshot(&snap, 1920.0, 1080.0);
            let node = snap.to_node().expect("something drawn");
            let texture = gtk::prelude::NativeExt::renderer(&win).expect("a renderer").render_texture(&node, None);
            let path = std::path::Path::new(&dir).join(format!("series-{name}.png"));
            texture.save_to_png(&path).expect("write png");
            println!("wrote {}", path.display());
        }
    }
}
