//! Server picker (Network Neighbourhood + manual) and sign-in.

use super::{bg, widgets, Active, App};
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use nv::auth::{self, Connect};
use nv::places::{self, Candidate, Origin};
use std::rc::Rc;
use std::sync::Arc;

/// Sign in as another user of the current server (the profile switcher).
pub fn switch_user(app: &Rc<App>, username: &str) {
    let Some(a) = app.backend() else { return };
    let mut cand = a.cand.clone();
    cand.username = username.to_string();
    try_connect(app, cand, None, app.window.clone().upcast());
}

pub fn push_servers(app: &Rc<App>) {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.set_margin_start(24);
    list.set_margin_end(24);

    let status = adw::StatusPage::new();
    status.set_icon_name(Some("video-display-symbolic"));
    status.set_title("Neighbourhood Video");
    status.set_description(Some("Pick a media server on your network."));
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.append(&status);
    content.append(&list);
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(640);
    clamp.set_child(Some(&content));
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&clamp));

    let header = adw::HeaderBar::new();
    let add = gtk::Button::from_icon_name("list-add-symbolic");
    add.set_tooltip_text(Some("Add a server"));
    header.pack_start(&add);
    let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
    refresh.set_tooltip_text(Some("Look again"));
    header.pack_end(&refresh);
    // Offline: the downloads are playable without any server.
    let offline_btn = gtk::Button::with_label("Downloads");
    offline_btn.set_tooltip_text(Some("Watch what you downloaded, no server needed"));
    let a = app.clone();
    offline_btn.connect_clicked(move |_| super::downloads_page::push_downloads(&a));
    header.pack_end(&offline_btn);
    let dlna_btn = gtk::Button::with_label("DLNA");
    dlna_btn.set_tooltip_text(Some("Browse DLNA / UPnP media servers (MiniDLNA, Plex, Serviio…)"));
    let a = app.clone();
    dlna_btn.connect_clicked(move |_| super::dlna_page::push_servers(&a));
    header.pack_end(&dlna_btn);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&scroller));
    let page = adw::NavigationPage::new(&tv, "Servers");
    page.set_tag(Some("servers"));
    app.nav.push(&page);

    let reload: Rc<dyn Fn()> = {
        let (app, list) = (app.clone(), list.clone());
        Rc::new(move || fill(&app, &list))
    };
    reload();
    let r = reload.clone();
    refresh.connect_clicked(move |_| r());
    let (app2, r2) = (app.clone(), reload.clone());
    add.connect_clicked(move |_| add_dialog(&app2, r2.clone()));
}

fn fill(app: &Rc<App>, list: &gtk::ListBox) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    list.append(&widgets::spinner_page("Looking for servers…"));
    let (app, list) = (app.clone(), list.clone());
    // Network Neighbourhood does the scanning; this only asks it (W712).
    bg(places::discover, move |found| {
        while let Some(c) = list.first_child() {
            list.remove(&c);
        }
        if found.is_empty() {
            list.append(&widgets::state_view("network-server-symbolic", "No servers found", "Add one with the + button, or let Network Neighbourhood scan your network.", None));
        }
        // Developer hook (debug builds only): sign in to the first saved server with a password from a file.
        #[cfg(debug_assertions)]
        if let (Ok(f), Some(first)) = (std::env::var("NV_DEV_PASSWORD_FILE"), found.iter().find(|c| c.origin == Origin::Saved)) {
            if let Ok(pw) = std::fs::read_to_string(f) {
                try_connect(&app, first.clone(), Some(pw.trim_end_matches(['\n', '\r']).to_string()), list.clone().upcast());
            }
        }
        for c in found {
            list.append(&row(&app, c));
        }
    });
}

fn row(app: &Rc<App>, c: Candidate) -> adw::ActionRow {
    let r = adw::ActionRow::new();
    r.set_title(&c.name);
    let origin = match c.origin {
        Origin::Saved => "Saved in Network Neighbourhood",
        Origin::Discovered => "Found on your network",
        Origin::Manual => "Added here",
    };
    r.set_subtitle(&format!("{} · {}", c.kind.label(), origin));
    r.set_activatable(true);
    r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let app = app.clone();
    r.connect_activated(move |row| try_connect(&app, c.clone(), None, row.upcast_ref::<gtk::Widget>().clone()));
    r
}

