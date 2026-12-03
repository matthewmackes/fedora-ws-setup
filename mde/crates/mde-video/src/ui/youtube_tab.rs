//! The YouTube tab: your subscriptions feed (from a local channel list, no cookies), search, and the
//! account menu (link once, sync again, add a channel, unlink). Contacts YouTube only when the tab is
//! opened, searched, or (if enabled) when the feed is pre-loaded in the background.

use super::{bg, widgets, App};
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use nv::model::Item;
use nv::ytaccount::{self, Account};
use nv::ytfeed;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

pub struct YtPage {
    pub widget: gtk::Box,
    app: Rc<App>,
    entry: gtk::SearchEntry,
    results: gtk::Box,
    searched: Cell<u64>,
    account: RefCell<Account>,
    /// What is showing: the feed (empty search) or search results.
    showing_feed: Cell<bool>,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

pub fn build(app: &Rc<App>) -> Rc<YtPage> {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
    col.set_margin_top(12);
    col.set_margin_bottom(12);

    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.set_margin_start(24);
    bar.set_margin_end(24);
    let entry = gtk::SearchEntry::new();
    entry.set_placeholder_text(Some("Search YouTube"));
    entry.set_hexpand(true);
    let menu = gtk::MenuButton::new();
    menu.set_icon_name("view-more-symbolic");
    menu.set_tooltip_text(Some("YouTube account and channels"));
    bar.append(&entry);
    bar.append(&menu);
    col.append(&bar);

    let results = gtk::Box::new(gtk::Orientation::Vertical, 16);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_vexpand(true);
    scroller.set_child(Some(&results));
    col.append(&scroller);

    let page = Rc::new(YtPage {
        widget: col, app: app.clone(), entry: entry.clone(), results, searched: Cell::new(0),
        account: RefCell::new(ytaccount::load(&ytaccount::path())), showing_feed: Cell::new(false),
    });

    let p = page.clone();
    entry.connect_activate(move |e| p.search(e.text().to_string()));
    let p = page.clone();
    entry.connect_search_changed(move |e| {
        let t = e.text().to_string();
        if t.trim().is_empty() {
            p.show_feed(false);
        } else if t.trim().len() >= 3 {
            p.search(t);
        }
    });

    // The account menu is rebuilt each time it opens, so it always reflects the current state.
    let pop = gtk::Popover::new();
    menu.set_popover(Some(&pop));
    let p = page.clone();
    pop.connect_show(move |pop| p.fill_menu(pop));
    page
}

impl YtPage {
    fn clear(&self) {
        while let Some(c) = self.results.first_child() {
            self.results.remove(&c);
        }
    }

    fn watched(&self) -> HashSet<String> {
        self.account.borrow().watched.iter().cloned().collect()
    }

    pub fn ensure_loaded(self: &Rc<Self>) {
        if !self.showing_feed.get() && self.entry.text().is_empty() {
            self.show_feed(false);
        }
    }

    /// Developer hook (debug builds only): run a search as if typed.
    #[cfg(debug_assertions)]
    pub fn dev_search(self: &Rc<Self>, q: &str) {
        self.entry.set_text(q);
        self.search(q.to_string());
    }

    /// Fill the on-disk feed cache without touching the UI (the background pre-load).
    pub fn preload_feed(self: &Rc<Self>) {
        let ids = self.account.borrow().channel_ids();
        if ids.is_empty() {
            return;
        }
        bg(move || {
            if ytfeed::load_cache(&ytfeed::cache_path()).is_some_and(|c| ytfeed::is_fresh(&c, now())) {
                return;
            }
            let entries = ytfeed::build_feed(&ids, ytfeed::FEED_LIMIT);
            if !entries.is_empty() {
                let _ = ytfeed::save_cache(&ytfeed::cache_path(), &ytfeed::Cached { fetched_at: now(), entries });
            }
        }, |_| {});
    }

