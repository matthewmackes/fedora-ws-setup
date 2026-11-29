//! The Live tab: Pluto TV channels (and the server's own Live TV, when it has tuners).

use super::{bg, widgets, App};
use adw::prelude::*;
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;
use nv::pluto::{self, Category, Channel, Program, Session};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

#[derive(Default)]
pub struct LiveData {
    pub session: Option<Session>,
    pub channels: Vec<Channel>,
    pub categories: Vec<Category>,
    pub guide: HashMap<String, Vec<Program>>,
    /// Channel ids in the order currently shown (for channel up/down).
    pub order: Vec<String>,
    /// Disk cache of the channel list and guide (stale-while-revalidate) and what it did, for the on-screen report.
    pub cache: nv::plutocache::DiskCache,
    pub stats: nv::plutocache::Stats,
    pub loaded_at: i64,
    /// Playback health of the live channel on screen (buffer, stalls, reconnects).
    pub health: Option<nv::plutocache::Health>,
    /// The recording buffer in front of the channel that is playing (stops when dropped).
    pub recorder: Option<nv::timeshift::Recorder>,
    /// Network probe for the player's top bar (interface, Wi-Fi, round-trip time).
    pub net: nv::netinfo::Monitor,
    /// The channel playing now and the one watched before it (where the buffering screen goes back to).
    /// Last pipeline measurement and when it was taken (the walk over the pipeline is not free).
    pub stats_at: (i64, nv::player::LiveStats),
    /// The guide in `guide` reaches this far ahead (unix seconds), so it is not fetched again on every open.
    pub guide_until: i64,
    /// Bumped on every tune, so a slow answer for an earlier channel can tell it has been overtaken.
    pub tune_gen: u64,
    pub cur_channel: Option<String>,
    pub prev_channel: Option<String>,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

pub fn find(app: &Rc<App>, id: &str) -> Option<Channel> {
    app.live.borrow().channels.iter().find(|c| c.id == id).cloned()
}

/// The channel `delta` steps from `current` in the visible order, wrapping around.
pub fn adjacent(app: &Rc<App>, current: &str, delta: i32) -> Option<Channel> {
    let l = app.live.borrow();
    let order: Vec<&String> = if l.order.is_empty() { l.channels.iter().map(|c| &c.id).collect() } else { l.order.iter().collect() };
    let i = order.iter().position(|id| id.as_str() == current)? as i32;
    let n = order.len() as i32;
    let id = order.get(((i + delta).rem_euclid(n)) as usize)?;
    l.channels.iter().find(|c| &c.id == *id).cloned()
}

/// "12 · Movies 24/7 — The Matrix" for the player title.
pub fn title_for(app: &Rc<App>, ch: &Channel) -> String {
    let l = app.live.borrow();
    let now_title = l.guide.get(&ch.id).and_then(|p| pluto::now_next(p, now()).0).map(|p| p.title.clone());
    let num = if ch.number > 0 { format!("{} · ", ch.number) } else { String::new() };
    match now_title {
        Some(t) if !t.is_empty() => format!("{num}{} — {t}", ch.name),
        _ => format!("{num}{}", ch.name),
    }
}

/// Make sure there is a fresh session (re-booting if it is stale), then call `done` with the stream URL.
pub fn stream_url(app: &Rc<App>, channel_id: &str, force_new: bool, done: impl FnOnce(Result<String, String>) + 'static) {
    let existing = if force_new { None } else { app.live.borrow().session.clone().filter(|s| s.is_fresh(now())) };
    let id = channel_id.to_string();
    let app2 = app.clone();
    bg(move || match existing {
        Some(s) => Ok((s.clone(), s.stream_url(&id), false)),
        None => pluto::start_session_retry(now()).map(|s| { let u = s.stream_url(&id); (s, u, true) }).map_err(|e| format!("{e:#}")),
    }, move |res| match res {
        Ok((session, url, is_new)) => {
            if is_new {
                app2.live.borrow_mut().session = Some(session);
            }
            done(Ok(url));
        }
        Err(e) => done(Err(e)),
    });
}

pub struct LivePage {
    pub widget: gtk::Box,
    loaded: Cell<bool>,
    app: Rc<App>,
    grid: gtk::FlowBox,
    status: gtk::Box,
    /// "YouTube Live" row above the Pluto grid.
    yt_row: gtk::Box,
    query: RefCell<String>,
    category: RefCell<Option<String>>,
    cat_ids: RefCell<Vec<Option<String>>>,
    category_drop: gtk::DropDown,
    /// Where the channel list and guide on screen came from, and how old they are.
    cache_label: gtk::Label,
}

pub fn build(app: &Rc<App>) -> Rc<LivePage> {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
    col.set_margin_top(12);
    col.set_margin_bottom(12);

    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    bar.set_margin_start(24);
    bar.set_margin_end(24);
    let entry = gtk::SearchEntry::new();
    entry.set_placeholder_text(Some("Find a channel or number"));
    entry.set_hexpand(true);
    let drop = gtk::DropDown::from_strings(&["All channels"]);
    let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
    refresh.set_tooltip_text(Some("Refresh the guide"));
    bar.append(&entry);
    bar.append(&drop);
    bar.append(&refresh);
    col.append(&bar);

    let note = widgets::label("Pluto TV is a free, ad-supported service. Its streams include its ads. Channels and guide come from Pluto and may vary by region.", &["nv-dim"]);
    note.set_margin_start(24);
    note.set_margin_end(24);
    note.set_wrap(true);
    col.append(&note);

    let cache_label = widgets::label("", &["nv-dim"]);
    cache_label.set_margin_start(24);
    cache_label.set_margin_end(24);
    cache_label.set_halign(gtk::Align::Start);
    cache_label.set_visible(false);
    col.append(&cache_label);

    let yt_row = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&yt_row);
    let status = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&status);

    let grid = gtk::FlowBox::new();
    grid.set_selection_mode(gtk::SelectionMode::None);
    grid.set_homogeneous(true);
    grid.set_min_children_per_line(2);
    grid.set_max_children_per_line(8);
    grid.set_column_spacing(12);
    grid.set_row_spacing(14);
    grid.set_margin_start(24);
    grid.set_margin_end(24);
    grid.set_valign(gtk::Align::Start);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_vexpand(true);
    scroller.set_child(Some(&grid));
    col.append(&scroller);

    let page = Rc::new(LivePage {
        widget: col, loaded: Cell::new(false), app: app.clone(), grid: grid.clone(), status, yt_row, query: RefCell::new(String::new()),
        category: RefCell::new(None), cat_ids: RefCell::new(vec![None]), category_drop: drop.clone(), cache_label,
    });

    // One filter function for the whole grid: cheap to re-run, tiles are built once.
    let p = page.clone();
    grid.set_filter_func(move |child| {
        let Some(id) = child.widget_name().strip_prefix("ch:").map(str::to_string) else { return true };
        let l = p.app.live.borrow();
        let Some(c) = l.channels.iter().find(|c| c.id == id) else { return false };
        !pluto::filter(std::slice::from_ref(c), &p.query.borrow(), p.category.borrow().as_deref()).is_empty()
    });
    let p = page.clone();
    entry.connect_search_changed(move |e| {
        *p.query.borrow_mut() = e.text().to_string();
        p.refilter();
    });
    let p = page.clone();
    drop.connect_selected_notify(move |d| {
        *p.category.borrow_mut() = p.cat_ids.borrow().get(d.selected() as usize).cloned().flatten();
        p.refilter();
    });
    let p = page.clone();
    refresh.connect_clicked(move |_| p.refresh_all());

    // Keep now-playing fresh while the tab is alive.
    let weak = Rc::downgrade(&page);
    glib::timeout_add_local(Duration::from_secs(120), move || match weak.upgrade() {
        Some(p) => {
            if p.loaded.get() && p.widget.is_mapped() {
                p.refresh_guide();
            }
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });
    page
}

