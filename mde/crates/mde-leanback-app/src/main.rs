//! `mde-leanback`: the set-top Lean Back host window. The GTK layer is thin: it draws the model and sends keys in.
//!
//!   mde-leanback --selftest    headless checks, prints JSON, exit 0 when ok
//!   mde-leanback --windowed    a normal window instead of fullscreen (development)
//!
//! Home shows the rail (Video, Music, Settings, Power). OK opens Video/Music **in-process**.
//! Back opens Sleep / Restart / Power off. Power commands only run in the set-top session (see `power.rs`).

mod adapters;
mod media;
mod wny_saver;

use adapters::{MusicApp, VideoApp, WnyApp};
use media::HostMedia;
use wny_saver::TourSaver;
use gtk4 as gtk;
use gtk::prelude::*;
use leanback::app::{AppId, LeanbackApp};
use leanback::identity;
use leanback::launch::App;
use leanback::leave::Choice;
use leanback::screen::{Effect, Route};
use leanback::host::startup::{brand_dirs, missing_tiers};
use leanback::host::settings_view::{self, Do};
use leanback::host::state;
use leanback::host::{home, power, Tv};
use leanback::hub::{InputHub, Raw};
use std::sync::{Arc, Mutex};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::rc::Rc;
use std::time::Instant;

/// True when a process whose comm matches the first 15 bytes of `bin` is running for this user.
fn sibling_running(bin: &str) -> bool {
    let want = &bin.as_bytes()[..bin.len().min(15)];
    let Ok(uid) = std::fs::read_to_string("/proc/self/status") else {
        return false;
    };
    let my_uid = uid.lines().find_map(|l| l.strip_prefix("Uid:").and_then(|r| r.split_whitespace().next()).and_then(|s| s.parse::<u32>().ok()));
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return false;
    };
    for ent in dir.flatten() {
        let pid = match ent.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) {
            Some(p) => p,
            None => continue,
        };
        let base = format!("/proc/{pid}");
        if let Some(u) = my_uid {
            let Ok(st) = std::fs::read_to_string(format!("{base}/status")) else { continue };
            let their = st.lines().find_map(|l| l.strip_prefix("Uid:").and_then(|r| r.split_whitespace().next()).and_then(|s| s.parse::<u32>().ok()));
            if their != Some(u) {
                continue;
            }
        }
        let Ok(comm) = std::fs::read(format!("{base}/comm")) else { continue };
        let name = comm.strip_suffix(b"\n").unwrap_or(&comm);
        if name == want {
            return true;
        }
    }
    false
}

fn hosted_apps(restricted: bool) -> Vec<Box<dyn LeanbackApp>> {
    vec![
        Box::new(VideoApp::new(!restricted)),
        Box::new(MusicApp::new()),
        Box::new(WnyApp::new()),
    ]
}

/// Expected settop Home rail (Q5–7 full rail minus Photos; Q8 WNY top-level).
fn expected_rail() -> &'static [&'static str] {
    &["Search", "Movies", "TV", "Live TV", "YouTube", "Music", "Radio", "Podcasts", "WNY Now", "Settings", "Power"]
}

fn build_settop(restricted: bool, appliance: bool, first_boot: bool) -> Tv {
    home::build_with_host(home::host_with(hosted_apps(restricted)), restricted, appliance, first_boot)
}

fn selftest() -> i32 {
    let tv = build_settop(false, true, false);
    let hosts_ok = tv.host_hosts(AppId::Video) && tv.host_hosts(AppId::Music) && tv.host_hosts(AppId::Wny);
    let want: Vec<String> = expected_rail().iter().map(|s| (*s).to_string()).collect();
    let model_ok = tv.depth() == 1 && tv.active() == AppId::Home && tv.home_labels() == want.as_slice() && hosts_ok;
    let media = HostMedia::new();
    let saver = TourSaver::new();
    let dirs = brand_dirs();
    let out = serde_json::json!({
        "ok": model_ok,
        "name": identity::NAME,
        "mpris": media.mpris_name(),
        "model": model_ok,
        "hosted": ["video", "music", "wny"],
        "media_session": true,
        "tour_screensaver": saver.label(),
        "rail": tv.home_labels(),
        "brand_dirs": dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>(),
        "wordmark_missing_tiers": missing_tiers(&dirs),
    });
    println!("{out}");
    if model_ok { 0 } else { 1 }
}

struct Ui {
    tv: RefCell<Tv>,
    rail: gtk::Box,
    panel: gtk::Box,
    status: gtk::Label,
    clock: gtk::Label,
    started: Instant,
    profile: Option<String>,
    /// One pipeline for every input: GTK keys, remotes and gamepads (evdev). De-duplicates a remote that shows up as both.
    hub: RefCell<InputHub>,
    /// The remap file as loaded at start, to tell which raw codes have an action.
    keymap: leanback::action::KeyMap,
    raw: Receiver<Raw>,
    held: RefCell<HashSet<leanback::Action>>,
    /// Where the Settings list started on the last frame (so it scrolls by the least it can).
    scroll_start: Cell<usize>,
    last_state: RefCell<String>,
    /// Messages from privileged actions that finished on a worker thread; shown by the 500 ms timer.
    finished: Arc<Mutex<Vec<String>>>,
    /// The accessibility look's CSS layer on top of the theme, and what it needs to be rebuilt when the look changes.
    idle: RefCell<leanback::idle::Idle>,
    preview: RefCell<leanback::host::preview::Preview>,
    /// A Wi-Fi scan that finished on its worker thread, waiting for the timer to show it.
    scanned: Arc<Mutex<Option<Vec<leanback::host::wifi::Network>>>>,
    kbd: leanback::keyboard_view::KeyboardView,
    win: gtk::ApplicationWindow,
    monitor: Option<(i32, i32)>,
    margins: leanback::host::layout::Margins,
    /// How many list rows fit on this screen.
    visible_rows: usize,
    wallpaper: gtk::Picture,
    scrim: gtk::Box,
    credit: gtk::Label,
    /// A wallpaper is on disk and loaded.
    has_wallpaper: Cell<bool>,
    wp_dir: Option<std::path::PathBuf>,
    /// A download is running / finished (the timer reloads the picture) / when to look again.
    wp_busy: Arc<std::sync::atomic::AtomicBool>,
    wp_done: Arc<std::sync::atomic::AtomicBool>,
    wp_next_check: Cell<i64>,
    /// The owner has the wallpaper switched on (Settings > Display).
    wp_enabled: Cell<bool>,
    /// When the status line was last set (ms), so a message clears itself after a few seconds.
    status_at: Cell<u64>,
    look_css: gtk::CssProvider,
    metrics: leanback::metrics::Metrics,
    /// In-process Video + Music GStreamer pipelines + speaker arbiter.
    media: HostMedia,
    /// WNY tour stop captions for the screensaver.
    tour_saver: RefCell<TourSaver>,
}

fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// The "more above / below" cue the lists show when they scroll.
fn more_cue(up: bool) -> gtk::Label {
    let l = gtk::Label::builder().label(if up { "\u{25B2} more" } else { "\u{25BC} more" }).xalign(0.0).build();
    l.add_css_class("lb-dim");
    l
}

fn row(text: &str, focused: bool) -> gtk::Label {
    // A line too long for the screen (large text, a long title) is cut with an ellipsis, never pushed off the edge.
    let l = gtk::Label::builder().label(text).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
    l.add_css_class("lb-menu-item");
    if focused {
        l.add_css_class("lb-focused");
    }
    l
}