    /// The landing: subscriptions, newest first. Shows the cache at once, then refreshes if stale.
    pub fn show_feed(self: &Rc<Self>, force: bool) {
        self.showing_feed.set(true);
        self.searched.set(self.searched.get() + 1);
        self.clear();
        let ids = self.account.borrow().channel_ids();
        if ids.is_empty() {
            self.results.append(&widgets::state_view(
                "emblem-favorite-symbolic",
                "Your subscriptions will appear here",
                "Link your YouTube account once (the ⋮ menu) to import your subscriptions, or add channels by hand. Or just search above.",
                None,
            ));
            return;
        }
        self.results.append(&widgets::spinner_page("Loading your subscriptions…"));
        let (this, watched) = (self.clone(), self.watched());
        let gen = self.searched.get();
        bg(move || {
            let cached = ytfeed::load_cache(&ytfeed::cache_path());
            if let Some(c) = cached.filter(|c| !force && ytfeed::is_fresh(c, now())) {
                return c.entries;
            }
            let entries = ytfeed::build_feed(&ids, ytfeed::FEED_LIMIT);
            if !entries.is_empty() {
                let _ = ytfeed::save_cache(&ytfeed::cache_path(), &ytfeed::Cached { fetched_at: now(), entries: entries.clone() });
            }
            entries
        }, move |entries| {
            if this.searched.get() != gen {
                return;
            }
            this.clear();
            if entries.is_empty() {
                this.results.append(&widgets::state_view("network-error-symbolic", "No videos yet", "Your channels had nothing new, or YouTube did not answer. Try Sync again.", None));
                return;
            }
            let items = ytfeed::to_items(&entries, &watched);
            if let Some(shelf) = this.grid("Subscriptions", &items) {
                this.results.append(&shelf);
            }
        });
    }

    fn search(self: &Rc<Self>, q: String) {
        self.showing_feed.set(false);
        let id = self.searched.get() + 1;
        self.searched.set(id);
        self.clear();
        if q.trim().is_empty() {
            return;
        }
        self.results.append(&widgets::spinner_page("Searching YouTube…"));
        let this = self.clone();
        let feed = ytfeed::load_cache(&ytfeed::cache_path()).map(|c| c.entries).unwrap_or_default();
        bg(
            move || {
                let q_lc = q.to_lowercase();
                let hits: Vec<_> = feed.into_iter().filter(|e| !e.short && (e.title.to_lowercase().contains(&q_lc) || e.channel.to_lowercase().contains(&q_lc))).take(24).collect();
                let feed_items = ytfeed::to_items(&hits, &std::collections::HashSet::new());
                match nv::youtube::search(&q, 24) {
                    Ok(network) => Ok(nv::lb::search::youtube_subscriptions_first(feed_items, network)),
                    Err(f) => Err(f.message()),
                }
            },
            move |res: Result<Vec<Item>, String>| {
            if this.searched.get() != id {
                return;
            }
            this.clear();
            match res {
                Ok(items) if items.is_empty() => this.results.append(&widgets::state_view("edit-find-symbolic", "No results", "Try different words.", None)),
                Ok(items) => {
                    if let Some(g) = this.grid("Results", &items) {
                        this.results.append(&g);
                    }
                }
                Err(e) => this.results.append(&widgets::state_view("network-error-symbolic", "YouTube didn't answer", &e, None)),
            }
        });
    }

    fn grid(&self, title: &str, items: &[Item]) -> Option<gtk::Box> {
        if items.is_empty() {
            return None;
        }
        let grid = gtk::FlowBox::new();
        grid.set_selection_mode(gtk::SelectionMode::None);
        grid.set_max_children_per_line(6);
        grid.set_column_spacing(12);
        grid.set_row_spacing(16);
        grid.set_margin_start(24);
        grid.set_margin_end(24);
        grid.set_valign(gtk::Align::Start);
        for it in items {
            grid.append(&widgets::card(&self.app, it));
        }
        let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let head = widgets::label(title, &["nv-shelf-title"]);
        col.append(&head);
        col.append(&grid);
        Some(col)
    }

    // ---------------------------------------------------------------- menu ---

    fn fill_menu(self: &Rc<Self>, pop: &gtk::Popover) {
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        col.set_margin_start(10);
        col.set_margin_end(10);
        col.set_margin_top(10);
        col.set_margin_bottom(10);
        col.set_width_request(300);
        let acct = self.account.borrow().clone();
        let status = if acct.is_linked() {
            format!("Linked once · {} channels · synced {}", acct.channels.len(), ago(now() - acct.synced_at))
        } else if acct.channels.is_empty() {
            "No account linked".to_string()
        } else {
            format!("{} channels added by hand", acct.channels.len())
        };
        col.append(&widgets::label(&status, &["nv-dim"]));
        let item = |label: &str, f: Box<dyn Fn()>, pop: &gtk::Popover| {
            let b = gtk::Button::with_label(label);
            b.add_css_class("flat");
            b.set_halign(gtk::Align::Fill);
            let p = pop.clone();
            b.connect_clicked(move |_| {
                p.popdown();
                f();
            });
            b
        };
        let t = self.clone();
        col.append(&item(if acct.is_linked() { "Sync again from Firefox…" } else { "Link my YouTube account…" }, Box::new(move || t.confirm_link()), pop));
        let t = self.clone();
        col.append(&item("Add a channel…", Box::new(move || t.add_channel_dialog()), pop));
        let t = self.clone();
        col.append(&item("Refresh the feed", Box::new(move || t.show_feed(true)), pop));
        if !acct.channels.is_empty() {
            let t = self.clone();
            col.append(&item("Unlink and delete imported data…", Box::new(move || t.confirm_unlink()), pop));
        }
        pop.set_child(Some(&col));
    }