impl LivePage {
    fn show_status(&self, w: Option<&impl IsA<gtk::Widget>>) {
        while let Some(c) = self.status.first_child() {
            self.status.remove(&c);
        }
        if let Some(w) = w {
            self.status.append(w);
        }
    }

    /// Re-run the filter and remember the visible order for channel up/down.
    fn refilter(&self) {
        self.grid.invalidate_filter();
        let l = self.app.live.borrow();
        let q = self.query.borrow().clone();
        let cat = self.category.borrow().clone();
        let order: Vec<String> = pluto::filter(&l.channels, &q, cat.as_deref()).into_iter().map(|c| c.id.clone()).collect();
        drop(l);
        self.app.live.borrow_mut().order = order;
    }

    /// First time the tab is shown: connect to Pluto (only if enabled) and fill the grid.
    pub fn ensure_loaded(self: &Rc<Self>) {
        if self.loaded.replace(true) {
            return;
        }
        // YouTube Live arrives on its own, so a slow or failing source never blocks the others.
        if self.app.settings.borrow().youtube_enabled {
            let this = self.clone();
            bg(|| nv::youtube::live_now("live", 14).unwrap_or_default(), move |items| {
                if let Some(shelf) = widgets::shelf(&this.app, "YouTube Live", &items) {
                    this.yt_row.append(&shelf);
                }
            });
        }
        if !self.app.settings.borrow().pluto_enabled {
            self.show_status(Some(&widgets::state_view("network-wireless-symbolic", "Pluto TV is off", "Turn on \"Pluto TV channels\" in Settings to browse free live channels.", None)));
            return;
        }
        // Show what is on disk at once (even if old), then bring it up to date in the background. A Pluto that
        // is slow or down no longer leaves an empty page.
        let (cache, stats) = {
            let l = self.app.live.borrow();
            (l.cache.clone(), l.stats.clone())
        };
        let on_disk = pluto::load_from_disk(&cache, &stats, now());
        let all_fresh = on_disk.is_some() && stats.report(0).kinds.iter().all(|k| k.source == nv::plutocache::Source::DiskFresh);
        let have_disk = on_disk.is_some();
        match on_disk {
            Some(snap) => self.apply_snapshot(snap),
            None => self.show_status(Some(&widgets::spinner_page("Loading live channels…"))),
        }
        self.update_cache_label();
        if all_fresh {
            return; // everything is younger than its refresh age: no network needed to show the page
        }
        self.refresh_in_background(have_disk);
    }