/// A Settings row: the label on the left and its value in a column of its own, so values line up down the page.
fn row2(label: &str, value: &str, focused: bool) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    b.add_css_class("lb-menu-item");
    if focused {
        b.add_css_class("lb-focused");
    }
    let l = gtk::Label::builder().label(label).xalign(0.0).width_request(430).build();
    // A long value is cut with an ellipsis instead of pushing the row past the panel and the safe area.
    let v = gtk::Label::builder().label(value).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(1).build();
    v.add_css_class("lb-dim");
    b.append(&l);
    b.append(&v);
    b
}

impl Ui {
    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn say(&self, msg: &str) {
        self.status.set_text(msg);
        self.status_at.set(self.now_ms());
    }

    /// A status message stays up for six seconds, then goes (it was left on screen indefinitely before).
    /// "Opening Video/Music…" clears as soon as that process is alive so Home does not keep advertising a launch
    /// that already succeeded.
    fn expire_status(&self) {
        let text = self.status.text();
        if text.is_empty() {
            return;
        }
        if let Some(bin) = text.strip_prefix("Opening ").and_then(|rest| {
            let name = rest.trim_end_matches('\u{2026}').trim_end_matches('.');
            match name {
                "Video" => Some("neighbourhood-video"),
                "Music" => Some("neighbourhood-music"),
                _ => None,
            }
        }) {
            if sibling_running(bin) {
                self.status.set_text("");
                return;
            }
        }
        if self.now_ms().saturating_sub(self.status_at.get()) > 6_000 {
            self.status.set_text("");
        }
    }

    fn render(&self) {
        self.draw();
        // The state file changes only when the screen does (cheap to compare, tiny to write).
        let mut snap = state::snapshot(&self.tv.borrow(), &self.status.text());
        // Where the window really is, so a window that does not fill the screen is visible from outside.
        snap["monitor"] = serde_json::json!(self.monitor.map(|(w, h)| format!("{w}x{h}")));
        snap["window"] = serde_json::json!(format!("{}x{}", self.win.width(), self.win.height()));
        let json = snap.to_string();
        if *self.last_state.borrow() != json {
            let _ = std::fs::write(state::runtime_dir().join(state::FILE), &json);
            *self.last_state.borrow_mut() = json;
        }
    }

