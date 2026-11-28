//! Title detail, series/episodes, search, and the single "play this" entry point.

use super::{bg, widgets, App};
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use nv::backend::VideoBackend;
use nv::model::*;
use nv::session::{format_clock, resume_decision, Resume};
use std::rc::Rc;

fn page_shell(title: &str, content: &impl IsA<gtk::Widget>) -> adw::NavigationPage {
    let header = adw::HeaderBar::new();
    header.set_show_title(false);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_top_bar_style(adw::ToolbarStyle::Flat);
    tv.set_content(Some(content));
    adw::NavigationPage::new(&tv, title)
}

/// Play `it`. Series resolve to their next episode. Offers "Resume / Start over" when relevant.
pub fn play_item(app: &Rc<App>, it: &Item, start: Option<u64>) {
    if it.kind == ItemKind::YouTube {
        super::player_page::start_youtube(app, it);
        return;
    }
    if it.kind == ItemKind::Series || it.kind == ItemKind::Season {
        let (app2, series_id) = (app.clone(), if it.kind == ItemKind::Series { it.id.clone() } else { it.series_id.clone().unwrap_or_default() });
        let Some(a) = app.backend() else { return };
        let be = a.be.clone();
        bg(move || {
            let eps = be.episodes(&series_id, None).unwrap_or_default();
            eps.iter().find(|e| !e.played).or_else(|| eps.first()).cloned()
        }, move |ep| match ep {
            Some(ep) => play_item(&app2, &ep, None),
            None => app2.toast("No episodes to play"),
        });
        return;
    }
    if start.is_none() {
        if let Resume::Prompt(pos) = resume_decision(it) {
            let d = adw::AlertDialog::new(Some(&it.display_title()), Some(&format!("You stopped at {}.", format_clock(pos))));
            d.add_responses(&[("restart", "Start over"), ("resume", &format!("Resume from {}", format_clock(pos)))]);
            d.set_response_appearance("resume", adw::ResponseAppearance::Suggested);
            d.set_default_response(Some("resume"));
            d.set_close_response("resume");
            let (app2, it2) = (app.clone(), it.clone());
            d.connect_response(None, move |_, id| {
                let s = if id == "restart" { 0 } else { pos };
                super::player_page::start(&app2, &it2, s);
            });
            d.present(Some(&app.window));
            return;
        }
    }
    super::player_page::start(app, it, start.unwrap_or(0));
}

pub fn push_detail(app: &Rc<App>, it: &Item) {
    let Some(a) = app.backend() else { return };
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&col));
    col.append(&widgets::spinner_page("Loading…"));
    let page = page_shell(&it.title, &scroller);
    app.nav.push(&page);

    // The list item is partial: fetch the full one (people, studios, media streams).
    let (app2, col2, id, be) = (app.clone(), col.clone(), it.id.clone(), a.be.clone());
    let fallback = it.clone();
    bg(move || be.item(&id).map_err(|e| format!("{e:#}")), move |res| {
        while let Some(c) = col2.first_child() {
            col2.remove(&c);
        }
        let full = res.unwrap_or(fallback);
        build_detail(&app2, &col2, &full);
    });
}