    fn apply_snapshot(self: &Rc<Self>, snap: pluto::LiveSnapshot) {
        let changed = {
            let mut l = self.app.live.borrow_mut();
            let changed = l.channels != snap.channels || l.categories != snap.categories;
            l.categories = snap.categories.clone();
            l.guide = snap.guide;
            l.channels = snap.channels.clone();
            l.loaded_at = now();
            changed
        };
        if changed || self.grid.first_child().is_none() {
            self.fill(&snap.channels, &snap.categories);
        } else {
            self.update_tiles();
        }
    }

    fn update_cache_label(&self) {
        let (stats, at) = {
            let l = self.app.live.borrow();
            (l.stats.clone(), l.loaded_at)
        };
        let r = stats.report(if at > 0 { now() - at } else { 0 });
        match r.banner() {
            Some(b) => {
                self.cache_label.set_text(&b);
                self.cache_label.set_visible(true);
            }
            None => self.cache_label.set_visible(false),
        }
    }

    /// Fetch from Pluto, save to disk, and update the page. With `have_disk` a failure keeps what is shown.
    fn refresh_in_background(self: &Rc<Self>, have_disk: bool) {
        let (cache, stats) = {
            let l = self.app.live.borrow();
            (l.cache.clone(), l.stats.clone())
        };
        let this = self.clone();
        bg(move || pluto::refresh(&cache, &stats, now()).map_err(|e| format!("{e:#}")), move |res| match res {
            Ok((s, snap)) => {
                this.app.live.borrow_mut().session = Some(s);
                this.apply_snapshot(snap);
                this.update_cache_label();
            }
            Err(e) => {
                this.update_cache_label();
                if !have_disk {
                    this.loaded.set(false);
                    let t = this.clone();
                    this.show_status(Some(&widgets::state_view("network-error-symbolic", "Can't reach Pluto TV", &e, Some(("Try again", Box::new(move || t.ensure_loaded()))))));
                }
            }
        });
    }

