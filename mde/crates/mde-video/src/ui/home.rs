//! Home: hero billboard + shelves (W720).

use super::{bg, widgets, App};
use adw::prelude::*;
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;
use nv::backend::VideoBackend;
use nv::model::*;
use std::rc::Rc;
use std::time::Duration;

struct HomeData {
    resume: Vec<Item>,
    next_up: Vec<Item>,
    latest: Vec<(String, Vec<Item>)>,
    favourites: Vec<Item>,
    error: Option<String>,
}

fn fetch(be: std::sync::Arc<nv::backend::JellyfinVideo>) -> HomeData {
    let mut d = HomeData { resume: vec![], next_up: vec![], latest: vec![], favourites: vec![], error: None };
    let libs = match be.libraries() {
        Ok(l) => l,
        Err(e) => {
            d.error = Some(format!("{e:#}"));
            return d;
        }
    };
    d.resume = be.resume(16).unwrap_or_default();
    d.next_up = be.next_up(16).unwrap_or_default();
    for l in &libs {
        if let Ok(items) = be.latest(&l.id, 20) {
            d.latest.push((format!("Recently added to {}", l.name), items));
        }
    }
    d.favourites = be
        .items(&ItemQuery { favourites_only: true, kinds: vec![ItemKind::Movie, ItemKind::Series], limit: 20, ..Default::default() })
        .map(|p| p.items)
        .unwrap_or_default();
    d
}

