//! "Optimise this server for streaming": audit, choose, confirm, apply, undo.

use super::{bg, App};
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use nv::tuning::{self, Recommendation, ServerGpu, ServerState, Severity};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Ctx {
    app: Rc<App>,
    dialog: adw::PreferencesDialog,
    state: ServerState,
    gpu: Cell<ServerGpu>,
    recs: RefCell<Vec<Recommendation>>,
    /// One switch per recommendation index (None for advice-only rows).
    switches: RefCell<Vec<Option<adw::SwitchRow>>>,
    list: adw::PreferencesGroup,
    rows: RefCell<Vec<gtk::Widget>>,
    apply_btn: gtk::Button,
}

fn server_key(app: &Rc<App>) -> String {
    app.backend().map(|a| a.cand.base_url).unwrap_or_default()
}

pub fn open(app: &Rc<App>) {
    let Some(active) = app.backend() else {
        app.toast("Connect to a server first");
        return;
    };
    app.toast("Checking the server's settings…");
    let client = active.be.client().clone();
    let app2 = app.clone();
    bg(move || tuning::audit(&client).map_err(|e| format!("{e:#}")), move |res| match res {
        Ok(state) => show(&app2, state),
        Err(e) => app2.toast(&format!("Could not read the server's settings: {e}")),
    });
}

fn show(app: &Rc<App>, state: ServerState) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title("Optimise server");
    let page = adw::PreferencesPage::new();

    let info = adw::PreferencesGroup::new();
    info.set_title("Your server");
    let ver = adw::ActionRow::new();
    ver.set_title(&format!("Jellyfin {}", if state.version.is_empty() { "(unknown version)" } else { &state.version }));
    ver.set_subtitle(if state.is_admin { "You are signed in as an administrator, so settings can be changed." } else { "This account is not an administrator, so settings can only be viewed." });
    info.add(&ver);
    let gpu_row = adw::ComboRow::new();
    gpu_row.set_title("The server's graphics hardware");
    gpu_row.set_subtitle("This app cannot see it. Choosing a type lets it propose hardware acceleration.");
    gpu_row.set_model(Some(&gtk::StringList::new(&["I don't know", "None (CPU only)", "Intel or AMD (VA-API)", "Intel Quick Sync", "NVIDIA"])));
    info.add(&gpu_row);
    page.add(&info);

    let list = adw::PreferencesGroup::new();
    list.set_title("Recommended changes");
    list.set_description(Some("Nothing is changed until you press Apply. A backup of the current settings is saved first, and you can undo."));
    page.add(&list);

    let actions = adw::PreferencesGroup::new();
    let apply_btn = gtk::Button::with_label("Apply selected changes");
    apply_btn.add_css_class("suggested-action");
    apply_btn.add_css_class("pill");
    apply_btn.set_halign(gtk::Align::Center);
    apply_btn.set_sensitive(state.is_admin);
    let undo_btn = gtk::Button::with_label("Undo the last change");
    undo_btn.add_css_class("pill");
    undo_btn.set_halign(gtk::Align::Center);
    let bx = gtk::Box::new(gtk::Orientation::Vertical, 8);
    bx.set_margin_top(6);
    bx.append(&apply_btn);
    bx.append(&undo_btn);
    actions.add(&bx);
    page.add(&actions);
    dialog.add(&page);

    let ctx = Rc::new(Ctx {
        app: app.clone(), dialog: dialog.clone(), state, gpu: Cell::new(ServerGpu::Unknown), recs: RefCell::new(vec![]),
        switches: RefCell::new(vec![]), list, rows: RefCell::new(vec![]), apply_btn: apply_btn.clone(),
    });
    rebuild(&ctx);

    let c = ctx.clone();
    gpu_row.connect_selected_notify(move |r| {
        c.gpu.set(match r.selected() { 1 => ServerGpu::None, 2 => ServerGpu::Vaapi, 3 => ServerGpu::Qsv, 4 => ServerGpu::Nvenc, _ => ServerGpu::Unknown });
        rebuild(&c);
    });
    let c = ctx.clone();
    apply_btn.connect_clicked(move |_| confirm_apply(&c));
    let c = ctx.clone();
    undo_btn.set_sensitive(tuning::latest_backup(&tuning::backup_dir(), &server_key(app)).is_some());
    undo_btn.connect_clicked(move |_| confirm_undo(&c));
    dialog.present(Some(&app.window));
}

