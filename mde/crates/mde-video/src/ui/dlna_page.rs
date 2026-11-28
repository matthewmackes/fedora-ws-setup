//! DLNA / UPnP media servers: pick one, browse its folders, play a video (W711). Read-only.

use super::{bg, widgets, App};
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use nv::dlna::{self, DlnaEntry, MediaServer};
use nv::model::*;
use std::rc::Rc;
use std::time::Duration;

const PAGE: u32 = 100;

fn page_with(title: &str, content: &impl IsA<gtk::Widget>) -> adw::NavigationPage {
    let scroller = gtk::ScrolledWindow::new();
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(760);
    clamp.set_child(Some(content));
    scroller.set_child(Some(&clamp));
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&scroller));
    adw::NavigationPage::new(&tv, title)
}

/// The list of DLNA servers found on the network.
pub fn push_servers(app: &Rc<App>) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 12);
    col.set_margin_start(24);
    col.set_margin_end(24);
    col.set_margin_top(12);
    col.append(&widgets::spinner_page("Looking for DLNA media servers…"));
    app.nav.push(&page_with("DLNA servers", &col));
    let (app2, col2) = (app.clone(), col.clone());
    bg(|| dlna::discover(Duration::from_secs(4)), move |servers| {
        while let Some(c) = col2.first_child() {
            col2.remove(&c);
        }
        if servers.is_empty() {
            col2.append(&widgets::state_view("network-server-symbolic", "No DLNA servers found", "None answered on this network. Servers such as MiniDLNA, Plex and Serviio appear here.", None));
            return;
        }
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        for s in servers {
            let row = adw::ActionRow::new();
            row.set_title(&gtk::glib::markup_escape_text(&s.name));
            row.set_subtitle(&gtk::glib::markup_escape_text(&s.location));
            row.set_activatable(true);
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let (a, srv) = (app2.clone(), s.clone());
            row.connect_activated(move |_| push_folder(&a, &srv, "0", &srv.name));
            list.append(&row);
        }
        col2.append(&list);
    });
}

fn video_item(s: &MediaServer, e: &DlnaEntry) -> Item {
    Item {
        id: format!("dlna:{}", e.id),
        backend_id: "dlna".into(),
        kind: ItemKind::Video,
        title: e.title.clone(),
        runtime_secs: e.duration_secs,
        overview: format!("From {}", s.name),
        ..Default::default()
    }
}

fn plan(e: &DlnaEntry) -> Option<PlaybackPlan> {
    Some(PlaybackPlan {
        item_id: format!("dlna:{}", e.id),
        media_source_id: e.id.clone(),
        method: PlayMethod::DirectPlay,
        url: e.url.clone()?,
        audio_url: None,
        container: e.mime.as_deref().and_then(|m| m.split('/').nth(1)).map(str::to_string),
        play_session_id: String::new(),
        audio: vec![],
        subtitles: e.subtitle_url.iter().map(|u| SubTrack { index: 0, title: "Subtitles".into(), codec: "srt".into(), is_text: true, external_url: Some(u.clone()), ..Default::default() }).collect(),
        runtime_secs: e.duration_secs,
        transcode_reasons: vec![],
    })
}

/// One folder of a server: sub-folders open, videos play.
pub fn push_folder(app: &Rc<App>, server: &MediaServer, id: &str, title: &str) {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let status = gtk::Label::new(Some("Loading…"));
    status.add_css_class("nv-dim");
    let col = gtk::Box::new(gtk::Orientation::Vertical, 12);
    col.set_margin_start(24);
    col.set_margin_end(24);
    col.set_margin_top(12);
    col.append(&list);
    col.append(&status);
    app.nav.push(&page_with(title, &col));

    let (app2, srv, oid) = (app.clone(), server.clone(), id.to_string());
    let (srv2, oid2) = (srv.clone(), oid.clone());
    bg(move || dlna::browse(&srv2, &oid2, 0, PAGE).map_err(|e| format!("{e:#}")), move |res| match res {
        Err(e) => status.set_text(&format!("Could not open this folder: {e}")),
        Ok((entries, total)) => {
            status.set_text(&if entries.is_empty() { "Empty".to_string() } else if (entries.len() as u32) < total { format!("Showing {} of {total}", entries.len()) } else { String::new() });
            for e in entries {
                if !e.is_container && !e.is_video() {
                    continue;
                }
                let row = adw::ActionRow::new();
                row.set_title(&gtk::glib::markup_escape_text(&e.title));
                row.set_activatable(true);
                if e.is_container {
                    row.set_subtitle(&e.child_count.map(|c| format!("{c} items")).unwrap_or_default());
                    row.add_prefix(&gtk::Image::from_icon_name("folder-symbolic"));
                    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                    let (a, s, id, t) = (app2.clone(), srv.clone(), e.id.clone(), e.title.clone());
                    row.connect_activated(move |_| push_folder(&a, &s, &id, &t));
                } else {
                    let meta = [e.duration_secs.map(|d| nv::session::format_clock(d)), e.resolution.clone(), e.size.map(|b| format!("{} MB", b / 1_000_000))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                    row.set_subtitle(&meta);
                    row.add_prefix(&gtk::Image::from_icon_name("video-x-generic-symbolic"));
                    row.add_suffix(&gtk::Image::from_icon_name("media-playback-start-symbolic"));
                    let (a, s, en) = (app2.clone(), srv.clone(), e.clone());
                    row.connect_activated(move |_| match plan(&en) {
                        Some(p) => super::player_page::begin_local(&a, video_item(&s, &en), p, 0),
                        None => a.toast("This entry has no playable address"),
                    });
                }
                list.append(&row);
            }
        }
    });
}
