//! Profile switcher and PIN prompts.

use super::{bg, widgets, App};
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use nv::profiles::{self, PinCheck, PinStore};
use std::rc::Rc;

fn server_key(app: &Rc<App>) -> String {
    app.backend().map(|a| a.cand.base_url).unwrap_or_default()
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Fill the popover with the server's users.
pub fn fill_switcher(app: &Rc<App>, pop: &gtk::Popover) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
    col.set_margin_start(12);
    col.set_margin_end(12);
    col.set_margin_top(12);
    col.set_margin_bottom(12);
    col.set_width_request(240);
    col.append(&widgets::label("Switch profile", &["nv-title-2"]));
    col.append(&widgets::spinner_page("Loading…"));
    pop.set_child(Some(&col));
    let Some(a) = app.backend() else { return };
    let (app2, pop2, base, me) = (app.clone(), pop.clone(), a.cand.base_url.clone(), a.cand.username.clone());
    bg(move || profiles::fetch_public_users(&base).unwrap_or_default(), move |users| {
        let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
        col.set_margin_start(12);
        col.set_margin_end(12);
        col.set_margin_top(12);
        col.set_margin_bottom(12);
        col.set_width_request(240);
        col.append(&widgets::label("Switch profile", &["nv-title-2"]));
        let store = PinStore::load(&profiles::pin_path());
        let key = server_key(&app2);
        if users.is_empty() {
            col.append(&widgets::label("This server hides its user list. Sign out from the server picker to use another account.", &["nv-dim"]));
        }
        for u in users {
            let current = u.name == me;
            let lock = if store.has_pin(&key, &u.name) { "  🔒" } else { "" };
            let b = gtk::Button::with_label(&format!("{}{}{}", u.name, lock, if current { "  ✓" } else { "" }));
            b.add_css_class("flat");
            b.set_sensitive(!current);
            let (a3, p3, name) = (app2.clone(), pop2.clone(), u.name.clone());
            b.connect_clicked(move |_| {
                p3.popdown();
                switch_with_pin(&a3, &name);
            });
            col.append(&b);
        }
        pop2.set_child(Some(&col));
    });
}

/// Switch to `name`, asking for that profile's app PIN first when one is set.
pub fn switch_with_pin(app: &Rc<App>, name: &str) {
    let key = server_key(app);
    if !PinStore::load(&profiles::pin_path()).has_pin(&key, name) {
        super::servers::switch_user(app, name);
        return;
    }
    ask_pin(app, &format!("PIN for {name}"), name, true);
}

/// Prompt for a PIN. `then_switch` signs in as `name` on success; otherwise it just unlocks (Settings).
pub fn ask_pin(app: &Rc<App>, title: &str, name: &str, then_switch: bool) {
    ask_pin_then(app, title, name, Box::new({
        let (a, n) = (app.clone(), name.to_string());
        move || if then_switch { super::servers::switch_user(&a, &n) }
    }));
}

pub fn ask_pin_then(app: &Rc<App>, title: &str, name: &str, on_ok: Box<dyn Fn()>) {
    let d = adw::AlertDialog::new(Some(title), Some("Enter the app PIN."));
    let entry = gtk::PasswordEntry::builder().show_peek_icon(true).build();
    d.set_extra_child(Some(&entry));
    d.add_responses(&[("cancel", "Cancel"), ("ok", "Unlock")]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    let (app2, key, user) = (app.clone(), server_key(app), name.to_string());
    d.connect_response(None, move |_, id| {
        if id != "ok" {
            return;
        }
        let mut store = PinStore::load(&profiles::pin_path());
        let r = store.verify(&key, &user, entry.text().as_str(), now());
        let _ = store.save(&profiles::pin_path());
        match r {
            PinCheck::Ok | PinCheck::NoPin => on_ok(),
            PinCheck::Wrong { attempts_left } => app2.toast(&format!("Wrong PIN. {attempts_left} tries left before a wait")),
            PinCheck::Locked { secs } => app2.toast(&format!("Too many wrong tries. Wait {secs} s")),
        }
    });
    d.present(Some(&app.window));
}

/// Settings → Profile: set or remove this profile's app PIN.
pub fn pin_row(app: &Rc<App>) -> adw::ActionRow {
    let user = app.backend().map(|a| a.cand.username).unwrap_or_default();
    let key = server_key(app);
    let has = PinStore::load(&profiles::pin_path()).has_pin(&key, &user);
    let row = adw::ActionRow::new();
    row.set_title("App PIN");
    row.set_subtitle(if has { "A PIN is needed to switch to this profile" } else { "No PIN: anyone can switch to this profile" });
    let btn = gtk::Button::with_label(if has { "Remove PIN" } else { "Set PIN…" });
    btn.set_valign(gtk::Align::Center);
    let app2 = app.clone();
    btn.connect_clicked(move |b| {
        let key = server_key(&app2);
        let user = app2.backend().map(|a| a.cand.username).unwrap_or_default();
        let mut store = PinStore::load(&profiles::pin_path());
        if store.has_pin(&key, &user) {
            store.remove_pin(&key, &user);
            let _ = store.save(&profiles::pin_path());
            b.set_label("Set PIN…");
            app2.toast("PIN removed");
            return;
        }
        let d = adw::AlertDialog::new(Some("Set an app PIN"), Some("4 to 8 digits. It is stored hashed, never as typed."));
        let e = gtk::PasswordEntry::builder().show_peek_icon(true).build();
        d.set_extra_child(Some(&e));
        d.add_responses(&[("cancel", "Cancel"), ("ok", "Set PIN")]);
        d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        let (a3, b3) = (app2.clone(), b.clone());
        d.connect_response(None, move |_, id| {
            if id != "ok" {
                return;
            }
            let (key, user) = (server_key(&a3), a3.backend().map(|a| a.cand.username).unwrap_or_default());
            let mut store = PinStore::load(&profiles::pin_path());
            match store.set_pin(&key, &user, e.text().as_str()).and_then(|_| store.save(&profiles::pin_path())) {
                Ok(()) => {
                    b3.set_label("Remove PIN");
                    a3.toast("PIN set");
                }
                Err(err) => a3.toast(&format!("{err}")),
            }
        });
        d.present(Some(&app2.window));
    });
    row.add_suffix(&btn);
    row
}