pub fn push_home(app: &Rc<App>) {
    let active = app.backend().expect("signed in");
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&widgets::spinner_page("Loading your library…"));
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&body));
    scroller.set_vexpand(true);

    // Home | Live tabs. The Live tab loads lazily, so Pluto is only contacted once it is opened.
    let stack = adw::ViewStack::new();
    stack.add_titled_with_icon(&scroller, Some("home"), "Home", "go-home-symbolic");
    // Restricted profiles do not get sources the server cannot rating-filter (Pluto TV, YouTube).
    let external = app.external_sources_allowed();
    let live = super::live::build(app);
    if external {
        stack.add_titled_with_icon(&live.widget, Some("live"), "Live", "media-playback-start-symbolic");
    }
    let yt = super::youtube_tab::build(app);
    if external && app.settings.borrow().youtube_enabled {
        stack.add_titled_with_icon(&yt.widget, Some("youtube"), "YouTube", "video-x-generic-symbolic");
    }
    // Cameras: the live map (radar, aircraft, weather, border waits), contacting the weather and aircraft
    // services only once the tab is opened.
    let cams = super::wnynow::live::build();
    if external {
        stack.add_titled_with_icon(&cams.widget, Some("cameras"), "WNY Now", "camera-web-symbolic");
    }
    // Background pre-load of the subscriptions feed (from the local list; no cookies), so it is fresh when opened.
    if external && app.settings.borrow().youtube_enabled && app.settings.borrow().youtube_preload {
        yt.preload_feed();
    }
    let (l2, y2, c2) = (live.clone(), yt.clone(), cams.clone());
    stack.connect_visible_child_name_notify(move |st| match st.visible_child_name().as_deref() {
        Some("live") => l2.ensure_loaded(),
        Some("youtube") => y2.ensure_loaded(),
        // Opening the map starts the tour afresh (a key on a past visit may have paused it).
        Some("cameras") => {
            c2.ensure_loaded();
            c2.canvas().tour_restart();
        }
        _ => {}
    });
    // Developer hook (debug builds only): NV_DEV_DLNA=1 opens the DLNA server list.
    #[cfg(debug_assertions)]
    if std::env::var("NV_DEV_DLNA").is_ok() {
        let a = app.clone();
        glib::timeout_add_local_once(Duration::from_secs(3), move || super::dlna_page::push_servers(&a));
    }
    // Developer hook (debug builds only): NV_DEV_DOWNLOADS=1 opens the Downloads page; =play plays the first one.
    #[cfg(debug_assertions)]
    if let Ok(mode) = std::env::var("NV_DEV_DOWNLOADS") {
        super::downloads_page::push_downloads(app);
        if mode == "play" {
            if let Some(d) = nv::offline::scan(&app.settings.borrow().download_path()).first() {
                super::downloads_page::play_offline(app, d);
            }
        }
    }
    // Developer hook (debug builds only): NV_DEV_LIBRARY="Movies" opens that library's grid.
    #[cfg(debug_assertions)]
    if let Ok(name) = std::env::var("NV_DEV_LIBRARY") {
        let (be, app2) = (active.be.clone(), app.clone());
        super::bg(move || be.libraries().unwrap_or_default().into_iter().find(|l| l.name == name), move |l| {
            if let Some(l) = l {
                super::library::push_library(&app2, &l.name, nv::model::ItemQuery { parent_id: Some(l.id), kinds: vec![nv::model::ItemKind::Movie], ..Default::default() }, true);
            }
        });
    }
    // Developer hook (debug builds only): NV_DEV_YT_TAB=1 opens the YouTube tab on its landing.
    #[cfg(debug_assertions)]
    if std::env::var("NV_DEV_YT_TAB").is_ok() {
        stack.set_visible_child_name("youtube");
        yt.ensure_loaded();
    }
    // Developer hook (debug builds only): NV_DEV_YT="query" opens the YouTube tab and searches.
    #[cfg(debug_assertions)]
    if let Ok(q) = std::env::var("NV_DEV_YT") {
        stack.set_visible_child_name("youtube");
        yt.dev_search(&q);
    }
    // Developer hook (debug builds only): NV_DEV_YT_PLAY="query" plays the first result.
    #[cfg(debug_assertions)]
    if let Ok(q) = std::env::var("NV_DEV_YT_PLAY") {
        let app2 = app.clone();
        super::bg(move || nv::youtube::search(&q, 3).ok().and_then(|v| v.into_iter().next()), move |it| {
            if let Some(it) = it {
                super::player_page::start_youtube(&app2, &it);
            }
        });
    }
    // Developer hook (debug builds only): NV_DEV_YT_LIVE_PLAY="query" plays the first live stream found.
    #[cfg(debug_assertions)]
    if let Ok(q) = std::env::var("NV_DEV_YT_LIVE_PLAY") {
        let app2 = app.clone();
        super::bg(move || nv::youtube::live_now(&q, 3).ok().and_then(|v| v.into_iter().next()), move |it| {
            if let Some(it) = it {
                super::player_page::start_youtube(&app2, &it);
            }
        });
    }
    // Developer hook (debug builds only): open on the Live tab.
    #[cfg(debug_assertions)]
    if std::env::var("NV_DEV_LIVE").is_ok() {
        stack.set_visible_child_name("live");
        live.ensure_loaded();
    }
    let switcher = adw::ViewSwitcher::new();
    switcher.set_stack(Some(&stack));
    switcher.set_policy(adw::ViewSwitcherPolicy::Wide);

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&switcher));
    header.set_show_back_button(true);
    let dl = gtk::Button::from_icon_name("folder-download-symbolic");
    dl.set_tooltip_text(Some("Downloads"));
    let a = app.clone();
    dl.connect_clicked(move |_| super::downloads_page::push_downloads(&a));
    header.pack_end(&dl);
    let browse = gtk::Button::from_icon_name("view-grid-symbolic");
    browse.set_tooltip_text(Some("Browse libraries"));
    let a = app.clone();
    browse.connect_clicked(move |b| super::library::push_browse_menu(&a, b.upcast_ref()));
    header.pack_end(&browse);
    let search = gtk::Button::from_icon_name("system-search-symbolic");
    search.set_tooltip_text(Some("Search"));
    header.pack_end(&search);
    let menu = gtk::Button::from_icon_name("emblem-system-symbolic");
    menu.set_tooltip_text(Some("Settings"));
    header.pack_end(&menu);
    // Profile switcher: the server's other users.
    let who = gtk::MenuButton::new();
    who.set_icon_name("avatar-default-symbolic");
    who.set_tooltip_text(Some(&format!("Signed in as {}. Switch profile", active.cand.username)));
    let pop = gtk::Popover::new();
    who.set_popover(Some(&pop));
    let a = app.clone();
    pop.connect_show(move |p| super::profile_ui::fill_switcher(&a, p));
    header.pack_end(&who);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&stack));
    let page = adw::NavigationPage::new(&tv, &active.cand.name);
    page.set_tag(Some("home"));
    app.nav.push(&page);

    let a = app.clone();
    search.connect_clicked(move |_| super::detail::push_search(&a));
    let a = app.clone();
    menu.connect_clicked(move |_| super::player_page::settings_dialog(&a));

    load(app, &body);
}

