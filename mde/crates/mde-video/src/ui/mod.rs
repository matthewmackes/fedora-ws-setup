//! Application shell: window, navigation, shared state and async helpers.

mod bufview;
mod cameras;
mod detail;
mod dlna_page;
mod downloads_page;
mod dvr_page;
mod home;
mod lb;
mod library;
mod live;
mod profile_ui;
mod player_page;
mod remote;
mod syncplay_ui;
mod wnynow;
mod servers;
mod tuning_dialog;
mod widgets;
mod youtube_tab;

use gtk4 as gtk;
use libadwaita as adw;
use adw::prelude::*;
use gtk::{gdk, glib};
use nv::auth::SessionStore;
use nv::backend::JellyfinVideo;
use nv::places::Candidate;
use nv::player::Player;
use nv::session::OfflineQueue;
use nv::settings::Settings;
use parking_lot::Mutex;
use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// True while the window is in Lean Back (read by the player page to hide desktop controls).
pub static LEAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub const APP_ID: &str = "org.mde.NeighbourhoodVideo";

/// What is playing, shared with MPRIS and the control API (other threads).
#[derive(Debug, Clone, Default)]
pub struct Now {
    pub title: String,
    pub subtitle: String,
    pub item_id: String,
    pub art_file: Option<String>,
    pub duration_secs: Option<f64>,
}

/// An active, signed-in server.
#[derive(Clone)]
pub struct Active {
    pub cand: Candidate,
    pub be: Arc<JellyfinVideo>,
    /// Limits from the server's policy for the signed-in user (parental controls).
    pub restrictions: nv::profiles::Restrictions,
}

pub struct App {
    pub window: adw::ApplicationWindow,
    pub nav: adw::NavigationView,
    pub toasts: adw::ToastOverlay,
    pub settings: RefCell<Settings>,
    pub active: RefCell<Option<Active>>,
    pub player: Arc<Player>,
    pub paintable: gdk::Paintable,
    /// Paintable of the two-source pipeline (video and audio served separately, e.g. YouTube).
    pub paintable_split: gdk::Paintable,
    pub caps: nv::profile::Capabilities,
    pub yt_cache: Arc<nv::youtube::ResolveCache>,
    /// Device profile for PlaybackInfo, built once from what GStreamer can decode.
    pub profile: Value,
    pub queue: Arc<Mutex<OfflineQueue>>,
    pub now: Arc<Mutex<Now>>,
    pub player_view: RefCell<Option<Rc<player_page::PlayerView>>>,
    pub cmds: Arc<remote::Commands>,
    pub live: RefCell<live::LiveData>,
    /// Lean Back (W837): the 10-foot UI, built once at start.
    pub lb: RefCell<Option<Rc<lb::Lb>>>,
    /// The window's `desktop`/`lb` stack.
    pub stack: RefCell<Option<gtk::Stack>>,
    /// The tuning suggestion is shown at most once per run.
    pub tuning_nudged: std::cell::Cell<bool>,
    /// A restricted profile's settings are unlocked for this run once its PIN was entered.
    pub settings_unlocked: std::cell::Cell<bool>,
    /// Automatic reconnect attempts used for the current playback (reset once it plays again).
    pub net_retries: std::cell::Cell<u32>,
    /// Cookie of the active idle inhibit (0 = none): the screen must not lock while a video plays.
    pub idle_cookie: std::cell::Cell<u32>,
    /// The server socket (other clients can control us; SyncPlay commands arrive here).
    pub socket_rx: RefCell<Option<std::sync::mpsc::Receiver<serde_json::Value>>>,
    /// Name of the SyncPlay group we are in, if any.
    pub group: RefCell<Option<String>>,
    /// The group's id for the item being played (needed to report "ready").
    pub group_item: RefCell<String>,
}

/// Run blocking work off the UI thread, then hand the result back on it.
pub fn bg<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
    glib::spawn_future_local(async move {
        if let Ok(v) = gio::spawn_blocking(work).await {
            done(v);
        }
    });
}

impl App {
    /// Keep the session awake exactly while video is playing here (windowed, PiP or fullscreen).
    /// GTK uses the compositor's idle-inhibit protocol, or the desktop portal when it lacks one.
    pub fn set_idle_inhibit(&self, on: bool) {
        let Some(gapp) = self.window.application() else { return };
        let cookie = self.idle_cookie.get();
        if on && cookie == 0 {
            self.idle_cookie.set(gapp.inhibit(Some(&self.window), gtk::ApplicationInhibitFlags::IDLE, Some("Playing a video")));
        } else if !on && cookie != 0 {
            gapp.uninhibit(cookie);
            self.idle_cookie.set(0);
        }
    }

    pub fn toast(&self, msg: &str) {
        if LEAN.load(std::sync::atomic::Ordering::Relaxed) {
            if let Some(lb) = self.lb.borrow().as_ref() {
                lb.toast(msg);
                return;
            }
        }
        self.toasts.add_toast(adw::Toast::new(msg));
    }

    /// A toast with a button (e.g. "Fix…") that stays up long enough to read and act on.
    pub fn toast_action(&self, msg: &str, label: &str, on_click: impl Fn() + 'static) {
        let t = adw::Toast::new(msg);
        t.set_button_label(Some(label));
        t.set_timeout(20);
        t.connect_button_clicked(move |_| on_click());
        self.toasts.add_toast(t);
    }

    pub fn backend(&self) -> Option<Active> {
        self.active.borrow().clone()
    }

    /// May this profile see sources the server cannot rating-filter (YouTube, Pluto TV)?
    pub fn external_sources_allowed(&self) -> bool {
        self.active.borrow().as_ref().map(|a| a.restrictions.allows_external_sources()).unwrap_or(true)
    }

    /// Persist current settings (errors are logged, never fatal).
    pub fn save_settings(&self) {
        if let Err(e) = self.settings.borrow().save() {
            tracing::warn!("could not save settings: {e:#}");
        }
    }
}

fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("../style.css"));
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
}

fn build(app: &adw::Application, start_lean: bool) -> Rc<App> {
    load_css();
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);

    // The video sink: a GTK4 paintable fed by GStreamer. Registered from the crate so no system plugin is needed.
    gstreamer::init().expect("initialise GStreamer");
    gstgtk4::plugin_register_static().expect("register gtk4paintablesink");
    let sink = gstreamer::ElementFactory::make("gtk4paintablesink").build().expect("gtk4paintablesink");
    let paintable = sink.property::<gdk::Paintable>("paintable");
    let player = Arc::new(Player::new(Some(sink), None).expect("create player"));
    // A second sink for the two-source pipeline (a sink can live in only one pipeline).
    let sink2 = gstreamer::ElementFactory::make("gtk4paintablesink").build().expect("gtk4paintablesink");
    let paintable_split = sink2.property::<gdk::Paintable>("paintable");
    player.enable_split(sink2, None).expect("two-source pipeline");
    let mut settings = Settings::load();
    // W744 is superseded by Lean Back: a `tv_mode` user starts in Lean Back from now on (W837).
    if nv::lb::mode::migrate_tv_mode(&mut settings) {
        let _ = settings.save();
    }
    let initial_mode = if start_lean || nv::lb::mode::wants_leanback(&std::env::args().collect::<Vec<_>>()) { nv::lb::mode::Mode::LeanBack } else { nv::lb::mode::initial(&[], &settings) };
    player.set_night_mode(settings.night_mode);

    let caps = nv::profile::Capabilities::probe();
    tracing::info!(video = ?caps.video, hw = ?caps.video_hw, "decoder capabilities");
    let profile = nv::profile::device_profile(&caps, settings.max_bitrate());
    let caps_for_state = caps.clone();

    let queue = OfflineQueue::open(&dirs::data_dir().unwrap_or_default().join("neighbourhood-video").join("pending.db"))
        .or_else(|_| OfflineQueue::in_memory())
        .expect("queue");

    let nav = adw::NavigationView::new();
    let toasts = adw::ToastOverlay::new();
    // `desktop` = the navigation view (it also hosts the player page); `lb` = Lean Back screens.
    let stack = gtk::Stack::new();
    stack.add_named(&nav, Some("desktop"));
    let outer = gtk::Overlay::new();
    outer.set_child(Some(&stack));
    toasts.set_child(Some(&outer));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Neighbourhood Video")
        .default_width(1280)
        .default_height(760)
        .content(&toasts)
        .build();
    window.add_css_class("nv-window");
    if settings.tv_mode {
        window.add_css_class("nv-tv");
    }

    let state = Rc::new(App {
        window: window.clone(),
        nav: nav.clone(),
        toasts,
        settings: RefCell::new(settings),
        active: RefCell::new(None),
        player: player.clone(),
        paintable,
        paintable_split,
        caps: caps_for_state,
        yt_cache: Arc::new(nv::youtube::ResolveCache::default()),
        profile,
        queue: Arc::new(Mutex::new(queue)),
        now: Arc::new(Mutex::new(Now::default())),
        player_view: RefCell::new(None),
        cmds: Arc::new(remote::Commands::default()),
        live: RefCell::new(live::LiveData::default()),
        lb: RefCell::new(None),
        stack: RefCell::new(None),
        tuning_nudged: std::cell::Cell::new(false),
        settings_unlocked: std::cell::Cell::new(false),
        net_retries: std::cell::Cell::new(0),
        idle_cookie: std::cell::Cell::new(0),
        socket_rx: RefCell::new(None),
        group: RefCell::new(None),
        group_item: RefCell::new(String::new()),
    });

    remote::start(&state);
    *state.stack.borrow_mut() = Some(stack);
    lb::attach(&state, &outer);
    // IR / CEC remotes and gamepads: one raw reader feeds both the desktop mapping and Lean Back's
    // input hub (R4 dedupe lives there). Only remote-/gamepad-looking devices are opened.
    let (raw_tx, raw_rx) = std::sync::mpsc::channel();
    // Always drain: devices are rescanned every few seconds, so a remote plugged in later still works.
    if nv::ir::start_raw(raw_tx) > 0 {
        tracing::info!("remote control / gamepad input enabled");
    }
    {
        let app_ir = state.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
            while let Ok(r) = raw_rx.try_recv() {
                lb::raw_event(&app_ir, r);
            }
            glib::ControlFlow::Continue
        });
    }
    // Drain the server socket: remote control and SyncPlay.
    let app_ws = state.clone();
    glib::timeout_add_local(std::time::Duration::from_millis(150), move || {
        let msgs: Vec<serde_json::Value> = app_ws.socket_rx.borrow().as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for m in msgs {
            if let Some(a) = nv::syncplay::route(&m) {
                player_page::handle_socket_action(&app_ws, a);
            }
        }
        glib::ControlFlow::Continue
    });
    servers::push_servers(&state);
    window.present();
    if initial_mode == nv::lb::mode::Mode::LeanBack {
        lb::set_mode(&state, nv::lb::mode::Mode::LeanBack);
    }
    state
}