    fn draw(&self) {
        let tv = self.tv.borrow();
        // The wallpaper shows on Home itself (not in Settings, a prompt, the keyboard or the screensaver).
        let on_home = tv.depth() == 1 && tv.top().route() == Route::Home && self.idle.borrow().state(self.now_ms()) != leanback::idle::IdleState::Screensaver && self.has_wallpaper.get() && self.wp_enabled.get();
        self.wallpaper.set_visible(on_home);
        self.scrim.set_visible(on_home);
        // Labels get a shadow only while the picture is behind them.
        if let Some(root) = self.win.child() {
            if on_home { root.add_css_class("lb-over-wallpaper") } else { root.remove_css_class("lb-over-wallpaper") }
        }
        self.credit.set_visible(on_home && !self.credit.text().is_empty());
        // Screensaver: a quiet dark screen with a big clock, centred, drifting a little each minute so nothing is lit in the
        // same place for long (burn-in), with no rail, status or corner clock.
        if self.idle.borrow().state(self.now_ms()) == leanback::idle::IdleState::Screensaver {
            let now_ms = self.now_ms();
            self.tour_saver.borrow_mut().tick(now_ms);
            let (hh_mm, minute) = match gtk::glib::DateTime::now_local() {
                Ok(now) => (now.format("%H:%M").map(|s| s.to_string()).unwrap_or_default(), now.minute() as u32),
                Err(_) => (String::new(), 0),
            };
            let (dx, dy) = leanback::host::saver::drift(minute);
            self.rail.set_visible(false);
            self.clock.set_visible(false);
            self.status.set_visible(false);
            self.panel.set_halign(gtk::Align::Center);
            self.panel.set_valign(gtk::Align::Center);
            self.panel.set_margin_start(self.margins.gap + dx);
            self.panel.set_margin_top(self.margins.panel_top + dy);
            clear(&self.panel);
            let t = gtk::Label::new(None);
            t.set_markup(&format!("<span font_size=\"110pt\" weight=\"bold\" foreground=\"#8d949e\">{hh_mm}</span>"));
            self.panel.append(&t);
            let stop = gtk::Label::builder().label(self.tour_saver.borrow().label()).build();
            stop.add_css_class("lb-heading");
            self.panel.append(&stop);
            let n = gtk::Label::builder().label(identity::NAME).build();
            n.add_css_class("lb-dim");
            self.panel.append(&n);
            return;
        }
        // Back to the normal layout (the screensaver hid and moved things).
        self.rail.set_visible(true);
        self.clock.set_visible(true);
        self.status.set_visible(true);
        self.panel.set_halign(gtk::Align::Fill);
        self.panel.set_valign(gtk::Align::Fill);
        self.panel.set_margin_start(self.margins.gap);
        self.panel.set_margin_top(self.margins.panel_top);
        // The remote tester: every key and what the TV understood by it.
        if let Some(lines) = tv.keytest_view() {
            clear(&self.rail);
            let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            clear(&self.panel);
            let h = gtk::Label::builder().label("Test your remote").xalign(0.0).build();
            h.add_css_class("lb-heading");
            self.panel.append(&h);
            let hint = gtk::Label::builder().label("Press any button. Press Back twice to leave.").xalign(0.0).build();
            hint.add_css_class("lb-dim");
            self.panel.append(&hint);
            if lines.is_empty() {
                let w = gtk::Label::builder().label("Waiting for a button\u{2026}").xalign(0.0).build();
                w.add_css_class("lb-title");
                self.panel.append(&w);
            }
            for (i, line) in lines.iter().enumerate() {
                let l = gtk::Label::builder().label(line.as_str()).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
                l.add_css_class(if i == 0 { "lb-title" } else { "lb-menu-item" });
                self.panel.append(&l);
            }
            return;
        }
        // Network > VPN: the connections (OK connects or disconnects) and the import from a USB drive.
        for (view, heading) in [(tv.vpn_view(), "VPN"), (tv.vpn_files_view(), "Choose a VPN file to import"), (tv.ports_view(), "Network ports"), (tv.server_pick_view(), "Choose default server")] {
            if let Some((lines, focus)) = view {
                clear(&self.rail);
                let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
                title.add_css_class("lb-title");
                self.rail.append(&title);
                clear(&self.panel);
                let h = gtk::Label::builder().label(heading).xalign(0.0).build();
                h.add_css_class("lb-heading");
                self.panel.append(&h);
                if heading == "VPN" && lines.len() == 1 {
                    let hint = gtk::Label::builder().label("No VPN yet. Put a .conf (WireGuard) or .ovpn (OpenVPN) file on a USB drive and import it.").xalign(0.0).wrap(true).build();
                    hint.add_css_class("lb-dim");
                    self.panel.append(&hint);
                }
                let (start, end) = settings_view::window(lines.len(), focus, self.scroll_start.get(), self.visible_rows);
                self.scroll_start.set(start);
                if start > 0 {
                    self.panel.append(&more_cue(true));
                }
                for (i, line) in lines.iter().enumerate().skip(start).take(end - start) {
                    self.panel.append(&row(line, i == focus));
                }
                if end < lines.len() {
                    self.panel.append(&more_cue(false));
                }
                return;
            }
        }
        // Network > IP address and DNS: automatic or fixed, and the keep-or-revert countdown.
        if let Some((lines, focus)) = tv.net_menu_view() {
            clear(&self.rail);
            let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            clear(&self.panel);
            let h = gtk::Label::builder().label("IP address and DNS").xalign(0.0).build();
            h.add_css_class("lb-heading");
            self.panel.append(&h);
            for (i, line) in lines.iter().enumerate() {
                self.panel.append(&row(line, i == focus));
            }
            return;
        }
        if let Some((lines, focus, left)) = tv.net_keep_view() {
            clear(&self.rail);
            let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            clear(&self.panel);
            let h = gtk::Label::builder().label("Keep these network settings?").xalign(0.0).build();
            h.add_css_class("lb-title");
            self.panel.append(&h);
            let n = gtk::Label::builder().label(format!("Going back to your previous settings in {left} seconds unless you keep these.")).xalign(0.0).wrap(true).build();
            n.add_css_class("lb-dim");
            self.panel.append(&n);
            for (i, line) in lines.iter().enumerate() {
                self.panel.append(&row(line, i == focus));
            }
            return;
        }
        // First boot: the guided checklist.
        if let Some((lines, focus)) = tv.setup_view() {
            clear(&self.rail);
            let title = gtk::Label::builder().label(identity::NAME).xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            clear(&self.panel);
            let h = gtk::Label::builder().label("Set up this TV").xalign(0.0).build();
            h.add_css_class("lb-title");
            self.panel.append(&h);
            let sub = gtk::Label::builder().label("Do these in any order. Press OK on one to start.").xalign(0.0).build();
            sub.add_css_class("lb-dim");
            self.panel.append(&sub);
            for (i, line) in lines.iter().enumerate() {
                self.panel.append(&row(line, i == focus));
            }
            return;
        }
        // Diagnostics: a read-only list of facts.
        if let Some((lines, focus)) = tv.diag_view() {
            clear(&self.rail);
            let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            clear(&self.panel);
            let h = gtk::Label::builder().label("Diagnostics").xalign(0.0).build();
            h.add_css_class("lb-heading");
            self.panel.append(&h);
            let (start, end) = settings_view::window(lines.len(), focus, self.scroll_start.get(), self.visible_rows);
            self.scroll_start.set(start);
            if start > 0 {
                self.panel.append(&more_cue(true));
            }
            for (i, line) in lines.iter().enumerate().skip(start).take(end - start) {
                // "label  value": the label in the first column, the value in the second.
                match line.split_once("  ") {
                    Some((k, v)) if !line.starts_with(' ') => self.panel.append(&row2(k, v, i == focus)),
                    _ => self.panel.append(&row(line.trim_start(), i == focus)),
                }
            }
            if end < lines.len() {
                self.panel.append(&more_cue(false));
            }
            return;
        }
        // The list of Wi-Fi networks.
        if let Some((lines, focus)) = tv.pick_view() {
            clear(&self.rail);
            let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            clear(&self.panel);
            let h = gtk::Label::builder().label("Choose a network").xalign(0.0).build();
            h.add_css_class("lb-heading");
            self.panel.append(&h);
            // Scroll by the least that keeps the focused line visible, like the Settings list.
            let (start, end) = settings_view::window(lines.len(), focus, self.scroll_start.get(), self.visible_rows);
            self.scroll_start.set(start);
            if start > 0 {
                self.panel.append(&more_cue(true));
            }
            for (i, line) in lines.iter().enumerate().skip(start).take(end - start) {
                self.panel.append(&row(line, i == focus));
            }
            if end < lines.len() {
                self.panel.append(&more_cue(false));
            }
            return;
        }
        // The on-screen keyboard (editing a Settings text row).
        if let Some(k) = tv.keyboard() {
            clear(&self.rail);
            let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            clear(&self.panel);
            self.kbd.render(&k.borrow());
            self.panel.append(self.kbd.widget());
            return;
        }
        // Safe mode: the few things that can get the box working again.
        if let Some((labels, focus, note)) = tv.safe_view() {
            clear(&self.rail);
            let title = gtk::Label::builder().label(identity::NAME).xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            clear(&self.panel);
            let h = gtk::Label::builder().label("Safe mode").xalign(0.0).build();
            h.add_css_class("lb-title");
            self.panel.append(&h);
            let why = gtk::Label::builder().label("The TV software stopped several times in a row, so it started here. Choose what to do.").xalign(0.0).wrap(true).build();
            why.add_css_class("lb-dim");
            self.panel.append(&why);
            for (i, label) in labels.iter().enumerate() {
                self.panel.append(&row(label, i == focus));
            }
            if let Some(note) = note {
                let n = gtk::Label::builder().label(note).xalign(0.0).wrap(true).build();
                n.add_css_class("lb-heading");
                self.panel.append(&n);
            }
            return;
        }
        // Choosing a new admin PIN (twice): dots only.
        if let Some(v) = tv.pinset_view() {
            clear(&self.rail);
            let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            clear(&self.panel);
            let h = gtk::Label::builder().label(v.heading).xalign(0.0).build();
            h.add_css_class("lb-heading");
            self.panel.append(&h);
            let dots: String = (0..v.slots).map(|i| if i < v.dots { "\u{25CF}" } else { "\u{25CB}" }).collect::<Vec<_>>().join(" ");
            self.panel.append(&row(&dots, true));
            let pick = gtk::Label::builder().label(format!("Digit: {}   (type digits, or Up/Down then Right to add; OK to continue; Back to delete)", v.picker)).xalign(0.0).wrap(true).build();
            pick.add_css_class("lb-dim");
            self.panel.append(&pick);
            if !v.message.is_empty() {
                let msg = gtk::Label::builder().label(v.message.as_str()).xalign(0.0).build();
                msg.add_css_class("lb-heading");
                self.panel.append(&msg);
            }
            return;
        }
        // The admin PIN: dots only, never the digits.
        if let Some(v) = tv.pin_view() {
            clear(&self.rail);
            let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            clear(&self.panel);
            let h = gtk::Label::builder().label("Enter your PIN").xalign(0.0).build();
            h.add_css_class("lb-heading");
            self.panel.append(&h);
            let dots: String = (0..v.slots).map(|i| if i < v.dots { "\u{25CF}" } else { "\u{25CB}" }).collect::<Vec<_>>().join(" ");
            self.panel.append(&row(&dots, true));
            let hint = if v.can_submit { "OK to confirm   Back to delete" } else { "Type your PIN, or Up/Down to pick a digit and Right to add it" };
            let pick = gtk::Label::builder().label(format!("Digit: {}   ({hint})", v.picker)).xalign(0.0).build();
            pick.add_css_class("lb-dim");
            self.panel.append(&pick);
            if !v.message.is_empty() {
                let msg = gtk::Label::builder().label(v.message.as_str()).xalign(0.0).build();
                msg.add_css_class("lb-heading");
                self.panel.append(&msg);
            }
            return;
        }
        // Settings: the nine categories on the left, the focused category's rows (label and value) on the right.
        if let Some(v) = tv.settings_view_from(self.scroll_start.get(), self.visible_rows) {
            clear(&self.rail);
            let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            for (i, c) in v.categories.iter().enumerate() {
                // While inside the rows the category stays marked, but it is the row that holds the focus.
                self.rail.append(&row(c, i == v.category && !v.in_rows));
            }
            clear(&self.panel);
            let h = gtk::Label::builder().label(v.categories.get(v.category).map(String::as_str).unwrap_or("")).xalign(0.0).build();
            h.add_css_class("lb-heading");
            self.panel.append(&h);
            // Scroll by the least that keeps the focused row on screen; say when there is more above or below.
            self.scroll_start.set(v.shown.0);
            if v.more_above {
                let m = gtk::Label::builder().label("\u{25B2} more").xalign(0.0).build();
                m.add_css_class("lb-dim");
                self.panel.append(&m);
            }
            for (i, (label, value)) in v.rows.iter().enumerate().skip(v.shown.0).take(v.shown.1 - v.shown.0) {
                self.panel.append(&row2(label, value, v.in_rows && i == v.row));
            }
            if v.more_below {
                let m = gtk::Label::builder().label("\u{25BC} more").xalign(0.0).build();
                m.add_css_class("lb-dim");
                self.panel.append(&m);
            }
            if let Ok(now) = gtk::glib::DateTime::now_local() {
                if let Ok(t) = now.format("%H:%M") {
                    self.clock.set_text(&t);
                }
            }
            return;
        }
        // Hosted Video / Music / WNY screens (in-process): host rail + browse_lines from the app screen.
        if tv.depth() > 1 && matches!(tv.active(), AppId::Video | AppId::Music | AppId::Wny) {
            clear(&self.rail);
            let title = gtk::Label::builder().label(identity::NAME).xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            for label in tv.home_labels() {
                let on = match (tv.active(), label.as_str()) {
                    (AppId::Video, "Search" | "Movies" | "TV" | "Live TV" | "YouTube") => true,
                    (AppId::Music, "Music" | "Radio" | "Podcasts") => true,
                    (AppId::Wny, "WNY Now") => true,
                    _ => false,
                };
                self.rail.append(&row(label, on));
            }
            clear(&self.panel);
            let app = tv.active().label();
            let h = gtk::Label::builder().label(app).xalign(0.0).build();
            h.add_css_class("lb-title");
            self.panel.append(&h);
            if let Some((lines, focused)) = tv.top().browse_lines() {
                for (i, line) in lines.iter().enumerate() {
                    self.panel.append(&row(line, focused == Some(i)));
                }
            } else {
                let focus = tv.top().focused().unwrap_or(0);
                let s = gtk::Label::builder()
                    .label(format!("In-process {app} · focus {focus}. Back returns to Home."))
                    .xalign(0.0)
                    .wrap(true)
                    .build();
                s.add_css_class("lb-dim");
                self.panel.append(&s);
            }
            let hint = gtk::Label::builder().label("Back returns to Home.").xalign(0.0).build();
            hint.add_css_class("lb-dim");
            self.panel.append(&hint);
            if let Ok(now) = gtk::glib::DateTime::now_local() {
                if let Ok(t) = now.format("%H:%M") {
                    self.clock.set_text(&t);
                }
            }
            return;
        }
        let on_prompt = tv.top().route() == Route::Other(leanback::leave::ROUTE_KEY.into());
        let focus = tv.top().focused().unwrap_or(0) as usize;
        clear(&self.rail);
        let title = gtk::Label::builder().label(identity::NAME).xalign(0.0).build();
        title.add_css_class("lb-title");
        self.rail.append(&title);
        // On the prompt the rail stays visible, but nothing in it is focused.
        // Only one thing holds the focus: not the rail while the viewer is inside the video shelf either.
        let in_shelf = tv.shelf_view().is_some_and(|(_, f)| f.is_some());
        let rail_focus = if on_prompt || in_shelf { None } else { Some(focus) };
        for (i, label) in tv.home_labels().iter().enumerate() {
            self.rail.append(&row(label, rail_focus == Some(i)));
        }
        clear(&self.panel);
        if on_prompt {
            let h = gtk::Label::builder().label("What would you like to do?").xalign(0.0).build();
            h.add_css_class("lb-heading");
            self.panel.append(&h);
            for (i, c) in Choice::ALL.iter().enumerate() {
                self.panel.append(&row(c.label(), i == focus));
            }
            let hint = gtk::Label::builder().label("Choose with Up and Down. Sleep, Restart and Power off need OK twice.").xalign(0.0).build();
            hint.add_css_class("lb-dim");
            self.panel.append(&hint);
        } else {
            let name = tv.home_labels().get(focus).cloned().unwrap_or_default();
            let h = gtk::Label::builder().label(&name).xalign(0.0).build();
            h.add_css_class("lb-title");
            self.panel.append(&h);
            let sub = match name.as_str() {
                "Search" => "Find movies, shows, music and more. Press OK.",
                "Movies" => "Your movie library. Press OK to open.",
                "TV" => "TV shows and series. Press OK to open.",
                "Live TV" => "Pluto and live channels. Press OK to tune.",
                "YouTube" => "Subscriptions and search. Press OK.",
                "Music" => "Your music library. Press OK to open.",
                "Radio" => "Radio stations. Press OK to open.",
                "Podcasts" => "Podcasts and episodes. Press OK to open.",
                "WNY Now" => "Western New York weather, cameras and tour. Press OK.",
                "Settings" => "Network, display, sound, system and more. Press OK.",
                "Power" => "Sleep, restart or power off. Press OK.",
                "Set up this TV" => "Welcome to MDE Leanback. Press OK to connect to your network and name this TV.",
                _ => "",
            };
            let s = gtk::Label::builder().label(sub).xalign(0.0).wrap(true).build();
            s.add_css_class("lb-dim");
            self.panel.append(&s);
            // The newest videos from the viewer's subscriptions, when the Video app has fetched them: a column the
            // viewer can move into (Right) and open (OK).
            if let Some((lines, focused)) = tv.shelf_view() {
                let h = gtk::Label::builder().label("New from your subscriptions").xalign(0.0).build();
                h.add_css_class("lb-heading");
                self.panel.append(&h);
                for (i, line) in lines.iter().enumerate() {
                    self.panel.append(&row(line, focused == Some(i)));
                }
                if focused.is_none() {
                    let hint = gtk::Label::builder().label("Press Right to choose one").xalign(0.0).build();
                    hint.add_css_class("lb-dim");
                    self.panel.append(&hint);
                }
            }
        }
        if let Ok(now) = gtk::glib::DateTime::now_local() {
            if let Ok(t) = now.format("%H:%M") {
                self.clock.set_text(&t);
            }
        }
    }

