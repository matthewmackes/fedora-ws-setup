//! "Watch together": join a SyncPlay group or start one with this title (W765).

use super::{bg, widgets, App};
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use nv::model::Item;
use nv::syncplay;
use std::rc::Rc;

pub fn open(app: &Rc<App>, item: &Item) {
    let Some(a) = app.backend() else { return };
    let d = adw::Dialog::new();
    d.set_title("Watch together");
    d.set_content_width(460);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
    col.set_margin_start(16);
    col.set_margin_end(16);
    col.set_margin_top(12);
    col.set_margin_bottom(16);
    let info = widgets::label("Everyone in a group sees the same moment: pause, play and seek are shared.", &["nv-dim"]);
    info.set_wrap(true);
    col.append(&info);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    col.append(&list);
    let status = gtk::Label::new(Some("Looking for groups…"));
    status.add_css_class("nv-dim");
    col.append(&status);

    let me = a.cand.username.clone();
    let new_btn = gtk::Button::with_label(&format!("Start a group and play “{}”", item.display_title()));
    new_btn.add_css_class("suggested-action");
    let (client, item2, d2, app2) = (a.be.client().clone(), item.clone(), d.clone(), app.clone());
    new_btn.connect_clicked(move |_| {
        d2.close();
        let (c, it, app3) = (client.clone(), item2.clone(), app2.clone());
        let name = format!("{me}'s group");
        bg(move || syncplay::create(&c, &name).and_then(|_| syncplay::set_queue(&c, &it.id, 0.0)).map_err(|e| format!("{e:#}")), move |r| if let Err(e) = r {
            app3.toast(&format!("Could not start a group: {e}"));
        });
    });
    col.append(&new_btn);
    if app.group.borrow().is_some() {
        let leave = gtk::Button::with_label("Leave the current group");
        let (c, d3, app3) = (a.be.client().clone(), d.clone(), app.clone());
        leave.connect_clicked(move |_| {
            d3.close();
            let (c, app4) = (c.clone(), app3.clone());
            bg(move || syncplay::leave(&c).is_ok(), move |ok| if ok { app4.toast("Left the group") });
        });
        col.append(&leave);
    }
    d.set_child(Some(&col));
    d.present(Some(&app.window));

    let (c, app3, d4) = (a.be.client().clone(), app.clone(), d.clone());
    bg({
        let c = c.clone();
        move || syncplay::list(&c).map_err(|e| format!("{e:#}"))
    }, move |res| match res {
        Err(e) => status.set_text(&format!("Could not list groups: {e}")),
        Ok(groups) => {
            status.set_text(if groups.is_empty() { "No groups yet. Start one below." } else { "Join a group:" });
            for g in groups {
                let row = adw::ActionRow::new();
                row.set_title(&gtk::glib::markup_escape_text(&g.name));
                row.set_subtitle(&format!("{} watching", g.members.len()));
                row.set_activatable(true);
                let (c2, d5, a5, gid) = (c.clone(), d4.clone(), app3.clone(), g.id.clone());
                row.connect_activated(move |_| {
                    d5.close();
                    let (c3, a6, gid2) = (c2.clone(), a5.clone(), gid.clone());
                    bg(move || syncplay::join(&c3, &gid2).map_err(|e| format!("{e:#}")), move |r| if let Err(e) = r {
                        a6.toast(&format!("Could not join: {e}"));
                    });
                });
                list.append(&row);
            }
        }
    });
}