fn build_detail(app: &Rc<App>, col: &gtk::Box, it: &Item) {
    let a = app.backend().unwrap();
    // Backdrop header
    let top = gtk::Overlay::new();
    let back = widgets::art_picture(-1, 380);
    back.set_hexpand(true);
    widgets::load_art(a.be.image_url_for(it, "Backdrop", 720).or_else(|| a.be.image_url_for(it, "Primary", 720)), &back);
    top.set_child(Some(&back));
    let scrim = gtk::Box::new(gtk::Orientation::Vertical, 0);
    scrim.add_css_class("nv-hero-scrim");
    top.add_overlay(&scrim);

    let info = gtk::Box::new(gtk::Orientation::Vertical, 10);
    info.set_valign(gtk::Align::End);
    info.set_margin_start(48);
    info.set_margin_end(48);
    info.set_margin_bottom(24);
    let t = widgets::label(&it.title, &["nv-title-1"]);
    t.set_wrap(true);
    info.append(&t);
    if let (ItemKind::Episode, Some(show)) = (it.kind, &it.series_name) {
        info.append(&widgets::label(&format!("{show} · {}", it.episode_label().unwrap_or_default()), &["nv-title-2"]));
    }
    info.append(&widgets::label(&widgets::meta_line(it), &["nv-dim"]));
    let chips = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    if let Some(r) = it.media.resolution_label() { chips.append(&widgets::chip(r)); }
    if let Some(c) = &it.media.video_codec { chips.append(&widgets::chip(&c.to_uppercase())); }
    if let Some(c) = &it.media.audio_codec {
        let ch = it.media.channels.map(|n| if n >= 6 { " 5.1".to_string() } else if n == 2 { " 2.0".into() } else { String::new() }).unwrap_or_default();
        chips.append(&widgets::chip(&format!("{}{ch}", c.to_uppercase())));
    }
    for g in it.genres.iter().take(3) {
        // A genre is a link: it opens that genre's page.
        let b = gtk::Button::with_label(g);
        b.add_css_class("flat");
        b.add_css_class("nv-chip");
        let (app2, g2) = (app.clone(), g.clone());
        b.connect_clicked(move |_| super::library::push_library(&app2, &g2, ItemQuery { genres: vec![g2.clone()], kinds: vec![ItemKind::Movie, ItemKind::Series], ..Default::default() }, false));
        chips.append(&b);
    }
    info.append(&chips);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    buttons.set_margin_top(6);
    let play = gtk::Button::with_label(if it.resume_secs > 0 { "▶  Resume" } else { "▶  Play" });
    play.add_css_class("nv-play");
    let (app2, it2) = (app.clone(), it.clone());
    play.connect_clicked(move |_| play_item(&app2, &it2, None));
    buttons.append(&play);
    if it.resume_secs > 0 {
        let restart = gtk::Button::with_label("Start over");
        restart.add_css_class("nv-secondary");
        let (app2, it2) = (app.clone(), it.clone());
        restart.connect_clicked(move |_| play_item(&app2, &it2, Some(0)));
        buttons.append(&restart);
    }
    let fav = gtk::ToggleButton::with_label(if it.favourite { "♥  In My List" } else { "♡  My List" });
    fav.set_active(it.favourite);
    fav.add_css_class("nv-secondary");
    let (be, id) = (a.be.clone(), it.id.clone());
    fav.connect_toggled(move |b| {
        let on = b.is_active();
        b.set_label(if on { "♥  In My List" } else { "♡  My List" });
        let (be, id) = (be.clone(), id.clone());
        bg(move || be.set_favourite(&id, on).is_ok(), |_| {});
    });
    buttons.append(&fav);
    if matches!(it.kind, ItemKind::Movie | ItemKind::Episode | ItemKind::MusicVideo | ItemKind::Video) {
        buttons.append(&super::downloads_page::download_button(app, it));
        let together = gtk::Button::with_label("👥  Watch together");
        together.add_css_class("nv-secondary");
        let (a2, it2) = (app.clone(), it.clone());
        together.connect_clicked(move |_| super::syncplay_ui::open(&a2, &it2));
        buttons.append(&together);
    }
    if it.kind.is_playable() {
        let watched = gtk::ToggleButton::with_label(if it.played { "✓  Watched" } else { "Mark watched" });
        watched.set_active(it.played);
        watched.add_css_class("nv-secondary");
        let (be, id) = (a.be.clone(), it.id.clone());
        watched.connect_toggled(move |b| {
            let on = b.is_active();
            b.set_label(if on { "✓  Watched" } else { "Mark watched" });
            let (be, id) = (be.clone(), id.clone());
            bg(move || be.set_watched(&id, on).is_ok(), |_| {});
        });
        buttons.append(&watched);
    }
    info.append(&buttons);
    top.add_overlay(&info);
    col.append(&top);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    body.set_margin_start(48);
    body.set_margin_end(48);
    body.set_margin_top(16);
    body.set_margin_bottom(36);
    if !it.overview.is_empty() {
        let o = widgets::label(&it.overview, &[]);
        o.set_wrap(true);
        o.set_selectable(true);
        body.append(&o);
    }
    let actors: Vec<&Person> = it.people.iter().filter(|p| p.kind == "Actor").take(8).collect();
    if !actors.is_empty() {
        body.append(&widgets::label("Cast", &["nv-title-2"]));
        let row = gtk::FlowBox::new();
        row.set_selection_mode(gtk::SelectionMode::None);
        row.set_max_children_per_line(4);
        for p in actors {
            // Each person opens their filmography on this server.
            let b = gtk::Button::with_label(&if p.role.is_empty() { p.name.clone() } else { format!("{} as {}", p.name, p.role) });
            b.add_css_class("flat");
            let (app2, pid, name) = (app.clone(), p.id.clone(), p.name.clone());
            b.connect_clicked(move |_| super::library::push_library(&app2, &name, ItemQuery { person_id: Some(pid.clone()), kinds: vec![ItemKind::Movie, ItemKind::Series], ..Default::default() }, false));
            row.append(&b);
        }
        body.append(&row);
    }
    if let Some(d) = it.people.iter().find(|p| p.kind == "Director") {
        body.append(&widgets::label(&format!("Directed by {}", d.name), &["nv-dim"]));
    }
    col.append(&body);

    if it.kind == ItemKind::Series {
        series_section(app, &body, it);
    } else {
        // Similar titles
        let (app2, be, id, body2) = (app.clone(), a.be.clone(), it.id.clone(), body.clone());
        bg(move || be.similar(&id, 12).unwrap_or_default(), move |sim| {
            if let Some(s) = widgets::shelf(&app2, "More like this", &sim) {
                s.set_margin_start(0);
                body2.append(&s);
            }
        });
    }
}