fn load(app: &Rc<App>, body: &gtk::Box) {
    let be = app.backend().unwrap().be;
    let (app, body) = (app.clone(), body.clone());
    bg(move || fetch(be), move |d| {
        while let Some(c) = body.first_child() {
            body.remove(&c);
        }
        if let Some(err) = d.error {
            let (a2, b2) = (app.clone(), body.clone());
            body.append(&widgets::state_view("network-error-symbolic", "Can't reach the server", &err, Some(("Try again", Box::new(move || {
                while let Some(c) = b2.first_child() { b2.remove(&c); }
                b2.append(&widgets::spinner_page("Loading your library…"));
                load(&a2, &b2);
            })))));
            return;
        }
        // Hero: first resume item, else newest of the first shelf, preferring one with a backdrop.
        let hero_pool: Vec<&Item> = d.resume.iter().chain(d.latest.iter().flat_map(|(_, v)| v.iter())).filter(|i| i.backdrop_count > 0 || i.series_id.is_some()).take(5).collect();
        if !hero_pool.is_empty() {
            body.append(&hero(&app, hero_pool.into_iter().cloned().collect()));
        }
        let col = gtk::Box::new(gtk::Orientation::Vertical, 24);
        col.set_margin_top(12);
        col.set_margin_bottom(36);
        let shelves: Vec<(String, &Vec<Item>)> = vec![
            ("Continue Watching".into(), &d.resume),
            ("Next Up".into(), &d.next_up),
            ("My List".into(), &d.favourites),
        ];
        for (t, items) in shelves {
            if let Some(s) = widgets::shelf(&app, &t, items) {
                col.append(&s);
            }
        }
        if let Some(s) = super::downloads_page::shelf(&app) {
            col.append(&s);
        }
        for (t, items) in &d.latest {
            if let Some(s) = widgets::shelf(&app, t, items) {
                col.append(&s);
            }
        }
        if col.first_child().is_none() {
            col.append(&widgets::state_view("folder-videos-symbolic", "Nothing here yet", "This server has no video libraries for your user.", None));
        }
        body.append(&col);

        // Developer hook (debug builds only): open the server-tuning dialog (read-only audit).
        #[cfg(debug_assertions)]
        if std::env::var("NV_DEV_TUNING").is_ok() {
            super::tuning_dialog::open(&app);
        }

        // Developer hook (debug builds only): auto-play a movie. NV_DEV_PLAY=1 plays the newest one;
        // any other value is searched as a title.
        #[cfg(debug_assertions)]
        if let Ok(want) = std::env::var("NV_DEV_PLAY") {
            if let Some(id) = want.strip_prefix("id:") {
                // NV_DEV_PLAY=id:<item id> plays that exact item (episodes too); NV_DEV_START = resume seconds.
                let start = std::env::var("NV_DEV_START").ok().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
                let (be, app2, id) = (app.backend().unwrap().be, app.clone(), id.to_string());
                bg(move || be.item(&id).ok(), move |it| {
                    if let Some(it) = it {
                        super::detail::play_item(&app2, &it, Some(start));
                    }
                });
            } else if want == "1" {
                if let Some(m) = d.latest.iter().flat_map(|(_, v)| v.iter()).find(|i| i.kind == ItemKind::Movie) {
                    super::detail::play_item(&app, m, Some(0));
                }
            } else {
                let (be, app2) = (app.backend().unwrap().be, app.clone());
                bg(move || be.search(&want, 5).ok().and_then(|v| v.into_iter().find(|i| i.kind == ItemKind::Movie)), move |m| {
                    if let Some(m) = m {
                        super::detail::play_item(&app2, &m, Some(0));
                    }
                });
            }
        }
    });
}

