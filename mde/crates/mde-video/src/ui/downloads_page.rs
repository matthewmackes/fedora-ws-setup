//! Downloads: the Download button on a title, the Downloads page, and offline playback (W785–W787).

use super::{widgets, App};
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use nv::downloads::{fetch_resumable, plan_eviction, Fetch, Stored};
use nv::model::*;
use nv::offline;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

fn root(app: &Rc<App>) -> std::path::PathBuf {
    app.settings.borrow().download_path()
}

fn human(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else {
        format!("{} MB", bytes / 1_000_000)
    }
}

/// Space this title will probably need: the server's bitrate × runtime, else 2 GB.
pub fn estimate_bytes(it: &Item) -> u64 {
    match (it.media.bitrate, it.runtime_secs) {
        (Some(b), Some(r)) if b > 0 && r > 0 => b / 8 * r,
        _ => 2_000_000_000,
    }
}

/// The Download button for the detail page: Download → progress (click to pause) → Downloaded (click to remove).
pub fn download_button(app: &Rc<App>, it: &Item) -> gtk::Button {
    let btn = gtk::Button::new();
    btn.add_css_class("nv-secondary");
    let have = offline::is_downloaded(&root(app), &it.id);
    btn.set_label(if have { "✓  Downloaded" } else { "⬇  Download" });
    let busy = Rc::new(std::cell::Cell::new(false));
    let cancel = Arc::new(AtomicBool::new(false));
    let (app2, it2) = (app.clone(), it.clone());
    btn.connect_clicked(move |b| {
        if busy.get() {
            cancel.store(true, Ordering::Relaxed);
            return;
        }
        let dir = root(&app2);
        if offline::is_downloaded(&dir, &it2.id) {
            let _ = offline::delete(&dir, &it2.id);
            b.set_label("⬇  Download");
            app2.toast("Download removed");
            return;
        }
        let Some(a) = app2.backend() else { return };
        // Make room first: evict watched-then-oldest downloads, never in-progress or pinned ones.
        let cap = app2.settings.borrow().download_cap_gb as u64 * 1_000_000_000;
        let stored: Vec<Stored> = offline::scan(&dir).iter().map(|d| Stored { id: d.item.id.clone(), bytes: d.bytes, downloaded_at: d.at, watched: d.item.played, in_progress: d.item.resume_secs > 0 && !d.item.played, pinned: false }).collect();
        match plan_eviction(&stored, cap, estimate_bytes(&it2)) {
            Ok(ids) => {
                for id in &ids {
                    let _ = offline::delete(&dir, id);
                }
                if !ids.is_empty() {
                    app2.toast(&format!("Removed {} old download(s) to make room", ids.len()));
                }
            }
            Err(e) => {
                app2.toast(&match e {
                    nv::downloads::EvictionError::TooBigForCap => "This is bigger than your download limit (Settings)".to_string(),
                    nv::downloads::EvictionError::NotEnoughSpace { short_by } => format!("Not enough room under your download limit: {} short", human(short_by)),
                });
                return;
            }
        }
        let _ = offline::save_meta(&dir, &it2);
        let c = a.be.client();
        let url = format!("{}/Items/{}/Download?api_key={}", c.base(), it2.id, c.token());
        let dest = offline::media_path(&dir, &it2.id, it2.media.container.as_deref());
        let (got, total, finished) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)), Arc::new(parking_lot::Mutex::new(None::<Result<Fetch, String>>)));
        busy.set(true);
        cancel.store(false, Ordering::Relaxed);
        {
            let (got, total, finished, cancel) = (got.clone(), total.clone(), finished.clone(), cancel.clone());
            std::thread::spawn(move || {
                let r = fetch_resumable(&url, &dest, |g, t| {
                    got.store(g, Ordering::Relaxed);
                    total.store(t.unwrap_or(0), Ordering::Relaxed);
                }, || cancel.load(Ordering::Relaxed))
                .map_err(|e| format!("{e:#}"));
                *finished.lock() = Some(r);
            });
        }
        app2.toast(&format!("Downloading {}…", it2.display_title()));
        let title = it2.display_title();
        let (b2, busy2, app3, weak) = (b.clone(), busy.clone(), app2.clone(), b.downgrade());
        glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            if weak.upgrade().is_none() {
                return glib::ControlFlow::Break;
            }
            match finished.lock().take() {
                None => {
                    let (g, t) = (got.load(Ordering::Relaxed), total.load(Ordering::Relaxed));
                    b2.set_label(&if t > 0 { format!("Downloading {}%  (click to pause)", g * 100 / t) } else { format!("Downloading {}…", human(g)) });
                    glib::ControlFlow::Continue
                }
                Some(res) => {
                    busy2.set(false);
                    match res {
                        Ok(Fetch::Done { .. }) => {
                            b2.set_label("✓  Downloaded");
                            nv::notify::send("Download finished", &title);
                            app3.toast("Download finished. It will play without the server");
                        }
                        Ok(Fetch::Cancelled { .. }) => {
                            b2.set_label("⬇  Resume download");
                            app3.toast("Download paused");
                        }
                        Err(e) => {
                            b2.set_label("⬇  Resume download");
                            app3.toast(&format!("Download stopped: {e}"));
                        }
                    }
                    glib::ControlFlow::Break
                }
            }
        });
    });
    btn
}