fn series_section(app: &Rc<App>, body: &gtk::Box, show: &Item) {
    let a = app.backend().unwrap();
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    head.append(&widgets::label("Episodes", &["nv-title-2"]));
    let drop = gtk::DropDown::from_strings(&[]);
    head.append(&drop);
    body.append(&head);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 4);
    body.append(&list);

    let (app2, be, sid) = (app.clone(), a.be.clone(), show.id.clone());
    let (drop2, list2) = (drop.clone(), list.clone());
    bg(move || be.seasons(&sid).unwrap_or_default(), move |seasons| {
        let names: Vec<String> = seasons.iter().map(|s| s.title.clone()).collect();
        let strs: Vec<&str> = names.iter().map(String::as_str).collect();
        drop2.set_model(Some(&gtk::StringList::new(&strs)));
        let seasons = Rc::new(seasons);
        let show_season = {
            let (app, list, seasons) = (app2.clone(), list2.clone(), seasons.clone());
            move |i: usize| {
                let Some(s) = seasons.get(i) else { return };
                while let Some(c) = list.first_child() { list.remove(&c); }
                list.append(&widgets::spinner_page("Loading episodes…"));
                let (app, list, be, sid, season) = (app.clone(), list.clone(), app.backend().unwrap().be, s.series_id.clone().unwrap_or_default(), s.id.clone());
                bg(move || be.episodes(&sid, Some(&season)).unwrap_or_default(), move |eps| {
                    while let Some(c) = list.first_child() { list.remove(&c); }
                    for e in &eps { list.append(&episode_row(&app, e)); }
                    if eps.is_empty() { list.append(&widgets::label("No episodes", &["nv-dim"])); }
                });
            }
        };
        // Start on the first season with an unwatched episode if we can tell; else the first.
        show_season(0);
        let show_season = Rc::new(show_season);
        let s2 = show_season.clone();
        drop2.connect_selected_notify(move |d| s2(d.selected() as usize));
    });
}