thread_local! {
    static STATE: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

pub fn run() -> glib::ExitCode {
    // HANDLES_COMMAND_LINE so `--leanback` (the desktop-entry action) reaches an already running app.
    let app = adw::Application::builder().application_id(std::env::var("NV_APP_ID").ok().filter(|i| !i.is_empty()).unwrap_or_else(|| APP_ID.to_string())).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    app.connect_command_line(|app, cmd| {
        let want_lean = cmd.arguments().iter().any(|a| a.to_str() == Some("--leanback"));
        let existing = STATE.with(|s| s.borrow().clone());
        match existing {
            Some(state) => {
                state.window.present();
                if want_lean {
                    lb::set_mode(&state, nv::lb::mode::Mode::LeanBack);
                }
            }
            None => {
                let state = build(app, want_lean);
                STATE.with(|s| *s.borrow_mut() = Some(state));
            }
        }
        0
    });
    app.run()
}

impl App {
    /// A fresh handle to the session store (it is just a directory path), usable on worker threads.
    pub fn store_clone(&self) -> SessionStore {
        SessionStore::new()
    }
}


/// `--demo-buffering`: show the buffering screen through every step on a timer (for looking at it and for
/// screenshots). Nothing is played and no server is contacted.
pub fn demo_buffering() -> glib::ExitCode {
    use nv::bufscreen::Signals;
    let app = adw::Application::builder().application_id("org.mde.NeighbourhoodVideoBufDemo").build();
    app.connect_activate(|app| {
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("../style.css"));
        if let Some(d) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
        let win = adw::ApplicationWindow::builder().application(app).default_width(1280).default_height(720).title("Buffering screen demo").build();
        let overlay = gtk::Overlay::new();
        let pic = gtk::Box::new(gtk::Orientation::Vertical, 0);
        pic.add_css_class("nv-bufscreen");
        overlay.set_child(Some(&pic));
        let buf = bufview::BufView::new();
        overlay.add_overlay(&buf.root);
        let bar = gtk::Label::new(Some("Pluto TV · Live   ·   Recording buffer 3 s   ·   Wi-Fi Home · 5 GHz · -52 dBm   ·   RTT 9 ms"));
        bar.add_css_class("nv-cache-badge");
        bar.add_css_class("nv-cache-good");
        bar.set_halign(gtk::Align::Fill);
        bar.set_valign(gtk::Align::Start);
        bar.set_xalign(0.0);
        overlay.add_overlay(&bar);
        win.set_content(Some(&overlay));
        win.present();
        *buf.host.borrow_mut() = "boot.pluto.tv".into();
        *buf.back_to.borrow_mut() = Some("Movies 24/7".into());
        *buf.net_hint.borrow_mut() = Some("Weak Wi-Fi signal (-72 dBm). Moving closer to the router or using a cable will help".into());
        // NV_DEMO_REDUCE=1 shows the reduced-motion look (cuts instead of fades, still bars).
        buf.reduce_setting.set(std::env::var_os("NV_DEMO_REDUCE").is_some());
        buf.goal.set(Some(20));
        let t0 = std::time::Instant::now();
        let b = buf.clone();
        pic.add_tick_callback(move |_, _| {
            let t = t0.elapsed().as_secs_f64();
            let mut s = Signals::default();
            match t {
                t if t < 3.0 => {}
                t if t < 6.0 => { s.prerolled = true; s.buffered = Some(t * 2.0 - 5.0); }
                t if t < 8.0 => { s.prerolled = true; s.buffered = Some(8.0); }
                t if t < 11.0 => { s.prerolled = true; s.started = true; s.stalled = true; s.reconnect = Some((2, 4)); }
                _ => {}
            }
            b.signals.set(s);
            b.show_info.set(t > 14.0);
            *b.info_text.borrow_mut() = "Stream cache [####----------------] 0.9s ahead\nWi-Fi Home · 5 GHz · -52 dBm\nRTT 9 ms".into();
            let waiting = t < 12.0 || (16.0..18.0).contains(&t);
            b.frame(b.model_now(), waiting);
            glib::ControlFlow::Continue
        });
    });
    app.run_with_args::<&str>(&[])
}


