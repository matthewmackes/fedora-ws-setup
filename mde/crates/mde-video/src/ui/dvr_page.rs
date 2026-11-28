//! DVR pages: scheduled recordings (with cancel) and finished recordings (W771).

use super::{bg, widgets, App};
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use nv::dvr;
use std::rc::Rc;

fn page(title: &str, content: &impl IsA<gtk::Widget>) -> adw::NavigationPage {
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(content));
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&scroller));
    adw::NavigationPage::new(&tv, title)
}

/// Scheduled recordings, soonest first, each with a Cancel button.
pub fn push_scheduled(app: &Rc<App>) {
    let Some(a) = app.backend() else { return };
    let col = gtk::Box::new(gtk::Orientation::Vertical, 12);
    col.set_margin_start(24);
    col.set_margin_end(24);
    col.set_margin_top(12);
    col.append(&widgets::spinner_page("Loading…"));
    app.nav.push(&page("Scheduled recordings", &col));
    let (client, app2, col2) = (a.be.client().clone(), app.clone(), col.clone());
    let c2 = client.clone();
    bg(move || dvr::timers(&c2).map_err(|e| format!("{e:#}")), move |res| {
        while let Some(c) = col2.first_child() {
            col2.remove(&c);
        }
        match res {
            Err(e) => col2.append(&widgets::state_view("dialog-error-symbolic", "Could not load", &e, None)),
            Ok(t) if t.is_empty() => col2.append(&widgets::state_view("media-record-symbolic", "Nothing scheduled", "Recordings you schedule from the TV guide appear here. This needs a server with a TV tuner.", None)),
            Ok(timers) => {
                let list = gtk::ListBox::new();
                list.add_css_class("boxed-list");
                list.set_selection_mode(gtk::SelectionMode::None);
                let offset = chrono::Local::now().offset().local_minus_utc();
                for t in timers {
                    let row = adw::ActionRow::new();
                    row.set_title(&gtk::glib::markup_escape_text(&t.name));
                    row.set_subtitle(&gtk::glib::markup_escape_text(&format!("{} · {}{}", dvr::when_label(&t, offset), t.channel, if t.series_timer_id.is_some() { " · series" } else { "" })));
                    let cancel = gtk::Button::with_label("Cancel");
                    cancel.set_valign(gtk::Align::Center);
                    let (cl, id, r2, app3) = (client.clone(), t.id.clone(), row.clone(), app2.clone());
                    cancel.connect_clicked(move |b| {
                        b.set_sensitive(false);
                        let (cl, id, r3, app4) = (cl.clone(), id.clone(), r2.clone(), app3.clone());
                        bg(move || dvr::cancel(&cl, &id).map_err(|e| format!("{e:#}")), move |res| match res {
                            Ok(()) => {
                                r3.set_sensitive(false);
                                app4.toast("Recording cancelled");
                            }
                            Err(e) => app4.toast(&format!("Could not cancel: {e}")),
                        });
                    });
                    row.add_suffix(&cancel);
                    list.append(&row);
                }
                col2.append(&list);
            }
        }
    });
}

/// Finished recordings as a card grid.
pub fn push_recordings(app: &Rc<App>) {
    let Some(a) = app.backend() else { return };
    let grid = gtk::FlowBox::new();
    grid.set_selection_mode(gtk::SelectionMode::None);
    grid.set_column_spacing(12);
    grid.set_row_spacing(16);
    grid.set_margin_start(24);
    grid.set_margin_end(24);
    grid.set_margin_top(12);
    grid.set_valign(gtk::Align::Start);
    let status = gtk::Label::new(Some("Loading…"));
    status.add_css_class("nv-dim");
    let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
    col.append(&grid);
    col.append(&status);
    app.nav.push(&page("Recordings", &col));
    let (client, app2) = (a.be.client().clone(), app.clone());
    bg(move || dvr::recordings(&client).map_err(|e| format!("{e:#}")), move |res| match res {
        Err(e) => status.set_text(&format!("Could not load: {e}")),
        Ok(items) => {
            status.set_text(if items.is_empty() { "No recordings yet" } else { "" });
            for it in &items {
                grid.append(&widgets::card(&app2, it));
            }
        }
    });
}
