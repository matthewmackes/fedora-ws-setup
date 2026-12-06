//! Lean Back: the thin GTK layer over the headless models in `nv::lb` (R5, W837/W860/W864-W868).
//!
//! The window holds a stack: `desktop` (the normal navigation view, which also hosts the player
//! page) and `lb` (Lean Back Home, browse, search, options). Playback always uses the one existing
//! player page; in Lean Back its desktop controls stay hidden and the bottom info bar
//! (`leanback::osd_view`) is drawn above everything.

use super::{bg, player_page, widgets, App};
use adw::prelude::*;
use gtk::{gdk, glib};
use gtk4 as gtk;
use leanback::guide::step_channel;
use leanback::input::Source;
use leanback::keyboard_view::KeyboardView;
use leanback::osd::{InfoBar, OsdModel};
use leanback::osd_view::OsdView;
use leanback::screen::{Effect, Legend, Navigator, Route, Screen};
use leanback::view::{install_theme, metrics_for_display, LegendBar};
use leanback::Action;
use libadwaita as adw;
use nv::backend::VideoBackend;
use nv::lb::bookmarks::{Bookmark, Bookmarks};
use nv::lb::home::{self, BrowseScreen, HomeInputs, HomeScreen, RowKey, Source as Src, Tile};
use nv::lb::input::{gtk_action, InputHub, Raw};
use nv::lb::mode::Mode;
use nv::lb::options::{OptionsCaps, OptionsScreen, SPEEDS, SUB_DELAYS, SUB_SIZES};
use nv::lb::phone::{self, Phone};
use nv::lb::playback::{Context, PlaybackScreen};
use nv::lb::quality::{self, QualityInput};
use nv::lb::search::{Phase, SearchScreen};
use nv::lb::volume_glue::{Press, VolumeGlue, SETTLE_MS};
use nv::model::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