/// The Downloads page: everything on disk, playable with the network off.
pub fn push_downloads(app: &Rc<App>) {
    let dir = root(app);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.set_margin_start(24);
    list.set_margin_end(24);
    list.set_margin_top(12);
    let status = adw::StatusPage::new();
    status.set_icon_name(Some("folder-download-symbolic"));
    status.set_title("Downloads");
    let col = gtk::Box::new(gtk::Orientation::Vertical, 12);
    col.append(&status);
    col.append(&list);
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(720);
    clamp.set_child(Some(&col));
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&clamp));
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&scroller));
    let page = adw::NavigationPage::new(&tv, "Downloads");
    app.nav.push(&page);

    let fill: Rc<dyn Fn()> = Rc::new({
        let (app, list, status, dir) = (app.clone(), list.clone(), status.clone(), dir.clone());
        move || {
            while let Some(c) = list.first_child() {
                list.remove(&c);
            }
            let all = offline::scan(&dir);
            status.set_description(Some(&if all.is_empty() {
                "Nothing downloaded yet. Open a title and choose Download.".to_string()
            } else {
                format!("{} title(s), {} · limit {} GB", all.len(), human(all.iter().map(|d| d.bytes).sum()), app.settings.borrow().download_cap_gb)
            }));
            for d in all {
                let row = adw::ActionRow::new();
                row.set_title(&gtk::glib::markup_escape_text(&d.item.display_title()));
                row.set_subtitle(&format!("{} · {}", human(d.bytes), widgets::meta_line(&d.item)));
                let play = gtk::Button::from_icon_name("media-playback-start-symbolic");
                play.set_valign(gtk::Align::Center);
                play.set_tooltip_text(Some("Play"));
                let (a, dl) = (app.clone(), d.clone());
                play.connect_clicked(move |_| play_offline(&a, &dl));
                let del = gtk::Button::from_icon_name("user-trash-symbolic");
                del.set_valign(gtk::Align::Center);
                del.set_tooltip_text(Some("Delete this download"));
                let (id, dir2) = (d.item.id.clone(), dir.clone());
                let again: Rc<std::cell::RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(std::cell::RefCell::new(None));
                let again2 = again.clone();
                del.connect_clicked(move |_| {
                    let _ = offline::delete(&dir2, &id);
                    if let Some(f) = again2.borrow().as_ref() {
                        f();
                    }
                });
                // Row buttons refresh through the page-level closure installed below.
                OFFLINE_REFRESH.with(|r| *again.borrow_mut() = r.borrow().clone());
                row.add_suffix(&play);
                row.add_suffix(&del);
                list.append(&row);
            }
        }
    });
    OFFLINE_REFRESH.with(|r| *r.borrow_mut() = Some(fill.clone()));
    fill();
}

thread_local! {
    static OFFLINE_REFRESH: std::cell::RefCell<Option<Rc<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
}

/// Play a file from disk with no server involved.
pub fn play_offline(app: &Rc<App>, d: &offline::Downloaded) {
    super::player_page::begin_local(app, offline::offline_item(d), offline::plan_for(d), d.item.resume_secs);
}

/// A shelf of downloads for Home (hidden when there are none).
pub fn shelf(app: &Rc<App>) -> Option<gtk::Box> {
    let items: Vec<Item> = offline::scan(&root(app)).iter().map(offline::offline_item).collect();
    widgets::shelf(app, "Downloaded", &items)
}