/// `--demo-guide`: the Lean Back programme guide over made-up channels and programmes (for looking at it and for
/// screenshots). Nothing is played and no server is contacted.
pub fn demo_guide() -> glib::ExitCode {
    use leanback::guide::{Badges, GuideChannel, GuideLayout, GuideProgramme, GuideSource, Provenance};
    struct Fake;
    impl GuideSource for Fake {
        fn layout(&self) -> GuideLayout { if std::env::args().any(|a| a == "--shelf") { GuideLayout::Shelf } else { GuideLayout::Timeline } }
        fn name(&self) -> &str { "Demo" }
        fn channels(&self) -> Vec<GuideChannel> {
            (0..24).map(|i| GuideChannel { id: format!("c{i}"), number: Some(i + 3), name: format!("Channel {}", i + 3), logo_url: None, streamable: true, source: "Pluto".into() }).collect()
        }
        fn programmes(&self, id: &str, from: i64, to: i64, _limit: usize) -> Vec<GuideProgramme> {
            let n: i64 = id.trim_start_matches('c').parse().unwrap_or(0);
            if self.layout() == GuideLayout::Shelf {
                // Newest first, one video per day.
                return (0..6).map(|k| GuideProgramme {
                    id: format!("v{n}-{k}"), title: format!("Video {} from channel {}", 6 - k, n + 1), start: to - k as i64 * 86400, end: to - k as i64 * 86400,
                    description: None, description_from: Provenance::Provider, poster_url: None, poster_from: Provenance::Provider, badges: Badges::default(), watched: k % 3 == 2,
                }).collect();
            }
            let len = 1800 * (2 + n % 3);
            let mut out = vec![];
            let mut t = (from / 1800) * 1800 - len;
            let mut k = 0;
            while t < to {
                out.push(GuideProgramme {
                    id: format!("{id}-{k}"), title: format!("{} {}", ["News Now", "Classic Movie", "Cooking Hour", "Cartoons", "Nature Special"][((n + k) % 5) as usize], k + 1),
                    start: t, end: t + len, description: Some("A made-up programme for the demo".into()), description_from: Provenance::Provider, poster_url: None, poster_from: Provenance::Provider,
                    badges: Badges { new: (n + k) % 4 == 0, live: false, hd: true, repeat: (n + k) % 7 == 0 }, watched: false,
                });
                t += len;
                k += 1;
            }
            out
        }
    }
    let app = adw::Application::builder().application_id("org.mde.NeighbourhoodVideoGuideDemo").build();
    app.connect_activate(|app| {
        let display = gdk::Display::default().expect("a display");
        let m = leanback::view::metrics_for_display(&display);
        let _theme = leanback::view::install_theme(&display, &m);
        let win = adw::ApplicationWindow::builder().application(app).default_width(1280).default_height(720).title("Guide demo").build();
        if std::env::args().any(|a| a == "--shelf") {
            let mut g = leanback::guide_model::ShelfGuide::new(Box::new(Fake));
            g.set_viewport(4, 5);
            let v = leanback::guide_view::ShelfView::new(&m);
            win.set_content(Some(v.widget()));
            win.present();
            let (g, v) = (std::rc::Rc::new(std::cell::RefCell::new(g)), std::rc::Rc::new(std::cell::RefCell::new(v)));
            let (g2, v2) = (g.clone(), v.clone());
            v.borrow().widget().add_tick_callback(move |_, _| {
                v2.borrow_mut().update(&g2.borrow(), 4);
                glib::ControlFlow::Continue
            });
            return;
        }
        let g = std::rc::Rc::new(std::cell::RefCell::new(leanback::guide_model::TimelineGuide::new(Box::new(Fake), chrono::Utc::now().timestamp())));
        let v = std::rc::Rc::new(std::cell::RefCell::new(leanback::guide_view::TimelineView::new(&m)));
        win.set_content(Some(v.borrow().widget()));
        win.present();
        let t0 = std::time::Instant::now();
        let (g2, v2) = (g.clone(), v.clone());
        let bench = std::env::args().any(|a| a == "--bench");
        let last_step = std::cell::Cell::new(0u64);
        let last_frame = std::cell::Cell::new(None::<i64>);
        let frames = std::cell::RefCell::new(Vec::<f64>::new());
        v.borrow().widget().add_tick_callback(move |_, clock| {
            use leanback::screen::Screen;
            let t = t0.elapsed().as_millis() as u64;
            // A little scripted movement so a screenshot shows the focus ring away from the corner.
            if t > 1500 && t < 1600 && !bench { g2.borrow_mut().handle(leanback::Action::Down, t); g2.borrow_mut().handle(leanback::Action::Right, t); }
            if bench {
                // W886: scripted scrolling for 10 s, one move every ~120 ms, then report the frame times.
                let step = t / 120;
                // NV_BENCH_STATIC=1: no cursor moves, to measure the machine's own frame jitter.
                if step != last_step.get() && t > 1000 && std::env::var_os("NV_BENCH_STATIC").is_none() {
                    last_step.set(step);
                    let a = match (step / 30) % 3 { 0 => leanback::Action::Down, 1 => leanback::Action::Right, _ => leanback::Action::Up };
                    g2.borrow_mut().handle(a, t);
                }
                let now_us = clock.frame_time();
                if t > 1000 {
                    if let Some(prev) = last_frame.replace(Some(now_us)) {
                        frames.borrow_mut().push((now_us - prev) as f64 / 1000.0);
                    }
                }
                if t > 11_000 {
                    let mut f = frames.borrow().clone();
                    f.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    let pct = |p: f64| f.get(((f.len() as f64 - 1.0) * p) as usize).copied().unwrap_or(0.0);
                    let (med, p95, p99, max) = (pct(0.5), pct(0.95), pct(0.99), f.last().copied().unwrap_or(0.0));
                    let rss_mb = std::fs::read_to_string("/proc/self/status").ok().and_then(|s| s.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| l.split_whitespace().nth(1).and_then(|k| k.parse::<f64>().ok()))).unwrap_or(0.0) / 1024.0;
                    let ok = med <= 16.7 && p99 <= 33.4;
                    println!("guide scroll: {} frames, median {med:.1} ms, p95 {p95:.1} ms, p99 {p99:.1} ms, max {max:.1} ms, rss {rss_mb:.0} MB, rows {} cells {}", f.len(), v2.borrow().row_widgets(), v2.borrow().cell_widgets());
                    println!("R9 budget (median <= 16 ms, p99 <= 33 ms): {}", if ok { "MET" } else { "NOT MET" });
                    std::process::exit(if ok { 0 } else { 1 });
                }
            }
            v2.borrow_mut().update(&g2.borrow());
            glib::ControlFlow::Continue
        });
    });
    app.run_with_args::<&str>(&[])
}


/// `--demo-zoom [steps]`: the Home hero's slow zoom on a cached backdrop, nothing else (for measuring its CPU and
/// memory). With `steps` the transition is stepped instead of continuous.
pub fn demo_zoom() -> glib::ExitCode {
    let stepped = std::env::args().any(|a| a == "steps");
    let app = adw::Application::builder().application_id("org.mde.NeighbourhoodVideoZoomDemo").build();
    app.connect_activate(move |app| {
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("../style.css"));
        if stepped {
            css.load_from_string(&format!("{}\n.nv-kb.nv-kb-run {{ transform: scale(1.06); transition: transform 20s steps(40, end); }}", include_str!("../style.css")));
        }
        if let Some(d) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
        let win = adw::ApplicationWindow::builder().application(app).default_width(1280).default_height(720).title("Zoom demo").build();
        let dir = dirs::cache_dir().unwrap_or_default().join("neighbourhood-video").join("web-art");
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir).map(|d| d.flatten().map(|e| e.path()).filter(|p| std::fs::metadata(p).map(|m| m.len() > 60_000).unwrap_or(false)).collect()).unwrap_or_default();
        files.sort();
        let pic = widgets::art_picture(-1, 420);
        pic.add_css_class("nv-kb");
        let overlay = gtk::Overlay::new();
        overlay.set_overflow(gtk::Overflow::Hidden);
        overlay.set_child(Some(&pic));
        win.set_content(Some(&overlay));
        win.present();
        let idx = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let show = {
            let (pic, idx) = (pic.clone(), idx.clone());
            move || {
                if files.is_empty() {
                    return;
                }
                let f = &files[idx.get() % files.len()];
                pic.set_filename(Some(f));
                idx.set(idx.get() + 1);
                pic.remove_css_class("nv-kb-run");
                let p2 = pic.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || p2.add_css_class("nv-kb-run"));
            }
        };
        show();
        glib::timeout_add_local(std::time::Duration::from_secs(12), move || {
            show();
            glib::ControlFlow::Continue
        });
    });
    app.run_with_args::<&str>(&[])
}