    /// The refresh button: channels, categories and guide again.
    pub fn refresh_all(self: &Rc<Self>) {
        let have = self.app.live.borrow().channels.len() > 0;
        self.refresh_in_background(have);
    }

    fn fill(self: &Rc<Self>, channels: &[Channel], cats: &[Category]) {
        self.show_status(None::<&gtk::Widget>);
        // Category dropdown: only categories that have playable channels.
        let used: Vec<&Category> = cats.iter().filter(|c| channels.iter().any(|ch| ch.stitched && ch.category_ids.contains(&c.id))).collect();
        let mut names = vec!["All channels".to_string()];
        let mut ids: Vec<Option<String>> = vec![None];
        for c in used {
            names.push(c.name.clone());
            ids.push(Some(c.id.clone()));
        }
        *self.cat_ids.borrow_mut() = ids;
        let strs: Vec<&str> = names.iter().map(String::as_str).collect();
        self.category_drop.set_model(Some(&gtk::StringList::new(&strs)));

        while let Some(c) = self.grid.first_child() {
            self.grid.remove(&c);
        }
        for ch in channels.iter().filter(|c| c.stitched) {
            let tile = self.tile(ch);
            let child = gtk::FlowBoxChild::new();
            child.set_widget_name(&format!("ch:{}", ch.id));
            child.set_child(Some(&tile));
            self.grid.append(&child);
        }
        self.refilter();

        // Developer hook (debug builds only): NV_DEV_LIVE_PLAY=<channel number> tunes straight in.
        #[cfg(debug_assertions)]
        if let Ok(n) = std::env::var("NV_DEV_LIVE_PLAY") {
            let want: u32 = n.parse().unwrap_or(0);
            if let Some(ch) = channels.iter().find(|c| c.stitched && c.number == want).or_else(|| channels.iter().find(|c| c.stitched)) {
                super::player_page::start_live(&self.app, ch);
            }
        }
    }