    /// Load the cached wallpaper (if any) into the picture and the credit line.
    fn load_wallpaper(&self) {
        let Some(dir) = &self.wp_dir else { return };
        match leanback::host::bing::current(dir) {
            Some((path, meta)) => {
                self.wallpaper.set_filename(Some(&path));
                self.credit.set_text(&meta.credit());
                self.has_wallpaper.set(true);
            }
            None => self.has_wallpaper.set(false),
        }
    }

    /// Keep the wallpaper fresh: look at most every ten minutes (a failed attempt waits half an hour), fetch in the
    /// background when the picture is missing or a day old, and show the new one when it lands. Never blocks the screen.
    fn tick_wallpaper(&self) {
        use std::sync::atomic::Ordering;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        if self.wp_done.swap(false, Ordering::SeqCst) {
            self.load_wallpaper();
        }
        if !self.wp_enabled.get() {
            return; // switched off: nothing is fetched
        }
        let Some(dir) = self.wp_dir.clone() else { return };
        if self.wp_busy.load(Ordering::SeqCst) || now < self.wp_next_check.get() {
            return;
        }
        self.wp_next_check.set(now + 600);
        let fetched = leanback::host::bing::load_meta(&dir).map(|m| m.fetched_at);
        if !leanback::host::bing::needs_refresh(fetched, now) {
            return;
        }
        self.wp_busy.store(true, Ordering::SeqCst);
        let (busy, done) = (self.wp_busy.clone(), self.wp_done.clone());
        std::thread::spawn(move || {
            match leanback::host::bing::fetch(&dir, now) {
                Ok(meta) => {
                    eprintln!("mde-leanback: wallpaper updated: {}", meta.credit());
                    done.store(true, Ordering::SeqCst);
                }
                Err(e) => eprintln!("mde-leanback: wallpaper not updated: {e}"),
            }
            busy.store(false, Ordering::SeqCst);
        });
        // If it failed, look again in half an hour rather than ten minutes.
        self.wp_next_check.set(now + 1800);
    }

    /// Re-read the subscription feed once a minute and hand Home the newest videos.
    fn refresh_shelf(&self) {
        let now_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let mut p = self.preview.borrow_mut();
        let (items, due) = p.video(now_s, 60);
        if due {
            let items = items.to_vec();
            self.tv.borrow_mut().set_shelf(items);
        }
    }