fn try_connect(app: &Rc<App>, c: Candidate, password: Option<String>, anchor: gtk::Widget) {
    let store_dir = app.store_clone();
    let cand = c.clone();
    let pw = password.clone();
    app.toast(&format!("Connecting to {}…", c.name));
    let app2 = app.clone();
    bg(move || {
        let r = auth::connect(&cand, pw.as_deref(), &store_dir)?;
        // The server's own policy for this user decides the restrictions.
        let restrictions = match &r {
            Connect::Ready(be) => be.client().get(&format!("/Users/{}", be.client().user_id())).ok().map(|u| nv::profiles::Restrictions::from_policy(&u["Policy"])).unwrap_or_default(),
            _ => Default::default(),
        };
        Ok::<_, anyhow::Error>((r, restrictions))
    }, move |res| match res.map(|(r, rs)| (r, rs)) {
        Ok((Connect::Ready(be), restrictions)) => finish_connect(&app2, c.clone(), be, restrictions),
        Ok((Connect::NeedPassword, _)) => password_dialog(&app2, c, anchor),
        Err(e) => {
            let wrong = matches!(e.downcast_ref::<mde_media_core::jellyfin::Error>(), Some(mde_media_core::jellyfin::Error::Unauthorized));
            if wrong && password.is_some() {
                app2.toast("Wrong user name or password");
                password_dialog(&app2, c, anchor);
            } else {
                app2.toast(&format!("Could not connect: {e:#}"));
            }
        }
    });
}

/// Make `be` the active server: remember it, open the control socket, and rebuild Home (the desktop's and, when Lean
/// Back is up, Lean Back's, which was built before any server was chosen).
fn finish_connect(app: &Rc<App>, c: Candidate, be: nv::backend::JellyfinVideo, restrictions: nv::profiles::Restrictions) {
    *app.active.borrow_mut() = Some(Active { cand: c.clone(), be: Arc::new(be), restrictions });
    app.settings.borrow_mut().last_server = Some(c.id.clone());
    app.save_settings();
    // Switching user: drop back to the picker first so Home is rebuilt for this user.
    open_socket(app);
    app.nav.pop_to_tag("servers");
    super::home::push_home(app);
    super::lb::rebuild_home(app);
}

/// Switch to `c` from Lean Back (no keyboard): a saved session or stored password only, never a dialog. When the server
/// needs a password it says so instead; success rebuilds Home for the new server.
pub fn connect_quiet(app: &Rc<App>, c: Candidate) {
    let store = app.store_clone();
    let cand = c.clone();
    app.toast(&format!("Connecting to {}…", c.name));
    let app2 = app.clone();
    bg(move || {
        let r = auth::connect(&cand, None, &store)?;
        let restrictions = match &r {
            Connect::Ready(be) => be.client().get(&format!("/Users/{}", be.client().user_id())).ok().map(|u| nv::profiles::Restrictions::from_policy(&u["Policy"])).unwrap_or_default(),
            _ => Default::default(),
        };
        Ok::<_, anyhow::Error>((r, restrictions))
    }, move |res| match res {
        Ok((Connect::Ready(be), restrictions)) => finish_connect(&app2, c, be, restrictions),
        Ok((Connect::NeedPassword, _)) => app2.toast(&format!("{} needs a password: sign in on the desktop first (Ctrl+L)", c.name)),
        Err(e) => app2.toast(&format!("Could not connect to {}: {e:#}", c.name)),
    });
}