    fn tile(self: &Rc<Self>, ch: &Channel) -> gtk::Button {
        let logo = widgets::art_picture(1, 1);
        // Logos load when the tile first appears, not all 458 at once.
        if let Some(u) = ch.logo_url.clone() {
            let loaded = Rc::new(Cell::new(false));
            let l2 = logo.clone();
            logo.connect_map(move |_| {
                if !loaded.replace(true) {
                    widgets::load_art(Some(u.clone()), &l2);
                }
            });
        }
        // A Picture's natural width is the image's pixel width, which would widen every tile in the
        // homogeneous grid. Overlay children do not affect the overlay's size, so a fixed spacer
        // sets the tile size and the logo sits on top of it.
        let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        spacer.set_size_request(200, 112);
        spacer.add_css_class("nv-art");
        logo.set_content_fit(gtk::ContentFit::Contain);
        logo.set_margin_start(10);
        logo.set_margin_end(10);
        logo.set_margin_top(8);
        logo.set_margin_bottom(8);
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&spacer));
        overlay.add_overlay(&logo);
        if ch.number > 0 {
            let badge = widgets::chip(&ch.number.to_string());
            badge.set_halign(gtk::Align::Start);
            badge.set_valign(gtk::Align::Start);
            badge.set_margin_start(6);
            badge.set_margin_top(6);
            overlay.add_overlay(&badge);
        }
        let (now_title, frac) = {
            let l = self.app.live.borrow();
            match l.guide.get(&ch.id).and_then(|p| pluto::now_next(p, now()).0) {
                Some(p) => (p.title.clone(), p.progress(now())),
                None => (String::new(), 0.0),
            }
        };
        let bar = gtk::ProgressBar::new();
        bar.add_css_class("nv-progress");
        bar.set_fraction(frac as f64);
        bar.set_valign(gtk::Align::End);
        bar.set_visible(!now_title.is_empty());
        overlay.add_overlay(&bar);

        let name = widgets::label(&ch.name, &["nv-card-title"]);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        // Bound the natural width: a single long title must not widen every tile in the grid.
        name.set_max_width_chars(24);
        name.set_margin_top(6);
        let now_l = widgets::label(&if now_title.is_empty() { "—".to_string() } else { now_title }, &["nv-dim", "nv-card-title"]);
        now_l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        now_l.set_max_width_chars(24);
        now_l.set_widget_name("now");
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        col.append(&overlay);
        col.append(&name);
        col.append(&now_l);
        let btn = gtk::Button::new();
        btn.set_child(Some(&col));
        btn.add_css_class("flat");
        btn.add_css_class("nv-card");
        btn.set_tooltip_text(Some(&ch.summary));
        let (app, ch2) = (self.app.clone(), ch.clone());
        btn.connect_clicked(move |_| super::player_page::start_live(&app, &ch2));
        btn
    }

    /// Re-fetch now/next and update the tiles in place. A failed fetch keeps the guide on screen.
    pub fn refresh_guide(self: &Rc<Self>) {
        let Some(session) = self.app.live.borrow().session.clone() else {
            // No session yet (Pluto was unreachable at start): a full refresh will make one.
            self.refresh_all();
            return;
        };
        let ids: Vec<String> = self.app.live.borrow().channels.iter().filter(|c| c.stitched).map(|c| c.id.clone()).collect();
        let (cache, stats) = {
            let l = self.app.live.borrow();
            (l.cache.clone(), l.stats.clone())
        };
        let this = self.clone();
        bg(move || {
            let (bodies, failed) = session.guide_bodies(&ids, chrono::Utc::now(), 240);
            if bodies.is_empty() {
                stats.note_refresh_failed(nv::plutocache::Kind::Guide, "guide unreachable");
                return None;
            }
            if let Ok(json) = serde_json::to_string(&bodies) {
                let _ = cache.store(nv::plutocache::Kind::Guide, &json, now());
            }
            if failed > 0 {
                stats.note_refresh_failed(nv::plutocache::Kind::Guide, &format!("{failed} guide request(s) failed"));
            } else {
                stats.note_refreshed(nv::plutocache::Kind::Guide);
            }
            let mut all = std::collections::HashMap::new();
            for b in &bodies {
                all.extend(pluto::parse_timelines(b));
            }
            Some(all)
        }, move |g| {
            if let Some(g) = g.filter(|g| !g.is_empty()) {
                {
                    let mut l = this.app.live.borrow_mut();
                    l.guide = g;
                    l.loaded_at = now();
                }
                this.update_tiles();
            }
            this.update_cache_label();
        });
    }

    fn update_tiles(&self) {
        let mut child = self.grid.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            let Some(id) = c.widget_name().strip_prefix("ch:").map(str::to_string) else { continue };
            let l = self.app.live.borrow();
            let np = l.guide.get(&id).and_then(|p| pluto::now_next(p, now()).0);
            update_tile(&c, np);
        }
    }
}

/// Walk a tile and update its "now" label and progress bar.
fn update_tile(w: &gtk::Widget, now_prog: Option<&Program>) {
    fn walk(w: &gtk::Widget, f: &mut dyn FnMut(&gtk::Widget)) {
        f(w);
        let mut c = w.first_child();
        while let Some(x) = c {
            walk(&x, f);
            c = x.next_sibling();
        }
    }
    walk(w, &mut |x| {
        if let Some(l) = x.downcast_ref::<gtk::Label>() {
            if l.widget_name() == "now" {
                l.set_text(&now_prog.map(|p| p.title.clone()).unwrap_or_else(|| "—".into()));
            }
        }
        if let Some(b) = x.downcast_ref::<gtk::ProgressBar>() {
            b.set_visible(now_prog.is_some());
            if let Some(p) = now_prog {
                b.set_fraction(p.progress(now()) as f64);
            }
        }
    });
}