    fn update_clock(&self) {
        if let Ok(now) = gtk::glib::DateTime::now_local() {
            if let Ok(t) = now.format("%H:%M") {
                self.clock.set_text(&t);
            }
        }
    }

    fn run_effects(&self, effects: Vec<Effect>) {
        for e in effects {
            match e {
                Effect::Toast(m) => self.say(&m),
                Effect::Custom(key) => {
                    if let Some(step) = key.strip_prefix("wake:") {
                        // RefreshFacts: redraw with the current time and facts. The rest need the apps and the output/CEC probes
                        // that are not in this window yet (W1195 stays partial); they are logged so a wake is visible in the journal.
                        if step == "RefreshFacts" {
                            self.update_clock();
                        } else {
                            eprintln!("mde-leanback: woke from sleep, step {step} (not connected yet)");
                        }
                        continue;
                    }
                    if key.starts_with("pin-ok:") {
                        // Unlocking Settings or confirming a gated row already applied — never "choose it again".
                        self.say("PIN accepted");
                        continue;
                    }
                    if key == "settings:changed:network.wifi" {
                        if let Some(on) = self.tv.borrow().settings_toggle("network.wifi") {
                            self.run_nmcli_labelled(leanback::host::wifi::radio_args(on), if on { "Wi-Fi is on" } else { "Wi-Fi is off" });
                        }
                        continue;
                    }
                    if key == "settings:run:network.join" {
                        // The scan can take a moment (a rescan when the list is stale): do it on a worker, then show the list.
                        self.say("Looking for networks\u{2026}");
                        let done = self.scanned.clone();
                        std::thread::spawn(move || {
                            let found = leanback::host::wifi::scan();
                            if let Ok(mut q) = done.lock() {
                                *q = Some(found);
                            }
                        });
                        continue;
                    }
                    if key == "priv:run" {
                        if let Some((args, ok)) = self.tv.borrow_mut().take_priv() {
                            self.run_privileged_with(args, ok);
                        }
                        continue;
                    }
                    if key == "net:run" {
                        if let Some((cmds, ok)) = self.tv.borrow_mut().take_net_cmds() {
                            self.run_nmcli_seq(cmds, ok);
                        }
                        continue;
                    }
                    if key == "wifi:join" {
                        if let Some(args) = self.tv.borrow_mut().take_join() {
                            self.run_nmcli(args);
                        }
                        continue;
                    }
                    if key == "settings:run:system.check" {
                        self.say("Checking for updates\u{2026}");
                        let done = self.finished.clone();
                        std::thread::spawn(move || {
                            let msg = match leanback::host::dnfupdate::run_check() {
                                leanback::host::dnfupdate::Check::UpToDate => "Up to date".to_string(),
                                leanback::host::dnfupdate::Check::Available(p) => leanback::host::dnfupdate::summary(&p),
                                leanback::host::dnfupdate::Check::Failed(_) => "Could not check for updates".to_string(),
                            };
                            if let Ok(mut q) = done.lock() {
                                q.push(msg);
                            }
                        });
                        continue;
                    }
                    if key == "settings:run:apps.clear_cache" {
                        self.say(&leanback::host::clearcache::run());
                        continue;
                    }
                    if key == "settings:run:storage.clear_auto" {
                        self.say(&leanback::host::clearcache::run_clear_auto());
                        continue;
                    }
                    if let Some(input) = key.strip_prefix("yt:add-channel:") {
                        self.say("Looking up that channel\u{2026}");
                        let input = input.to_string();
                        let done = self.finished.clone();
                        std::thread::spawn(move || {
                            let msg = match std::process::Command::new("neighbourhood-video").arg("--add-youtube-channel").arg(&input).output() {
                                Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
                                Ok(o) => {
                                    let err = String::from_utf8_lossy(&o.stderr);
                                    err.lines().next().unwrap_or("Could not add that channel").to_string()
                                }
                                Err(_) => "neighbourhood-video is not installed".into(),
                            };
                            if let Ok(mut q) = done.lock() {
                                q.push(if msg.is_empty() { "Channel added".into() } else { msg });
                            }
                        });
                        continue;
                    }
                    if let Some(path) = key.strip_prefix("yt:import-takeout:") {
                        self.say("Importing YouTube subscriptions\u{2026}");
                        let path = path.to_string();
                        let done = self.finished.clone();
                        std::thread::spawn(move || {
                            let msg = match std::process::Command::new("neighbourhood-video").arg("--import-takeout").arg(&path).output() {
                                Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
                                Ok(o) => {
                                    let err = String::from_utf8_lossy(&o.stderr);
                                    err.lines().next().unwrap_or("Import failed").to_string()
                                }
                                Err(_) => "neighbourhood-video is not installed".into(),
                            };
                            if let Ok(mut q) = done.lock() {
                                q.push(if msg.is_empty() { "Subscriptions imported".into() } else { msg });
                            }
                        });
                        continue;
                    }
                    if key == "settings:changed:display.look" {
                        if let Some(i) = self.tv.borrow().settings_choice("display.look") {
                            let look = leanback::host::look::save(leanback::access::Look::from_index(i));
                            self.look_css.load_from_string(&leanback::access::css(&self.metrics, look));
                            self.say(&format!("Text size and contrast: {}", look.label()));
                        }
                        continue;
                    }
                    if let Some(id) = key.strip_prefix("settings:changed:") {
                        // A switch reports 1 / 0, a slider its value.
                        let slider = self.tv.borrow().settings_slider(id).or_else(|| self.tv.borrow().settings_toggle(id).map(|b| b as i32));
                        if id == "display.wallpaper" {
                            self.wp_enabled.set(slider.unwrap_or(1) != 0);
                        }
                        if leanback::host::rowprefs::change(id, slider) {
                            leanback::idle::set_screensaver_minutes(leanback::host::rowprefs::saver_minutes(leanback::host::rowprefs::load().screensaver_secs));
                            continue;
                        }
                    }
                    let toggle = key.strip_prefix("settings:changed:").and_then(|id| self.tv.borrow().settings_toggle(id));
                    if let Some(args) = settings_view::privileged_args(&key, toggle) {
                        self.run_privileged(args);
                        continue;
                    }
                    if key == "pause:music" {
                        // Sibling desktop Music (if any) plus in-process arbiter (Q11).
                        let _ = mde_media_core::control::pause_sibling(3847);
                        match self.media.video_focused() {
                            Some(msg) => self.say(&msg),
                            None => self.say("Music paused"),
                        }
                        continue;
                    }
                    if key == "pause:video" {
                        match self.media.music_focused() {
                            Some(msg) => self.say(&msg),
                            None => self.say("Video paused"),
                        }
                        continue;
                    }
                    if key == "stop:media" {
                        self.say(&self.media.stop_active());
                        continue;
                    }
                    if let Some(uri) = key.strip_prefix("play:video:") {
                        let live = uri.contains(".m3u8") || uri.contains("pluto");
                        match self.media.play_video(uri, live) {
                            Ok(msg) => self.say(&msg),
                            Err(e) => self.say(&e),
                        }
                        continue;
                    }
                    if let Some(uri) = key.strip_prefix("play:music:") {
                        match self.media.play_music(uri) {
                            Ok(msg) => self.say(&msg),
                            Err(e) => self.say(&e),
                        }
                        continue;
                    }
                    if let Some(spec) = key.strip_prefix("tune:") {
                        // Live tile / Pluto: open LiveGuide, claim speakers, play URI when one is known.
                        let fx = self.tv.borrow_mut().open_app_route(AppId::Video, Route::LiveGuide);
                        self.run_effects(fx);
                        let _ = self.media.video_focused();
                        if let Ok(uri) = std::env::var("MDE_LB_LIVE_URI") {
                            match self.media.play_video(&uri, true) {
                                Ok(msg) => self.say(&format!("Tuning {spec} — {msg}")),
                                Err(e) => self.say(&format!("Tuning {spec}: {e}")),
                            }
                        } else {
                            self.say(&format!("Tuning {spec} — buffering…"));
                        }
                        self.render();
                        continue;
                    }
                    if let Some((app, extra)) = leanback::launch::from_deep_link_key(&key) {
                        match leanback::launch::launch_with_envs(app, &extra, &self.launch_envs()) {
                            Ok(()) => self.say(&format!("Opening {}\u{2026}", app.label())),
                            Err(m) => self.say(&m),
                        }
                        continue;
                    }
                    if let Some(app) = App::from_effect_key(&key) {
                        match leanback::launch::launch_with_envs(app, &[], &self.launch_envs()) {
                            Ok(()) => self.say(&format!("Opening {}\u{2026}", app.label())),
                            Err(m) => self.say(&m),
                        }
                    } else if let Some(what) = key.strip_prefix("power:") {
                        self.run_power(what);
                    } else if let Some(act) = settings_view::action_for(&key) {
                        match act {
                            // A power row in Settings opens the confirming prompt: nothing powers the TV off on one press.
                            Do::Power(_) => self.tv.borrow_mut().ask_power(),
                            Do::NotConnected(msg) => self.say(&msg),
                            Do::AskPin => {
                                self.tv.borrow_mut().ask_pin();
                                self.render();
                            }
                        }
                    }
                }
                Effect::TogglePause => self.say(&self.media.toggle_pause()),
                Effect::Seek { seconds } => self.say(&self.media.seek(seconds)),
                Effect::Step(n) => self.say(&format!("Step {n:+}")),
                Effect::Tune(n) => self.say(&format!("Channel {n}")),
                Effect::VolumeStep(n) => self.say(&format!("Volume {n:+}")),
                Effect::VolumeMute => self.say("Mute"),
                Effect::Osd(model) => {
                    let _ = model;
                    /* OSD widget wiring next — keep input responsive */
                }
                Effect::OpenOptions => self.say("Options"),
                _ => {}
            }
        }
    }