/// `neighbourhood-video --demo-wnynow`: WNY Now with fixed, offline data for screenshots and frame-rate
/// checks. Flags: `--scenario calm|storm|lake-effect|emergency|stale|night`, `--state <screen>`,
/// `--freeze` (stop all motion), `--perf` (frame meter), `--zoom MILES`, `--exit-after SECS` (prints the
/// measured frame rate and quits). See `nv::cameras::scenario`.
pub fn demo_wnynow() -> glib::ExitCode {
    use nv::cameras::{layers, radar, scenario, theme};
    let argv: Vec<String> = std::env::args().collect();
    let demo = match scenario::DemoArgs::parse(&argv) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("--demo-wnynow: {e}");
            return glib::ExitCode::from(2);
        }
    };
    let fixture = scenario::build(demo.scenario);
    let app = adw::Application::builder().application_id("org.mde.NeighbourhoodVideoWnyNowDemo").build();
    app.connect_activate(move |app| {
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        let display = gdk::Display::default().expect("a display");
        let win = adw::ApplicationWindow::builder().application(app).default_width(1280).default_height(720).title("WNY Now").build();
        // The scene's own clock decides the day/night tint, so a frozen frame never depends on the time of day.
        let local_min = (((fixture.now_unix - 5 * 3600).rem_euclid(86_400)) / 60) as f64;
        let sun = layers::sun_times(2026, 11, 29, -5.0);
        let tint = theme::tint(local_min, sun);
        let _css = wnynow::install_css(&display, 720, tint);
        let canvas = wnynow::canvas::Canvas::new();
        canvas.set_tint(tint);
        match demo.zoom {
            Some(z) => canvas.set_zoom(z),
            None => canvas.restore_zoom(None, None),
        }
        // The demo never touches the real config; it reports what would be saved.
        canvas.connect_zoom_changed(|step| println!("zoom saved: {step}"));
        canvas.set_focusable(true);
        canvas.grab_focus();
        for (ms, action) in demo.script.clone() {
            let canvas = canvas.clone();
            let fixture_for_script = fixture.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(ms as u64), move || match action.as_str() {
                "in" => canvas.zoom_step(true),
                "out" => canvas.zoom_step(false),
                "cycle" => canvas.zoom_cycle(),
                "menu" => {
                    canvas.sheet_key(nv::cameras::sheet::Key::Menu);
                }
                "f1" | "red" => {
                    canvas.sheet_key(nv::cameras::sheet::Key::Red);
                }
                "f2" | "green" => {
                    canvas.sheet_key(nv::cameras::sheet::Key::Green);
                }
                "f4" | "blue" => {
                    canvas.sheet_key(nv::cameras::sheet::Key::Blue);
                }
                "up" => {
                    if !canvas.sheet_key(nv::cameras::sheet::Key::Up) {
                        canvas.pin_move(nv::cameras::pins::Dir::Up);
                    }
                }
                "down" => {
                    if !canvas.sheet_key(nv::cameras::sheet::Key::Down) {
                        canvas.pin_move(nv::cameras::pins::Dir::Down);
                    }
                }
                "left" => {
                    if !canvas.sheet_key(nv::cameras::sheet::Key::Left) {
                        canvas.pin_move(nv::cameras::pins::Dir::Left);
                    }
                }
                "right" => {
                    if !canvas.sheet_key(nv::cameras::sheet::Key::Right) {
                        canvas.pin_move(nv::cameras::pins::Dir::Right);
                    }
                }
                "ok" => {
                    if !canvas.sheet_key(nv::cameras::sheet::Key::Ok) {
                        canvas.pin_activate();
                    }
                }
                "back" => {
                    if !canvas.sheet_key(nv::cameras::sheet::Key::Back) {
                        canvas.pin_back();
                    }
                }
                a if a.starts_with("focus:") => canvas.focus_pin(&a["focus:".len()..]),
                a if a.starts_with("stop:") => {
                    if let Some(stop) = demo_stop(&a["stop:".len()..], &fixture_for_script) {
                        canvas.show_stop(&stop, false);
                    }
                }
                "tour" => canvas.tour_toggle(),
                "wheel-up" => canvas.zoom_wheel(-1.0),
                "wheel-down" => canvas.zoom_wheel(1.0),
                other => eprintln!("--script: unknown action {other:?} (this build knows: tour, stop:<intro|weather|aircraft|bridges|alert|lake|headline|camera|overview>, in, out, cycle, wheel-up, wheel-down, up, down, left, right, ok, back, menu, f1/red, f2/green, f4/blue, focus:<pin id>)"),
            });
        }
        canvas.set_show_perf(demo.perf);
        canvas.set_label(&match demo.state {
            Some(st) => format!("{} / {}{}", demo.scenario.name(), st.name(), if demo.freeze { " / frozen" } else { "" }),
            None => format!("{}{}", demo.scenario.name(), if demo.freeze { " / frozen" } else { "" }),
        });
        canvas.set_pins(nv::cameras::pins::from_fixture(&fixture));
        canvas.connect_pin_activated(|p| println!("activated: {} ({})", p.name, p.id));
        canvas.set_frozen(demo.freeze);
        canvas.set_alerts(&fixture.alerts);
        {
            // What each sheet tab lists, built from the scenario (the demo never reads the real config).
            use nv::cameras::{config::CameraConfig, feeds, sheet::Tab, sheet_rows};
            let cfg = CameraConfig::default();
            let feed_list = feeds::catalogue();
            let data = sheet_rows::Data {
                now_unix: fixture.now_unix,
                lake: &fixture.lake,
                metars: &fixture.metars,
                gauges: &fixture.gauges,
                quakes: &fixture.quakes,
                aircraft: &fixture.aircraft,
                crossings: &fixture.crossings,
                cameras: &fixture.cameras,
                feeds: &feed_list,
                config: &cfg,
                tour_on: true,
                chime_on: true,
                ticker_on: true,
                around: nv::cameras::geo::BUFFALO,
            };
            for tab in Tab::ALL {
                canvas.set_sheet_rows(tab, sheet_rows::rows_for(tab, &data));
            }
            canvas.connect_sheet_row(|tab, row| println!("sheet row: {tab:?} #{row}"));
            // --state sheet-*: open that tab straight away.
            use nv::cameras::scenario::DemoState as D;
            let open = match demo.state {
                Some(D::SheetMenu) => Some(Tab::Menu),
                Some(D::SheetConditions) => Some(Tab::Conditions),
                Some(D::SheetScanner) => Some(Tab::Scanner),
                Some(D::SheetAircraft) => Some(Tab::Aircraft),
                Some(D::SheetBridges) => Some(Tab::Bridges),
                Some(D::SheetDistance) => Some(Tab::Distance),
                Some(D::SheetSettings) => Some(Tab::Settings),
                _ => None,
            };
            if let Some(t) = open {
                canvas.show_sheet(t);
            }
            if demo.state == Some(D::KeyCard) {
                canvas.set_keycard_forced(true);
            }
        }
        {
            use nv::cameras::chyron;
            // Alerts first, then headlines (the same ordering the app uses); a down news layer says so in the scroll.
            let items = if fixture.down_layers.contains(&"news") {
                ["WIVB", "WKBW", "NPR"].iter().map(|s| chyron::down_item(s)).collect()
            } else {
                let mut all = chyron::alert_items(&fixture.alerts, fixture.now_unix);
                all.extend(fixture.news.clone());
                chyron::order(all, fixture.now_unix)
            };
            canvas.set_ticker_items(items);
        }
        {
            use nv::cameras::hud as hudm;
            let local = chrono::DateTime::from_timestamp(fixture.now_unix - 5 * 3600, 0).map(|d| d.naive_utc()).unwrap_or_default();
            let health: Vec<hudm::Health> = hudm::LAYERS.iter().map(|(name, ..)| hudm::health_in(name, &fixture.stale_layers, &fixture.down_layers)).collect();
            canvas.set_hud(wnynow::hud::HudData {
                now: local,
                sun,
                night: tint.night > 0.5,
                conditions: Some(fixture.conditions.clone()),
                pill: hudm::alert_pill(&fixture.alerts),
                health,
                counts: (fixture.aircraft.len(), fixture.crossings.len(), fixture.cameras.len()),
                summary: nv::cameras::summary::summarise(&nv::cameras::summary::Input {
                    alerts: &fixture.alerts,
                    aircraft: &fixture.aircraft,
                    crossings: &fixture.crossings,
                    conditions: Some(&fixture.conditions),
                    temp_trend: None,
                }),
            });
        }
        canvas.set_tour_data(wnynow::canvas::TourData {
            alerts: fixture.alerts.clone(),
            crossings: fixture.crossings.clone(),
            cameras: fixture.cameras.clone(),
            headlines: fixture.news.clone(),
            summary: nv::cameras::summary::summarise(&nv::cameras::summary::Input {
                alerts: &fixture.alerts,
                aircraft: &fixture.aircraft,
                crossings: &fixture.crossings,
                conditions: Some(&fixture.conditions),
                temp_trend: None,
            }),
            conditions: Some(fixture.conditions.clone()),
        });
        canvas.set_wind(nv::cameras::flow::samples_from(&fixture.conditions, &fixture.metars));
        canvas.set_plane_clock(fixture.now_unix as f64);
        canvas.set_aircraft(fixture.aircraft.clone(), true);
        canvas.set_continuous(!demo.freeze);
        // Radar: the scenario's offline loop, or (with --live-radar) the real last hour from NOAA.
        {
            let scope = nv::cameras::scope::Scope::new(1280.0, 720.0, canvas.zoom());
            let bbox = radar::view_bbox(&scope, 0.0);
            let (rw, rh) = radar::request_size(&scope);
            if demo.live_radar {
                let (tx, rx) = std::sync::mpsc::channel::<Vec<radar::Frame>>();
                std::thread::spawn(move || {
                    let frames: Vec<radar::Frame> = radar::fetch_times()
                        .map(|t| radar::frame_times(&t))
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|t| radar::fetch_frame(bbox, rw, rh, t))
                        .collect();
                    let _ = tx.send(frames);
                });
                let canvas = canvas.clone();
                glib::timeout_add_local(std::time::Duration::from_millis(250), move || match rx.try_recv() {
                    Ok(frames) => {
                        println!("live radar: {} frames", frames.len());
                        canvas.set_radar(&frames, bbox);
                        glib::ControlFlow::Break
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                    Err(_) => glib::ControlFlow::Break,
                });
            } else if !fixture.radar_cells.is_empty() {
                let frames = radar::synthetic_frames(rw, rh, &fixture.radar_cells, fixture.radar_drift, 12, fixture.now_unix * 1000);
                canvas.set_radar(&frames, bbox);
            }
        }
        win.set_content(Some(&canvas));
        win.present();
        // --state card-* / overview: show that stop at once (no flight) once the window has a size.
        {
            use nv::cameras::scenario::DemoState as D;
            let stop = match demo.state {
                Some(D::CardIntro) => demo_stop("intro", &fixture),
                Some(D::Overview) => demo_stop("overview", &fixture),
                Some(D::CardWeather) => demo_stop("weather", &fixture),
                Some(D::CardAircraft) => demo_stop("aircraft", &fixture),
                Some(D::CardBridges) => demo_stop("bridges", &fixture),
                Some(D::CardAlert) => demo_stop("alert", &fixture),
                Some(D::CardHeadline) => demo_stop("headline", &fixture),
                Some(D::CardCamera) => demo_stop("camera", &fixture),
                Some(D::CardLakeEffect) => demo_stop("lake", &fixture),
                _ => None,
            };
            if demo.state == Some(D::Takeover) {
                // The first round is what is "already in force" (silent); the second brings the alerts as new.
                let canvas = canvas.clone();
                let round = nv::cameras::alerts::Round { land: fixture.alerts.clone(), marine: vec![], ipaws: vec![] };
                canvas.set_alert_round(&nv::cameras::alerts::Round::default());
                glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || canvas.set_alert_round(&round));
            }
            if let Some(stop) = stop {
                let canvas = canvas.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || canvas.show_stop(&stop, true));
            }
        }
        if let Some(secs) = demo.exit_after {
            let (app, canvas) = (app.clone(), canvas.clone());
            glib::timeout_add_seconds_local_once(secs, move || {
                println!("{}  static builds: {}", canvas.frame_summary(), canvas.static_builds());
                app.quit();
            });
        }
    });
    app.run_with_args::<&str>(&[])
}

