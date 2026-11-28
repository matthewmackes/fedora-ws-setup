//! The YouTube tab: search (and, later, the subscriptions feed). Contacts YouTube only when it is
//! opened or searched.

use super::{bg, widgets, App};
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use nv::model::Item;
use std::cell::Cell;
use std::rc::Rc;

pub struct YtPage {
    pub widget: gtk::Box,
    app: Rc<App>,
    entry: gtk::SearchEntry,
    results: gtk::Box,
    searched: Cell<u64>,
}

pub fn build(app: &Rc<App>) -> Rc<YtPage> {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
    col.set_margin_top(12);
    col.set_margin_bottom(12);
    let entry = gtk::SearchEntry::new();
    entry.set_placeholder_text(Some("Search YouTube"));
    entry.set_margin_start(24);
    entry.set_margin_end(24);
    col.append(&entry);
    let results = gtk::Box::new(gtk::Orientation::Vertical, 16);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_vexpand(true);
    scroller.set_child(Some(&results));
    col.append(&scroller);
    let page = Rc::new(YtPage { widget: col, app: app.clone(), entry: entry.clone(), results, searched: Cell::new(0) });
    // Search when the user pauses typing (activate = immediately).
    let p = page.clone();
    entry.connect_activate(move |e| p.search(e.text().to_string()));
    let p = page.clone();
    entry.connect_search_changed(move |e| {
        let t = e.text().to_string();
        if t.trim().len() >= 3 {
            p.search(t);
        }
    });
    page
}

impl YtPage {
    fn clear(&self) {
        while let Some(c) = self.results.first_child() {
            self.results.remove(&c);
        }
    }

    /// Developer hook (debug builds only): run a search as if typed.
    #[cfg(debug_assertions)]
    pub fn dev_search(self: &Rc<Self>, q: &str) {
        self.entry.set_text(q);
        self.search(q.to_string());
    }

    pub fn ensure_loaded(self: &Rc<Self>) {
        if self.results.first_child().is_none() {
            self.results.append(&widgets::state_view("system-search-symbolic", "Search YouTube", "Type above to find videos. They play in this player with hardware decoding.", None));
        }
        self.entry.grab_focus();
    }

    fn search(self: &Rc<Self>, q: String) {
        let id = self.searched.get() + 1;
        self.searched.set(id);
        self.clear();
        if q.trim().is_empty() {
            return;
        }
        self.results.append(&widgets::spinner_page("Searching YouTube…"));
        let this = self.clone();
        bg(move || nv::youtube::search(&q, 24).map_err(|f| f.message()), move |res| {
            if this.searched.get() != id {
                return;
            }
            this.clear();
            match res {
                Ok(items) => this.show(items),
                Err(e) => this.results.append(&widgets::state_view("network-error-symbolic", "YouTube didn't answer", &e, None)),
            }
        });
    }

    fn show(&self, items: Vec<Item>) {
        if items.is_empty() {
            self.results.append(&widgets::state_view("edit-find-symbolic", "No results", "Try different words.", None));
            return;
        }
        let grid = gtk::FlowBox::new();
        grid.set_selection_mode(gtk::SelectionMode::None);
        grid.set_max_children_per_line(6);
        grid.set_column_spacing(12);
        grid.set_row_spacing(16);
        grid.set_margin_start(24);
        grid.set_margin_end(24);
        grid.set_valign(gtk::Align::Start);
        for it in &items {
            grid.append(&widgets::card(&self.app, it));
        }
        self.results.append(&grid);
    }
}