    /// Run `pkexec mde-privileged <args>` on a worker thread (polkit's rule lets only this session's user do it, no password).
    /// The outcome is shown the next time the 500 ms timer runs. Only in the set-top session: elsewhere it just says so.
    fn run_privileged(&self, args: Vec<String>) {
        if !power::allowed(self.profile.as_deref(), std::env::var("MDE_TV_ALLOW_POWER").ok().as_deref()) {
            self.say("That needs the set-top session (this is a development run)");
            return;
        }
        self.say("Working\u{2026}");
        let done = self.finished.clone();
        std::thread::spawn(move || {
            let ok = Command::new("pkexec").arg("/usr/bin/mde-privileged").args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
            if let Ok(mut q) = done.lock() {
                q.push(settings_view::privileged_message(&args, ok));
            }
        });
    }

    /// Run `nmcli <args>` (joining a network) on a worker thread; the outcome is shown by the 500 ms timer. NetworkManager lets
    /// the active local session do this without a password. The arguments were built and checked by `wifi::join_args`.
    /// Run several `nmcli` calls in order on a worker thread (stopping at the first failure); the outcome is shown later.
    /// Run `pkexec mde-privileged <args>` on a worker thread and show `ok_message` or a failure line when it finishes.
    fn run_privileged_with(&self, args: Vec<String>, ok_message: String) {
        if !power::allowed(self.profile.as_deref(), std::env::var("MDE_TV_ALLOW_POWER").ok().as_deref()) {
            self.say("That needs the set-top session (this is a development run)");
            return;
        }
        self.say("Working\u{2026}");
        let done = self.finished.clone();
        std::thread::spawn(move || {
            let ok = Command::new("pkexec").arg("/usr/bin/mde-privileged").args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
            if let Ok(mut q) = done.lock() {
                q.push(if ok { ok_message } else { "That did not work (see the journal)".to_string() });
            }
        });
    }

    fn run_nmcli_seq(&self, cmds: Vec<Vec<String>>, ok_message: String) {
        if !power::allowed(self.profile.as_deref(), std::env::var("MDE_TV_ALLOW_POWER").ok().as_deref()) {
            self.say("Changing the network needs the set-top session (this is a development run)");
            return;
        }
        // Changing a system connection needs the privileged helper (the TV's own user may not), which re-checks every value.
        let Some(args) = leanback::host::staticip::helper_args(&cmds) else {
            self.say("Could not change the network settings");
            return;
        };
        self.say("Applying network settings\u{2026}");
        let done = self.finished.clone();
        std::thread::spawn(move || {
            let ok = Command::new("pkexec").arg("/usr/bin/mde-privileged").args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
            if let Ok(mut q) = done.lock() {
                q.push(if ok { ok_message } else { "Could not change the network settings".to_string() });
            }
        });
    }

    fn run_nmcli_labelled(&self, args: Vec<String>, ok_message: &'static str) {
        if !power::allowed(self.profile.as_deref(), std::env::var("MDE_TV_ALLOW_POWER").ok().as_deref()) {
            self.say("That needs the set-top session (this is a development run)");
            return;
        }
        let done = self.finished.clone();
        std::thread::spawn(move || {
            let ok = Command::new("nmcli").args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
            if let Ok(mut q) = done.lock() {
                q.push(if ok { ok_message.to_string() } else { "Could not change Wi-Fi (is there a Wi-Fi adapter?)".to_string() });
            }
        });
    }

    fn run_nmcli(&self, args: Vec<String>) {
        if !power::allowed(self.profile.as_deref(), std::env::var("MDE_TV_ALLOW_POWER").ok().as_deref()) {
            self.say("Joining a network needs the set-top session (this is a development run)");
            return;
        }
        self.say("Joining\u{2026}");
        let done = self.finished.clone();
        let name = args.get(3).cloned().unwrap_or_default();
        std::thread::spawn(move || {
            let ok = Command::new("nmcli").args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
            if let Ok(mut q) = done.lock() {
                q.push(if ok { format!("Connected to {name}") } else { format!("Could not join {name}: check the password") });
            }
        });
    }

    fn run_power(&self, what: &str) {
        let Some((prog, args)) = power::command_for(what) else { return };
        let really = power::allowed(self.profile.as_deref(), std::env::var("MDE_TV_ALLOW_POWER").ok().as_deref());
        self.say(&power::announcement(what, really));
        if really {
            let _ = Command::new(prog).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        }
    }

    /// Phone typing (privacy.webremote): bind Video's control page on the LAN with a stored token.
    fn launch_envs(&self) -> Vec<(&'static str, String)> {
        let p = leanback::host::rowprefs::load();
        if !leanback::host::rowprefs::web_remote_on(&p) {
            return vec![];
        }
        let Some(token) = leanback::host::rowprefs::web_remote_token(&p) else { return vec![] };
        vec![("NV_CONTROL_BIND", "0.0.0.0".into()), ("NV_CONTROL_TOKEN", token)]
    }

    /// Carry out what the hub produced (OK short/long, de-duplicated).
    fn actions(&self, acts: Vec<leanback::Action>) {
        for a in acts {
            self.key(a);
        }
    }

    fn gtk_key(&self, action: leanback::Action, down: bool) {
        let now = self.now_ms();
        // A press of a key that is already down is an auto-repeat; a release forgets the key.
        let repeat = if down {
            !self.held.borrow_mut().insert(action)
        } else {
            self.held.borrow_mut().remove(&action);
            false
        };
        let acts = self.hub.borrow_mut().gtk(action, down, repeat, now);
        self.actions(acts);
    }

