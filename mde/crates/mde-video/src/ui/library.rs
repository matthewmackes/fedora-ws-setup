//! Library browsing (W721), filters (W781) and the genre / person / studio pages (W724): one page,
//! driven by a base query that the filter bar refines.

use super::{bg, widgets, App};
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use nv::backend::VideoBackend;
use nv::model::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const PAGE: u64 = 60;

/// Sort choices: label, Jellyfin `SortBy`, default descending?
pub const SORTS: &[(&str, &str, bool)] = &[
    ("Title", "SortName", false),
    ("Recently added", "DateCreated", true),
    ("Release year", "ProductionYear,SortName", true),
    ("Rating", "CommunityRating,SortName", true),
    ("Runtime", "Runtime,SortName", true),
];

/// Watched-state choices.
pub const WATCHED: &[&str] = &["Any", "Unwatched", "Watched", "In progress"];

struct State {
    base: ItemQuery,
    sort: Cell<usize>,
    descending: Cell<bool>,
    genre: RefCell<Option<String>>,
    min_rating: Cell<f32>,
    watched: Cell<usize>,
    start: Cell<u64>,
    total: Cell<u64>,
    loading: Cell<bool>,
    /// Bumped on every refilter so late replies for an old filter are dropped.
    generation: Cell<u64>,
}

impl State {
    /// The base query refined by the current filter bar.
    fn query(&self) -> ItemQuery {
        let mut q = self.base.clone();
        let (_, by, _) = SORTS[self.sort.get().min(SORTS.len() - 1)];
        q.sort_by = Some(by.to_string());
        q.descending = self.descending.get();
        q.start = self.start.get();
        q.limit = PAGE;
        if let Some(g) = self.genre.borrow().clone() {
            q.genres = vec![g];
        }
        if self.min_rating.get() > 0.0 {
            q.min_community_rating = Some(self.min_rating.get());
        }
        match self.watched.get() {
            1 => q.unplayed_only = true,
            2 => q.played_only = true,
            3 => q.resumable = true,
            _ => {}
        }
        q
    }
}