/// A tour stop by name, using what the scenario has (the first alert, the most notable aircraft, ...).
fn demo_stop(name: &str, f: &nv::cameras::scenario::Fixture) -> Option<nv::cameras::tour::Stop> {
    use nv::cameras::tour::Stop;
    Some(match name {
        "intro" => Stop::Intro,
        "overview" => Stop::Overview,
        "weather" => Stop::Weather,
        "bridges" => Stop::Bridges,
        "lake" => Stop::LakeEffect,
        "headline" => Stop::Headline(0),
        "alert" => Stop::Alert(f.alerts.iter().find(|a| !nv::cameras::weather::is_lake_effect(a))?.id.clone()),
        "aircraft" => Stop::Aircraft(nv::cameras::tour::notable_aircraft(&f.aircraft, 1).first()?.hex.clone()),
        "camera" => Stop::Camera(format!("cam:{}", f.cameras.iter().find(|c| c.id == "peace").or(f.cameras.first())?.id)),
        _ => return None,
    })
}

/// `neighbourhood-video --demo-cameras`: the map-first Cameras screen with sample cameras, driven by
/// the keyboard, so the map can be seen and screenshotted before real sources are wired in.
pub fn demo_cameras() -> glib::ExitCode {
    use nv::cameras::model::{Camera, CameraKind, Media, SourceClass};
    let cam = |id: &str, name: &str, kind: CameraKind, lat: f64, lon: f64| Camera {
        id: id.into(), name: name.into(), kind, source: "demo".into(), class: SourceClass::Official, lat, lon, state: "NY".into(), county: None,
        media: Media::Still { url: "https://example.invalid/a.jpg".into(), every_secs: 10 },
    };
    let cams = vec![
        cam("dt1", "I-190 at Church St", CameraKind::Traffic, 42.8864, -78.8784),
        cam("dt2", "Skyway", CameraKind::Traffic, 42.8790, -78.8700),
        cam("dt3", "Canalside", CameraKind::Scenic, 42.8780, -78.8760),
        cam("harbor", "Outer Harbor", CameraKind::Harbour, 42.8500, -78.8900),
        cam("peace", "Peace Bridge plaza", CameraKind::Traffic, 42.9066, -78.9055),
        cam("niagara", "Niagara Falls Blvd", CameraKind::Traffic, 43.0962, -79.0377),
        cam("fortniagara", "Fort Niagara lighthouse", CameraKind::Scenic, 43.2620, -79.0630),
        cam("lockport", "Lockport locks", CameraKind::Scenic, 43.1706, -78.6903),
        cam("kbski", "Kissing Bridge", CameraKind::Weather, 42.5890, -78.6430),
        cam("holival", "Holiday Valley", CameraKind::Weather, 42.2660, -78.6690),
        cam("dunkirk", "Dunkirk pier", CameraKind::Harbour, 42.4895, -79.3349),
        cam("batavia", "Batavia Thruway", CameraKind::Traffic, 42.9980, -78.1870),
    ];
    let app = adw::Application::builder().application_id("org.mde.NeighbourhoodVideoCamerasDemo").build();
    app.connect_activate(move |app| {
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        let display = gdk::Display::default().expect("a display");
        let m = leanback::view::metrics_for_display(&display);
        let _theme = leanback::view::install_theme(&display, &m);
        let win = adw::ApplicationWindow::builder().application(app).default_width(1100).default_height(1000).title("WNY Now").build();
        // `--tab`: the real Cameras tab widget (no sample cameras), as it appears in the app.
        if std::env::args().any(|a| a == "--tab") {
            let tab = if std::env::args().any(|a| a == "--viewer") {
                // Sample cameras whose pictures come from a local test server (NV_DEMO_CAM_URL).
                let url = std::env::var("NV_DEMO_CAM_URL").unwrap_or_else(|_| "http://127.0.0.1:8099/cam.jpg".into());
                use nv::cameras::model::{Camera, CameraKind, Media, SourceClass};
                let mk = |id: &str, name: &str, lat: f64, lon: f64| Camera { id: id.into(), name: name.into(), kind: CameraKind::Traffic, source: "demo".into(), class: SourceClass::Official, lat, lon, state: "NY".into(), county: None, media: Media::Still { url: url.clone(), every_secs: 3 } };
                cameras::build_tab_with(vec![mk("c1", "I-190 at Church St", 42.8864, -78.8784), mk("c2", "Peace Bridge plaza", 42.9066, -78.9055), mk("c3", "Niagara Falls Blvd", 43.0962, -79.0377)])
            } else {
                cameras::build_tab()
            };
            win.set_content(Some(&tab.widget));
            win.present();
            // In the app the Home page owns the tab; here nothing does, so keep it alive for the run.
            std::mem::forget(tab.clone());
            tab.ensure_loaded();
            // `--home`: a made-up Home pin (clearly labelled as a demo position) to check how it draws.
            if std::env::args().any(|a| a == "--home") {
                let t = tab.clone();
                glib::timeout_add_local_once(std::time::Duration::from_secs(4), move || t.set_home(Some(("Home (demo position)".into(), nv::cameras::geo::LatLon::new(42.9235, -78.7500).unwrap()))));
            }
            // `--menu` / `--bands`: open the Menu list or the distance list by itself (for screenshots).
            for (flag, action) in [("--menu", leanback::Action::Menu), ("--bands", leanback::Action::Blue)] {
                if std::env::args().any(|a| a == flag) {
                    let t = tab.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_secs(5), move || {
                        use leanback::screen::Screen;
                        let _ = t.screen().borrow_mut().handle(action, 0);
                        t.render_overlay();
                    });
                }
            }
            // `--conditions` / `--banner`: show the Conditions panel / the red alert banner by themselves.
            if std::env::args().any(|a| a == "--conditions") {
                let t = tab.clone();
                glib::timeout_add_local_once(std::time::Duration::from_secs(20), move || t.demo_conditions());
            }
            if std::env::args().any(|a| a == "--banner") {
                let t = tab.clone();
                glib::timeout_add_local_once(std::time::Duration::from_secs(6), move || t.demo_banner("LAKE EFFECT SNOW WARNING: Southern Erie; Genesee"));
            }
            // `--keydialog`: open the 511NY key dialog by itself (for screenshots).
            if std::env::args().any(|a| a == "--keydialog") {
                let t = tab.clone();
                glib::timeout_add_local_once(std::time::Duration::from_secs(5), move || t.key_dialog());
            }
            // `--viewer`: open the first sample camera by itself.
            if std::env::args().any(|a| a == "--viewer") {
                let t = tab.clone();
                glib::timeout_add_local_once(std::time::Duration::from_secs(6), move || t.view_camera("c1"));
            }
            // `--panel`: open the Scanner panel by itself (for screenshots; a person presses Green / F2).
            if std::env::args().any(|a| a == "--panel") {
                let t = tab.clone();
                glib::timeout_add_local_once(std::time::Duration::from_secs(6), move || t.open_panel());
            }
            // `--dashboard`: enter Dashboard mode by itself (for screenshots; a person presses Yellow / F3).
            if std::env::args().any(|a| a == "--dashboard") {
                let t = tab.clone();
                glib::timeout_add_local_once(std::time::Duration::from_secs(6), move || t.enter_dashboard());
            }
            return;
        }
        use nv::cameras::map_screen::Extra;
        let ll = |lat: f64, lon: f64| nv::cameras::geo::LatLon::new(lat, lon).unwrap();
        let extras = vec![
            (Extra::Border { port: "090101".into(), name: "Peace Bridge".into(), label: "12 min".into() }, ll(42.9066, -78.9055)),
            (Extra::Border { port: "090102".into(), name: "Rainbow Bridge".into(), label: "6 min".into() }, ll(43.0905, -79.0680)),
            (Extra::Feed { id: "bcfy:47977".into(), name: "Buffalo Fire Dept".into(), service: nv::cameras::model::Service::Fire }, ll(42.8700, -78.8500)),
            (Extra::Feed { id: "bcfy:42583".into(), name: "Buffalo PD Ch 2".into(), service: nv::cameras::model::Service::Police }, ll(42.8300, -78.7300)),
        ];
        let screen = std::rc::Rc::new(std::cell::RefCell::new(nv::cameras::map_screen::MapScreen::new(cams.clone(), 900.0).with_extras(extras)));
        let view = std::rc::Rc::new(cameras::MapView::new(screen.clone()));
        let caption = gtk::Label::new(None);
        caption.add_css_class("lb-heading");
        caption.add_css_class("lb-tech");
        caption.set_margin_bottom(8);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        col.append(view.widget());
        view.widget().set_vexpand(true);
        col.append(&caption);
        win.set_content(Some(&col));
        let upd = {
            let (screen, view, caption) = (screen.clone(), view.clone(), caption.clone());
            move || {
                let s = screen.borrow();
                let text = match s.open_list() {
                    Some((n, cur)) => format!("{} cameras here: {}", n.members.len(), n.members.iter().enumerate().map(|(i, &c)| format!("{}{}", if i == cur { "> " } else { "" }, s.cameras()[c].name)).collect::<Vec<_>>().join(" | ")),
                    None => match (s.focused_camera(), s.focused_extra()) {
                        (Some(c), _) => format!("{}  ·  {}", c.name, nv::cameras::map_screen::miles_label(c.pos().unwrap())),
                        (None, Some(e)) => match &e.extra {
                            nv::cameras::map_screen::Extra::Home { label } => format!("Home  ·  {label}"),
                            nv::cameras::map_screen::Extra::Border { name, label, .. } => format!("{name} border crossing  ·  wait {label}"),
                            nv::cameras::map_screen::Extra::Feed { name, service, .. } => format!("{name}  ·  {} scanner feed", service_word(*service)),
                        },
                        _ => String::new(),
                    },
                };
                caption.set_text(&text);
                view.update();
            }
        };
        upd();
        // Live radar, aircraft, border waits and weather: the same layers the real Cameras tab uses.
        cameras::start_live(&view, &screen, std::rc::Rc::new(upd.clone()));
        let keys = gtk::EventControllerKey::new();
        {
            let (screen, upd) = (screen.clone(), upd.clone());
            keys.connect_key_pressed(move |_, key, _, _| {
                use leanback::screen::Screen;
                if let Some(a) = leanback::view::key_to_action(key, false, false) {
                    let _ = screen.borrow_mut().handle(a, 0);
                    upd();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        win.add_controller(keys);
        win.present();
    });
    app.run_with_args::<&str>(&[])
}

fn service_word(s: nv::cameras::model::Service) -> &'static str {
    match s {
        nv::cameras::model::Service::Police => "police",
        nv::cameras::model::Service::Fire => "fire",
        nv::cameras::model::Service::Combined => "police and fire",
    }
}