    /// Every ~20 ms: events from the remote and gamepad reader threads, and the long-press timer.
    fn poll_input(&self) {
        let now = self.now_ms();
        while let Ok(r) = self.raw.try_recv() {
            // A key going down: tell the remote tester which raw code it was (it shows it beside what the TV made of it).
            if r.ev.ty == 1 && r.ev.value == 1 {
                self.tv.borrow_mut().note_raw(format!("code {}", r.ev.code));
                // A remote button nothing is assigned to would otherwise show nothing at all in the tester.
                if r.source == leanback::input::Source::Evdev && self.keymap.map(r.ev.code).is_none() {
                    self.tv.borrow_mut().note_unassigned(r.ev.code);
                    // The tester only redraws on render; no action follows an unassigned key, so draw it now.
                    self.render();
                }
            }
            let acts = self.hub.borrow_mut().raw(r, now);
            self.actions(acts);
        }
        let acts = self.hub.borrow_mut().tick(now);
        self.actions(acts);
    }

    fn key(&self, action: leanback::Action) {
        let now = self.now_ms();
        // The first key after the screensaver only wakes the screen; it must not also act.
        if !self.idle.borrow_mut().input(now) {
            self.render();
            return;
        }
        let fx = self.tv.borrow_mut().handle(action, now);
        self.run_effects(fx);
        self.render();
    }
}

fn main() -> gtk::glib::ExitCode {
    // `mde-leanback --fetch-wallpaper`: fetch today's Bing picture now (support / first boot), print what it got.
    if std::env::args().any(|a| a == "--fetch-wallpaper") {
        let Some(dir) = leanback::host::bing::cache_dir() else {
            eprintln!("no cache directory");
            std::process::exit(1);
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        match leanback::host::bing::fetch(&dir, now) {
            Ok(meta) => {
                println!("{}", meta.credit());
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("wallpaper not fetched: {e}");
                std::process::exit(1);
            }
        }
    }
    if std::env::args().any(|a| a == "--selftest") {
        std::process::exit(selftest());
    }
    let windowed = std::env::args().any(|a| a == "--windowed");
    let app = gtk::Application::builder().application_id("org.mde.Leanback").build();
    app.connect_activate(move |app| {
        let display = gtk::gdk::Display::default().expect("a display");
        let metrics = leanback::view::metrics_for_display(&display);
        leanback::view::install_theme(&display, &metrics);
        let look_css = gtk::CssProvider::new();
        look_css.load_from_string(&leanback::access::css(&metrics, leanback::access::Look::from_prefs(&leanback::host::look::load())));
        gtk::style_context_add_provider_for_display(&display, &look_css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 20);
        leanback::view::install_motion(&display);
        let win = gtk::ApplicationWindow::builder().application(app).title(identity::NAME).build();
        if !windowed {
            // Ask for the whole monitor explicitly: left to itself the window took its content's width (1366 px on a
            // 1920 px screen, leaving an empty strip down the right side).
            if let Some((w, h)) = leanback::view::monitor_size(&display) {
                win.set_default_size(w, h);
            }
            win.fullscreen();
        } else {
            // A development window the size of a 720p TV, so a screenshot looks like the real thing.
            win.set_default_size(1280, 720);
        }
        win.add_css_class("lb-root");

        let profile = std::env::var("MDE_SESSION_PROFILE").ok();
        let appliance = profile.as_deref() == Some("settop");
        let rail = gtk::Box::new(gtk::Orientation::Vertical, 8);
        rail.set_width_request((380.0 * metrics.scale) as i32);
        let (mw, mh) = leanback::view::monitor_size(&display).unwrap_or((1920, 1080));
        let margins = leanback::host::layout::margins(mw, mh);
        rail.set_margin_start(margins.edge_x);
        rail.set_margin_top(margins.edge_y);
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 12);
        panel.set_hexpand(true);
        panel.set_margin_top(margins.panel_top);
        panel.set_margin_start(margins.gap);
        panel.set_margin_end(margins.edge_x);
        let status = gtk::Label::builder().xalign(0.0).build();
        status.add_css_class("lb-dim");
        let clock = gtk::Label::builder().xalign(1.0).build();
        clock.add_css_class("lb-heading");
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        top.append(&rail);
        top.append(&panel);
        top.set_vexpand(true);
        let strip = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        strip.set_margin_start(margins.edge_x);
        strip.set_margin_end(margins.edge_x);
        strip.set_margin_bottom(margins.strip_bottom);
        status.set_hexpand(true);
        let credit = gtk::Label::builder().xalign(1.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(90).build();
        credit.add_css_class("lb-dim");
        credit.set_visible(false);
        strip.append(&status);
        strip.append(&credit);
        strip.append(&clock);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&top);
        root.append(&strip);
        // The Home wallpaper (Bing's image of the day) sits behind everything, with a dark gradient over it for legibility.
        let wallpaper = gtk::Picture::new();
        wallpaper.set_content_fit(gtk::ContentFit::Cover);
        wallpaper.set_can_shrink(true);
        wallpaper.set_hexpand(true);
        wallpaper.set_vexpand(true);
        wallpaper.set_visible(false);
        let scrim = gtk::Box::new(gtk::Orientation::Vertical, 0);
        scrim.add_css_class("lb-wallpaper-scrim");
        scrim.set_can_target(false);
        scrim.set_visible(false);
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&wallpaper));
        overlay.add_overlay(&scrim);
        overlay.add_overlay(&root);
        win.set_child(Some(&overlay));
        let scrim_css = gtk::CssProvider::new();
        scrim_css.load_from_string(
            // Darker on the left (the menu), darker along the bottom (the credit and the clock), and a soft shadow behind every
            // label while the picture is showing, so text stays readable on a bright photo too.
            ".lb-wallpaper-scrim { background-image: linear-gradient(to top, rgba(11,13,16,0.72) 0%, rgba(11,13,16,0) 24%), linear-gradient(to right, rgba(11,13,16,0.94) 0%, rgba(11,13,16,0.80) 45%, rgba(11,13,16,0.50) 100%); } \
             .lb-over-wallpaper label { text-shadow: 0 1px 4px rgba(0,0,0,0.9), 0 0 14px rgba(0,0,0,0.55); }",
        );
        gtk::style_context_add_provider_for_display(&display, &scrim_css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 15);

        // Remotes (CEC, IR, MCE, Flirc) and gamepads straight from /dev/input, on the box (or with MDE_TV_EVDEV=1).
        let (tx, raw) = channel();
        let devices = if appliance || std::env::var("MDE_TV_EVDEV").as_deref() == Ok("1") { { leanback::hidremote::start_raw(tx.clone()); leanback::evdev::start_raw(tx) } } else { 0 };
        // One update check a minute after start (the network is up by then), so the Updates row can say something true; the
    // viewer can check again from Settings. Not in a development run, and never in safe mode.
    if power::allowed(profile.as_deref(), std::env::var("MDE_TV_ALLOW_POWER").ok().as_deref()) {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(60));
            let _ = leanback::host::dnfupdate::run_check();
        });
    }
    let ui = Rc::new(Ui {
            tv: RefCell::new(build_settop(false, appliance, (appliance || std::env::var("MDE_TV_FIRSTBOOT").as_deref() == Ok("1")) && !leanback::host::firstboot::is_done())),
            rail,
            panel,
            status,
            clock,
            started: Instant::now(),
            profile,
            hub: RefCell::new(InputHub::new(leanback::evdev::load_keymap())),
            keymap: leanback::evdev::load_keymap(),
            raw,
            held: RefCell::new(HashSet::new()),
            scroll_start: Cell::new(0),
            last_state: RefCell::new(String::new()),
            finished: Arc::new(Mutex::new(Vec::new())),
            idle: RefCell::new(leanback::idle::Idle::new(0)),
            preview: RefCell::new(Default::default()),
            scanned: Arc::new(Mutex::new(None)),
            kbd: leanback::keyboard_view::KeyboardView::new(),
            win: win.clone(),
            monitor: leanback::view::monitor_size(&display),
            margins,
            visible_rows: leanback::host::layout::visible_rows(mh),
            wallpaper,
            scrim,
            credit,
            has_wallpaper: Cell::new(false),
            wp_dir: leanback::host::bing::cache_dir(),
            wp_busy: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            wp_done: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            wp_next_check: Cell::new(0),
            wp_enabled: Cell::new(leanback::host::rowprefs::wallpaper_enabled(&leanback::host::rowprefs::load())),
            status_at: Cell::new(0),
            look_css,
            metrics,
            media: HostMedia::new(),
            tour_saver: RefCell::new(TourSaver::new()),
        });
        leanback::idle::set_screensaver_minutes(leanback::host::rowprefs::saver_minutes(leanback::host::rowprefs::load().screensaver_secs));
        eprintln!("mde-leanback: {devices} remote/gamepad device(s) opened (mpris={})", ui.media.mpris_name());
        // The session found the host crash-looping: start in safe mode instead of Home. (`MDE_TV_SAFEMODE=1` forces it in
        // development, to look at; nothing is changed until an option is confirmed.)
        let flagged = leanback::host::safeflag::flag_path().is_some_and(|p| leanback::host::safeflag::is_set_at(&p));
        if (appliance && flagged) || std::env::var("MDE_TV_SAFEMODE").as_deref() == Ok("1") {
            ui.tv.borrow_mut().open_safe_mode();
        }
        ui.load_wallpaper();
        ui.refresh_shelf();
        ui.render();
        // Development only: `MDE_TV_DEMO=settings` presses the keys that open Settings (and `settings-system` goes on to the
        // System page), so a screenshot can be taken without a remote or `xdotool`.
        if let Ok(demo) = std::env::var("MDE_TV_DEMO") {
            use leanback::Action as A;
            let steps: Vec<A> = match demo.as_str() {
                "settings" => vec![A::Down, A::Down, A::Ok],
                "settings-system" => vec![A::Down, A::Down, A::Ok, A::Down, A::Down, A::Down, A::Down, A::Right],
                "power" => vec![A::Down, A::Down, A::Down, A::Ok],
                // `keys:Down,Right,Ok`: any sequence of action names (development only).
                other => other.strip_prefix("keys:").map(|l| l.split(',').filter_map(|n| n.trim().parse::<A>().ok()).collect()).unwrap_or_default(),
            };
            for a in steps {
                ui.key(a);
            }
        }

        let keys = gtk::EventControllerKey::new();
        let ui2 = ui.clone();
        keys.connect_key_pressed(move |_, key, keycode, state| {
            if let Some(action) = leanback::view::key_to_action(key, state.contains(gtk::gdk::ModifierType::CONTROL_MASK), false) {
                ui2.gtk_key(action, true);
                return gtk::glib::Propagation::Stop;
            }
            // In the remote tester, a button nothing is assigned to is still listed (with its name and keycode).
            let name = key.name().map(|n| n.to_string()).unwrap_or_else(|| "unnamed key".into());
            ui2.tv.borrow_mut().note_unassigned_key(&name, keycode);
            ui2.render();
            gtk::glib::Propagation::Proceed
        });
        let ui2 = ui.clone();
        keys.connect_key_released(move |_, key, _, state| {
            if let Some(action) = leanback::view::key_to_action(key, state.contains(gtk::gdk::ModifierType::CONTROL_MASK), false) {
                ui2.gtk_key(action, false);
            }
        });
        win.add_controller(keys);
        // Remote and gamepad events, and the OK long-press timer.
        let ui4 = ui.clone();
        // 40 ms keeps remotes snappy without a 50 Hz idle wake on the appliance.
        gtk::glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
            ui4.poll_input();
            gtk::glib::ControlFlow::Continue
        });
        // Timers (the leave prompt's confirmation window) and the clock.
        let ui3 = ui.clone();
        gtk::glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            if let Some(msg) = ui3.finished.lock().ok().and_then(|mut q| if q.is_empty() { None } else { Some(q.remove(0)) }) {
                ui3.say(&msg);
            }
            if let Some(msg) = ui3.media.take_buffer_toast() {
                ui3.say(&msg);
            }
            ui3.refresh_shelf();
            ui3.tick_wallpaper();
            ui3.expire_status();
            if let Some(found) = ui3.scanned.lock().ok().and_then(|mut s| s.take()) {
                if found.is_empty() {
                    ui3.say("No Wi-Fi networks found");
                } else {
                    ui3.tv.borrow_mut().open_wifi(found);
                    ui3.say("");
                }
            }
            let now = ui3.now_ms();
            let fx = ui3.tv.borrow_mut().tick(now);
            ui3.run_effects(fx);
            ui3.render();
            gtk::glib::ControlFlow::Continue
        });
        // SIGUSR1 saves a picture of the window to the runtime directory (end-to-end tests and support over ssh).
        {
            let win = win.clone();
            gtk::glib::unix_signal_add_local(10, move || {
                match screenshot(&win, &state::runtime_dir().join(state::SCREENSHOT)) {
                    Ok(()) => eprintln!("mde-leanback: screenshot saved"),
                    Err(e) => {
                        eprintln!("mde-leanback: screenshot failed: {e}");
                        // stderr is the console on the appliance: leave the reason where an ssh session can read it.
                        let _ = std::fs::write(state::runtime_dir().join("mde-tv-screenshot.err"), e);
                    }
                }
                gtk::glib::ControlFlow::Continue
            });
        }
        win.present();
        // First frame drawn: hand the screen over from the boot splash (W1124b).
        gtk::glib::idle_add_local_once(|| {
            leanback::host::handoff::quit_splash_if_enabled();
        });
    });
    app.run_with_args::<&str>(&[])
}