/// Open a library page. `filters` shows the genre/rating/watched bar (off for person/studio pages).
pub fn push_library(app: &Rc<App>, title: &str, base: ItemQuery, filters: bool) {
    let Some(active) = app.backend() else { return };
    let st = Rc::new(State {
        base, sort: Cell::new(0), descending: Cell::new(false), genre: RefCell::new(None), min_rating: Cell::new(0.0),
        watched: Cell::new(0), start: Cell::new(0), total: Cell::new(0), loading: Cell::new(false), generation: Cell::new(0),
    });

    let grid = gtk::FlowBox::new();
    grid.set_selection_mode(gtk::SelectionMode::None);
    grid.set_max_children_per_line(10);
    grid.set_column_spacing(12);
    grid.set_row_spacing(16);
    grid.set_margin_start(24);
    grid.set_margin_end(24);
    grid.set_margin_bottom(24);
    grid.set_valign(gtk::Align::Start);
    let status = gtk::Label::new(None);
    status.add_css_class("nv-dim");
    status.set_margin_bottom(12);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);

    // --- filter bar ---
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.set_margin_start(24);
    bar.set_margin_end(24);
    bar.set_margin_top(8);
    let sort = gtk::DropDown::from_strings(&SORTS.iter().map(|s| s.0).collect::<Vec<_>>());
    let order = gtk::ToggleButton::with_label("↓");
    order.set_tooltip_text(Some("Descending / ascending"));
    bar.append(&sort);
    bar.append(&order);
    let genre = gtk::DropDown::from_strings(&["All genres"]);
    let rating = gtk::DropDown::from_strings(&["Any rating", "6+ ★", "7+ ★", "8+ ★"]);
    let watched = gtk::DropDown::from_strings(WATCHED);
    if filters {
        bar.append(&genre);
        bar.append(&rating);
        bar.append(&watched);
    }
    let count = widgets::label("", &["nv-dim"]);
    count.set_hexpand(true);
    count.set_halign(gtk::Align::End);
    bar.append(&count);
    body.append(&bar);
    body.append(&grid);
    body.append(&status);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_vexpand(true);
    scroller.set_child(Some(&body));

    let header = adw::HeaderBar::new();
    header.set_show_title(true);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&scroller));
    let page = adw::NavigationPage::new(&tv, title);
    app.nav.push(&page);

    let genres: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec![]));
    // --- loading ---
    let load: Rc<RefCell<Option<Rc<dyn Fn(bool)>>>> = Rc::new(RefCell::new(None));
    let f: Rc<dyn Fn(bool)> = {
        let (app, st, grid, status, count) = (app.clone(), st.clone(), grid.clone(), status.clone(), count.clone());
        Rc::new(move |reset: bool| {
            if st.loading.get() {
                return;
            }
            if reset {
                st.generation.set(st.generation.get() + 1);
                st.start.set(0);
                while let Some(c) = grid.first_child() {
                    grid.remove(&c);
                }
            } else if st.start.get() >= st.total.get() && st.total.get() > 0 {
                return;
            }
            st.loading.set(true);
            status.set_text("Loading…");
            let (q, gen) = (st.query(), st.generation.get());
            let (app2, st2, grid2, status2, count2) = (app.clone(), st.clone(), grid.clone(), status.clone(), count.clone());
            let be = app.backend().unwrap().be;
            bg(move || be.items(&q).map_err(|e| format!("{e:#}")), move |res| {
                if st2.generation.get() != gen {
                    return;
                }
                st2.loading.set(false);
                match res {
                    Ok(page) => {
                        st2.total.set(page.total);
                        st2.start.set(st2.start.get() + page.items.len() as u64);
                        for it in &page.items {
                            grid2.append(&widgets::card(&app2, it));
                        }
                        count2.set_text(&format!("{} titles", page.total));
                        status2.set_text(&if page.total == 0 { "Nothing matches these filters".to_string() } else if st2.start.get() < page.total { "Scroll for more".to_string() } else { String::new() });
                    }
                    Err(e) => status2.set_text(&format!("Could not load: {e}")),
                }
            });
        })
    };
    *load.borrow_mut() = Some(f.clone());

    // refilter on any control change
    let refilter = {
        let f = f.clone();
        move || f(true)
    };
    let (s2, r2) = (st.clone(), refilter.clone());
    sort.connect_selected_notify(move |d| {
        let i = d.selected() as usize;
        s2.sort.set(i);
        s2.descending.set(SORTS.get(i).map(|x| x.2).unwrap_or(false));
        r2();
    });
    let (s2, r2) = (st.clone(), refilter.clone());
    order.set_active(false);
    order.connect_toggled(move |b| {
        s2.descending.set(b.is_active());
        r2();
    });
    let (s2, r2, gs) = (st.clone(), refilter.clone(), genres.clone());
    genre.connect_selected_notify(move |d| {
        let i = d.selected() as usize;
        *s2.genre.borrow_mut() = if i == 0 { None } else { gs.borrow().get(i - 1).cloned() };
        r2();
    });
    let (s2, r2) = (st.clone(), refilter.clone());
    rating.connect_selected_notify(move |d| {
        s2.min_rating.set([0.0, 6.0, 7.0, 8.0].get(d.selected() as usize).copied().unwrap_or(0.0));
        r2();
    });
    let (s2, r2) = (st.clone(), refilter.clone());
    watched.connect_selected_notify(move |d| {
        s2.watched.set(d.selected() as usize);
        r2();
    });
    // infinite scroll: load the next page near the bottom
    let f2 = f.clone();
    scroller.connect_edge_reached(move |_, pos| {
        if pos == gtk::PositionType::Bottom {
            f2(false);
        }
    });

    // genres for the filter come from the same library
    if filters {
        let (be, parent) = (active.be.clone(), st.base.parent_id.clone());
        let (gdrop, gs) = (genre.clone(), genres.clone());
        bg(move || be.genres(parent.as_deref()).unwrap_or_default(), move |names| {
            let mut all = vec!["All genres".to_string()];
            all.extend(names.iter().cloned());
            gdrop.set_model(Some(&gtk::StringList::new(&all.iter().map(String::as_str).collect::<Vec<_>>())));
            *gs.borrow_mut() = names;
        });
    }
    f(true);
}

/// The "Browse" entry: one button per video library.
pub fn push_browse_menu(app: &Rc<App>, anchor: &gtk::Widget) {
    let _ = anchor;
    let Some(a) = app.backend() else { return };
    let (be, app2) = (a.be.clone(), app.clone());
    bg(move || be.libraries().unwrap_or_default(), move |libs| {
        let d = adw::AlertDialog::new(Some("Browse"), Some("Pick a library"));
        let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
        for l in libs {
            let b = gtk::Button::with_label(&l.name);
            let (a3, name, id, ty, dlg) = (app2.clone(), l.name.clone(), l.id.clone(), l.collection_type.clone(), d.clone());
            b.connect_clicked(move |_| {
                dlg.close();
                let kinds = match ty.as_str() {
                    "tvshows" => vec![ItemKind::Series],
                    "musicvideos" => vec![ItemKind::MusicVideo],
                    "homevideos" => vec![ItemKind::Video],
                    _ => vec![ItemKind::Movie],
                };
                push_library(&a3, &name, ItemQuery { parent_id: Some(id.clone()), kinds, ..Default::default() }, true);
            });
            col.append(&b);
        }
        // Live TV extras: shown for every server; they explain themselves when there is no tuner.
        for (label, scheduled) in [("Recordings", false), ("Scheduled recordings", true)] {
            let b = gtk::Button::with_label(label);
            let (a3, dlg) = (app2.clone(), d.clone());
            b.connect_clicked(move |_| {
                dlg.close();
                if scheduled { super::dvr_page::push_scheduled(&a3) } else { super::dvr_page::push_recordings(&a3) }
            });
            col.append(&b);
        }
        d.set_extra_child(Some(&col));
        d.add_response("close", "Close");
        d.present(Some(&app2.window));
    });
}