fn episode_row(app: &Rc<App>, e: &Item) -> gtk::Button {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    row.add_css_class("nv-episode-row");
    let art = widgets::art_picture(168, 94);
    if let Some(a) = app.backend() {
        widgets::load_art(a.be.image_url_for(e, "Primary", 200), &art);
    }
    let ov = gtk::Overlay::new();
    ov.set_child(Some(&art));
    if let Some(p) = e.progress() {
        let bar = gtk::ProgressBar::new();
        bar.set_fraction(p as f64);
        bar.add_css_class("nv-progress");
        bar.set_valign(gtk::Align::End);
        ov.add_overlay(&bar);
    }
    row.append(&ov);
    let text = gtk::Box::new(gtk::Orientation::Vertical, 4);
    text.set_valign(gtk::Align::Center);
    let num = e.episode_number.map(|n| format!("{n}. ")).unwrap_or_default();
    text.append(&widgets::label(&format!("{num}{}{}", e.title, if e.played { "  ✓" } else { "" }), &["nv-title-2"]));
    if let Some(rt) = e.runtime_secs { text.append(&widgets::label(&format!("{} min", rt / 60), &["nv-dim"])); }
    let o = widgets::label(&e.overview, &["nv-dim"]);
    o.set_wrap(true);
    o.set_lines(2);
    o.set_ellipsize(gtk::pango::EllipsizeMode::End);
    text.append(&o);
    text.set_hexpand(true);
    row.append(&text);
    let b = gtk::Button::new();
    b.set_child(Some(&row));
    b.add_css_class("flat");
    let (app2, e2) = (app.clone(), e.clone());
    b.connect_clicked(move |_| play_item(&app2, &e2, None));
    b
}

pub fn push_search(app: &Rc<App>) {
    let Some(a) = app.backend() else { return };
    let entry = gtk::SearchEntry::new();
    entry.set_placeholder_text(Some("Search movies, shows, people…"));
    entry.set_hexpand(true);
    let results = gtk::Box::new(gtk::Orientation::Vertical, 16);
    results.set_margin_start(24);
    results.set_margin_end(24);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_vexpand(true);
    scroller.set_child(Some(&results));

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&entry));
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&scroller));
    let page = adw::NavigationPage::new(&tv, "Search");
    app.nav.push(&page);
    entry.grab_focus();

    // Debounce: only the latest query's results are shown.
    let gen = Rc::new(std::cell::Cell::new(0u64));
    let (app2, be) = (app.clone(), a.be.clone());
    entry.connect_search_changed(move |e| {
        let q = e.text().to_string();
        let id = gen.get() + 1;
        gen.set(id);
        while let Some(c) = results.first_child() { results.remove(&c); }
        if q.trim().len() < 2 { return; }
        results.append(&widgets::spinner_page("Searching…"));
        let (be, app, results, gen) = (be.clone(), app2.clone(), results.clone(), gen.clone());
        // YouTube is searched alongside the server (when enabled), and arrives as its own shelf.
        let yt_on = app.settings.borrow().youtube_enabled;
        let (q_yt, app_yt, results_yt, gen_yt) = (q.clone(), app.clone(), results.clone(), gen.clone());
        if yt_on {
            bg(move || nv::youtube::search(&q_yt, 12).unwrap_or_default(), move |vids| {
                if gen_yt.get() != id || vids.is_empty() { return; }
                if let Some(s) = widgets::shelf(&app_yt, "YouTube", &vids) { s.set_margin_start(0); results_yt.append(&s); }
            });
        }
        bg(move || be.search(&q, 40).unwrap_or_default(), move |items| {
            if gen.get() != id { return; }
            while let Some(c) = results.first_child() { results.remove(&c); }
            let group = |kinds: &[ItemKind]| items.iter().filter(|i| kinds.contains(&i.kind)).cloned().collect::<Vec<_>>();
            let mut any = false;
            for (title, kinds) in [("Movies", vec![ItemKind::Movie]), ("Shows", vec![ItemKind::Series]), ("Episodes", vec![ItemKind::Episode]), ("Music videos", vec![ItemKind::MusicVideo, ItemKind::Video])] {
                if let Some(s) = widgets::shelf(&app, title, &group(&kinds)) { s.set_margin_start(0); results.append(&s); any = true; }
            }
            if !any { results.append(&widgets::state_view("edit-find-symbolic", "No results", "Try another title, actor, or genre.", None)); }
        });
    });
}