/// Render the window's widget tree to a PNG (what the app draws; the compositor's own output is separate).
fn screenshot(win: &gtk::ApplicationWindow, path: &std::path::Path) -> Result<(), String> {
    use gtk::prelude::NativeExt;
    // The window can report 0x0 before the compositor has configured it: fall back to the requested size, then 1080p.
    let (dw, dh) = win.default_size();
    let pick = |actual: i32, wanted: i32, fallback: i32| if actual > 0 { actual } else if wanted > 0 { wanted } else { fallback };
    let (w, h) = (pick(win.width(), dw, 1920), pick(win.height(), dh, 1080));
    // The window's content (a toplevel's own paintable can come out empty); the window background is the app's dark base.
    let content = win.child();
    let paintable = gtk::WidgetPaintable::new(content.as_ref().or(Some(win.upcast_ref::<gtk::Widget>())));
    let snap = gtk::Snapshot::new();
    // The window's dark base colour is the window's own background, not part of its content: paint it first or the
    // picture is white text on nothing.
    snap.append_color(&gtk::gdk::RGBA::new(0.043, 0.051, 0.063, 1.0), &gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
    paintable.snapshot(&snap, w as f64, h as f64);
    let node = snap.to_node().ok_or_else(|| format!("nothing drawn yet (window {w}x{h}, mapped={}, fullscreen={}, child={}, child_size={}x{}, scale={})", win.is_mapped(), win.is_fullscreen(), win.child().is_some(), win.child().map(|c| c.width()).unwrap_or(-1), win.child().map(|c| c.height()).unwrap_or(-1), win.scale_factor()))?;
    let renderer = win.native().and_then(|n| n.renderer()).ok_or("no renderer")?;
    let texture = renderer.render_texture(node, None);
    texture.save_to_png(path).map_err(|e| e.to_string())
}