/// Recompute and redraw the list (no network: the audit is already in hand).
fn rebuild(c: &Rc<Ctx>) {
    for w in c.rows.borrow_mut().drain(..) {
        c.list.remove(&w);
    }
    let recs = tuning::recommend(&c.state, c.gpu.get());
    let mut switches = Vec::new();
    if recs.is_empty() {
        let r = adw::ActionRow::new();
        r.set_title(if c.state.is_admin { "Nothing to change" } else { "Administrator access is needed to tune the server" });
        r.set_subtitle(if c.state.is_admin { "This server is already set up well for this player." } else { "Sign in with an administrator account to see recommendations." });
        c.list.add(&r);
        c.rows.borrow_mut().push(r.upcast());
    }
    for rec in &recs {
        if rec.changes.is_empty() {
            // Advice only: shown, but there is nothing to apply.
            let r = adw::ActionRow::new();
            r.set_title(&rec.title);
            r.set_subtitle(&rec.why);
            r.set_subtitle_lines(0);
            r.add_prefix(&gtk::Image::from_icon_name("dialog-information-symbolic"));
            c.list.add(&r);
            c.rows.borrow_mut().push(r.upcast());
            switches.push(None);
            continue;
        }
        let exp = adw::ExpanderRow::new();
        exp.set_title(&rec.title);
        exp.set_subtitle(&rec.why);
        exp.set_subtitle_lines(0);
        let sw = adw::SwitchRow::new();
        sw.set_title("Include this change");
        sw.set_active(rec.severity == Severity::Recommended);
        sw.set_sensitive(c.state.is_admin);
        exp.add_row(&sw);
        for ch in &rec.changes {
            let line = adw::ActionRow::new();
            line.set_title(&tuning::describe(ch));
            line.add_css_class("monospace");
            exp.add_row(&line);
        }
        c.list.add(&exp);
        c.rows.borrow_mut().push(exp.upcast());
        switches.push(Some(sw));
    }
    *c.recs.borrow_mut() = recs;
    *c.switches.borrow_mut() = switches;
}

fn selected(c: &Rc<Ctx>) -> Vec<Recommendation> {
    let recs = c.recs.borrow();
    c.switches.borrow().iter().enumerate().filter_map(|(i, s)| s.as_ref().filter(|s| s.is_active()).map(|_| recs[i].clone())).collect()
}

fn confirm_apply(c: &Rc<Ctx>) {
    let sel = selected(c);
    if sel.is_empty() {
        c.app.toast("No changes are selected");
        return;
    }
    let n: usize = sel.iter().map(|r| r.changes.len()).sum();
    let d = adw::AlertDialog::new(Some("Change the server's settings?"), Some(&format!("{n} setting(s) will be changed on this Jellyfin server. A backup is saved first, and \"Undo the last change\" restores it. Other users of the server are affected too.")));
    d.add_responses(&[("cancel", "Cancel"), ("apply", "Apply changes")]);
    d.set_response_appearance("apply", adw::ResponseAppearance::Destructive);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    let c2 = c.clone();
    d.connect_response(None, move |_, id| {
        if id == "apply" {
            do_apply(&c2, sel.clone());
        }
    });
    d.present(Some(&c.dialog));
}

fn do_apply(c: &Rc<Ctx>, sel: Vec<Recommendation>) {
    let Some(active) = c.app.backend() else { return };
    let (client, state, key) = (active.be.client().clone(), c.state.clone(), server_key(&c.app));
    c.apply_btn.set_sensitive(false);
    let c2 = c.clone();
    bg(move || {
        let refs: Vec<&Recommendation> = sel.iter().collect();
        tuning::apply(&client, &key, &state, &refs, &tuning::backup_dir(), chrono::Utc::now().timestamp()).map_err(|e| format!("{e:#}"))
    }, move |res| {
        c2.apply_btn.set_sensitive(c2.state.is_admin);
        match res {
            Ok(done) if done.not_applied.is_empty() => {
                c2.app.toast(&format!("Done: {} setting(s) changed. A backup was saved.", done.changed_keys.len()));
                c2.dialog.close();
            }
            Ok(done) => c2.app.toast(&format!("Changed {}; the server ignored: {}", done.changed_keys.len(), done.not_applied.join(", "))),
            Err(e) => c2.app.toast(&format!("Nothing was changed: {e}")),
        }
    });
}

fn confirm_undo(c: &Rc<Ctx>) {
    let Some(path) = tuning::latest_backup(&tuning::backup_dir(), &server_key(&c.app)) else {
        c.app.toast("There is no backup to restore");
        return;
    };
    let d = adw::AlertDialog::new(Some("Restore the previous settings?"), Some("The server's transcoding settings go back to exactly what they were before the last change."));
    d.add_responses(&[("cancel", "Cancel"), ("undo", "Restore")]);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    let c2 = c.clone();
    d.connect_response(None, move |_, id| {
        if id != "undo" {
            return;
        }
        let Some(active) = c2.app.backend() else { return };
        let (client, path, c3) = (active.be.client().clone(), path.clone(), c2.clone());
        bg(move || tuning::revert(&client, &path).map_err(|e| format!("{e:#}")), move |res| match res {
            Ok(()) => {
                c3.app.toast("Restored the previous server settings");
                c3.dialog.close();
            }
            Err(e) => c3.app.toast(&format!("Could not restore: {e}")),
        });
    });
    d.present(Some(&c.dialog));
}