const LB_CSS: &str = r#"
.lb-scrim { background-image: linear-gradient(to right, alpha(#0b0d10, 0.92) 0%, alpha(#0b0d10, 0.55) 55%, alpha(#0b0d10, 0.35) 100%), linear-gradient(to top, #0b0d10 0%, alpha(#0b0d10, 0) 55%); }
.lb-tile-caption-box { background-image: linear-gradient(to top, alpha(black, 0.85), alpha(black, 0)); padding: 24px 10px 8px; }
.lb-tile { padding: 0; border: none; }
.lb-tile.lb-focused, .lb-tile:focus { transform: scale(1.04); }
.lb-row-title { font-weight: 700; margin: 6px 0 4px 4px; }
.lb-menu-item { background: transparent; border: none; box-shadow: none; }
.lb-menu-item label { font-weight: 600; }
.lb-menu-item.lb-active label { color: #e5484d; }
.lb-panel { background: alpha(black, 0.8); border-radius: 18px; padding: 24px 32px; }
.lb-option-row { padding: 10px 16px; border-radius: 10px; }
.lb-option-row.lb-focused { background: alpha(#e5484d, 0.35); }
.lb-key-cap { background: alpha(white, 0.12); border-radius: 10px; padding: 14px 20px; min-width: 56px; }
.lb-key-cap.lb-focused { background: #e5484d; }
.lb-keyboard { padding: 12px; }
.lb-hint { font-size: 0.9em; opacity: 0.7; }
"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Feed,
    Bookmarks,
}

/// Lets the view keep a handle on a screen the Navigator owns.
struct Shared<S: Screen>(Rc<RefCell<S>>);

impl<S: Screen> Screen for Shared<S> {
    fn route(&self) -> Route {
        self.0.borrow().route()
    }
    fn handle(&mut self, a: Action, now: u64) -> Vec<Effect> {
        self.0.borrow_mut().handle(a, now)
    }
    fn legend(&self) -> Legend {
        self.0.borrow().legend()
    }
    fn focused(&self) -> Option<u32> {
        self.0.borrow().focused()
    }
    fn captures_back(&self) -> bool {
        self.0.borrow().captures_back()
    }
}

enum View {
    Home(Rc<RefCell<HomeScreen>>, Rc<HomeWidgets>),
    Browse(Rc<RefCell<BrowseScreen>>, Rc<BrowseWidgets>),
    Search(Rc<RefCell<SearchScreen>>, Rc<SearchWidgets>),
    Options(Rc<RefCell<OptionsScreen>>, Rc<OptionsWidgets>),
    Playback(Rc<RefCell<PlaybackScreen>>),
    /// The Pluto programme guide (W850): a time grid with a sticky channel column.
    Timeline(Rc<RefCell<leanback::guide_model::TimelineGuide>>, Rc<RefCell<leanback::guide_view::TimelineView>>),
    /// YouTube subscriptions (W858): a row per channel, newest videos beside it.
    /// Kept for match arms / guide view until the old shelf path is fully deleted; Y1 uses `YouTube` cards.
    #[allow(dead_code)]
    Shelf(Rc<RefCell<leanback::guide_model::ShelfGuide>>, Rc<RefCell<leanback::guide_view::ShelfView>>),
    /// The YouTube TV screen: rows of thumbnail cards (new, continue, watch later, one row per channel).
    YouTube(Rc<RefCell<nv::lb::yt_screen::YouTubeScreen>>, Rc<YtWidgets>),
    /// The Cameras map (W921): the same screen model and view as the desktop tab.
    Cameras(Rc<RefCell<WnyScreen>>, Rc<super::wnynow::live::WnyTab>),
}

impl View {
    fn widget(&self) -> Option<gtk::Widget> {
        match self {
            View::Home(_, w) => Some(w.root.clone().upcast()),
            View::Browse(_, w) => Some(w.root.clone().upcast()),
            View::Search(_, w) => Some(w.root.clone().upcast()),
            View::Options(_, w) => Some(w.root.clone().upcast()),
            View::Playback(_) => None,
            View::Timeline(_, v) => Some(v.borrow().widget().clone().upcast()),
            View::Shelf(_, v) => Some(v.borrow().widget().clone().upcast()),
            View::YouTube(_, w) => Some(w.root.clone().upcast()),
            View::Cameras(_, v) => Some(v.widget.clone()),
        }
    }
}

/// Channel rows shown at once in the YouTube shelf.
const SHELF_ROWS: usize = 4;

struct HomeWidgets {
    root: gtk::Box,
    menu: Vec<gtk::Button>,
    rows_box: gtk::Box,
    tiles: RefCell<HashMap<u32, gtk::Button>>,
    title: gtk::Label,
    sub: gtk::Label,
    summary: gtk::Label,
    note: gtk::Label,
}

struct BrowseWidgets {
    root: gtk::ScrolledWindow,
    tiles: RefCell<Vec<gtk::Button>>,
}

struct SearchWidgets {
    root: gtk::Box,
    keyboard: KeyboardView,
    results: gtk::Box,
    phone_note: gtk::Label,
    qr: gtk::DrawingArea,
    qr_data: Rc<RefCell<Vec<Vec<bool>>>>,
    tiles: RefCell<HashMap<u32, gtk::Button>>,
}

struct OptionsWidgets {
    root: gtk::Box,
    rows: gtk::Box,
}

pub struct Lb {
    pub root: gtk::Overlay,
    backdrop: gtk::Picture,
    backdrop_url: RefCell<Option<String>>,
    self_weak: RefCell<Option<std::rc::Weak<Lb>>>,
    last_guide_tick: Cell<u64>,
    content: gtk::Box,
    osd: OsdView,
    /// "Still watching?" after 3 h with no key (W844).
    still: RefCell<nv::lb::still::StillGuard>,
    still_view: leanback::idle_view::StillWatchingView,
    saver: leanback::idle_view::Screensaver,
    legend: LegendBar,
    nav: RefCell<Navigator>,
    views: RefCell<Vec<View>>,
    hub: RefCell<InputHub>,
    volume: RefCell<VolumeGlue<leanback::volume::Wpctl>>,
    pub bookmarks: RefCell<Bookmarks>,
    /// The servers the Settings panel offered (its `server` row indexes into this).
    server_choices: RefCell<Vec<nv::places::Candidate>>,
    phone: Phone,
    phone_run: RefCell<Option<Arc2>>,
    items: RefCell<HashMap<String, Item>>,
    home_inputs: RefCell<HomeInputs>,
    origin: Cell<Origin>,
    t0: Instant,
    held: RefCell<HashSet<u32>>,
    last_item: RefCell<String>,
    theme: RefCell<Option<gtk::CssProvider>>,
    was_fullscreen: Cell<bool>,
    mode: Cell<Mode>,
    feed: RefCell<Vec<nv::ytfeed::Entry>>,
    /// (current, previous) live channel numbers, for the previous-channel swap; survives channel changes.
    channel_history: RefCell<(Option<u32>, Option<u32>)>,
    /// The Cameras tab model/view, built on first use and shared with the desktop UI's tab.
    cameras: RefCell<Option<Rc<super::wnynow::live::WnyTab>>>,
    /// Tile size from the 10-foot metrics of the current output.
    tile_size: Cell<(i32, i32)>,
    /// Guide live preview (W853): a muted corner player, started only after focus has rested.
    preview: RefCell<leanback::preview::PreviewController>,
    preview_pic: gtk::Picture,
    preview_box: gtk::ScrolledWindow,
    preview_player: RefCell<Option<Rc<nv::player::Player>>>,
    /// Three failed previews in five minutes turn previews off for a while (fetch-only fallback, W1132/W1163).
    preview_breaker: RefCell<leanback::guard::Breaker>,
}

type Arc2 = std::sync::Arc<std::sync::atomic::AtomicBool>;

fn now_unix() -> i64 {
    chrono::Utc::now().timestamp()
}

impl Lb {
    pub fn new(app: &Rc<App>) -> Rc<Lb> {
        let (keymap, err) = nv::lb::input::load_keymap(&nv::lb::input::remap_path());
        if let Some(e) = err {
            tracing::warn!("Lean Back key remap ignored: {e}");
        }
        let backdrop = gtk::Picture::new();
        backdrop.set_content_fit(gtk::ContentFit::Cover);
        backdrop.set_opacity(0.55);
        let scrim = gtk::Box::new(gtk::Orientation::Vertical, 0);
        scrim.add_css_class("lb-scrim");
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.set_hexpand(true);
        content.set_vexpand(true);
        content.add_css_class("lb-safe");
        let root = gtk::Overlay::new();
        root.add_css_class("lb-root");
        root.set_child(Some(&backdrop));
        root.add_overlay(&scrim);
        root.add_overlay(&content);
        // The guide's live preview sits in the top-right corner and takes no clicks.
        let preview_pic = gtk::Picture::new();
        preview_pic.add_css_class("lb-preview");
        preview_pic.set_halign(gtk::Align::End);
        preview_pic.set_valign(gtk::Align::Start);
        preview_pic.set_can_shrink(true);
        preview_pic.set_content_fit(gtk::ContentFit::Cover);
        preview_pic.set_halign(gtk::Align::Start);
        preview_pic.set_margin_top(0);
        preview_pic.set_can_target(false);
        preview_pic.set_visible(false);
        // A scroller that does not propagate the picture's natural size pins the pane to the slot the guide reserves.
        let preview_box = gtk::ScrolledWindow::new();
        preview_box.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
        preview_box.set_propagate_natural_width(false);
        preview_box.set_propagate_natural_height(false);
        preview_box.set_halign(gtk::Align::Start);
        preview_box.set_valign(gtk::Align::Start);
        preview_box.set_size_request(384, 216);
        preview_box.set_can_target(false);
        preview_box.set_child(Some(&preview_pic));
        root.add_overlay(&preview_box);

        let allow = app.external_sources_allowed();
        // Honour the shared Settings prefs (same file mde-tv writes for Display → Screensaver after).
        if let Some(cfg) = leanback::keymap_file::config_dir() {
            let p = leanback::prefs::Prefs::load_from(&leanback::prefs::path(&cfg));
            let mins = match p.screensaver_secs {
                None => u64::MAX,
                Some(s) => (s as u64 / 60).max(1),
            };
            leanback::idle::set_screensaver_minutes(mins);
        }
        let home_rc = Rc::new(RefCell::new(HomeScreen::new(&HomeInputs::default(), allow)));
        let nav = Navigator::new(Box::new(Shared(home_rc.clone())));
        let hw = build_home_widgets(&home_rc.borrow());
        let lb = Rc::new(Lb {
            root,
            backdrop,
            backdrop_url: RefCell::new(None),
            self_weak: RefCell::new(None),
            last_guide_tick: Cell::new(0),
            content,
            osd: OsdView::new(),
            still: RefCell::new(nv::lb::still::StillGuard::new(0)),
            still_view: leanback::idle_view::StillWatchingView::new(),
            saver: leanback::idle_view::Screensaver::new(),
            legend: LegendBar::new(),
            nav: RefCell::new(nav),
            views: RefCell::new(vec![View::Home(home_rc, hw)]),
            hub: RefCell::new(InputHub::new(keymap)),
            volume: RefCell::new(VolumeGlue::new(leanback::volume::Wpctl)),
            bookmarks: RefCell::new(Bookmarks::load(&nv::lb::bookmarks::path())),
            server_choices: RefCell::new(vec![]),
            phone: Phone::default(),
            phone_run: RefCell::new(None),
            items: RefCell::new(HashMap::new()),
            home_inputs: RefCell::new(HomeInputs::default()),
            origin: Cell::new(Origin::Feed),
            t0: Instant::now(),
            held: RefCell::new(HashSet::new()),
            last_item: RefCell::new(String::new()),
            theme: RefCell::new(None),
            was_fullscreen: Cell::new(false),
            mode: Cell::new(Mode::Desktop),
            feed: RefCell::new(vec![]),
            channel_history: RefCell::new((None, None)),
            cameras: RefCell::new(None),
            tile_size: Cell::new((200, 300)),
            preview: RefCell::new(leanback::preview::PreviewController::new(app.settings.borrow().lean_preview)),
            preview_pic,
            preview_box,
            preview_player: RefCell::new(None),
            preview_breaker: RefCell::new(leanback::guard::Breaker::new(3, 5 * 60_000)),
        });
        // Timer: held-OK detection, digit commit, OSD expiry, phone text, playback clock.
        let (a, l) = (app.clone(), lb.clone());
        glib::timeout_add_local(Duration::from_millis(120), move || {
            if l.mode.get() == Mode::LeanBack {
                l.tick(&a);
            }
            glib::ControlFlow::Continue
        });
        *lb.self_weak.borrow_mut() = Some(Rc::downgrade(&lb));
        lb
    }

    fn now_ms(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64
    }

    // ------------------------------------------------------------- input ---

    /// Evdev/gamepad events from the reader threads (the same raw stream feeds both modes).
    pub fn raw(self: &Rc<Self>, app: &Rc<App>, r: Raw) {
        // Any key press counts as activity, mapped or not (a remote button we have no action for still means "I am here").
        if r.ev.ty == nv::lb::input::EV_KEY && r.ev.value == 1 && self.mode.get() == Mode::LeanBack && self.activity() {
            return;
        }
        let acts = self.hub.borrow_mut().raw(r, self.now_ms());
        self.feed(app, r.source, acts);
    }

    pub fn mpris(self: &Rc<Self>, app: &Rc<App>, a: Action) {
        let acts = self.hub.borrow_mut().mpris(a, self.now_ms());
        self.feed(app, Source::Mpris, acts);
    }

    /// A key was pressed on any device: restart the idle clocks and withdraw the idle overlays. Returns true when the
    /// screensaver was up, so the key only wakes the screen and must not also act.
    fn activity(self: &Rc<Self>) -> bool {
        let now = self.now_ms();
        let was_saver = self.still.borrow().screensaver(now);
        if self.still.borrow_mut().input(now) == nv::lb::still::StillAction::Dismiss {
            self.still_view.dismiss();
        }
        if was_saver {
            self.saver.hide();
        }
        was_saver
    }

    /// Route actions: mode toggles and volume first, then the active screen.
    fn feed(self: &Rc<Self>, app: &Rc<App>, source: Source, actions: Vec<Action>) {
        if !actions.is_empty() && self.activity() {
            return; // the screensaver was up: this key only woke the screen
        }
        for a in actions {
            match (self.mode.get(), a) {
                // The buffering cover takes Back / OK / channel keys / Info while it is up (any mode).
                (_, a) if a != Action::ToggleLeanBack && super::player_page::buf_action(app, a) => {}
                (_, Action::ToggleLeanBack) => set_mode(app, self.mode.get().toggled()),
                (Mode::Desktop, Action::Home) => set_mode(app, Mode::LeanBack),
                (Mode::Desktop, _) => {}
                (Mode::LeanBack, Action::Home) if self.nav.borrow().depth() == 1 => set_mode(app, Mode::Desktop),
                (Mode::LeanBack, Action::VolumeUp) => self.volume_press(source, Some(1)),
                (Mode::LeanBack, Action::VolumeDown) => self.volume_press(source, Some(-1)),
                (Mode::LeanBack, Action::Mute) => self.volume_press(source, None),
                (Mode::LeanBack, _) => self.dispatch(app, a),
            }
        }
    }

    fn volume_press(self: &Rc<Self>, source: Source, steps: Option<i32>) {
        let r = match steps {
            Some(n) => self.volume.borrow_mut().press(source, n),
            None => self.volume.borrow_mut().press_mute(source),
        };
        match r {
            Press::Done(v) => self.osd.show(OsdModel::Volume { level: v.level, muted: v.muted }, self.now_ms()),
            Press::Settle => {
                let l = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(SETTLE_MS), move || {
                    if let Some(Press::Done(v)) = l.volume.borrow_mut().settle() {
                        l.osd.show(OsdModel::Volume { level: v.level, muted: v.muted }, l.now_ms());
                    }
                });
            }
            Press::Failed => self.osd.show(OsdModel::Toast("Volume control is not available (wpctl)".into()), self.now_ms()),
        }
    }

    fn dispatch(self: &Rc<Self>, app: &Rc<App>, a: Action) {
        // YouTube "next in Ns" overlay: OK starts now, Back cancels; do not pop Playback underneath.
        if self.nav.borrow().top().route() == Route::Playback && player_page::lb_autonext_action(app, a) {
            self.render(app);
            return;
        }
        let was_playback = self.nav.borrow().top().route() == Route::Playback;
        let fx = self.nav.borrow_mut().dispatch(a, self.now_ms());
        let still = self.nav.borrow().top().route() == Route::Playback;
        if was_playback && !still && player_page::lb_player_visible(app) {
            player_page::lb_stop(app);
        }
        self.apply(app, fx);
    }

    fn apply(self: &Rc<Self>, app: &Rc<App>, fx: Vec<Effect>) {
        let now = self.now_ms();
        for e in fx {
            match e {
                Effect::Osd(m) => self.osd.show(m, now),
                Effect::Toast(t) => self.osd.show(OsdModel::Toast(t), now),
                Effect::AskLeave => self.osd.show(OsdModel::LeavePrompt, now),
                Effect::LeaveLeanBack => set_mode(app, Mode::Desktop),
                Effect::Pop => {}
                Effect::Push(r) => self.push_route(app, r),
                Effect::Replace(_) => {}
                Effect::TogglePause => player_page::toggle_play(app),
                Effect::Seek { seconds } => player_page::seek_by(app, seconds as f64),
                Effect::Step(d) => self.step(app, d),
                Effect::Tune(n) => self.tune_number(app, n),
                Effect::VolumeStep(n) => self.volume_press(Source::Gtk, Some(n)),
                Effect::VolumeMute => self.volume_press(Source::Gtk, None),
                Effect::OpenOptions => self.open_options(app),
                Effect::OpenGuide => self.push_route(app, Route::LiveGuide),
                Effect::OpenSearch => self.push_route(app, Route::Search),
                Effect::Custom(s) => self.custom(app, &s),
                // Standalone Video has no host: opening another app means starting its binary (W1123).
                Effect::Open(id, _) => {
                    if let Some(a) = id.launch_app() {
                        self.custom(app, a.effect_key());
                    }
                }
            }
        }
        self.render(app);
    }

    // ---------------------------------------------------------- effects ---

    /// OK on a map pin: a border crossing shows its wait, a feed says where it plays, a camera opens
    /// its viewer (cameras arrive with the sources, W910/W911).
    fn map_pin(self: &Rc<Self>, verb: &str, rest: &str) {
        let now = self.now_ms();
        let text = match verb {
            "border" => {
                let _ = rest;
                "No wait time yet".to_string()
            }
            "feed" => "Scanner feeds play from the Scanner panel (Green)".into(),
            _ => "The camera viewer is not connected yet".into(),
        };
        self.osd.show(OsdModel::Toast(text), now);
    }

    fn custom(self: &Rc<Self>, app: &Rc<App>, s: &str) {
        let (verb, rest) = s.split_once(':').unwrap_or((s, ""));
        match verb {
            "open" => self.open_tile(app, rest),
            "tune" => self.open_tile(app, rest),
            "bookmark" => {
                if let Some(it) = self.items.borrow().get(rest).cloned() {
                    self.toggle_bookmark(app, &it);
                }
            }
            "ytlater" => self.yt_toggle_later(app, rest),
            "ytwatched" => self.yt_toggle_watched(app, rest),
            "ytlike" => self.yt_like(rest),
            "bookmark-current" => {
                if let Some(n) = player_page::lb_now(app) {
                    self.toggle_bookmark(app, &n.item);
                }
            }
            "border" | "feed" | "camera" => self.map_pin(verb, rest),
            "search" => self.run_search(app, rest),
            // Reminders were added or removed: keep them on disk.
            "reminders-changed" => {
                let list = self.views.borrow().last().and_then(|v| if let View::Timeline(g, _) = v { Some(g.borrow().reminders().clone()) } else { None });
                if let Some(l) = list {
                    let _ = nv::lb::hints::save_reminders(&nv::lb::hints::reminders_path(), &l);
                }
            }
            // A reminder came due: the guide holds a Watch / Dismiss prompt (OK / Back). Say so on screen.
            "reminder" => {
                let text = self.views.borrow().last().and_then(|v| if let View::Timeline(g, _) = v { g.borrow().prompt().map(|r| format!("Starting now on {}: {}. OK to watch, Back to dismiss", r.channel_name, r.title)) } else { None });
                if let Some(t) = text {
                    self.osd.show(OsdModel::Toast(t), self.now_ms());
                }
            }
            // Yellow on a shelf video: "<video id>:<1|0>" marks it watched (a local mark; YouTube is not told).
            "watched" => {
                if let Some((video, flag)) = rest.rsplit_once(':') {
                    let on = flag == "1";
                    let path = nv::ytaccount::path();
                    let mut acct = nv::ytaccount::load(&path);
                    if acct.set_watched(video, on) {
                        let _ = nv::ytaccount::save(&path, &acct);
                    }
                    for v in self.views.borrow().iter() {
                        if let View::Shelf(g, _) = v {
                            g.borrow_mut().mark_watched(video, on);
                        }
                    }
                }
            }
            // From the YouTube shelf: "<channel id>:<video id>" plays that video.
            "play" => {
                let video = rest.rsplit(':').next().unwrap_or("");
                let entry = self.feed.borrow().iter().find(|e| e.video_id == video).cloned();
                if let Some(e) = entry {
                    let watched: HashSet<String> = nv::ytaccount::load(&nv::ytaccount::path()).watched.into_iter().collect();
                    if let Some(it) = nv::ytfeed::to_items(&[e], &watched).into_iter().next() {
                        self.origin.set(Origin::Feed);
                        player_page::start_youtube(app, &it);
                    }
                }
            }
            "launch" => {
                let msg = match nv::lb::launch::launch(&format!("launch:{rest}")) {
                    Ok(()) => "Opening Neighbourhood Music…".to_string(),
                    Err(e) => e,
                };
                self.osd.show(OsdModel::Toast(msg), self.now_ms());
            }
            "record" => self.osd.show(OsdModel::Toast("Recording is set from the server's guide".into()), self.now_ms()),
            "options" => self.open_options(app),
            "opt" => self.apply_option(app, rest),
            // `changed:`/`submit:` come from the keyboard and are consumed by the search screen.
            _ => {}
        }
    }

    fn toggle_bookmark(self: &Rc<Self>, app: &Rc<App>, it: &Item) {
        let Some(vid) = nv::youtube::video_id(&it.id).map(str::to_string) else { return };
        let b = Bookmark { video_id: vid, title: it.title.clone(), channel: it.series_name.clone().unwrap_or_default(), added: now_unix() };
        let added = self.bookmarks.borrow_mut().toggle(b);
        if let Err(e) = self.bookmarks.borrow().save(&nv::lb::bookmarks::path()) {
            tracing::warn!("could not save bookmarks: {e:#}");
        }
        self.osd.show(OsdModel::Toast(if added { format!("Bookmarked: {}", it.title) } else { "Bookmark removed".into() }), self.now_ms());
        self.refresh_home_rows(app);
    }

    fn open_tile(self: &Rc<Self>, app: &Rc<App>, key: &str) {
        let Some(it) = self.items.borrow().get(key).cloned() else { return };
        // Where it was opened decides what Up/Down mean while it plays (Q8).
        let from_bookmarks = self.views.borrow().last().is_some_and(|v| match v {
            View::Home(h, _) => h.borrow().focused_row() == Some(RowKey::Bookmarks),
            View::Browse(b, _) => b.borrow().route() == Route::Bookmarks,
            _ => false,
        });
        self.origin.set(if from_bookmarks { Origin::Bookmarks } else { Origin::Feed });
        match it.backend_id.as_str() {
            nv::pluto::BACKEND_ID => {
                if let Some(ch) = nv::pluto::channel_id(&it.id).and_then(|id| super::live::find(app, id)) {
                    player_page::start_live(app, &ch);
                }
            }
            nv::youtube::BACKEND_ID => player_page::start_youtube(app, &it),
            _ => match it.kind {
                ItemKind::Series | ItemKind::Season | ItemKind::Collection => self.play_series(app, &it),
                _ => player_page::start(app, &it, it.resume_secs),
            },
        }
    }

    /// A series tile plays its next unwatched episode (else the first): Lean Back has no detail page.
    fn play_series(self: &Rc<Self>, app: &Rc<App>, it: &Item) {
        let Some(a) = app.backend() else { return };
        let (be, id, app2) = (a.be.clone(), it.id.clone(), app.clone());
        bg(move || {
            let eps = be.episodes(&id, None).unwrap_or_default();
            eps.iter().find(|e| !e.played).or(eps.first()).cloned()
        }, move |ep| match ep {
            Some(e) => player_page::start(&app2, &e, e.resume_secs),
            None => app2.toast("Nothing to play here"),
        });
    }

    /// Up/Down/Channel keys during playback (Q7, Q8, Q11).
    fn step(self: &Rc<Self>, app: &Rc<App>, delta: i32) {
        let Some(now) = player_page::lb_now(app) else { return };
        match (now.item.backend_id.as_str(), self.playback_context(&now.item)) {
            (nv::pluto::BACKEND_ID, _) => {
                let chans = self.pluto_channels(app);
                let cur = nv::pluto::channel_id(&now.item.id).and_then(|id| chans.iter().position(|c| c.id == id));
                if let Some(i) = cur.and_then(|c| step_channel(&chans, c, delta)) {
                    if let Some(ch) = super::live::find(app, &chans[i].id) {
                        self.osd.show(OsdModel::ChannelBanner { number: chans[i].number, name: chans[i].name.clone() }, self.now_ms());
                        player_page::start_live(app, &ch);
                    }
                }
            }
            (_, Context::Bookmark) => {
                let vid = nv::youtube::video_id(&now.item.id).unwrap_or("").to_string();
                let next = self.bookmarks.borrow().step(&vid, delta).cloned();
                if let Some(b) = next {
                    self.osd.show(OsdModel::ChannelBanner { number: None, name: format!("{} — {}", b.title, b.channel) }, self.now_ms());
                    player_page::start_youtube(app, &b.to_item());
                }
            }
            (_, Context::Feed) => {
                let feed = self.feed.borrow().clone();
                let vid = nv::youtube::video_id(&now.item.id).unwrap_or("").to_string();
                if let Some(i) = feed.iter().position(|e| e.video_id == vid) {
                    let j = (i as i32 + delta).rem_euclid(feed.len() as i32) as usize;
                    let e = &feed[j];
                    let it = nv::ytfeed::to_items(std::slice::from_ref(e), &HashSet::new()).remove(0);
                    self.osd.show(OsdModel::ChannelBanner { number: None, name: format!("{} — {}", e.title, e.channel) }, self.now_ms());
                    player_page::start_youtube(app, &it);
                }
            }
            _ => player_page::play_adjacent(app, delta),
        }
    }

    fn pluto_channels(&self, app: &Rc<App>) -> Vec<leanback::guide::GuideChannel> {
        let l = app.live.borrow();
        let ordered: Vec<nv::pluto::Channel> = if l.order.is_empty() {
            l.channels.clone()
        } else {
            l.order.iter().filter_map(|id| l.channels.iter().find(|c| &c.id == id).cloned()).collect()
        };
        nv::lb::guide_src::pluto_channels(&ordered)
    }

    fn tune_number(self: &Rc<Self>, app: &Rc<App>, n: u32) {
        let chans = self.pluto_channels(app);
        if let Some(i) = leanback::guide::find_by_number(&chans, n) {
            if let Some(ch) = super::live::find(app, &chans[i].id) {
                self.osd.show(OsdModel::ChannelBanner { number: chans[i].number, name: chans[i].name.clone() }, self.now_ms());
                player_page::start_live(app, &ch);
            }
        }
    }

    fn playback_context(&self, it: &Item) -> Context {
        if it.kind == ItemKind::Channel || it.live {
            Context::Live
        } else if it.kind == ItemKind::Episode {
            Context::Episode
        } else if it.backend_id == nv::youtube::BACKEND_ID {
            if self.origin.get() == Origin::Bookmarks && nv::youtube::video_id(&it.id).is_some_and(|v| self.bookmarks.borrow().contains(v)) { Context::Bookmark } else { Context::Feed }
        } else {
            Context::Film
        }
    }

    // ---------------------------------------------------------- options ---

    fn open_options(self: &Rc<Self>, app: &Rc<App>) {
        let Some(now) = player_page::lb_now(app) else { return };
        let ctx = self.playback_context(&now.item);
        let audio: Vec<String> = now.plan.audio.iter().enumerate().map(|(i, t)| if t.title.is_empty() { t.language.clone().unwrap_or_else(|| format!("Track {}", i + 1)) } else { t.title.clone() }).collect();
        let mut subs = vec!["Off".to_string()];
        subs.extend(now.plan.subtitles.iter().map(|t| if t.title.is_empty() { t.language.clone().unwrap_or_else(|| "Subtitle".into()) } else { t.title.clone() }));
        let jellyfin = nv::lb::home::Source::from_backend(&now.item.backend_id) == Src::Jellyfin && !now.live;
        let st = app.settings.borrow().clone();
        let mut quality = vec![];
        let mut q_sel = 0;
        if jellyfin {
            quality.push("Auto".to_string());
            quality.extend(nv::settings::QUALITY_PRESETS.iter().map(|p| p.0.to_string()));
            q_sel = st.leanback_quality.map(|q| q + 1).unwrap_or(0);
        }
        let caps = OptionsCaps {
            audio,
            audio_selected: now.audio_pick,
            subtitles: if now.plan.subtitles.is_empty() { vec![] } else { subs },
            subtitle_selected: now.sub_pick.map(|p| p + 1).unwrap_or(0),
            subtitle_size: nv::settings::SIZE_PRESETS.iter().position(|p| p.1 == st.subtitle_style.size_pct).unwrap_or(1),
            quality,
            quality_selected: q_sel,
            bookmarked: nv::youtube::video_id(&now.item.id).is_some_and(|v| self.bookmarks.borrow().contains(v)),
            can_download: now.item.backend_id == nv::youtube::BACKEND_ID && !now.item.live,
            can_record: false,
        };
        let s = Rc::new(RefCell::new(OptionsScreen::new(ctx, &caps)));
        let w = Rc::new(OptionsWidgets { root: gtk::Box::new(gtk::Orientation::Vertical, 0), rows: gtk::Box::new(gtk::Orientation::Vertical, 4) });
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
        panel.add_css_class("lb-panel");
        panel.set_halign(gtk::Align::Center);
        panel.set_valign(gtk::Align::Center);
        panel.set_vexpand(true);
        panel.append(&widgets::label("Options", &["lb-title"]));
        panel.append(&w.rows);
        w.root.append(&panel);
        self.nav.borrow_mut().push(Box::new(Shared(s.clone())));
        self.views.borrow_mut().push(View::Options(s, w));
        // Options float over the playing video: show the lean stack on top of the player.
        self.show_lean_page(app, true);
    }

    /// Lean Back's Settings: the same options panel, with a Server row (the one in use is selected) and Connect.
    fn open_settings(self: &Rc<Self>, app: &Rc<App>, found: Vec<nv::places::Candidate>) {
        let current = app.backend().map(|a| a.cand.id.clone()).or_else(|| app.settings.borrow().last_server.clone());
        let names: Vec<String> = found.iter().map(|c| c.name.clone()).collect();
        let cur = current.and_then(|id| found.iter().position(|c| c.id == id));
        *self.server_choices.borrow_mut() = found;
        let s = Rc::new(RefCell::new(OptionsScreen::settings(names, cur)));
        let w = Rc::new(OptionsWidgets { root: gtk::Box::new(gtk::Orientation::Vertical, 0), rows: gtk::Box::new(gtk::Orientation::Vertical, 4) });
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
        panel.add_css_class("lb-panel");
        panel.set_halign(gtk::Align::Center);
        panel.set_valign(gtk::Align::Center);
        panel.set_vexpand(true);
        panel.append(&widgets::label("Settings", &["lb-title"]));
        panel.append(&w.rows);
        w.root.append(&panel);
        self.nav.borrow_mut().push(Box::new(Shared(s.clone())));
        self.views.borrow_mut().push(View::Options(s, w));
        self.show_lean_page(app, true);
    }

    fn apply_option(self: &Rc<Self>, app: &Rc<App>, rest: &str) {
        let mut it = rest.split(':');
        let (id, idx) = (it.next().unwrap_or(""), it.next().and_then(|n| n.parse::<usize>().ok()));
        // Lean Back's Settings panel (not playback options): choosing a server changes nothing until Connect.
        match (id, idx) {
            ("server", Some(_)) | ("none", None) => return,
            ("connect", None) => {
                let pick = self.views.borrow().iter().rev().find_map(|v| match v {
                    View::Options(o, _) => o.borrow().server_index(),
                    _ => None,
                });
                let cand = pick.and_then(|i| self.server_choices.borrow().get(i).cloned());
                if let Some(c) = cand {
                    super::servers::connect_quiet(app, c);
                } else {
                    self.toast("Pick a server first, then press Connect");
                }
                return;
            }
            _ => {}
        }
        let Some(now) = player_page::lb_now(app) else { return };
        match (id, idx) {
            ("audio", Some(i)) => app.player.select_audio(i as i32),
            ("subtitles", Some(i)) => {
                let pick = i.checked_sub(1).and_then(|p| now.plan.subtitles.get(p)).map(|t| t.index);
                player_page::select_subtitle(app, &now.plan, pick);
            }
            ("sub_size", Some(i)) => {
                let st = {
                    let mut s = app.settings.borrow_mut();
                    s.subtitle_style.size_pct = nv::settings::SIZE_PRESETS.get(i).map(|p| p.1).unwrap_or(100);
                    s.subtitle_style.clone()
                };
                app.player.apply_subtitle_style(&st);
                app.save_settings();
            }
            ("sub_delay", Some(i)) => {
                let ms = [-1000, -500, -100, 0, 100, 500, 1000].get(i).copied().unwrap_or(0);
                let st = {
                    let mut s = app.settings.borrow_mut();
                    s.subtitle_style.delay_ms = ms;
                    s.subtitle_style.clone()
                };
                app.player.apply_subtitle_style(&st);
            }
            ("speed", Some(i)) => {
                let rate = [0.75, 1.0, 1.25, 1.5, 2.0].get(i).copied().unwrap_or(1.0);
                let _ = app.player.set_rate(rate);
            }
            ("quality", Some(i)) => {
                app.settings.borrow_mut().leanback_quality = i.checked_sub(1);
                app.save_settings();
                // Applies to the stream, so restart it at the same position.
                let pos = app.player.position_secs() as u64;
                let item = now.item.clone();
                player_page::lb_stop(app);
                player_page::start(app, &item, pos);
            }
            ("bookmark", None) => self.toggle_bookmark(app, &now.item),
            ("download", None) => player_page::download_youtube(app, &now.item),
            ("guide", None) => self.push_route(app, Route::LiveGuide),
            _ => {}
        }
    }

    // ---------------------------------------------------------- routes ----

    fn push_screen<S: Screen + 'static>(&self, s: Rc<RefCell<S>>, v: View) {
        self.nav.borrow_mut().push(Box::new(Shared(s)));
        self.views.borrow_mut().push(v);
    }

    /// Push the Timeline guide over the Pluto channels and the guide already loaded for the Live tab (no network
    /// on the UI thread: the loader reads that snapshot). Returns false when there is nothing to show.
    /// True when a session exists and the guide loaded for the Live tab (about 4 h) has not been extended yet.
    fn guide_needs_extending(&self, app: &Rc<App>) -> bool {
        let l = app.live.borrow();
        l.session.is_some() && !l.guide.is_empty() && l.guide_until < now_unix() + 3600
    }

    fn push_timeline(self: &Rc<Self>, app: &Rc<App>) -> bool {
        let channels = {
            let l = app.live.borrow();
            let ordered: Vec<nv::pluto::Channel> = if l.order.is_empty() { l.channels.clone() } else { l.order.iter().filter_map(|id| l.channels.iter().find(|c| &c.id == id).cloned()).collect() };
            ordered.into_iter().filter(|c| c.stitched).collect::<Vec<_>>()
        };
        let guide = app.live.borrow().guide.clone();
        if channels.is_empty() || guide.is_empty() {
            return false;
        }
        let loader: nv::lb::guide_src::PlutoLoader = Box::new(move |ids, _from, _to| ids.iter().filter_map(|id| guide.get(id).map(|p| (id.clone(), p.clone()))).collect());
        let src = nv::lb::guide_src::PlutoGuide::new(&channels, loader, Box::new(|| chrono::Utc::now().timestamp()));
        let mut guide = leanback::guide_model::TimelineGuide::new(Box::new(src), now_unix());
        guide.set_reminders(nv::lb::hints::load_reminders(&nv::lb::hints::reminders_path()));
        // Genre tabs: each channel's first Pluto category (only categories that have a playable channel become tabs).
        {
            let l = app.live.borrow();
            let names: std::collections::HashMap<&str, &str> = l.categories.iter().map(|c| (c.id.as_str(), c.name.as_str())).collect();
            let map: std::collections::HashMap<String, String> = l.channels.iter().filter(|c| c.stitched).filter_map(|c| c.category_ids.iter().find_map(|id| names.get(id.as_str())).map(|n| (c.id.clone(), n.to_string()))).collect();
            eprintln!("DBG cats={} chans={} map={}", l.categories.len(), l.channels.len(), map.len());
            guide.set_categories(map);
        }
        let g = Rc::new(RefCell::new(guide));
        let Some(display) = gdk::Display::default() else { return false };
        let mut tv = leanback::guide_view::TimelineView::new(&metrics_for_display(&display));
        tv.set_logo_loader(|url, pic| widgets::load_art_scaled(Some(url.to_string()), pic, (160, 120)));
        let view = Rc::new(RefCell::new(tv));
        let m = metrics_for_display(&display);
        let (pw, ph) = view.borrow().preview_size();
        g.borrow_mut().set_viewport(view.borrow().rows_fit(), 6);
        self.preview_box.set_size_request(pw, ph);
        self.preview_box.set_margin_start(m.margin_x);
        self.preview_box.set_margin_top(m.margin_y);
        self.push_screen(g.clone(), View::Timeline(g, view));
        true
    }

    /// The rows of the YouTube screen as tiles: planned from the feed, the watched marks, the resume store and the
    /// Watch-later list (all read from disk here, none from the network).
    fn yt_rows(&self, app: &Rc<App>) -> Vec<nv::lb::yt_screen::TileRow> {
        let now = now_unix();
        let entries = self.feed.borrow().clone();
        let acct = nv::ytaccount::load(&nv::ytaccount::path());
        let watched: HashSet<String> = acct.watched.iter().cloned().collect();
        let progress = nv::ytresume::Store::load(&nv::ytresume::path()).in_progress();
        let later = nv::ytlater::Later::load(&nv::ytlater::path());
        nv::lb::yt_screen::plan(&entries, &watched, &progress, later.items())
            .into_iter()
            .map(|row| {
                let live_ids: std::collections::HashSet<String> = self.feed.borrow().iter().filter(|e| e.live).map(|e| e.video_id.clone()).collect();
                let items: Vec<Item> = row
                    .videos
                    .iter()
                    .map(|v| {
                        let is_live = row.kind == nv::lb::yt_screen::RowKind::Live || live_ids.contains(&v.video_id);
                        Item {
                            id: nv::youtube::item_id(&v.video_id),
                            backend_id: nv::youtube::BACKEND_ID.into(),
                            kind: ItemKind::YouTube,
                            title: v.title.clone(),
                            overview: v.channel.clone(),
                            series_name: Some(v.channel.clone()),
                            has_primary: true,
                            played: v.watched,
                            added: v.published,
                            live: is_live,
                            ..Default::default()
                        }
                    })
                    .collect();
                let mut tiles = self.tiles_for(app, &items);
                for (t, v) in tiles.iter_mut().zip(&row.videos) {
                    t.subtitle = Some(if v.published > 0 { format!("{} \u{b7} {}", v.channel, nv::lb::yt_screen::time_ago(v.published, now)) } else { v.channel.clone() });
                    t.progress = v.progress;
                    t.played = v.watched;
                    t.is_new = nv::lb::yt_screen::is_new(v.published, now) && !v.watched && row.kind != nv::lb::yt_screen::RowKind::Live;
                    t.live = row.kind == nv::lb::yt_screen::RowKind::Live || live_ids.contains(&v.video_id);
                }
                nv::lb::yt_screen::TileRow { kind: row.kind, title: row.title, channel_id: row.channel_id, tiles }
            })
            .collect()
    }

    /// Open the YouTube screen on the saved feed at once; if the saved feed is old, refresh it in the background and
    /// slide the new videos in when they arrive. False when there is nothing to show.
    fn push_youtube(self: &Rc<Self>, app: &Rc<App>) -> bool {
        let cached = nv::ytfeed::load_cache(&nv::ytfeed::cache_path());
        let fetched_at = cached.as_ref().map(|c| c.fetched_at).unwrap_or(0);
        *self.feed.borrow_mut() = cached.map(|c| c.entries).unwrap_or_default();
        let rows = self.yt_rows(app);
        if rows.is_empty() {
            return false;
        }
        let screen = Rc::new(RefCell::new(nv::lb::yt_screen::YouTubeScreen::new(rows)));
        let w = build_yt_widgets();
        fill_yt(&screen.borrow(), &w);
        self.push_screen(screen.clone(), View::YouTube(screen, w));
        if now_unix() - fetched_at > nv::ytfeed::MAX_AGE_SECS {
            let app2 = app.clone();
            bg(
                || nv::ytfeed::refresh_cache(&nv::ytaccount::path(), &nv::ytfeed::cache_path(), now_unix()).is_ok(),
                move |ok| {
                    let Some(lb) = app2.lb.borrow().clone() else { return };
                    if ok {
                        *lb.feed.borrow_mut() = nv::ytfeed::load_cache(&nv::ytfeed::cache_path()).map(|c| c.entries).unwrap_or_default();
                        lb.refresh_yt(&app2);
                    }
                },
            );
        }
        true
    }

    /// Rebuild the rows of an open YouTube screen (new data, a Watch-later or watched change); focus stays put.
    fn refresh_yt(self: &Rc<Self>, app: &Rc<App>) {
        let rows = self.yt_rows(app);
        for v in self.views.borrow().iter() {
            if let View::YouTube(y, w) = v {
                y.borrow_mut().set_rows(rows);
                fill_yt(&y.borrow(), w);
                break;
            }
        }
        self.render(app);
    }

    /// Red on a video: add it to Watch later, or take it off. Kept on this box only.
    fn yt_toggle_later(self: &Rc<Self>, app: &Rc<App>, key: &str) {
        let Some(vid) = self.items.borrow().get(key).and_then(|it| nv::youtube::video_id(&it.id).map(str::to_string)) else { return };
        let entry = self.feed.borrow().iter().find(|e| e.video_id == vid).cloned();
        let path = nv::ytlater::path();
        let mut later = nv::ytlater::Later::load(&path);
        let saved = match &entry {
            Some(e) => nv::ytlater::Saved { video_id: vid.clone(), title: e.title.clone(), channel: e.channel.clone(), channel_id: e.channel_id.clone(), at: now_unix(), published: e.published },
            None => {
                let it = self.items.borrow().get(key).cloned().unwrap_or_default();
                nv::ytlater::Saved { video_id: vid.clone(), title: it.title.clone(), channel: it.series_name.clone().unwrap_or_default(), channel_id: String::new(), at: now_unix(), published: it.added }
            }
        };
        let on = later.toggle(saved);
        let _ = later.save(&path);
        self.toast(if on { "Added to Watch later" } else { "Removed from Watch later" });
        self.refresh_yt(app);
    }

    /// Yellow on a video: mark it watched, or unwatched. A local mark; YouTube is not told.
    /// W810: like the focused video on the viewer's YouTube account. Off unless Settings > Apps > "YouTube likes and subscriptions" is on;
    /// the browser's cookies are read only for this one request (`ytwrite`).
    fn yt_like(self: &Rc<Self>, key: &str) {
        let Some(vid) = self.items.borrow().get(key).and_then(|it| nv::youtube::video_id(&it.id).map(str::to_string)) else { return };
        if !nv::ytwrite::enabled() {
            self.toast("Turn on YouTube likes in Settings > Apps first");
            return;
        }
        self.toast("Liking\u{2026}");
        let me = self.clone();
        super::bg(
            move || -> Result<String, String> {
                let w = nv::ytwrite::Write::parse("like", &vid).map_err(|e| e.to_string())?;
                let profiles = nv::ytaccount::firefox_profiles();
                let p = nv::ytaccount::pick_profile(&profiles).ok_or("Firefox's cookies were not found")?;
                let cookies = nv::ytwrite::read_cookies(&p.path).map_err(|e| e.to_string())?;
                let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                nv::ytwrite::perform(&w, &cookies, &nv::ytwrite::Net, ts).map_err(|e| e.to_string())
            },
            move |res| match res {
                Ok(msg) => me.toast(&msg),
                Err(e) => me.toast(&e),
            },
        );
    }

    fn yt_toggle_watched(self: &Rc<Self>, app: &Rc<App>, key: &str) {
        let Some(vid) = self.items.borrow().get(key).and_then(|it| nv::youtube::video_id(&it.id).map(str::to_string)) else { return };
        let path = nv::ytaccount::path();
        let mut acct = nv::ytaccount::load(&path);
        let now_watched = !acct.watched.iter().any(|w| w == &vid);
        if acct.set_watched(&vid, now_watched) {
            let _ = nv::ytaccount::save(&path, &acct);
        }
        if now_watched {
            // A watched video is no longer "watch later".
            let lpath = nv::ytlater::path();
            let mut later = nv::ytlater::Later::load(&lpath);
            if later.remove(&vid) {
                let _ = later.save(&lpath);
            }
        }
        self.toast(if now_watched { "Marked watched" } else { "Marked unwatched" });
        self.refresh_yt(app);
    }

    /// The Cameras map. One screen and view are kept for the session so the live layers start once; the
    /// map takes the whole content area.
    fn push_cameras(self: &Rc<Self>) {
        let (tab, first) = {
            let mut slot = self.cameras.borrow_mut();
            let first = slot.is_none();
            if first {
                *slot = Some(super::wnynow::live::build());
            }
            match slot.as_ref() {
                Some(t) => (t.clone(), first),
                None => {
                    self.toast("Cameras could not open");
                    return;
                }
            }
        };
        tab.ensure_loaded();
        // Restart the tour only the first time this session; later visits resume where they left off.
        if first {
            tab.canvas().tour_restart();
        }
        let screen = Rc::new(RefCell::new(WnyScreen { canvas: tab.canvas().clone() }));
        self.push_screen(screen.clone(), View::Cameras(screen, tab));
    }

    fn push_browse(self: &Rc<Self>, route: Route, tiles: Vec<Tile>) {
        let s = Rc::new(RefCell::new(BrowseScreen::new(route, tiles, 5)));
        let w = build_browse_widgets(self, &s.borrow());
        self.push_screen(s.clone(), View::Browse(s, w));
    }

    fn push_route(self: &Rc<Self>, app: &Rc<App>, r: Route) {
        let allow = app.external_sources_allowed();
        match r {
            Route::Movies | Route::Shows => {
                let Some(a) = app.backend() else {
                    return self.osd.show(OsdModel::Toast("Sign in on the desktop first (Ctrl+L)".into()), self.now_ms());
                };
                let kinds = if r == Route::Movies { vec![ItemKind::Movie] } else { vec![ItemKind::Series] };
                let (be, app2, r2) = (a.be.clone(), app.clone(), r.clone());
                self.osd.show(OsdModel::Toast("Loading\u{2026}".into()), self.now_ms());
                let label = if r == Route::Movies { "movies" } else { "shows" };
                bg(
                    move || be.items(&ItemQuery { kinds, sort_by: Some("DateCreated".into()), descending: true, limit: 60, ..Default::default() }).map(|p| p.items),
                    move |res| {
                        if let Some(lb) = app2.lb.borrow().clone() {
                            match res {
                                Err(e) => {
                                    lb.toast(&format!("Could not load {label}: {e:#}"));
                                }
                                Ok(items) if items.is_empty() => {
                                    lb.toast(nv::lb::hints::empty_message(label));
                                }
                                Ok(items) => {
                                    let tiles = lb.tiles_for(&app2, &items);
                                    lb.push_browse(r2, tiles);
                                    lb.render(&app2);
                                }
                            }
                        }
                    },
                );
            }
            Route::LiveGuide if allow && self.guide_needs_extending(app) => {
                // Fetch the next 24 hours from now once (off the UI thread), then open the guide with them. Starting at now (not
                // after the cached hours) leaves no gap between the cached part and the new part.
                self.toast("Loading the guide\u{2026}");
                let session = app.live.borrow().session.clone();
                let ids: Vec<String> = app.live.borrow().channels.iter().filter(|c| c.stitched).map(|c| c.id.clone()).collect();
                let (app2, from) = (app.clone(), chrono::Utc::now() - chrono::Duration::minutes(30));
                bg(move || session.map(|s| s.guide(&ids, from, GUIDE_AHEAD_MIN)).unwrap_or_default(), move |extra| {
                    if let Some(lb) = app2.lb.borrow().clone() {
                        let got = !extra.is_empty();
                        {
                            let mut l = app2.live.borrow_mut();
                            nv::lb::guide_src::merge_guides(&mut l.guide, extra);
                            l.guide_until = from.timestamp() + GUIDE_AHEAD_MIN as i64 * 60; // also set when the fetch failed: do not retry on every open
                        }
                        lb.push_route(&app2, Route::LiveGuide);
                        if !got {
                            lb.toast("Could not load more guide data");
                        }
                    }
                });
                return;
            }
            Route::LiveGuide if allow => {
                // The real programme guide when the channel list and guide are loaded; the plain channel grid
                // otherwise (Pluto not loaded yet, or no guide data).
                if !self.push_timeline(app) {
                    let tiles = self.pluto_tiles(app, 400);
                    if tiles.is_empty() {
                        self.toast(nv::lb::hints::empty_message("live"));
                        return;
                    }
                    self.push_browse(Route::LiveGuide, tiles);
                }
            }
            Route::YouTubeGuide if allow => {
                // Television-style rows of thumbnail cards (new, continue, watch later, one row per channel).
                if !self.push_youtube(app) {
                    self.toast(nv::lb::hints::empty_message("youtube"));
                }
            }
            Route::Bookmarks if allow => {
                let tiles = self.bookmark_tiles(app);
                if tiles.is_empty() {
                    self.toast(nv::lb::hints::empty_message("bookmarks"));
                    return;
                }
                self.push_browse(Route::Bookmarks, tiles);
            }
            Route::Other(k) if k == "cameras" && allow => self.push_cameras(),
            Route::Search => self.push_search(app, allow),
            Route::Settings => {
                self.toast("Looking for servers\u{2026}");
                let app2 = app.clone();
                bg(nv::places::discover, move |found| {
                    if let Some(lb) = app2.lb.borrow().clone() {
                        let msg = match found.len() {
                            0 => "No servers found on this network".to_string(),
                            1 => "Found 1 server".to_string(),
                            n => format!("Found {n} servers"),
                        };
                        lb.open_settings(&app2, found);
                        lb.render(&app2);
                        lb.toast(&msg);
                    }
                });
                return;
            }
            _ => {}
        }
        self.render(app);
    }

    fn push_search(self: &Rc<Self>, app: &Rc<App>, allow: bool) {
        let mut titles: Vec<String> = self.bookmarks.borrow().items().iter().map(|b| b.title.clone()).collect();
        titles.extend(self.feed.borrow().iter().map(|e| e.title.clone()));
        titles.extend(app.live.borrow().channels.iter().map(|c| c.name.clone()));
        let suggest: leanback::keyboard::SuggestFn = Box::new(move |p: &str| {
            let q = p.to_lowercase();
            let mut out: Vec<String> = vec![];
            for t in &titles {
                // Complete to the first word that starts with what was typed.
                if let Some(w) = t.split_whitespace().find(|w| w.to_lowercase().starts_with(&q)) {
                    let w = w.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
                    if !w.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&w)) {
                        out.push(w);
                    }
                }
            }
            out
        });
        let s = Rc::new(RefCell::new(SearchScreen::new(suggest, allow)));
        let w = build_search_widgets();
        // Phone typing (W841): only when the user opted into the LAN with a token (R6).
        let token = std::env::var("NV_CONTROL_TOKEN").ok().filter(|t| !t.is_empty());
        let bind = std::env::var("NV_CONTROL_BIND").ok();
        match phone::availability(bind.as_deref(), token.as_deref()) {
            Ok(()) => {
                let port = app.settings.borrow().control_port + 1;
                self.phone.open("Type here to search");
                match (phone::serve(self.phone.clone(), &format!("{}:{port}", bind.as_deref().unwrap_or("0.0.0.0")), token.clone()), phone::lan_ip()) {
                    (Ok(run), Some(ip)) => {
                        *self.phone_run.borrow_mut() = Some(run);
                        let url = phone::entry_url(&ip, port, token.as_deref().unwrap_or(""));
                        if let Some(m) = phone::qr_matrix(&url) {
                            *w.qr_data.borrow_mut() = m;
                            w.qr.queue_draw();
                            w.qr.set_visible(true);
                        }
                        w.phone_note.set_text(&format!("Or type on your phone: scan the code ({ip}:{port})"));
                    }
                    _ => {
                        self.phone.close();
                        w.phone_note.set_text("Phone typing could not start (port in use or no network)");
                    }
                }
            }
            Err(why) => w.phone_note.set_text(&why),
        }
        self.push_screen(s.clone(), View::Search(s, w));
    }

    fn close_phone(&self) {
        self.phone.close();
        if let Some(run) = self.phone_run.borrow_mut().take() {
            run.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn run_search(self: &Rc<Self>, app: &Rc<App>, q: &str) {
        let q = q.to_string();
        let (be, allow) = (app.backend().map(|a| a.be.clone()), app.external_sources_allowed());
        let yt = allow && app.settings.borrow().youtube_enabled;
        // Local sources need no network: Pluto lineup names, bookmarks, cached subscriptions.
        let pluto: Vec<Tile> = if allow { self.pluto_tiles(app, 400).into_iter().filter(|t| t.title.to_lowercase().contains(&q.to_lowercase())).collect() } else { vec![] };
        let feed = self.feed.borrow().clone();
        let (app2, q2) = (app.clone(), q.clone());
        self.osd.show(OsdModel::Toast(format!("Searching for {q}…")), self.now_ms());
        bg(move || {
            let mut items: Vec<Item> = be.as_ref().and_then(|b| b.search(&q2, 20).ok()).unwrap_or_default();
            if yt {
                let q_lc = q2.to_lowercase();
                let hits: Vec<nv::ytfeed::Entry> = feed
                    .into_iter()
                    .filter(|e| !e.short && (e.title.to_lowercase().contains(&q_lc) || e.channel.to_lowercase().contains(&q_lc)))
                    .take(20)
                    .collect();
                let feed_items = nv::ytfeed::to_items(&hits, &std::collections::HashSet::new());
                let network = nv::youtube::search(&q2, 10).unwrap_or_default();
                items.extend(nv::lb::search::youtube_subscriptions_first(feed_items, network));
            }
            items
        }, move |items| {
            let Some(lb) = app2.lb.borrow().clone() else { return };
            let mut tiles = lb.tiles_for(&app2, &items);
            tiles.extend(pluto);
            for v in lb.views.borrow().iter() {
                if let View::Search(s, w) = v {
                    s.borrow_mut().set_results(tiles.clone());
                    fill_search_results(&lb, w, &s.borrow());
                }
            }
            lb.render(&app2);
        });
    }

    // ------------------------------------------------------------ data ----

    /// Tiles for items from the signed-in server or YouTube; remembers the items to open later.
    fn tiles_for(&self, app: &Rc<App>, items: &[Item]) -> Vec<Tile> {
        let a = app.backend();
        let mut out = vec![];
        for it in items {
            let (art, fan) = match it.backend_id.as_str() {
                nv::youtube::BACKEND_ID => (nv::youtube::video_id(&it.id).map(nv::youtube::thumbnail_url), None),
                nv::pluto::BACKEND_ID => (None, None),
                _ => match &a {
                    Some(a) => (a.be.image_url_for(it, "Primary", 450), a.be.image_url_for(it, "Backdrop", 1080)),
                    None => (None, None),
                },
            };
            let t = Tile::from_item(it, art, fan);
            self.items.borrow_mut().insert(t.key(), it.clone());
            out.push(t);
        }
        out
    }

    fn pluto_tiles(&self, app: &Rc<App>, limit: usize) -> Vec<Tile> {
        let l = app.live.borrow();
        let now = now_unix();
        let mut v = vec![];
        let chans: Vec<&nv::pluto::Channel> = if l.order.is_empty() { l.channels.iter().collect() } else { l.order.iter().filter_map(|id| l.channels.iter().find(|c| &c.id == id)).collect() };
        for ch in chans.into_iter().filter(|c| c.stitched).take(limit) {
            let nownext = l.guide.get(&ch.id).and_then(|p| nv::pluto::now_next(p, now).0);
            let it = Item {
                id: nv::pluto::item_id(&ch.id),
                backend_id: nv::pluto::BACKEND_ID.into(),
                kind: ItemKind::Channel,
                title: if ch.number > 0 { format!("{} · {}", ch.number, ch.name) } else { ch.name.clone() },
                overview: nownext.map(|p| p.title.clone()).unwrap_or_else(|| ch.summary.clone()),
                live: true,
                ..Default::default()
            };
            let mut t = Tile::from_item(&it, ch.logo_url.clone(), nownext.and_then(|p| p.thumbnail.clone()));
            t.subtitle = nownext.map(|p| p.title.clone());
            t.progress = nownext.map(|p| p.progress(now));
            self.items.borrow_mut().insert(t.key(), it);
            v.push(t);
        }
        v
    }

    fn youtube_tiles(&self, app: &Rc<App>, limit: usize) -> Vec<Tile> {
        let watched: HashSet<String> = nv::ytaccount::load(&nv::ytaccount::path()).watched.into_iter().collect();
        let entries: Vec<nv::ytfeed::Entry> = self.feed.borrow().iter().take(limit).cloned().collect();
        let items = nv::ytfeed::to_items(&entries, &watched);
        self.tiles_for(app, &items)
    }

    fn bookmark_tiles(&self, app: &Rc<App>) -> Vec<Tile> {
        let items: Vec<Item> = self.bookmarks.borrow().items().iter().map(Bookmark::to_item).collect();
        self.tiles_for(app, &items)
    }

    /// Fetch everything Home shows, off the UI thread, then fill the rows.
    pub fn load_home(self: &Rc<Self>, app: &Rc<App>) {
        let be = app.backend().map(|a| a.be.clone());
        let ext = app.external_sources_allowed();
        let (pluto_on, yt_on) = (ext && app.settings.borrow().pluto_enabled, ext && app.settings.borrow().youtube_enabled);
        let session = app.live.borrow().session.clone().filter(|s| s.is_fresh(now_unix()));
        struct Fetched {
            resume: Vec<Item>,
            next_up: Vec<Item>,
            latest: Vec<Item>,
            pluto: Option<(nv::pluto::Session, Vec<nv::pluto::Channel>, HashMap<String, Vec<nv::pluto::Program>>)>,
            feed: Vec<nv::ytfeed::Entry>,
        }
        let app2 = app.clone();
        bg(move || {
            let mut d = Fetched { resume: vec![], next_up: vec![], latest: vec![], pluto: None, feed: vec![] };
            if let Some(be) = &be {
                d.resume = be.resume(16).unwrap_or_default();
                d.next_up = be.next_up(16).unwrap_or_default();
                for l in be.libraries().unwrap_or_default().iter().filter(|l| l.is_video()) {
                    d.latest.extend(be.latest(&l.id, 12).unwrap_or_default());
                }
            }
            if pluto_on {
                let now = now_unix();
                let res = session.map(Ok).unwrap_or_else(|| nv::pluto::start_session(now));
                if let Ok(s) = res {
                    if let Ok(chs) = s.channels() {
                        let ids: Vec<String> = chs.iter().filter(|c| c.stitched).take(40).map(|c| c.id.clone()).collect();
                        let g = s.guide(&ids, chrono::Utc::now(), 60);
                        d.pluto = Some((s, chs, g));
                    }
                }
            }
            if yt_on {
                d.feed = nv::ytfeed::load_cache(&nv::ytfeed::cache_path()).map(|c| c.entries).unwrap_or_default();
            }
            d
        }, move |d| {
            let Some(lb) = app2.lb.borrow().clone() else { return };
            if let Some((s, chs, g)) = d.pluto {
                let mut l = app2.live.borrow_mut();
                l.session = Some(s);
                let mut sorted = chs.clone();
                sorted.sort_by_key(|c| if c.number == 0 { u32::MAX } else { c.number });
                l.order = sorted.iter().map(|c| c.id.clone()).collect();
                l.channels = chs;
                l.guide.extend(g);
            }
            *lb.feed.borrow_mut() = d.feed;
            let mut resume = d.resume;
            resume.extend(d.next_up);
            let recent = home::unified(d.latest, &|_| true);
            let inputs = HomeInputs {
                resume: lb.tiles_for(&app2, &resume),
                live_now: lb.pluto_tiles(&app2, 12),
                youtube_new: lb.youtube_tiles(&app2, 20),
                bookmarks: lb.bookmark_tiles(&app2),
                recent: lb.tiles_for(&app2, &recent),
            };
            *lb.home_inputs.borrow_mut() = inputs;
            lb.refresh_home_rows(&app2);
            // Same background refresh as the YouTube screen: Home's "new" row must not sit on a stale cache.
            if yt_on {
                let fetched_at = nv::ytfeed::load_cache(&nv::ytfeed::cache_path()).map(|c| c.fetched_at).unwrap_or(0);
                if now_unix() - fetched_at > nv::ytfeed::MAX_AGE_SECS {
                    let app3 = app2.clone();
                    bg(
                        || nv::ytfeed::refresh_cache(&nv::ytaccount::path(), &nv::ytfeed::cache_path(), now_unix()).is_ok(),
                        move |ok| {
                            let Some(lb) = app3.lb.borrow().clone() else { return };
                            if !ok {
                                return;
                            }
                            *lb.feed.borrow_mut() = nv::ytfeed::load_cache(&nv::ytfeed::cache_path()).map(|c| c.entries).unwrap_or_default();
                            lb.home_inputs.borrow_mut().youtube_new = lb.youtube_tiles(&app3, 20);
                            lb.refresh_home_rows(&app3);
                        },
                    );
                }
            }
        });
    }

    fn refresh_home_rows(self: &Rc<Self>, app: &Rc<App>) {
        // Bookmarks are local and may have just changed: rebuild that row from the store.
        let bm = self.bookmark_tiles(app);
        self.home_inputs.borrow_mut().bookmarks = bm;
        let inputs = self.home_inputs.borrow().clone();
        if let Some(View::Home(h, w)) = self.views.borrow().first() {
            h.borrow_mut().set_inputs(&inputs);
            fill_home(self, &h.borrow(), w);
        }
        self.render(app);
    }

    // ------------------------------------------------------------- tick ---

    /// "Still watching?": ask after 3 h without a key, then pause (video) or stop (live channel).
    fn tick_still(self: &Rc<Self>, app: &Rc<App>, now: u64) {
        use nv::lb::still::StillAction as S;
        let now_info = player_page::lb_now(app);
        let playing = now_info.is_some() && player_page::lb_player_visible(app) && app.player.state() == nv::player::PlayState::Playing;
        let live = now_info.as_ref().map(|n| n.live).unwrap_or(false);
        // Fanart-less screensaver: black with a clock after 10 minutes in menus.
        if self.still.borrow().screensaver(now) {
            self.saver.show(None, &chrono::Local::now().format("%H:%M").to_string());
        }
        let act = self.still.borrow_mut().tick(now, playing, live);
        match act {
            S::None => {}
            S::Show(left) => {
                self.still_view.render(leanback::idle::StillWatchingResult::Waiting { seconds_left: left });
            }
            S::Dismiss => self.still_view.dismiss(),
            S::Pause => {
                self.still_view.dismiss();
                let _ = app.player.pause();
                self.osd.show(OsdModel::Toast("Paused: nobody answered \"Still watching?\"".into()), now);
            }
            S::Stop => {
                self.still_view.dismiss();
                player_page::lb_stop(app);
                self.osd.show(OsdModel::Toast("Stopped the channel: nobody answered \"Still watching?\"".into()), now);
            }
        }
    }

    fn tick(self: &Rc<Self>, app: &Rc<App>) {
        let now = self.now_ms();
        let held = self.hub.borrow_mut().tick(now);
        if !held.is_empty() {
            self.feed(app, Source::Evdev, held);
        }
        self.osd.refresh(now);
        self.tick_still(app, now);
        let cmd = self.preview.borrow_mut().tick(now);
        self.apply_preview(app, cmd);
        // The programme guide keeps its own clock (the "now" line, "starting soon" tints, reminders).
        if now / 1000 != self.last_guide_tick.get() {
            self.last_guide_tick.set(now / 1000);
            let tl = self.views.borrow().last().and_then(|v| if let View::Timeline(g, _) = v { Some(g.clone()) } else { None });
            if let Some(g) = tl {
                let fx = g.borrow_mut().tick(now_unix());
                if !fx.is_empty() {
                    self.apply(app, fx);
                } else {
                    self.render(app);
                }
            }
        }
        // Phone text arrives once per send.
        if let Some(text) = self.phone.take() {
            for v in self.views.borrow().iter() {
                if let View::Search(s, _) = v {
                    s.borrow_mut().set_text(&text);
                }
            }
            self.render(app);
        }
        // Keep the playback screen in step with the real player.
        let playing_now = player_page::lb_now(app);
        let visible = player_page::lb_player_visible(app);
        let pb_index = self.views.borrow().iter().position(|v| matches!(v, View::Playback(_)));
        if visible && pb_index.is_none() && playing_now.is_some() {
            self.enter_playback(app);
        } else if !visible && pb_index.is_some() {
            // The player left (stopped, ended, error): drop Playback and anything over it.
            let idx = pb_index.unwrap_or(1);
            while self.nav.borrow().depth() > idx.max(1) {
                self.nav.borrow_mut().dispatch(Action::Back, now);
            }
            self.views.borrow_mut().truncate(self.nav.borrow().depth());
            self.render(app);
        }
        let top_playback = self.nav.borrow().top().route() == Route::Playback;
        if let (Some(View::Playback(p)), Some(n)) = (self.views.borrow().last(), &playing_now) {
            let _ = top_playback;
            let mut p = p.borrow_mut();
            p.set_playing(app.player.state() == nv::player::PlayState::Playing);
            p.set_clock(app.player.position_secs() as i64, app.player.duration_secs().map(|d| d as i64));
            let fx = p.tick(now);
            drop(p);
            // A new item (tuned, stepped, autoplayed) brings the info bar up (W865).
            if *self.last_item.borrow() != n.item.id {
                *self.last_item.borrow_mut() = n.item.id.clone();
                if let Some(View::Playback(p)) = self.views.borrow().last() {
                    let mut p = p.borrow_mut();
                    p.set_info(self.info_for(app, &n.item));
                    drop(p);
                }
                self.osd.show(OsdModel::Info(self.info_for(app, &n.item)), now);
            } else if let Some(View::Playback(p)) = self.views.borrow().last() {
                p.borrow_mut().set_info(self.info_for(app, &n.item));
            }
            if !fx.is_empty() {
                self.apply(app, fx);
            }
        }
    }

    fn enter_playback(self: &Rc<Self>, app: &Rc<App>) {
        let Some(n) = player_page::lb_now(app) else { return };
        let ctx = self.playback_context(&n.item);
        let chans = self.pluto_channels(app);
        if ctx.is_live() {
            // Remember what was on before this channel (a re-entry on the same channel changes nothing).
            let number = chans.iter().find(|c| c.id == n.item.id).and_then(|c| c.number);
            if let Some(num) = number {
                let mut h = self.channel_history.borrow_mut();
                if h.0 != Some(num) {
                    *h = (Some(num), h.0);
                }
            }
        }
        let previous = if ctx.is_live() { self.channel_history.borrow().1 } else { None };
        let mut s = PlaybackScreen::new(ctx).with_channels(chans).with_previous_channel(previous);
        s.set_info(self.info_for(app, &n.item));
        let s = Rc::new(RefCell::new(s));
        // Drop anything stacked above Home from before (options left open, etc.).
        self.nav.borrow_mut().push(Box::new(Shared(s.clone())));
        self.views.borrow_mut().push(View::Playback(s));
        *self.last_item.borrow_mut() = String::new();
        self.show_lean_page(app, false);
        self.render(app);
        // No popup when playback opens (the owner asked for none): the key hints that used to show here are gone.
    }

    /// Toasts in Lean Back are drawn by the OSD, large and at the bottom.
    pub fn toast(&self, msg: &str) {
        self.osd.show(OsdModel::Toast(msg.to_string()), self.now_ms());
    }

    pub fn info_for(&self, app: &Rc<App>, it: &Item) -> InfoBar {
        let now = now_unix();
        if let Some(ch) = nv::pluto::channel_id(&it.id).and_then(|id| super::live::find(app, id)) {
            let l = app.live.borrow();
            let progs = l.guide.get(&ch.id);
            let (cur, next) = progs.map(|p| nv::pluto::now_next(p, now)).unwrap_or((None, None));
            return InfoBar {
                logo_url: ch.logo_url.clone(),
                number: (ch.number > 0).then_some(ch.number),
                title: ch.name.clone(),
                subtitle: None,
                now: cur.map(|p| p.title.clone()),
                next: next.map(|p| p.title.clone()),
                progress: cur.map(|p| p.progress(now)),
                enriched: false,
            };
        }
        let pos = app.player.position_secs();
        let dur = app.player.duration_secs().unwrap_or(0.0);
        InfoBar {
            title: it.display_title(),
            subtitle: it.series_name.clone().filter(|_| it.kind != ItemKind::Episode).or_else(|| it.year.map(|y| y.to_string())),
            progress: (dur > 0.0).then(|| (pos / dur) as f32),
            now: Some(format!("{} / {}", leanback::osd_view::fmt_time(pos as i64), leanback::osd_view::fmt_time(dur as i64))).filter(|_| dur > 0.0),
            ..Default::default()
        }
    }

    /// Show the lean stack child (options over the video) or the desktop child (the player).
    fn show_lean_page(&self, app: &Rc<App>, lean: bool) {
        if let Some(stack) = app.stack.borrow().as_ref() {
            stack.set_visible_child_name(if lean { "lb" } else { "desktop" });
        }
    }

    // ----------------------------------------------------------- render ---

    /// Redraw from the models: swap the visible screen, focus, backdrop, legend.
    pub fn render(self: &Rc<Self>, app: &Rc<App>) {
        // Drop views the Navigator popped; close what they owned.
        let depth = self.nav.borrow().depth();
        let had_search = self.views.borrow().iter().any(|v| matches!(v, View::Search(..)));
        self.views.borrow_mut().truncate(depth);
        if had_search && !self.views.borrow().iter().any(|v| matches!(v, View::Search(..))) {
            self.close_phone();
        }
        let views = self.views.borrow();
        let Some(top) = views.last() else { return };
        let top_is_playback = matches!(top, View::Playback(_));
        // Playback shows the player page; every other screen (options over a video included) the lean page.
        if self.mode.get() == Mode::LeanBack {
            self.show_lean_page(app, !top_is_playback);
        }
        if let Some(w) = top.widget() {
            if self.content.first_child().as_ref() != Some(&w) {
                while let Some(c) = self.content.first_child() {
                    self.content.remove(&c);
                }
                w.set_vexpand(true);
                self.content.append(&w);
            }
        }
        let legend = match top {
            View::Home(h, w) => {
                for (i, b) in w.menu.iter().enumerate() {
                    b.remove_css_class("lb-active");
                    if h.borrow().menu().get(i) == Some(&home::MenuItem::Home) {
                        b.add_css_class("lb-active");
                    }
                }
                render_home(self, &h.borrow(), w);
                h.borrow().legend()
            }
            View::Browse(b, w) => {
                render_browse(self, &b.borrow(), w);
                b.borrow().legend()
            }
            View::Search(s, w) => {
                render_search(self, &s.borrow(), w);
                s.borrow().legend()
            }
            View::Options(o, w) => {
                render_options(&o.borrow(), w);
                Legend::default()
            }
            View::Playback(_) => Legend::default(),
            View::Timeline(g, v) => {
                v.borrow_mut().update(&g.borrow());
                g.borrow().legend()
            }
            View::Shelf(g, v) => {
                v.borrow_mut().update(&g.borrow(), SHELF_ROWS);
                g.borrow().legend()
            }
            View::YouTube(y, w) => {
                render_yt(self, &y.borrow(), w);
                y.borrow().legend()
            }
            View::Cameras(g, _) => g.borrow().legend(),
        };
        self.legend.set(&legend);
        self.preview_follow_focus(app);
    }

    /// Feed the guide's focused channel to the preview controller; any other screen closes it.
    fn preview_follow_focus(self: &Rc<Self>, app: &Rc<App>) {
        let focused = match self.views.borrow().last() {
            Some(View::Timeline(g, _)) => g.borrow().focused_channel().filter(|c| c.streamable).map(|c| c.id.clone()),
            _ => None,
        };
        let on_guide = focused.is_some() || matches!(self.views.borrow().last(), Some(View::Timeline(..)));
        let now = self.now_ms();
        let cmd = {
            let mut p = self.preview.borrow_mut();
            let _ = p.set_enabled(app.settings.borrow().lean_preview);
            if on_guide { p.focus(focused.as_deref(), now) } else { p.close() }
        };
        self.apply_preview(app, cmd);
    }

    fn apply_preview(self: &Rc<Self>, app: &Rc<App>, cmd: Option<leanback::preview::PreviewCommand>) {
        use leanback::preview::PreviewCommand as C;
        match cmd {
            Some(C::Stop) => {
                if let Some(p) = self.preview_player.borrow().as_ref() {
                    p.stop();
                }
                self.preview_pic.set_visible(false);
            }
            Some(C::Start(channel)) => {
                let now = self.now_ms();
                // A preview that keeps failing is switched off for a while: the guide still works without it.
                if self.preview_breaker.borrow().is_open(now) {
                    return;
                }
                // The preview is a nicety: whatever goes wrong inside it (a RefCell double borrow in a callback, W1105)
                // must never take the whole app down.
                if let Err(f) = leanback::guard::run("channel preview", || self.start_preview(app, &channel)) {
                    tracing::warn!("{f}");
                    if let Some(p) = self.preview_player.borrow().as_ref() {
                        p.stop();
                    }
                    self.preview_pic.set_visible(false);
                    if self.preview_breaker.borrow_mut().record(now) {
                        self.osd.show(OsdModel::Toast("Previews are turned off for now: they kept failing".into()), now);
                    }
                }
            }
            None => {}
        }
    }

    /// Start the muted preview of `channel` (the body of `apply_preview`'s Start, run inside the crash guard).
    fn start_preview(self: &Rc<Self>, app: &Rc<App>, channel: &str) {
        let url = app.live.borrow().session.clone().filter(|s| s.is_fresh(chrono::Utc::now().timestamp())).map(|s| s.stream_url(channel));
        let Some(url) = url else { return };
        // Copy the handle out first: the closure below writes to the same cell, and a live borrow here panicked.
        let existing = self.preview_player.borrow().clone();
        let player = existing.or_else(|| {
            let sink = gstreamer::ElementFactory::make("gtk4paintablesink").build().ok()?;
            let paintable = sink.property::<gdk::Paintable>("paintable");
            // The preview has no sound: a fake audio sink, and volume 0 as well.
            let audio = gstreamer::ElementFactory::make("fakesink").build().ok()?;
            let p = Rc::new(nv::player::Player::new(Some(sink), Some(audio)).ok()?);
            p.set_volume(0.0);
            p.set_video_only(true);
            self.preview_pic.set_paintable(Some(&paintable));
            *self.preview_player.borrow_mut() = Some(p.clone());
            Some(p)
        });
        if let Some(p) = player {
            p.set_live(true);
            p.set_uri(&url);
            let _ = p.play();
            self.preview_pic.set_visible(true);
        }
    }

    fn set_backdrop(&self, url: Option<String>) {
        if *self.backdrop_url.borrow() == url {
            return;
        }
        *self.backdrop_url.borrow_mut() = url.clone();
        match url {
            Some(u) => {
                // Decode at screen size off the UI thread; drop the result if focus has moved on meanwhile.
                let want = u.clone();
                let app_lb = self.self_weak.borrow().clone();
                widgets::load_art_scaled_guarded(Some(u), &self.backdrop, (1920, 1080), move || {
                    app_lb.as_ref().and_then(|w| w.upgrade()).map(|lb| lb.backdrop_url.borrow().as_deref() == Some(want.as_str())).unwrap_or(false)
                });
            }
            None => self.backdrop.set_paintable(None::<&gdk::Paintable>),
        }
    }
}

/// How far ahead the Live TV guide is loaded (minutes): 24 hours.
const GUIDE_AHEAD_MIN: u32 = 24 * 60;

// ---------------------------------------------------------------- widgets ---

fn tile_button(t: &Tile, size: (i32, i32)) -> gtk::Button {
    let b = gtk::Button::new();
    b.set_size_request(size.0, size.1);
    b.set_hexpand(false);
    b.set_vexpand(false);
    b.add_css_class("lb-tile");
    b.add_css_class("lb-focusable");
    b.set_can_focus(true);
    let ov = gtk::Overlay::new();
    let pic = widgets::art_picture(1, 1);
    pic.set_can_shrink(true);
    pic.set_content_fit(if t.source == Src::Pluto { gtk::ContentFit::Contain } else { gtk::ContentFit::Cover });
    // Tiles are small: decode the poster at tile size (twice, for sharpness), off the UI thread.
    widgets::load_art_scaled(t.art_url.clone(), &pic, (size.0 * 2, size.1 * 2));
    ov.set_child(Some(&pic));
    let cap = gtk::Box::new(gtk::Orientation::Vertical, 0);
    cap.add_css_class("lb-tile-caption-box");
    cap.set_valign(gtk::Align::End);
    let title = gtk::Label::new(Some(&t.title));
    title.set_xalign(0.0);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_max_width_chars(18);
    title.add_css_class("lb-tile-caption");
    cap.append(&title);
    if let Some(s) = &t.subtitle {
        let sub = gtk::Label::new(Some(s));
        sub.set_xalign(0.0);
        sub.set_ellipsize(gtk::pango::EllipsizeMode::End);
        sub.set_max_width_chars(22);
        sub.add_css_class("lb-dim");
        sub.add_css_class("lb-small");
        cap.append(&sub);
    }
    if let Some(p) = t.progress.filter(|_| !t.live) {
        let bar = gtk::ProgressBar::new();
        bar.set_fraction(p as f64);
        bar.add_css_class("lb-progress");
        cap.append(&bar);
    }
    ov.add_overlay(&cap);
    let badge = gtk::Label::new(Some(if t.live { "LIVE" } else { t.source.label() }));
    badge.add_css_class("lb-badge");
    if t.live {
        badge.add_css_class("lb-badge-live");
    }
    badge.set_halign(gtk::Align::Start);
    badge.set_valign(gtk::Align::Start);
    badge.set_margin_start(8);
    badge.set_margin_top(8);
    ov.add_overlay(&badge);
    // What the file is: disc (DVD, Blu-ray) and picture (4K, HDR) badges in the poster's top-right corner.
    if !t.brands.is_empty() && !t.live {
        let row = leanback::view::brand_row(&t.brands);
        row.set_halign(gtk::Align::End);
        row.set_valign(gtk::Align::Start);
        row.set_margin_end(8);
        row.set_margin_top(8);
        ov.add_overlay(&row);
    }
    // A scrolled window with no natural-size propagation pins the tile to exactly `size`,
    // however large the artwork is.
    let sw = gtk::ScrolledWindow::new();
    sw.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
    sw.set_size_request(size.0, size.1);
    sw.set_child(Some(&ov));
    b.set_child(Some(&sw));
    // Screen-reader label (R10, W745 pattern).
    b.update_property(&[gtk::accessible::Property::Label(&format!("{}, {}", t.title, t.source.label()))]);
    b
}

struct YtWidgets {
    root: gtk::Box,
    rows_box: gtk::Box,
    cards: RefCell<HashMap<u32, gtk::Button>>,
    /// The focused video's full title and its line below (channel, when, views).
    title: gtk::Label,
    sub: gtk::Label,
    note: gtk::Label,
}

/// Landscape thumbnail card (16:9): the picture, the title over a dark strip at its foot, a check mark when watched, a
/// progress bar when part-watched.
fn yt_card(t: &Tile, size: (i32, i32)) -> gtk::Button {
    let b = gtk::Button::new();
    b.set_size_request(size.0, size.1);
    b.set_hexpand(false);
    b.set_vexpand(false);
    b.add_css_class("lb-yt-card");
    b.add_css_class("lb-focusable");
    if t.played {
        b.add_css_class("lb-played");
    }
    b.set_can_focus(true);
    let ov = gtk::Overlay::new();
    let pic = widgets::art_picture(1, 1);
    pic.set_can_shrink(true);
    pic.set_content_fit(gtk::ContentFit::Cover);
    widgets::load_art_scaled(t.art_url.clone(), &pic, (size.0 * 2, size.1 * 2));
    ov.set_child(Some(&pic));
    let cap = gtk::Box::new(gtk::Orientation::Vertical, 0);
    cap.add_css_class("lb-tile-caption-box");
    cap.set_valign(gtk::Align::End);
    let title = gtk::Label::new(Some(&t.title));
    title.set_xalign(0.0);
    title.set_wrap(true);
    title.set_lines(2);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_max_width_chars(30);
    title.add_css_class("lb-tile-caption");
    cap.append(&title);
    if let Some(s) = &t.subtitle {
        let sub = gtk::Label::new(Some(s));
        sub.set_xalign(0.0);
        sub.set_ellipsize(gtk::pango::EllipsizeMode::End);
        sub.add_css_class("lb-dim");
        sub.add_css_class("lb-small");
        cap.append(&sub);
    }
    if let Some(p) = t.progress.filter(|p| *p > 0.0) {
        let bar = gtk::ProgressBar::new();
        bar.set_fraction(p as f64);
        bar.add_css_class("lb-progress");
        cap.append(&bar);
    }
    ov.add_overlay(&cap);
    if t.live {
        let badge = gtk::Label::new(Some("LIVE"));
        badge.add_css_class("lb-badge");
        badge.add_css_class("lb-badge-live");
        badge.set_halign(gtk::Align::Start);
        badge.set_valign(gtk::Align::Start);
        badge.set_margin_start(8);
        badge.set_margin_top(8);
        ov.add_overlay(&badge);
    } else if t.played {
        let check = gtk::Label::new(Some("\u{2713} Watched"));
        check.add_css_class("lb-yt-check");
        check.set_halign(gtk::Align::End);
        check.set_valign(gtk::Align::Start);
        check.set_margin_end(8);
        check.set_margin_top(8);
        ov.add_overlay(&check);
    } else if t.is_new {
        let badge = gtk::Label::new(Some("NEW"));
        badge.add_css_class("lb-yt-new");
        badge.set_halign(gtk::Align::Start);
        badge.set_valign(gtk::Align::Start);
        badge.set_margin_start(8);
        badge.set_margin_top(8);
        ov.add_overlay(&badge);
    }
    let sw = gtk::ScrolledWindow::new();
    sw.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
    sw.set_size_request(size.0, size.1);
    sw.set_child(Some(&ov));
    b.set_child(Some(&sw));
    b.update_property(&[gtk::accessible::Property::Label(&format!("{}{}", t.title, if t.played { ", watched" } else { "" }))]);
    b
}

fn build_yt_widgets() -> Rc<YtWidgets> {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    root.add_css_class("lb-root");
    let head = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let heading = widgets::label("YouTube", &["lb-title"]);
    heading.set_xalign(0.0);
    let title = gtk::Label::new(None);
    title.set_xalign(0.0);
    title.set_wrap(true);
    title.set_lines(2);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.add_css_class("lb-heading");
    let sub = gtk::Label::new(None);
    sub.set_xalign(0.0);
    sub.add_css_class("lb-dim");
    head.append(&heading);
    head.append(&title);
    head.append(&sub);
    let rows_box = gtk::Box::new(gtk::Orientation::Vertical, 14);
    let sw = gtk::ScrolledWindow::new();
    sw.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    sw.set_vexpand(true);
    sw.set_child(Some(&rows_box));
    let note = gtk::Label::new(None);
    note.set_xalign(0.0);
    note.add_css_class("lb-dim");
    root.append(&head);
    root.append(&sw);
    root.append(&note);
    Rc::new(YtWidgets { root, rows_box, cards: RefCell::new(HashMap::new()), title, sub, note })
}

/// Card size for the YouTube screen: five across a 1080p screen.
const YT_CARD: (i32, i32) = (330, 186);

fn fill_yt(y: &nv::lb::yt_screen::YouTubeScreen, w: &YtWidgets) {
    while let Some(c) = w.rows_box.first_child() {
        w.rows_box.remove(&c);
    }
    let mut map = HashMap::new();
    for (r, row) in y.rows().iter().enumerate() {
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        head.set_halign(gtk::Align::Start);
        if row.kind == nv::lb::yt_screen::RowKind::Channel {
            if let Some(id) = row.channel_id.as_deref() {
                if let Some(p) = nv::ytavatar::cached(id) {
                    let pic = gtk::Picture::new();
                    pic.set_filename(Some(&p));
                    pic.set_content_fit(gtk::ContentFit::Cover);
                    pic.set_size_request(36, 36);
                    pic.add_css_class("lb-yt-avatar");
                    head.append(&pic);
                }
            }
        }
        head.append(&widgets::label(&row.title, &["lb-heading", "lb-row-title"]));
        col.append(&head);
        let strip = gtk::Box::new(gtk::Orientation::Horizontal, 20);
        // Room around the cards: the focus ring is drawn outside a card and the scroll areas clip at their edge.
        strip.set_margin_start(14);
        strip.set_margin_end(14);
        strip.set_margin_top(14);
        strip.set_margin_bottom(14);
        for (c, t) in row.tiles.iter().enumerate() {
            let b = yt_card(t, YT_CARD);
            map.insert(1000 + (r * 100 + c) as u32, b.clone());
            strip.append(&b);
        }
        let hs = gtk::ScrolledWindow::new();
        hs.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        hs.set_child(Some(&strip));
        col.append(&hs);
        w.rows_box.append(&col);
    }
    *w.cards.borrow_mut() = map;
    w.note.set_text(if y.rows().is_empty() { "No videos yet. Re-import your subscriptions or check the network." } else { "" });
}

fn render_yt(lb: &Rc<Lb>, y: &nv::lb::yt_screen::YouTubeScreen, w: &YtWidgets) {
    let focused = y.graph().focused();
    for (id, b) in w.cards.borrow().iter() {
        if Some(*id) == focused {
            b.add_css_class("lb-focused");
            b.grab_focus();
        } else {
            b.remove_css_class("lb-focused");
        }
    }
    match y.focused_tile() {
        Some(t) => {
            w.title.set_text(&t.title);
            w.sub.set_text(t.subtitle.as_deref().unwrap_or(""));
        }
        None => {
            w.title.set_text("");
            w.sub.set_text("");
        }
    }
    let _ = lb;
}

fn build_home_widgets(h: &HomeScreen) -> Rc<HomeWidgets> {
    let root = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    let menu_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    menu_box.add_css_class("lb-menu");
    menu_box.set_valign(gtk::Align::Center);
    let mut menu = vec![];
    for m in h.menu() {
        let b = gtk::Button::with_label(m.label());
        b.add_css_class("lb-menu-item");
        b.add_css_class("lb-focusable");
        if let Some(l) = b.child().and_then(|c| c.downcast::<gtk::Label>().ok()) {
            l.set_xalign(0.0);
        }
        menu_box.append(&b);
        menu.push(b);
    }
    let right = gtk::Box::new(gtk::Orientation::Vertical, 8);
    right.set_hexpand(true);
    let info = gtk::Box::new(gtk::Orientation::Vertical, 6);
    info.set_vexpand(true);
    info.set_valign(gtk::Align::End);
    let title = gtk::Label::new(None);
    title.add_css_class("lb-title");
    title.set_xalign(0.0);
    title.set_wrap(true);
    let sub = gtk::Label::new(None);
    sub.add_css_class("lb-dim");
    sub.set_xalign(0.0);
    let summary = gtk::Label::new(None);
    summary.set_xalign(0.0);
    summary.set_wrap(true);
    summary.set_lines(3);
    summary.set_ellipsize(gtk::pango::EllipsizeMode::End);
    summary.set_max_width_chars(80);
    summary.add_css_class("lb-small");
    let note = gtk::Label::new(None);
    note.add_css_class("lb-dim");
    note.set_xalign(0.0);
    info.append(&title);
    info.append(&sub);
    info.append(&summary);
    info.append(&note);
    let rows_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_min_content_height(420);
    scroller.set_child(Some(&rows_box));
    right.append(&info);
    right.append(&scroller);
    root.append(&menu_box);
    root.append(&right);
    Rc::new(HomeWidgets { root, menu, rows_box, tiles: RefCell::new(HashMap::new()), title, sub, summary, note })
}

/// Rebuild the widget rows after data arrives (only a handful of rows x 20 tiles; R9 caps them).
fn fill_home(lb: &Rc<Lb>, h: &HomeScreen, w: &HomeWidgets) {
    while let Some(c) = w.rows_box.first_child() {
        w.rows_box.remove(&c);
    }
    let mut map = HashMap::new();
    for (r, row) in h.rows().iter().enumerate() {
        let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
        col.append(&widgets::label(row.key.title(), &["lb-heading", "lb-row-title"]));
        let strip = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        for (c, t) in row.tiles.iter().enumerate() {
            let b = tile_button(t, lb.tile_size.get());
            map.insert(1000 + (r * 100 + c) as u32, b.clone());
            strip.append(&b);
        }
        let hs = gtk::ScrolledWindow::new();
        hs.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        hs.set_child(Some(&strip));
        col.append(&hs);
        w.rows_box.append(&col);
    }
    *w.tiles.borrow_mut() = map;
    w.note.set_text(if h.rows().is_empty() { "Nothing to show yet. Sign in to a server on the desktop UI, or enable Pluto TV / YouTube in Settings." } else { "" });
    let _ = lb;
}

fn render_home(lb: &Rc<Lb>, h: &HomeScreen, w: &HomeWidgets) {
    let focused = h.focused();
    for (i, b) in w.menu.iter().enumerate() {
        if focused == Some(i as u32) {
            b.add_css_class("lb-focused");
            b.grab_focus();
        } else {
            b.remove_css_class("lb-focused");
        }
    }
    for (id, b) in w.tiles.borrow().iter() {
        if focused == Some(*id) {
            b.add_css_class("lb-focused");
            b.grab_focus();
        } else {
            b.remove_css_class("lb-focused");
        }
    }
    match h.focused_tile() {
        Some(t) => {
            w.title.set_text(&t.title);
            w.sub.set_text(&[Some(t.source.label().to_string()), t.subtitle.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · "));
            w.summary.set_text(if t.subtitle.as_deref() == Some(t.summary.as_str()) { "" } else { &t.summary });
            lb.set_backdrop(t.fanart_url.clone().or_else(|| t.art_url.clone().filter(|_| t.source == Src::YouTube)));
        }
        None => {
            w.title.set_text(h.focused_menu().map(|m| m.label()).unwrap_or(""));
            w.sub.set_text("");
            w.summary.set_text("");
            lb.set_backdrop(None);
        }
    }
}

fn build_browse_widgets(lb: &Lb, b: &BrowseScreen) -> Rc<BrowseWidgets> {
    let grid = gtk::Grid::new();
    grid.set_row_spacing(16);
    grid.set_column_spacing(16);
    grid.set_halign(gtk::Align::Start);
    let mut tiles = vec![];
    for (i, t) in b.tiles().iter().enumerate() {
        let btn = tile_button(t, lb.tile_size.get());
        grid.attach(&btn, (i % b.columns()) as i32, (i / b.columns()) as i32, 1, 1);
        tiles.push(btn);
    }
    if tiles.is_empty() {
        grid.attach(&widgets::label("Nothing here yet.", &["lb-dim"]), 0, 0, 1, 1);
    }
    let root = gtk::ScrolledWindow::new();
    root.set_child(Some(&grid));
    root.set_hexpand(true);
    Rc::new(BrowseWidgets { root, tiles: RefCell::new(tiles) })
}

fn render_browse(lb: &Rc<Lb>, b: &BrowseScreen, w: &BrowseWidgets) {
    let f = b.focused();
    for (i, btn) in w.tiles.borrow().iter().enumerate() {
        if f == Some(i as u32) {
            btn.add_css_class("lb-focused");
            btn.grab_focus();
        } else {
            btn.remove_css_class("lb-focused");
        }
    }
    lb.set_backdrop(b.focused_tile().and_then(|t| t.fanart_url.clone()));
}

fn build_search_widgets() -> Rc<SearchWidgets> {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let keyboard = KeyboardView::new();
    let results = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let phone_note = gtk::Label::new(None);
    phone_note.add_css_class("lb-hint");
    phone_note.set_xalign(0.0);
    phone_note.set_wrap(true);
    let qr_data: Rc<RefCell<Vec<Vec<bool>>>> = Rc::default();
    let qr = gtk::DrawingArea::new();
    qr.set_content_width(160);
    qr.set_content_height(160);
    qr.set_halign(gtk::Align::Start);
    qr.set_visible(false);
    let d = qr_data.clone();
    qr.set_draw_func(move |_, cr, w, h| {
        let m = d.borrow();
        let n = m.len().max(1) as f64 + 4.0;
        let cell = (w.min(h) as f64 / n).floor().max(1.0);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        let _ = cr.paint();
        cr.set_source_rgb(0.0, 0.0, 0.0);
        for (y, row) in m.iter().enumerate() {
            for (x, dark) in row.iter().enumerate() {
                if *dark {
                    cr.rectangle((x as f64 + 2.0) * cell, (y as f64 + 2.0) * cell, cell, cell);
                    let _ = cr.fill();
                }
            }
        }
    });
    root.append(keyboard.widget());
    let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    bottom.append(&qr);
    bottom.append(&phone_note);
    root.append(&bottom);
    let rs = gtk::ScrolledWindow::new();
    rs.set_vexpand(true);
    rs.set_child(Some(&results));
    root.append(&rs);
    Rc::new(SearchWidgets { root, keyboard, results, phone_note, qr, qr_data, tiles: RefCell::new(HashMap::new()) })
}

fn fill_search_results(lb: &Rc<Lb>, w: &SearchWidgets, s: &SearchScreen) {
    while let Some(c) = w.results.first_child() {
        w.results.remove(&c);
    }
    let mut map = HashMap::new();
    for (r, g) in s.groups().iter().enumerate() {
        w.results.append(&widgets::label(g.source.label(), &["lb-heading", "lb-row-title"]));
        let strip = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        for (c, t) in g.tiles.iter().enumerate() {
            let b = tile_button(t, lb.tile_size.get());
            map.insert((r * 100 + c) as u32, b.clone());
            strip.append(&b);
        }
        let hs = gtk::ScrolledWindow::new();
        hs.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        hs.set_child(Some(&strip));
        w.results.append(&hs);
    }
    if s.groups().is_empty() && !s.query().is_empty() {
        w.results.append(&widgets::label("No results.", &["lb-dim"]));
    }
    *w.tiles.borrow_mut() = map;
}

fn render_search(lb: &Rc<Lb>, s: &SearchScreen, w: &SearchWidgets) {
    let typing = s.phase() == Phase::Typing;
    w.keyboard.widget().set_visible(typing);
    w.results.parent().map(|p| p.set_visible(!typing || !s.groups().is_empty()));
    if typing {
        w.keyboard.render(s.keyboard());
    }
    let f = s.focused();
    for (id, b) in w.tiles.borrow().iter() {
        if !typing && f == Some(*id) {
            b.add_css_class("lb-focused");
            b.grab_focus();
        } else {
            b.remove_css_class("lb-focused");
        }
    }
    lb.set_backdrop(if typing { None } else { s.focused_tile().and_then(|t| t.fanart_url.clone()) });
}

fn render_options(o: &OptionsScreen, w: &OptionsWidgets) {
    while let Some(c) = w.rows.first_child() {
        w.rows.remove(&c);
    }
    let f = o.focused();
    for (i, r) in o.rows().iter().enumerate() {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 24);
        row.add_css_class("lb-option-row");
        if f == Some(i as u32) {
            row.add_css_class("lb-focused");
        }
        let l = gtk::Label::new(Some(&r.label));
        l.set_hexpand(true);
        l.set_xalign(0.0);
        row.append(&l);
        if let Some(v) = r.value() {
            row.append(&gtk::Label::new(Some(&format!("<  {v}  >"))));
        }
        w.rows.append(&row);
    }
}

// ------------------------------------------------------------ mode glue ---

/// Install the keyboard capture, raw input and the window stack. Called once from `build`.
pub fn attach(app: &Rc<App>, outer: &gtk::Overlay) {
    let lb = Lb::new(app);
    *app.lb.borrow_mut() = Some(lb.clone());
    if let Some(stack) = app.stack.borrow().as_ref() {
        stack.add_named(&lb.root, Some("lb"));
    }
    // OSD (info bar, volume, banners) and the colour-key legend float above both stack pages.
    outer.add_overlay(lb.osd.widget());
    outer.add_overlay(lb.still_view.widget());
    outer.add_overlay(lb.saver.widget());
    lb.legend.widget().set_valign(gtk::Align::End);
    lb.legend.widget().set_can_target(false);
    outer.add_overlay(lb.legend.widget());
    // GTK keys, captured before any widget sees them.
    let key = gtk::EventControllerKey::new();
    key.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (a, l) = (app.clone(), lb.clone());
    key.connect_key_pressed(move |_, keyval, keycode, state| {
        let name = keyval.name().map(|s| s.to_string()).unwrap_or_default();
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        let lean = l.mode.get() == Mode::LeanBack;
        let Some(action) = gtk_action(&name, ctrl) else {
            // Letters type into the search field while it is up.
            if lean && !ctrl {
                if let Some(c) = keyval.to_unicode().filter(|c| !c.is_control()) {
                    let mut handled = false;
                    for v in l.views.borrow().iter() {
                        if let View::Search(s, _) = v {
                            if s.borrow().phase() == Phase::Typing {
                                let t = format!("{}{c}", s.borrow().keyboard().text());
                                s.borrow_mut().set_text(&t);
                                handled = true;
                            }
                        }
                    }
                    if handled {
                        l.render(&a);
                        return glib::Propagation::Stop;
                    }
                }
            }
            return glib::Propagation::Proceed;
        };
        if !lean {
            // Desktop: only the two mode keys are ours.
            return match action {
                Action::ToggleLeanBack | Action::Home => {
                    set_mode(&a, Mode::LeanBack);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            };
        }
        let repeat = !l.held.borrow_mut().insert(keycode);
        let acts = l.hub.borrow_mut().gtk(action, true, repeat, l.now_ms());
        l.feed(&a, Source::Gtk, acts);
        glib::Propagation::Stop
    });
    let (a, l) = (app.clone(), lb.clone());
    key.connect_key_released(move |_, keyval, keycode, state| {
        if l.mode.get() != Mode::LeanBack {
            return;
        }
        l.held.borrow_mut().remove(&keycode);
        let name = keyval.name().map(|s| s.to_string()).unwrap_or_default();
        if let Some(action) = gtk_action(&name, state.contains(gdk::ModifierType::CONTROL_MASK)) {
            let acts = l.hub.borrow_mut().gtk(action, false, false, l.now_ms());
            l.feed(&a, Source::Gtk, acts);
        }
    });
    app.window.add_controller(key);
    // The player page appearing/leaving moves the Navigator in step.
    let (a, l) = (app.clone(), lb.clone());
    app.nav.connect_visible_page_notify(move |_| {
        if l.mode.get() == Mode::LeanBack {
            l.tick(&a);
        }
    });
}

/// Switch the window between the desktop UI and Lean Back (W837). Playback is never touched.
/// A fresh Lean Back Home: restrictions may have changed with the signed-in user, and a server may have been chosen
/// since Lean Back came up. Does nothing outside Lean Back.
pub fn rebuild_home(app: &Rc<App>) {
    let Some(lb) = app.lb.borrow().clone() else { return };
    if lb.mode.get() != Mode::LeanBack {
        return;
    }
    let allow = app.external_sources_allowed();
    let h = Rc::new(RefCell::new(HomeScreen::new(&lb.home_inputs.borrow(), allow)));
    let hw = build_home_widgets(&h.borrow());
    fill_home(&lb, &h.borrow(), &hw);
    *lb.nav.borrow_mut() = Navigator::new(Box::new(Shared(h.clone())));
    *lb.views.borrow_mut() = vec![View::Home(h, hw)];
    lb.load_home(app);
    if player_page::lb_player_visible(app) {
        lb.enter_playback(app);
    } else {
        lb.show_lean_page(app, true);
    }
    lb.render(app);
}

pub fn set_mode(app: &Rc<App>, mode: Mode) {
    let Some(lb) = app.lb.borrow().clone() else { return };
    if lb.mode.get() == mode {
        return;
    }
    lb.mode.set(mode);
    // Idle overlays belong to Lean Back: never leave one up over the desktop UI.
    lb.saver.hide();
    lb.still_view.dismiss();
    super::LEAN.store(mode == Mode::LeanBack, std::sync::atomic::Ordering::Relaxed);
    {
        let mut s = app.settings.borrow_mut();
        s.leanback_last = mode == Mode::LeanBack;
    }
    app.save_settings();
    match mode {
        Mode::LeanBack => {
            if let Some(display) = gdk::Display::default() {
                let m = metrics_for_display(&display);
                let first = lb.theme.borrow().is_none();
                if first {
                    let css = gtk::CssProvider::new();
                    css.load_from_string(LB_CSS);
                    gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 11);
                }
                lb.tile_size.set((m.tile_w, m.tile_h));
                *lb.theme.borrow_mut() = Some(install_theme(&display, &m));
            }
            app.window.add_css_class("lb-window");
            lb.was_fullscreen.set(app.window.is_fullscreen());
            app.window.set_fullscreened(true);
            rebuild_home(app);
            // No server chosen yet (Lean Back was opened directly): reconnect to the one used last time, quietly.
            if app.backend().is_none() {
                super::servers::auto_connect_last(app);
            }
        }
        Mode::Desktop => {
            app.window.remove_css_class("lb-window");
            if !lb.was_fullscreen.get() {
                app.window.set_fullscreened(false);
            }
            lb.close_phone();
            lb.show_lean_page(app, false);
            player_page::lb_refresh_controls(app);
        }
    }
}

/// MPRIS Next/Previous/Stop in Lean Back go through the same `Action` path (R1, R4).
pub fn mpris_command(app: &Rc<App>, c: &super::remote::Command) -> bool {
    use super::remote::Command;
    let Some(lb) = app.lb.borrow().clone() else { return false };
    if lb.mode.get() != Mode::LeanBack {
        return false;
    }
    let a = match c {
        Command::Next => Action::Next,
        Command::Previous => Action::Previous,
        Command::Stop => Action::Stop,
        _ => return false,
    };
    lb.mpris(app, a);
    true
}

/// Raw evdev/gamepad events (both modes): drives the hub; the old desktop mapping stays for
/// the desktop UI.
pub fn raw_event(app: &Rc<App>, r: Raw) {
    let Some(lb) = app.lb.borrow().clone() else { return };
    // Desktop UI: keep the existing remote behaviour for plain remote keys.
    if lb.mode.get() == Mode::Desktop && r.source == Source::Evdev && r.ev.ty == nv::lb::input::EV_KEY && (r.ev.value == 1 || r.ev.value == 2) {
        if let Some(k) = nv::ir::map_key(r.ev.code) {
            player_page::handle_remote_key(app, k);
        }
    }
    lb.raw(app, r);
}

/// Max bitrate for Lean Back playback: the manual choice, else automatic from this machine's
/// decoders (W867). `None` outside Lean Back.
pub fn lean_max_bitrate(app: &Rc<App>) -> Option<u64> {
    if !super::LEAN.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    let st = app.settings.borrow();
    let on_lan = app.backend().map(|a| mde_media_core::cache::is_lan_host(&a.cand.base_url)).unwrap_or(true);
    let input = QualityInput { max_height: quality::max_height_from_caps(&app.caps), throughput_bps: None, on_lan };
    let idx = quality::effective(st.leanback_quality, &input);
    nv::settings::QUALITY_PRESETS.get(idx).map(|p| p.1)
}

#[allow(dead_code)]
const _USE: (&[&str; 5], &[&str; 4], &[&str; 7]) = (&SPEEDS, &SUB_SIZES, &SUB_DELAYS);

/// The WNY Now canvas as a Lean Back screen: every remote action becomes the key the canvas already understands,
/// so the remote and the keyboard take exactly the same path (`Canvas::handle_key`).
pub struct WnyScreen {
    canvas: super::wnynow::canvas::Canvas,
}

impl WnyScreen {
    fn key_for(a: Action) -> Option<gdk::Key> {
        use gdk::Key as K;
        Some(match a {
            Action::Up => K::Up,
            Action::Down => K::Down,
            Action::Left => K::Left,
            Action::Right => K::Right,
            Action::Ok | Action::OkLong => K::Return,
            Action::Back => K::Escape,
            Action::Menu => K::m,
            Action::Red => K::F1,
            Action::Green => K::F2,
            Action::Yellow => K::F3,
            Action::Blue => K::F4,
            Action::PlayPause | Action::Play | Action::Pause => K::space,
            Action::Next => K::AudioNext,
            Action::Info => K::i,
            Action::PageUp | Action::SeekForward => K::plus,
            Action::PageDown | Action::SeekBack => K::minus,
            _ => return None,
        })
    }
}

impl Screen for WnyScreen {
    fn route(&self) -> Route {
        Route::Other("cameras-map".into())
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        if let Some(key) = Self::key_for(action) {
            let _ = self.canvas.handle_key(key);
        }
        Vec::new()
    }

    /// Back closes the sheet, a fan-out or the fullscreen console first; it leaves only when none is open.
    fn captures_back(&self) -> bool {
        self.canvas.sheet_open() || self.canvas.is_console() || self.canvas.focused_pin().is_some()
    }
}

#[cfg(test)]
mod wny_screen_tests {
    use super::*;

    #[test]
    fn every_remote_action_the_canvas_understands_maps_to_its_key_and_the_rest_to_none() {
        use gdk::Key as K;
        let m = |a| WnyScreen::key_for(a);
        assert_eq!((m(Action::Up), m(Action::Down), m(Action::Left), m(Action::Right)), (Some(K::Up), Some(K::Down), Some(K::Left), Some(K::Right)));
        assert_eq!((m(Action::Ok), m(Action::OkLong), m(Action::Back)), (Some(K::Return), Some(K::Return), Some(K::Escape)));
        assert_eq!((m(Action::Menu), m(Action::Red), m(Action::Green), m(Action::Yellow), m(Action::Blue)), (Some(K::m), Some(K::F1), Some(K::F2), Some(K::F3), Some(K::F4)));
        assert_eq!((m(Action::PlayPause), m(Action::Play), m(Action::Pause)), (Some(K::space), Some(K::space), Some(K::space)));
        assert_eq!((m(Action::SeekForward), m(Action::PageUp)), (Some(K::plus), Some(K::plus)), "FF zooms in");
        assert_eq!((m(Action::SeekBack), m(Action::PageDown)), (Some(K::minus), Some(K::minus)), "RW zooms out");
        assert_eq!((m(Action::VolumeUp), m(Action::Mute), m(Action::Digit(3))), (None, None, None), "volume is the player's, not the map's");
    }
}