static AUTO_IN_FLIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Lean Back with no server chosen (it was opened directly, or by a remote): sign in to the server used last time, quietly.
/// Only a saved session or stored password is used; there is never a dialog here (a TV has no keyboard), and when it
/// cannot connect Lean Back says "Sign in on the desktop first" as before. One attempt runs at a time.
/// Prefers Video's `last_server`, then the shared MDE-TV registry default (Accounts & Servers).
pub fn auto_connect_last(app: &Rc<App>) {
    if app.backend().is_some() {
        return;
    }
    let last = app.settings.borrow().last_server.clone();
    let registry_url = leanback::keymap_file::config_dir().and_then(|c| {
        let r = leanback::servers::Registry::load_from(&leanback::servers::path(&c));
        r.default_for(leanback::servers::Media::Video).map(|s| s.url.clone())
    });
    if last.is_none() && registry_url.is_none() {
        return;
    }
    if AUTO_IN_FLIGHT.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let store = app.store_clone();
    let app2 = app.clone();
    bg(move || {
        let found = places::discover();
        let cand = last
            .as_ref()
            .and_then(|id| found.iter().find(|c| &c.id == id).cloned())
            .or_else(|| {
                let url = registry_url.as_deref()?;
                let want = url.trim_end_matches('/').to_ascii_lowercase();
                found.iter().find(|c| c.base_url.trim_end_matches('/').to_ascii_lowercase() == want).cloned()
            })
            .or_else(|| {
                // Manual servers.json written by Settings may not appear in NN discover yet.
                places::load_manual().into_iter().find(|c| last.as_ref().is_some_and(|id| &c.id == id) || registry_url.as_ref().is_some_and(|u| c.base_url.trim_end_matches('/').eq_ignore_ascii_case(u.trim_end_matches('/'))))
            })?;
        match auth::connect(&cand, None, &store).ok()? {
            Connect::Ready(be) => {
                let restrictions = be.client().get(&format!("/Users/{}", be.client().user_id())).ok().map(|u| nv::profiles::Restrictions::from_policy(&u["Policy"])).unwrap_or_default();
                Some((cand, be, restrictions))
            }
            Connect::NeedPassword => None,
        }
    }, move |res| {
        AUTO_IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst);
        // Someone may have signed in by hand while this ran: never replace their choice.
        if app2.backend().is_some() {
            return;
        }
        match res {
            Some((cand, be, restrictions)) => finish_connect(&app2, cand, be, restrictions),
            None => app2.toast("Could not reconnect: choose a server in Settings \u{b7} Accounts, or sign in on the desktop (Ctrl+L)"),
        }
    });
}

fn password_dialog(app: &Rc<App>, c: Candidate, anchor: gtk::Widget) {
    let d = adw::AlertDialog::new(Some(&format!("Sign in to {}", c.name)), Some(&c.base_url));
    let user = gtk::Entry::builder().placeholder_text("User name").text(&c.username).build();
    let pass = gtk::PasswordEntry::builder().placeholder_text("Password").show_peek_icon(true).build();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
    col.append(&user);
    col.append(&pass);
    d.set_extra_child(Some(&col));
    d.add_responses(&[("cancel", "Cancel"), ("ok", "Sign in")]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    let app2 = app.clone();
    let (u, p) = (user.clone(), pass.clone());
    d.connect_response(None, move |_, id| {
        if id == "ok" {
            let mut c2 = c.clone();
            c2.username = u.text().to_string();
            try_connect(&app2, c2, Some(p.text().to_string()), anchor.clone());
        }
    });
    d.present(Some(&app.window));
}

fn add_dialog(app: &Rc<App>, reload: Rc<dyn Fn()>) {
    let d = adw::AlertDialog::new(Some("Add a server"), Some("Jellyfin address, for example 192.168.1.20:8096"));
    let url = gtk::Entry::builder().placeholder_text("Address").build();
    let name = gtk::Entry::builder().placeholder_text("Name (optional)").build();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
    col.append(&url);
    col.append(&name);
    d.set_extra_child(Some(&col));
    d.add_responses(&[("cancel", "Cancel"), ("ok", "Add")]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.connect_response(None, move |_, id| {
        if id != "ok" || url.text().trim().is_empty() {
            return;
        }
        let base = mde_media_core::jellyfin::normalize_http_url(url.text().as_str());
        let mut list = places::load_manual();
        list.push(Candidate {
            id: format!("manual:{base}"),
            name: if name.text().is_empty() { base.clone() } else { name.text().to_string() },
            kind: mde_media_core::model::BackendKind::Jellyfin,
            base_url: base,
            username: String::new(),
            origin: Origin::Manual,
            credential_file: String::new(),
            credential_scope: String::new(),
            reachable: None,
        });
        let _ = places::save_manual(&list);
        reload();
    });
    d.present(Some(&app.window));
}

/// Hold the server socket so other Jellyfin clients can control this app and SyncPlay can reach it.
/// Quietly skipped for servers it cannot reach this way (https).
pub fn open_socket(app: &Rc<App>) {
    let Some(a) = app.backend() else { return };
    let c = a.be.client().clone();
    let app2 = app.clone();
    bg(move || {
        let rx = nv::ws::connect(c.base(), c.token(), &nv::auth::client_info().device_id).ok();
        if rx.is_some() {
            // Tell the server we can be controlled (this is what lists us as a cast target).
            let _ = c.post_json("/Sessions/Capabilities/Full", serde_json::json!({"PlayableMediaTypes": ["Video"], "SupportedCommands": [], "SupportsMediaControl": true}));
        }
        rx
    }, move |rx| {
        *app2.socket_rx.borrow_mut() = rx;
    });
}