    fn confirm_link(self: &Rc<Self>) {
        let profiles = ytaccount::firefox_profiles();
        let Some(profile) = ytaccount::pick_profile(&profiles).cloned() else {
            self.app.toast("Firefox's profile was not found. Is Firefox installed?");
            return;
        };
        let d = adw::AlertDialog::new(
            Some("Import your YouTube subscriptions?"),
            Some("This reads your Firefox cookies ONCE, through yt-dlp, to fetch your subscriptions and watch history. Only channel and video ids are kept, never the cookies, and nothing is changed on your account. After this the app does not use your cookies; press \"Sync again\" if you want a refresh. You can unlink at any time to delete what was imported."),
        );
        d.add_responses(&[("cancel", "Cancel"), ("link", "Read once and import")]);
        d.set_response_appearance("link", adw::ResponseAppearance::Suggested);
        d.set_default_response(Some("cancel"));
        d.set_close_response("cancel");
        let this = self.clone();
        d.connect_response(None, move |_, id| {
            if id == "link" {
                this.run_sync(profile.clone());
            }
        });
        d.present(Some(&self.app.window));
    }

    fn run_sync(self: &Rc<Self>, profile: ytaccount::Profile) {
        self.app.toast("Reading your subscriptions once…");
        let this = self.clone();
        bg(move || ytaccount::sync_once(&profile, now()), move |res| match res {
            Ok(mut fresh) => {
                // Keep channels added by hand.
                for c in this.account.borrow().channels.iter().cloned() {
                    fresh.add_channel(c);
                }
                if let Err(e) = ytaccount::save(&ytaccount::path(), &fresh) {
                    this.app.toast(&format!("Imported, but could not save: {e:#}"));
                    return;
                }
                this.app.toast(&format!("Imported {} channels and {} watched videos. Your cookies were not kept.", fresh.channels.len(), fresh.watched.len()));
                *this.account.borrow_mut() = fresh;
                this.show_feed(true);
            }
            Err(e) => this.app.toast(&e.message()),
        });
    }

    fn add_channel_dialog(self: &Rc<Self>) {
        let d = adw::AlertDialog::new(Some("Add a channel"), Some("Paste a channel link or type its @name. No account needed."));
        let e = gtk::Entry::builder().placeholder_text("@name or https://www.youtube.com/@name").build();
        d.set_extra_child(Some(&e));
        d.add_responses(&[("cancel", "Cancel"), ("add", "Add")]);
        d.set_response_appearance("add", adw::ResponseAppearance::Suggested);
        let this = self.clone();
        d.connect_response(None, move |_, id| {
            if id != "add" || e.text().trim().is_empty() {
                return;
            }
            let (input, t2) = (e.text().to_string(), this.clone());
            t2.app.toast("Finding the channel…");
            bg(move || ytaccount::resolve_channel(&input).map_err(|e| format!("{e:#}")), move |res| match res {
                Ok(ch) => {
                    let added = t2.account.borrow_mut().add_channel(ch.clone());
                    let _ = ytaccount::save(&ytaccount::path(), &t2.account.borrow());
                    t2.app.toast(&if added { format!("Added {}", ch.name) } else { format!("{} is already in your list", ch.name) });
                    t2.show_feed(true);
                }
                Err(e) => t2.app.toast(&format!("Could not add it: {e}")),
            });
        });
        d.present(Some(&self.app.window));
    }

    fn confirm_unlink(self: &Rc<Self>) {
        let d = adw::AlertDialog::new(Some("Delete the imported YouTube data?"), Some("This removes your imported channel list, watched marks and the cached feed from this computer. Your YouTube account is not touched."));
        d.add_responses(&[("cancel", "Cancel"), ("unlink", "Delete it")]);
        d.set_response_appearance("unlink", adw::ResponseAppearance::Destructive);
        d.set_default_response(Some("cancel"));
        d.set_close_response("cancel");
        let this = self.clone();
        d.connect_response(None, move |_, id| {
            if id == "unlink" {
                match ytaccount::unlink(&ytaccount::path()) {
                    Ok(()) => {
                        *this.account.borrow_mut() = Account::default();
                        this.app.toast("Deleted the imported data");
                        this.show_feed(false);
                    }
                    Err(e) => this.app.toast(&format!("Could not delete it: {e:#}")),
                }
            }
        });
        d.present(Some(&self.app.window));
    }
}

fn ago(secs: i64) -> String {
    match secs {
        s if s < 90 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86_400),
    }
}