/// Rotating billboard: backdrop, title, meta, Play / More info. Pauses on hover.
/// Slow 20 s zoom (1.0 → 1.06) on a backdrop; restarts for each new picture. Off with reduced motion or
/// when the desktop has animations disabled.
pub fn restart_slow_zoom(pic: &impl IsA<gtk::Widget>, app: &Rc<App>) {
    pic.remove_css_class("nv-kb-run");
    let animations = gtk::Settings::default().map(|s| s.is_gtk_enable_animations()).unwrap_or(true);
    if app.settings.borrow().reduced_motion || !animations {
        return;
    }
    let weak = pic.downgrade();
    // A beat later, so the class removal above is rendered first and the zoom starts from 1.0.
    glib::timeout_add_local_once(Duration::from_millis(60), move || {
        if let Some(w) = weak.upgrade() {
            w.add_css_class("nv-kb-run");
        }
    });
}

fn hero(app: &Rc<App>, items: Vec<Item>) -> gtk::Overlay {
    let overlay = gtk::Overlay::new();
    overlay.add_css_class("nv-hero");
    let backdrop = widgets::art_picture(-1, 420);
    backdrop.set_hexpand(true);
    backdrop.add_css_class("nv-kb");
    overlay.set_overflow(gtk::Overflow::Hidden);
    overlay.set_child(Some(&backdrop));
    let scrim = gtk::Box::new(gtk::Orientation::Vertical, 0);
    scrim.add_css_class("nv-hero-scrim");
    overlay.add_overlay(&scrim);

    let info = gtk::Box::new(gtk::Orientation::Vertical, 10);
    info.set_valign(gtk::Align::End);
    info.set_halign(gtk::Align::Start);
    info.set_margin_start(48);
    info.set_margin_bottom(36);
    info.set_width_request(560);
    let title = widgets::label("", &["nv-title-1"]);
    title.set_wrap(true);
    let meta = widgets::label("", &["nv-dim"]);
    let over = widgets::label("", &[]);
    over.set_wrap(true);
    over.set_lines(3);
    over.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let play = gtk::Button::with_label("▶  Play");
    play.add_css_class("nv-play");
    let more = gtk::Button::with_label("More info");
    more.add_css_class("nv-secondary");
    buttons.append(&play);
    buttons.append(&more);
    info.append(&title);
    info.append(&meta);
    info.append(&over);
    info.append(&buttons);
    overlay.add_overlay(&info);

    let current: Rc<std::cell::Cell<usize>> = Rc::new(std::cell::Cell::new(0));
    let items = Rc::new(items);
    let show = {
        let (app, items, backdrop, title, meta, over, play) = (app.clone(), items.clone(), backdrop.clone(), title.clone(), meta.clone(), over.clone(), play.clone());
        Rc::new(move |i: usize| {
            let it = &items[i % items.len()];
            title.set_text(&it.display_title());
            meta.set_text(&widgets::meta_line(it));
            over.set_text(&it.overview);
            play.set_label(if it.resume_secs > 0 { "▶  Resume" } else { "▶  Play" });
            if let Some(a) = app.backend() {
                widgets::load_art(a.be.image_url_for(it, "Backdrop", 720).or_else(|| a.be.image_url_for(it, "Primary", 720)), &backdrop);
            }
            restart_slow_zoom(&backdrop, &app);
        })
    };
    show(0);
    let (a, it, sh) = (app.clone(), items.clone(), current.clone());
    play.connect_clicked(move |_| {
        let i = sh.get() % it.len();
        super::detail::play_item(&a, &it[i], None);
    });
    let (a, it, sh) = (app.clone(), items.clone(), current.clone());
    more.connect_clicked(move |_| {
        let i = sh.get() % it.len();
        super::detail::push_detail(&a, &it[i]);
    });

    // Rotate every 12 s unless the pointer is over the hero or motion is reduced.
    let hovering = Rc::new(std::cell::Cell::new(false));
    let motion = gtk::EventControllerMotion::new();
    let h = hovering.clone();
    motion.connect_enter(move |_, _, _| h.set(true));
    let h = hovering.clone();
    motion.connect_leave(move |_| h.set(false));
    overlay.add_controller(motion);
    if items.len() > 1 && !app.settings.borrow().reduced_motion {
        let (cur, show, hovering) = (current.clone(), show.clone(), hovering.clone());
        let weak = overlay.downgrade();
        glib::timeout_add_local(Duration::from_secs(12), move || {
            if weak.upgrade().is_none() {
                return glib::ControlFlow::Break;
            }
            if !hovering.get() {
                cur.set(cur.get() + 1);
                show(cur.get());
            }
            glib::ControlFlow::Continue
        });
    }
    overlay
}
