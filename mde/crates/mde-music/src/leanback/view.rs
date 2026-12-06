//! GTK view for Music Lean Back (W870-W873): draws the models in `super::core`, using the shared
//! toolkit for the theme, legend bar, OSD and keyboard. No Lean Back logic lives here beyond
//! translating GTK keys to `Action`s and carrying out the effects the models ask for.

use super::core::{Core, Entry};
use super::home::{HomeData, Section, MENU_BASE};
use super::list::{ListKind, ListScreen};
use super::lyrics::ShownLine;
use crate::leanback::now_playing::{QueueItem, Snapshot, Zone};
use super::spectrum::{Bars, BANDS};
use super::{clock, Tile};
use crate::model::{Track, RepeatMode};
use crate::ui::{play_track, AppState};
use ::leanback::idle::IdleState;
use ::leanback::hub::{InputHub, Raw};
use ::leanback::input::{Dedupe, LongPress, Source};
use ::leanback::keyboard_view::KeyboardView;
use ::leanback::metrics::Metrics;
use ::leanback::osd_view::OsdView;
use ::leanback::screen::Route;
use ::leanback::view::{install_theme, metrics_for_display, LegendBar};
use ::leanback::volume::Wpctl;
use ::leanback::{Action, Effect};
use gtk4 as gtk;
use gtk::gdk;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Instant;

/// Milliseconds on a monotonic clock, for the models.
fn now_ms() -> u64 {
    use std::sync::OnceLock;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// GTK key to remote action (R1). Keyboard stand-ins for remote keys: `[`/`]` are Channel Down/Up,
/// F1-F4 the colour keys, `i` Info, `m`/F10 Menu, `/` Search. Ctrl+L and Home toggle the mode and
/// are handled before this.
pub fn key_to_action(key: gdk::Key, ctrl: bool) -> Option<Action> {
    ::leanback::view::key_to_action_with(key, ctrl, false, music_overrides())
}

/// Music's differences from the shared map (W1127): Page keys page lists (the shared map makes them Channel), `[`/`]`
/// stand in for Channel Down/Up, Space pauses, remote colour keysyms, and the keyboard Home key is left to the window.
pub fn music_overrides() -> &'static ::leanback::keyover::KeyOverrides {
    static T: std::sync::OnceLock<::leanback::keyover::KeyOverrides> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        ::leanback::keyover::KeyOverrides::new()
            .with("Home", None)
            .with("Page_Up", Some(Action::PageUp))
            .with("Page_Down", Some(Action::PageDown))
            .with("bracketright", Some(Action::ChannelUp))
            .with("bracketleft", Some(Action::ChannelDown))
            .with("space", Some(Action::PlayPause))
            .with("Red", Some(Action::Red))
            .with("Green", Some(Action::Green))
            .with("Yellow", Some(Action::Yellow))
            .with("Blue", Some(Action::Blue))
    })
}

/// Messages from worker threads (network) to the UI thread.
enum Msg {
    /// Cast devices found on the network (W1015); shown as a list to pick from.
    CastDevices(Vec<mde_media_core::cast::CastDevice>),
    /// The device now playing this (or none after a stop).
    CastActive(Option<mde_media_core::cast::CastDevice>),
    /// An Instant Mix built from the playing track (W1005): played as a new queue.
    Mix(Vec<Track>),
    Home(HomeData),
    /// The tracks behind a Home section's tiles (the radio list), so OK can play from a tile.
    SectionTracks(&'static str, Vec<Track>),
    /// The shows behind the Podcasts tiles, so OK can open one.
    Shows(Vec<crate::podcasts::Show>),
    /// The latest weather for the Visual Stage.
    Weather(stage::Sky, Option<f64>),
    /// The output rate PipeWire reports after a change was asked for: what was asked, and what it did.
    Rate(u32, Result<super::rates::State, String>),
    /// Headlines and alerts for Happening Now.
    News(Vec<nv::cameras::chyron::Item>, Vec<aircraft3d::panel::Focus>),
    /// The albums behind the YouTube Music tiles (the channels), so Channel Up/Down and OK can use them.
    YtAlbums(Vec<crate::model::Album>),
    /// A channel's tracks, ready to play from the start (Channel Up/Down).
    PlayChannel(usize, String, Vec<Track>),
    /// The audio outputs found for the output menu.
    Outputs(Vec<super::outputs::Sink>),
    /// The system default output's name (for the signal path).
    OutputName(Option<String>),
    /// The servers found for the Lean Back server menu.
    Servers(Vec<crate::model::ServerTarget>),
    /// A server the user chose connected (or not): adopt it and reload the library.
    Connected(crate::model::ServerTarget, Arc<dyn crate::backend::MediaBackend>),
    List { key: String, title: String, kind: ListKind, tiles: Vec<Tile>, tracks: Vec<Track> },
    Lyrics(String, Option<String>),
    Play(Vec<Track>, usize),
    Toast(String),
}

fn genre_subtitle(albums: Option<u32>, songs: Option<u32>) -> String {
    match (albums, songs) {
        (Some(a), _) => format!("{a} albums"),
        (None, Some(s)) => format!("{s} songs"),
        _ => String::new(),
    }
}

fn tile_of_track(t: &Track) -> Tile {
    // The numbers are part of the line (W1029): "AC/DC · Back in Black · 96 kHz"; the format itself is a badge on the row.
    let q = super::quality::detail(t).map(|d| format!(" \u{b7} {d}")).unwrap_or_default();
    Tile { id: t.id.clone(), title: t.title.clone(), subtitle: format!("{} \u{b7} {}{q}", t.artist, t.album), art_url: t.cover_url.clone(), badge: Some(t.source.badge().into()) }
}

thread_local! {
    static IN_FLIGHT: RefCell<std::collections::HashSet<String>> = RefCell::default();
}

/// Show the picture for `url`: from the cache at once, else fetched off the UI thread.
fn bind_art(pic: &gtk::Picture, url: Option<&str>) {
    let Some(url) = url.map(str::trim).filter(|u| !u.is_empty()) else {
        pic.set_filename(None::<&str>);
        return;
    };
    if let Some(p) = crate::artwork::cached_image_path(url) {
        pic.set_filename(Some(p));
        return;
    }
    if !IN_FLIGHT.with(|s| s.borrow_mut().insert(url.to_string())) {
        return;
    }
    let (pic, url) = (pic.clone(), url.to_string());
    gtk::glib::spawn_future_local(async move {
        let u = url.clone();
        if let Ok(Ok(path)) = gtk::gio::spawn_blocking(move || crate::artwork::fetch_image_file(&u)).await {
            pic.set_filename(Some(path));
        }
        IN_FLIGHT.with(|s| s.borrow_mut().remove(&url));
    });
}

/// Largest side, in pixels, tile and row art is decoded to (W848). Full-size covers are never
/// decoded on the UI thread for a tile.
const THUMB_PX: i32 = 320;

/// A decoded, downscaled picture, ready to become a texture on the UI thread.
struct Thumb {
    bytes: gtk::glib::Bytes,
    width: i32,
    height: i32,
    stride: usize,
    alpha: bool,
}

/// Decode `path` scaled to fit `max_px` (aspect kept, never enlarged). Runs off the UI thread.
fn decode_thumb(path: &std::path::Path, max_px: i32) -> Option<Thumb> {
    let (_, w, h) = gtk::gdk_pixbuf::Pixbuf::file_info(path)?;
    // `from_file_at_scale` would enlarge small art; only scale down.
    let pb = if w > max_px || h > max_px {
        gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(path, max_px, max_px, true).ok()?
    } else {
        gtk::gdk_pixbuf::Pixbuf::from_file(path).ok()?
    };
    Some(Thumb { bytes: pb.read_pixel_bytes(), width: pb.width(), height: pb.height(), stride: pb.rowstride() as usize, alpha: pb.has_alpha() })
}

impl Thumb {
    fn texture(&self) -> gtk::gdk::Texture {
        let fmt = if self.alpha { gtk::gdk::MemoryFormat::R8g8b8a8 } else { gtk::gdk::MemoryFormat::R8g8b8 };
        gtk::gdk::MemoryTexture::new(self.width, self.height, fmt, &self.bytes, self.stride).upcast()
    }
}

thread_local! {
    static THUMBS: RefCell<std::collections::HashMap<String, gtk::gdk::Texture>> = RefCell::default();
    static THUMBS_IN_FLIGHT: RefCell<std::collections::HashSet<String>> = RefCell::default();
}

/// Like `bind_art` for tiles and list rows: the picture is a downscaled texture. Fetching and
/// decoding both happen off the UI thread; only the cheap texture upload is on it.
fn bind_thumb(pic: &gtk::Picture, url: Option<&str>) {
    let Some(url) = url.map(str::trim).filter(|u| !u.is_empty()) else {
        pic.set_paintable(None::<&gtk::gdk::Texture>);
        return;
    };
    if let Some(t) = THUMBS.with(|m| m.borrow().get(url).cloned()) {
        pic.set_paintable(Some(&t));
        return;
    }
    if !THUMBS_IN_FLIGHT.with(|s| s.borrow_mut().insert(url.to_string())) {
        return;
    }
    let (pic, url) = (pic.clone(), url.to_string());
    gtk::glib::spawn_future_local(async move {
        let u = url.clone();
        let thumb = gtk::gio::spawn_blocking(move || crate::artwork::fetch_image_file(&u).ok().and_then(|p| decode_thumb(&p, THUMB_PX))).await.ok().flatten();
        if let Some(t) = thumb {
            let tex = t.texture();
            pic.set_paintable(Some(&tex));
            THUMBS.with(|m| {
                let mut m = m.borrow_mut();
                if m.len() >= 600 {
                    m.clear();
                }
                m.insert(url.clone(), tex);
            });
        }
        THUMBS_IN_FLIGHT.with(|s| s.borrow_mut().remove(&url));
    });
}

fn label(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
    l.add_css_class(class);
    l
}

/// A song (or item) title: bold, so it reads first.
fn title_label(text: &str, class: &str) -> gtk::Label {
    let l = label(text, class);
    l.set_markup(&format!("<b>{}</b>", gtk::glib::markup_escape_text(text)));
    l
}

/// Pango markup for "Artist · Album": the artist in the regular sans, a dim separator, then the album in an italic serif face and
/// a lighter tone, so title, artist and album are three different voices. Text without the separator is left as one plain run.
fn artist_album_markup(artist: &str, album: &str, sep: &str) -> String {
    let e = |t: &str| gtk::glib::markup_escape_text(t).to_string();
    if album.trim().is_empty() {
        return e(artist);
    }
    format!("{}<span alpha=\"45%\">{}</span><span font_family=\"serif\" style=\"italic\" alpha=\"75%\">{}</span>", e(artist), e(sep), e(album))
}

/// A tile or row subtitle. Track subtitles read "Artist \u{b7} Album"; anything else (a year, a count) stays plain.
fn subtitle_label(sub: &str, class: &str) -> gtk::Label {
    let l = label(sub, class);
    if let Some((artist, album)) = sub.split_once(" \u{b7} ") {
        l.set_markup(&artist_album_markup(artist, album, " \u{b7} "));
    }
    l
}

struct NowWidgets {
    root: gtk::Box,
    art: gtk::Picture,
    title: gtk::Label,
    artist: gtk::Label,
    state: gtk::Label,
    /// The playing track's format badges (FLAC, MP3, Hi-Res...).
    formats: gtk::Box,
    /// The signal path panel (W1028), shown while the Signal path option is on.
    path: gtk::Box,
    lyrics: gtk::Box,
    queue: gtk::Box,
    next: gtk::Label,
    progress: gtk::ProgressBar,
    time: gtk::Label,
    /// The track's length, at the right end of the progress bar (pass 12).
    time_total: gtk::Label,
    time_row: gtk::Box,
    /// HF-Player-style transport row of Material icons (W1087/W1088): shuffle, previous, play/pause, next, repeat, like.
    transport: gtk::Box,
    /// The overlay holding the stage picture (hidden in cover-only mode).
    stage_box: gtk::Overlay,
    viz: gtk::DrawingArea,
    /// The aircraft hologram laid over the stage when the Aircraft overhead scene is showing.
    aircraft: Rc<aircraft3d::panel::ModelPanel>,
    /// A GLSL scene from the scenes folder, drawn by the GPU over the stage picture when chosen.
    shader: Rc<aircraft3d::shader_panel::ShaderPanel>,
    /// Everything that fades after 5 s of quiet (R10 / Q33).
    fading: Vec<gtk::Widget>,
}

/// The Visual Stage's running state on Now Playing (W1040+): the beat tracker, the weather, and the scene in use.
struct StageState {
    beat: stage::BeatTracker,
    started: std::time::Instant,
    track: String,
    /// The scene chosen for this track once there was enough music to judge (None until then).
    picked: Option<stage::SceneId>,
    /// A scene chosen with the Visual scene option; `None` = automatic.
    manual: Option<stage::SceneId>,
    sky: stage::Sky,
    temp_f: Option<f64>,
    /// The cover colour for this track, once its picture is on disk (None until then, or when it has none).
    art: Option<[f32; 3]>,
    /// Scenes dropped into the scenes folder (W1044), and the one chosen by hand (None = a built-in or automatic).
    plugins: Vec<stage::PluginScene>,
    manual_plugin: Option<usize>,
    /// GLSL scenes from the scenes folder (name, source) and the one chosen by hand.
    shaders: Vec<(String, String)>,
    manual_shader: Option<usize>,
    /// The cover as a tiny picture; drawn scaled up with smoothing it is a blur (Album wash).
    cover: Option<gtk::gdk_pixbuf::Pixbuf>,
    /// The live aircraft near Buffalo (filled by a worker while the visualiser runs), and the one the scene shows.
    aircraft: std::sync::Arc<parking_lot::Mutex<Vec<nv::cameras::aircraft::Aircraft>>>,
    aircraft_on: std::sync::Arc<std::sync::atomic::AtomicBool>,
    nearest: Option<aircraft3d::panel::Focus>,
    /// Recent aircraft positions for the Radar scene's tails (W1047).
    trails: std::sync::Arc<parking_lot::Mutex<super::radar_view::Trails>>,
    /// Recent spectrum columns (about ten a second, the last 48) for the Spectrogram scene.
    trail: std::collections::VecDeque<Vec<f32>>,
    trail_n: u32,
    /// The scene actually being drawn right now (after fallbacks).
    current_scene: Option<stage::SceneId>,
}

impl StageState {
    fn new() -> Self {
        Self { beat: stage::BeatTracker::new(), started: std::time::Instant::now(), track: String::new(), picked: None, manual: std::env::var("NV_STAGE_SCENE").ok().and_then(|n| stage::SceneId::ALL.iter().copied().find(|s| s.name().eq_ignore_ascii_case(n.trim()) || format!("{s:?}").eq_ignore_ascii_case(n.trim()))), sky: stage::Sky::Cloudy, temp_f: None, art: None, plugins: Vec::new(), manual_plugin: None, shaders: Vec::new(), manual_shader: None, cover: None, aircraft: Default::default(), aircraft_on: Default::default(), nearest: None, trails: Default::default(), trail: Default::default(), trail_n: 0, current_scene: None }
    }
}

/// Lean Back opened with no server connected yet (W1001): load the library when one arrives, tell the user only once.
#[derive(Default)]
struct ServerWait {
    waiting: Cell<bool>,
}

impl ServerWait {
    /// No server yet. True the first time (say so), false while already waiting (stay quiet).
    fn start(&self) -> bool {
        !self.waiting.replace(true)
    }

    /// The tick asks each time; true exactly when we were waiting and a server is now there.
    fn should_load(&self, have_server: bool) -> bool {
        self.waiting.get() && have_server
    }

    /// The library load has started.
    fn done(&self) {
        self.waiting.set(false);
    }
}

struct Inner {
    state: Rc<AppState>,
    core: RefCell<Core>,
    metrics: Cell<Metrics>,
    root: gtk::Overlay,
    backdrop: gtk::Picture,
    backdrop_url: RefCell<Option<String>>,
    pages: gtk::Stack,
    home_menu: gtk::Box,
    home_rows: gtk::Box,
    home_page: gtk::Box,
    list_page: gtk::Box,
    options_page: gtk::Box,
    keyboard: KeyboardView,
    now: NowWidgets,
    legend: LegendBar,
    osd: OsdView,
    saver: gtk::Picture,
    /// Ambient mode (W1049): the sky's scene with a clock, shown over the screensaver when nothing is playing.
    ambient: gtk::DrawingArea,
    ambient_started: std::time::Instant,
    bars: RefCell<Bars>,
    top_row: Cell<usize>,
    /// The first library data has arrived (until then an empty Home means "still loading", not "nothing here").
    data_loaded: Cell<bool>,
    /// When a tile was opened and its list is still being fetched (a spinner shows after a moment, so a quick answer never flashes it).
    opening: Cell<Option<std::time::Instant>>,
    /// The track and play state Home was last drawn for, so the Now Playing panel follows them.
    home_seen: RefCell<(String, bool)>,
    list_tracks: RefCell<HashMap<String, Vec<Track>>>,
    rx: mpsc::Receiver<Msg>,
    tx: mpsc::Sender<Msg>,
    long: RefCell<LongPress>,
    /// One press, one action across GTK + remotes (R4). Remotes go through [`InputHub`]; GTK still uses these.
    dedupe: RefCell<Dedupe>,
    /// Shared remote/gamepad pipeline (same as Video and the settop host).
    hub: RefCell<InputHub>,
    active: Cell<bool>,
    /// Lean Back came up before a server was connected (the desktop's reconnect is still running): the tick loads the
    /// library as soon as a backend arrives, instead of leaving Home empty until a key is pressed (W1001).
    waiting_for_server: ServerWait,
    /// The servers offered by the menu (`server:use:<index>` indexes into this).
    server_choices: RefCell<Vec<crate::model::ServerTarget>>,
    /// The tracks behind the Liked / Recently played tiles on Home, by section key (`liked`, `recent`), so OK can play from one.
    personal_tracks: RefCell<HashMap<&'static str, Vec<Track>>>,
    shows: RefCell<Vec<crate::podcasts::Show>>,
    stage: Rc<RefCell<StageState>>,
    /// Now Playing shows only the stage, the title and the progress (W1045 full screen).
    stage_full: Cell<bool>,
    /// Flash limit (W1070): on by default; beats brighten scenes by at most half as much.
    flash_cap: Cell<bool>,
    ambient_tick: Cell<u32>,
    transport_sig: Cell<i32>,
    /// Large synced lyrics drawn over the stage (W1048); off until you switch it on.
    stage_lyrics: Cell<bool>,
    /// 0 = cover and stage together, 1 = cover only, 2 = stage only (HF-Player-style art-first screen, W1088).
    cover_mode: Cell<u8>,
    /// The latest level meter reading (W1032), kept while playing.
    level: Cell<Option<(f32, f32)>>,
    /// The last GLSL compile error that was shown, so each is reported once.
    last_shader_error: RefCell<String>,
    /// The headline ticker over the stage (W1062), off until you switch it on.
    ticker: Cell<bool>,
    /// Large text / high contrast (W1070), installed as a second style layer over the theme.
    look: Cell<super::access::Look>,
    look_provider: RefCell<Option<gtk::CssProvider>>,
    /// The sleep timer in minutes (0 = off) and a counter that cancels an earlier timer when it changes (W1071).
    sleep_minutes: Cell<u32>,
    sleep_gen: Cell<u64>,
    /// The headlines and alerts behind the Happening Now tiles (`news:<index>`).
    news_items: RefCell<Vec<nv::cameras::chyron::Item>>,
    /// The aircraft behind the 'Overhead' items (looked up by their `aircraft:<hex>` key), the hologram panel on a flight card, and
    /// the aircraft the open card shows.
    flights: RefCell<Vec<aircraft3d::panel::Focus>>,
    cast_devices: RefCell<Vec<mde_media_core::cast::CastDevice>>,
    cast_active: RefCell<Option<mde_media_core::cast::CastDevice>>,
    card_panel: Rc<aircraft3d::panel::ModelPanel>,
    card_focus: RefCell<Option<aircraft3d::panel::Focus>>,
    alerts: RefCell<super::alerting::Watcher>,
    /// YouTube Music channels (albums) and the one playing, if the queue came from one (W1007).
    yt_albums: RefCell<Vec<crate::model::Album>>,
    channel: Cell<Option<usize>>,
    /// The signal path panel is on (W1028).
    show_path: Cell<bool>,
    /// Bit-perfect mode (W1021) and the EQ state to return to when it is turned off.
    bit_perfect: Cell<bool>,
    /// The crossfeed profile you chose (W1031); bit-perfect mode switches it off without forgetting it.
    crossfeed: Cell<mde_media_core::eq::crossfeed::Profile>,
    /// The ReplayGain mode you chose (W1025); bit-perfect mode turns it off without forgetting it.
    replaygain: Cell<crate::player::ReplayGain>,
    saved_dsp: Cell<Option<super::signal_path::SavedDsp>>,
    /// Names for search type-ahead (the loaded library) and your recent searches (W1013).
    suggest_pool: Rc<RefCell<Vec<String>>>,
    recent_searches: Rc<RefCell<Vec<String>>>,
    /// The outputs the menu offered (`output:use:<index>` indexes into this) and the default output's name.
    output_choices: RefCell<Vec<super::outputs::Sink>>,
    output_name: RefCell<Option<String>>,
    viz_timer: RefCell<Option<gtk::glib::SourceId>>,
    tick_timer: RefCell<Option<gtk::glib::SourceId>>,
    /// Counts main leanback ticks so idle (not playing) can run heavy work every other beat.
    tick_n: Cell<u32>,
    shown_osd: RefCell<Option<::leanback::osd::OsdModel>>,
    lyrics_asked: RefCell<Option<String>>,
    liked: Cell<bool>,
}

pub struct LeanbackUi {
    inner: Rc<Inner>,
}

impl LeanbackUi {
    pub fn new(state: Rc<AppState>) -> Self {
        let display = gtk::gdk::Display::default().expect("display");
        let metrics = metrics_for_display(&display);
        let (tx, rx) = mpsc::channel();
        let core = Core::new(now_ms(), 5, Box::new(Wpctl));

        let backdrop = gtk::Picture::new();
        backdrop.set_content_fit(gtk::ContentFit::Cover);
        backdrop.set_can_shrink(true);
        backdrop.set_hexpand(true);
        backdrop.set_vexpand(true);
        backdrop.add_css_class("lb-backdrop");
        backdrop.set_opacity(::leanback::backdrop::OPACITY as f64);

        // Home: left menu, right rows.
        let home_menu = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        home_menu.add_css_class("lb-menu");
        let home_rows = gtk::Box::new(gtk::Orientation::Vertical, metrics.gap);
        home_rows.set_hexpand(true);
        let home_page = gtk::Box::new(gtk::Orientation::Vertical, metrics.gap);
        home_page.append(&home_menu);
        home_page.append(&home_rows);

        let list_page = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let options_page = gtk::Box::new(gtk::Orientation::Vertical, 8);
        options_page.set_halign(gtk::Align::Center);
        options_page.set_valign(gtk::Align::Center);
        options_page.add_css_class("lb-menu");
        let keyboard = KeyboardView::new();

        let now = Self::build_now(&metrics);

        let pages = gtk::Stack::new();
        // Each page takes its own height: one tall page must not make every other page taller than the screen.
        pages.set_vhomogeneous(false);
        pages.set_vexpand(true);
        pages.set_hexpand(true);
        pages.add_named(&home_page, Some("home"));
        pages.add_named(&list_page, Some("list"));
        pages.add_named(&now.root, Some("now"));
        pages.add_named(&options_page, Some("options"));
        pages.add_named(keyboard.widget(), Some("keyboard"));

        let legend = LegendBar::new();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.add_css_class("lb-root");
        content.add_css_class("lb-safe");
        content.append(&pages);
        content.append(legend.widget());

        let osd = OsdView::new();
        // Pass 17: toasts and the volume bar sit above the colour-key legend instead of printing over it.
        osd.widget().set_margin_bottom((metrics.row_h as f64 * 1.25) as i32);
        osd.widget().add_css_class("mu-osd");
        osd.widget().set_halign(gtk::Align::Center);
        osd.widget().set_hexpand(false);
        let saver = gtk::Picture::new();
        saver.set_content_fit(gtk::ContentFit::Cover);
        saver.add_css_class("lb-root");
        saver.set_visible(false);

        let root = gtk::Overlay::new();
        root.add_css_class("lb-root");
        root.set_child(Some(&backdrop));
        root.add_overlay(&content);
        root.add_overlay(osd.widget());
        root.add_overlay(&saver);
        let ambient = gtk::DrawingArea::new();
        ambient.set_hexpand(true);
        ambient.set_vexpand(true);
        ambient.set_can_target(false);
        ambient.set_visible(false);
        root.add_overlay(&ambient);

        let inner = Rc::new(Inner {
            state,
            core: RefCell::new(core),
            metrics: Cell::new(metrics),
            root,
            backdrop,
            backdrop_url: RefCell::default(),
            pages,
            home_menu,
            home_rows,
            home_page,
            list_page,
            options_page,
            keyboard,
            now,
            legend,
            osd,
            saver,
            ambient,
            ambient_started: std::time::Instant::now(),
            bars: RefCell::new(Bars::new(BANDS)),
            top_row: Cell::new(0),
            data_loaded: Cell::new(false),
            opening: Cell::new(None),
            home_seen: RefCell::new((String::new(), false)),
            list_tracks: RefCell::default(),
            rx,
            tx,
            long: RefCell::new(LongPress::new(500)),
            dedupe: RefCell::new(Dedupe::new(80)),
            hub: RefCell::new(InputHub::new(::leanback::evdev::load_keymap())),
            active: Cell::new(false),
            waiting_for_server: ServerWait::default(),
            server_choices: RefCell::default(),
            personal_tracks: RefCell::default(),
            shows: RefCell::default(),
            stage: Rc::new(RefCell::new(StageState::new())),
            stage_full: Cell::new(false),
            flash_cap: Cell::new(true),
            ambient_tick: Cell::new(0),
            transport_sig: Cell::new(-1),
            stage_lyrics: Cell::new(false),
            cover_mode: Cell::new(0),
            level: Cell::new(None),
            last_shader_error: RefCell::default(),
            ticker: Cell::new(false),
            look: Cell::new(super::access::Look::Normal),
            look_provider: RefCell::new(None),
            sleep_minutes: Cell::new(0),
            sleep_gen: Cell::new(0),
            news_items: RefCell::default(),
            flights: RefCell::default(),
            cast_devices: RefCell::default(),
            cast_active: RefCell::default(),
            card_panel: aircraft3d::panel::ModelPanel::new_compact(),
            card_focus: RefCell::default(),
            alerts: RefCell::default(),
            yt_albums: RefCell::default(),
            channel: Cell::new(None),
            show_path: Cell::new(false),
            bit_perfect: Cell::new(false),
            crossfeed: Cell::new(mde_media_core::eq::crossfeed::Profile::Off),
            replaygain: Cell::new(crate::player::ReplayGain::Off),
            saved_dsp: Cell::new(None),
            suggest_pool: Rc::default(),
            recent_searches: Rc::default(),
            output_choices: RefCell::default(),
            output_name: RefCell::default(),
            viz_timer: RefCell::default(),
            tick_timer: RefCell::default(),
            tick_n: Cell::new(0),
            shown_osd: RefCell::default(),
            lyrics_asked: RefCell::default(),
            liked: Cell::new(false),
        });
        let weak = Rc::downgrade(&inner);
        inner.now.viz.set_draw_func(move |_, cr, w, h| {
            let Some(i) = weak.upgrade() else { return };
            let mut frame_and_scene = i.stage_frame();
            frame_and_scene.0.aspect = w as f32 / (h as f32).max(1.0);
            // A GLSL scene chosen by hand: the GPU draws it over this picture with the music and the palette as inputs.
            let shader_src = {
                let st = i.stage.borrow();
                st.manual_shader.and_then(|n| st.shaders.get(n).map(|s| s.1.clone()))
            };
            match shader_src {
                Some(src) => {
                    let f = &frame_and_scene.0;
                    let p = f.palette();
                    i.now.shader.set_scene(&src);
                    i.now.shader.set_inputs(aircraft3d::shader::Inputs { width: w as f32, height: h as f32, time: f.t as f32, beat: f.beat, energy: f.energy(), bands: aircraft3d::shader::resample_bands(&f.bands), accent: p.accent, sky_top: p.top, sky_bottom: p.bottom });
                }
                None => i.now.shader.hide(),
            }
            let prims = match i.stage.borrow().manual_plugin.and_then(|n| i.stage.borrow().plugins.get(n).cloned()) {
                Some(p) => p.render(&frame_and_scene.0),
                None => stage::render(frame_and_scene.1, &frame_and_scene.0),
            };
            draw_prims(cr, w as f64, h as f64, &prims, i.stage.borrow().cover.as_ref());
            // Large synced lyrics: the current line, centred in big type with a shadow (follows the playback position).
            if i.stage_lyrics.get() {
                let line = i.core.try_borrow().ok().and_then(|c| c.now().borrow().lyric_lines(0, 0).into_iter().find(|l| l.current).map(|l| l.text));
                if let Some(text) = line.filter(|t| !t.trim().is_empty()) {
                    let (w, h) = (w as f64, h as f64);
                    cr.select_font_face("Sans", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
                    let mut px = super::lyric_wrap::font_px(h, 1);
                    let mut lines = super::lyric_wrap::wrap(&text, super::lyric_wrap::max_chars(w, px));
                    px = super::lyric_wrap::font_px(h, lines.len());
                    lines = super::lyric_wrap::wrap(&text, super::lyric_wrap::max_chars(w, px));
                    cr.set_font_size(px);
                    let block = lines.len() as f64 * px * 1.25;
                    let mut y = (h - block) / 2.0 + px;
                    for l in &lines {
                        let tw = cr.text_extents(l).map(|e| e.x_advance()).unwrap_or(0.0);
                        let x = (w - tw) / 2.0;
                        cr.set_source_rgba(0.0, 0.0, 0.0, 0.7);
                        cr.move_to(x + px * 0.04, y + px * 0.04);
                        let _ = cr.show_text(l);
                        cr.set_source_rgba(1.0, 1.0, 1.0, 0.97);
                        cr.move_to(x, y);
                        let _ = cr.show_text(l);
                        y += px * 1.25;
                    }
                }
            }
            if i.ticker.get() {
                let text = super::news::ticker_text(&i.news_items.borrow());
                if !text.is_empty() {
                    let (w, h) = (w as f64, h as f64);
                    let size = (h * 0.08).clamp(14.0, 48.0);
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.6);
                    cr.rectangle(0.0, h - size * 1.6, w, size * 1.6);
                    let _ = cr.fill();
                    cr.select_font_face("Sans", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
                    cr.set_font_size(size);
                    let tw = cr.text_extents(&text).map(|e| e.x_advance()).unwrap_or(0.0);
                    let x = super::news::ticker_x(w, tw, i.stage.borrow().started.elapsed().as_secs_f64(), size * 4.0);
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
                    cr.move_to(x, h - size * 0.5);
                    let _ = cr.show_text(&text);
                }
            }
        });
        // Ambient mode: the scene for the weather and the hour, a large clock and a weather line.
        {
            let weak = Rc::downgrade(&inner);
            inner.ambient.set_draw_func(move |_, cr, w, h| {
                let Some(i) = weak.upgrade() else { return };
                let (sky, temp_f) = {
                    let st = i.stage.borrow();
                    (st.sky, st.temp_f)
                };
                let now = chrono::Local::now();
                let (hour, minute) = (chrono::Timelike::hour(&now), chrono::Timelike::minute(&now));
                let night = super::ambient::is_night(hour);
                let calm = !gtk::Settings::default().map(|s| s.is_gtk_enable_animations()).unwrap_or(true);
                let mut f = stage::Frame { bands: vec![], t: i.ambient_started.elapsed().as_secs_f64() * 0.15, beat: 0.0, mood: stage::Mood::Calm, tempo: stage::Tempo::Slow, sky, night, temp_f, art: None, high_contrast: i.look.get().contrast(), trail: vec![], planes: vec![], map: Default::default(), labels: Default::default(), pins: Default::default(), aspect: 2.0 };
                f.calm();
                if !calm {
                    f.t = 3.0 + i.ambient_started.elapsed().as_secs_f64() * 0.15;
                }
                let prims = stage::render(super::ambient::scene_for(sky, night), &f);
                draw_prims(cr, w as f64, h as f64, &prims, None);
                // A soft dark veil so the text reads on any scene.
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.35);
                cr.rectangle(0.0, 0.0, w as f64, h as f64);
                let _ = cr.fill();
                cr.select_font_face("Sans", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
                let clock = super::ambient::clock_text(hour, minute);
                cr.set_font_size(h as f64 * 0.17);
                let ext = cr.text_extents(&clock).map(|e| e.x_advance()).unwrap_or(0.0);
                cr.move_to((w as f64 - ext) / 2.0, h as f64 * 0.52);
                let _ = cr.show_text(&clock);
                let line = super::ambient::weather_line(sky, temp_f);
                cr.set_font_size(h as f64 * 0.05);
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.8);
                let ext = cr.text_extents(&line).map(|e| e.x_advance()).unwrap_or(0.0);
                cr.move_to((w as f64 - ext) / 2.0, h as f64 * 0.62);
                let _ = cr.show_text(&line);
            });
        }
        // Happening Now: headlines and alerts now, then every ten minutes, on their own thread (shared code with Video / WNY Now).
        {
            let tx = inner.tx.clone();
            std::thread::spawn(move || {
                let mut backoff = nv::cameras::chyron_feed::Backoff::default();
                loop {
                    let now = chrono::Utc::now().timestamp();
                    let mut all = nv::cameras::chyron_feed::fetch_round(now).items(now);
                    all.extend(nv::cameras::chyron_feed::fetch_news(&mut backoff, now as u64).items);
                    all.extend(super::local::fetch_fresh());
                    let mut items = nv::cameras::chyron::order(all, now);
                    // Earthquakes and music news are slow: a week's window, after the fresh items.
                    items.extend(super::local::slow_items(super::local::fetch_slow(), now, 6));
                    // Aircraft overhead (the nearest few with a 3D model), from the same live feed WNY Now uses.
                    let flights = nv::cameras::aircraft::fetch().map(|l| super::overhead::flight_items(&l, now, 3)).unwrap_or_default();
                    let (flight_items, focuses): (Vec<_>, Vec<_>) = flights.into_iter().unzip();
                    items.extend(flight_items);
                    if !items.is_empty() && tx.send(Msg::News(items, focuses)).is_err() {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_secs(600));
                }
            });
        }
        // The weather for the Visual Stage: now, then every ten minutes, on its own thread.
        {
            let tx = inner.tx.clone();
            std::thread::spawn(move || loop {
                if let Some((sky, t)) = super::weather::fetch() {
                    if tx.send(Msg::Weather(sky, t)).is_err() {
                        return;
                    }
                }
                std::thread::sleep(std::time::Duration::from_secs(600));
            });
        }
        // The radar for the Visual Stage's Radar scene (shared with the desktop Stage tab).
        start_radar_refresh();
        // Aircraft near Buffalo for the Visual Stage's aircraft scene (the same feed WNY Now uses): fetched every 30 s, and only while
        // the visualiser is running, so it costs nothing otherwise.
        {
            let (list, on, trails) = {
                let st = inner.stage.borrow();
                (st.aircraft.clone(), st.aircraft_on.clone(), st.trails.clone())
            };
            std::thread::spawn(move || loop {
                if on.load(std::sync::atomic::Ordering::Relaxed) {
                    if let Some(l) = nv::cameras::aircraft::fetch() {
                        let now: Vec<(String, f32, f32)> = l.iter().filter(|a| !a.on_ground).map(|a| {
                            let (e, s) = nv::cameras::geo::project(a.pos);
                            (a.hex.clone(), e as f32, s as f32)
                        }).collect();
                        trails.lock().update(&now);
                        *list.lock() = l;
                    }
                }
                std::thread::sleep(std::time::Duration::from_secs(30));
            });
        }
        // Learn the default output once at start, so the EQ you chose for it comes back (W1030).
        {
            let tx = inner.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::OutputName(super::outputs::list().into_iter().find(|s| s.is_default).map(|s| s.name)));
            });
        }
        // The maximum volume is remembered across runs (W1026).
        // Shared Settings "Volume limit" first; Music history as a fallback for older installs.
        let cap = leanback::keymap_file::config_dir()
            .map(|c| leanback::prefs::Prefs::load_from(&leanback::prefs::path(&c)))
            .and_then(|p| p.volume_cap)
            .or_else(|| inner.state.history.get_setting("lb_volume_cap").and_then(|v| super::vol_cap::from_setting(&v)));
        if let Some(cap) = cap {
            inner.core.borrow_mut().set_volume_cap(Some(cap));
        }
        // Bit-perfect mode is remembered across runs (W1021): switch the EQ to bypass again, remembering it was on.
        if inner.state.history.get_setting("lb_bit_perfect").as_deref() == Some("1") {
            let (bypass, saved) = super::signal_path::enable(inner.state.player.eq_bypass());
            inner.state.player.set_eq_bypass(bypass);
            inner.saved_dsp.set(Some(saved));
            inner.bit_perfect.set(true);
            inner.state.player.set_buffer_secs(10);
        }
        // Scenes dropped into ~/.config/neighbourhood-music/scenes (W1044): loaded now; a file that does not parse is reported.
        {
            let dir = dirs::config_dir().map(|d| d.join("neighbourhood-music").join("scenes"));
            if let Some(dir) = dir {
                let (ok, bad) = stage::plugin::load_dir(&dir);
                for (file, why) in &bad {
                    tracing::warn!("scene {file}: {why}");
                }
                if let Some((file, why)) = bad.first() {
                    inner.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("Scene {file}: {why}")), now_ms());
                }
                inner.stage.borrow_mut().plugins = ok;
                // GLSL scenes (*.frag): Shadertoy-style, drawn by the GPU.
                let (shaders, bad) = aircraft3d::shader::load_dir(&dir);
                for (file, why) in &bad {
                    tracing::warn!("scene {file}: {why}");
                }
                if let Some((file, why)) = bad.first() {
                    inner.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("Scene {file}: {why}")), now_ms());
                }
                inner.stage.borrow_mut().shaders = shaders;
            }
        }
        // Prefer the shared Settings prefs (same file mde-tv writes); fall back to Music's own history key.
        let mins = leanback::keymap_file::config_dir()
            .map(|c| leanback::prefs::Prefs::load_from(&leanback::prefs::path(&c)))
            .map(|p| match p.screensaver_secs {
                None => u64::MAX,
                Some(s) => (s as u64 / 60).max(1),
            })
            .or_else(|| inner.state.history.get_setting("lb_saver_min").and_then(|v| v.parse().ok()))
            .unwrap_or(0);
        ::leanback::idle::set_screensaver_minutes(mins);
        inner.cover_mode.set(inner.state.history.get_setting("lb_cover_mode").and_then(|v| v.parse().ok()).filter(|m| *m < 3).unwrap_or(0));
        inner.apply_cover_mode();
        inner.stage_lyrics.set(inner.state.history.get_setting("lb_stage_lyrics").as_deref() == Some("on"));
        inner.ticker.set(inner.state.history.get_setting("lb_ticker").as_deref() == Some("on"));
        inner.state.player.set_fade_secs(inner.state.history.get_setting("lb_fade").and_then(|v| v.parse().ok()).filter(|n| [3, 6, 10].contains(n)).unwrap_or(0));
        // Gapless playback is on unless you switched it off (W1024).
        inner.state.player.set_gapless(inner.state.history.get_setting("lb_gapless").as_deref() != Some("off"));
        // The remembered look (large text / high contrast).
        inner.look.set(super::access::Look::from_key(&inner.state.history.get_setting("lb_look").unwrap_or_default()));
        // The flash limit is on unless you switched it off (W1070).
        inner.flash_cap.set(inner.state.history.get_setting("lb_flash_cap").as_deref() != Some("off"));
        // ReplayGain is remembered across runs (W1025).
        inner.replaygain.set(match inner.state.history.get_setting("lb_replaygain").as_deref() {
            Some("Track") => crate::player::ReplayGain::Track,
            Some("Album") => crate::player::ReplayGain::Album,
            _ => crate::player::ReplayGain::Off,
        });
        // Crossfeed is remembered across runs (W1031).
        {
            use mde_media_core::eq::crossfeed::Profile;
            let saved = match inner.state.history.get_setting("lb_crossfeed").as_deref() {
                Some("light") => Profile::Light,
                Some("medium") => Profile::Medium,
                Some("strong") => Profile::Strong,
                _ => Profile::Off,
            };
            inner.crossfeed.set(saved);
            inner.apply_crossfeed();
        }
        // Search type-ahead: the loaded names and your recent searches (W1013).
        if let Some(v) = inner.state.history.get_setting("lb_recent_searches").and_then(|j| serde_json::from_str::<Vec<String>>(&j).ok()) {
            *inner.recent_searches.borrow_mut() = v;
        }
        {
            let (pool, recent) = (inner.suggest_pool.clone(), inner.recent_searches.clone());
            inner.core.borrow_mut().set_suggestions(move |q| super::suggest::suggest(q, &pool.borrow(), &recent.borrow()));
        }
        Self { inner }
    }

    fn build_now(m: &Metrics) -> NowWidgets {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, m.gap * 2);
        let art = gtk::Picture::new();
        art.set_content_fit(gtk::ContentFit::Cover);
        art.set_can_shrink(true);
        let side = (m.tile_w as f64 * 2.4) as i32;
        art.set_size_request(side, side);
        art.set_valign(gtk::Align::Start);
        art.add_css_class("lb-tile");
        let right = gtk::Box::new(gtk::Orientation::Vertical, 10);
        right.set_hexpand(true);
        let title = label("", "lb-title");
        title.set_wrap(true);
        title.set_lines(2);
        let artist = label("", "lb-heading");
        let state = label("", "lb-small");
        state.add_css_class("mu-status");
        let path = gtk::Box::new(gtk::Orientation::Vertical, 2);
        path.set_visible(false);
        let lyrics = gtk::Box::new(gtk::Orientation::Vertical, 6);
        lyrics.set_vexpand(true);
        lyrics.set_valign(gtk::Align::Center);
        let queue = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let next = label("", "lb-small");
        let progress = gtk::ProgressBar::new();
        progress.add_css_class("lb-progress");
        let time = label("", "lb-small");
        time.set_hexpand(true);
        let time_total = label("", "lb-small");
        time_total.set_xalign(1.0);
        let time_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        time_row.append(&time);
        time_row.append(&time_total);
        let viz = gtk::DrawingArea::new();
        viz.set_content_height((m.row_h as f64 * 3.2) as i32);
        viz.set_hexpand(true);
        for w in [title.upcast_ref::<gtk::Widget>(), artist.upcast_ref(), art.upcast_ref()] {
            let _ = w;
        }
        right.append(&title);
        right.append(&artist);
        let formats = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        formats.set_halign(gtk::Align::Start);
        right.append(&state);
        right.append(&formats);
        right.append(&path);
        right.append(&lyrics);
        // The stage picture with the aircraft hologram panel floating over it (hidden unless that scene is showing).
        let aircraft = aircraft3d::panel::ModelPanel::new_compact();
        aircraft.widget.set_halign(gtk::Align::Center);
        aircraft.widget.set_valign(gtk::Align::Center);
        aircraft.widget.set_margin_end(0);
        aircraft.widget.set_margin_bottom(0);
        let stage_box = gtk::Overlay::new();
        stage_box.set_child(Some(&viz));
        stage_box.add_overlay(&aircraft.widget);
        let shader = aircraft3d::shader_panel::ShaderPanel::new();
        stage_box.add_overlay(&shader.widget);
        right.append(&stage_box);
        right.append(&progress);
        right.append(&time_row);
        let transport = gtk::Box::new(gtk::Orientation::Horizontal, m.gap * 2);
        transport.set_halign(gtk::Align::Center);
        right.append(&transport);
        right.append(&next);
        right.append(&queue);
        root.append(&art);
        root.append(&right);
        let fading = vec![next.clone().upcast(), queue.clone().upcast(), progress.clone().upcast(), time_row.clone().upcast(), state.clone().upcast()];
        NowWidgets { root, art, title, artist, state, formats, path, lyrics, queue, next, progress, time, time_total, time_row, transport, stage_box, viz, aircraft, shader, fading }
    }

    pub fn widget(&self) -> &gtk::Overlay {
        &self.inner.root
    }

    pub fn is_active(&self) -> bool {
        self.inner.active.get()
    }

    /// Switch on: theme, data, timers. The caller shows the widget.
    pub fn enter(&self, on_leave: Rc<dyn Fn()>) {
        let i = &self.inner;
        if i.active.replace(true) {
            return;
        }
        if let Some(d) = gtk::gdk::Display::default() {
            let m = metrics_for_display(&d);
            i.metrics.set(m);
            thread_local! { static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) }; }
            PROVIDER.with(|p| {
                if let Some(old) = p.borrow_mut().take() {
                    gtk::style_context_remove_provider_for_display(&d, &old);
                }
                *p.borrow_mut() = Some(install_theme(&d, &m));
            });
        }
        if let Some(d) = gtk::gdk::Display::default() {
            let amber = gtk::CssProvider::new();
            amber.load_from_string(&format!(
                "spinner.lb-amber-spinner {{ color: {a}; }} .lb-now-card {{ background: #1a1e24; border-radius: 12px; }} spinner.lb-amber-spinner.lb-still {{ opacity: 0.4; }}",
                a = ::leanback::material::AMBER
            ));
            gtk::style_context_add_provider_for_display(&d, &amber, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 20);
            let polish = gtk::CssProvider::new();
            let m = i.metrics.get();
            polish.load_from_string(&super::polish::css(m.font_px, m.small_px));
            gtk::style_context_add_provider_for_display(&d, &polish, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 21);
        }
        i.apply_look();
        i.now.aircraft.set_high_contrast(i.look.get().contrast());
        i.card_panel.set_high_contrast(i.look.get().contrast());
        i.refresh_data();
        i.render();
        // One 250 ms tick while Lean Back is on (idle fade, long press, workers, position).
        let weak = Rc::downgrade(i);
        let leave = on_leave;
        let id = gtk::glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
            let Some(i) = weak.upgrade() else { return gtk::glib::ControlFlow::Break };
            if !i.active.get() {
                return gtk::glib::ControlFlow::Break;
            }
            i.tick(&leave);
            gtk::glib::ControlFlow::Continue
        });
        *i.tick_timer.borrow_mut() = Some(id);
    }

    pub fn leave(&self) {
        let i = &self.inner;
        i.active.set(false);
        if let Some(id) = i.tick_timer.borrow_mut().take() {
            id.remove();
        }
        i.set_visualiser(false);
    }

    /// Feed a GTK key press while Lean Back is on. True when consumed.
    pub fn key_pressed(&self, key: gdk::Key, ctrl: bool, leave: &Rc<dyn Fn()>) -> bool {
        let Some(a) = key_to_action(key, ctrl) else { return false };
        let i = &self.inner;
        if a == Action::ToggleLeanBack {
            leave();
            return true;
        }
        if !i.dedupe.borrow_mut().accept(a, Source::Gtk, now_ms()) {
            return true;
        }
        if let Some(a) = i.long.borrow_mut().down(a, now_ms()) {
            i.press(a, leave);
        }
        true
    }

    /// A raw remotes/gamepad event through the shared [`InputHub`] (W1125 / Q13).
    /// When Lean Back is off, only Home / Guide toggles the mode.
    pub fn remote_raw(&self, r: Raw, leave: &Rc<dyn Fn()>) {
        let i = &self.inner;
        let now = now_ms();
        let acts = i.hub.borrow_mut().raw(r, now);
        if !i.active.get() {
            if acts.iter().any(|a| matches!(a, Action::Home | Action::ToggleLeanBack)) {
                leave();
            }
            return;
        }
        for a in acts {
            if matches!(a, Action::Home | Action::ToggleLeanBack) {
                leave();
                continue;
            }
            i.press(a, leave);
        }
    }

    /// Long-press timer for the shared hub (call from the input poll).
    pub fn remote_tick(&self, leave: &Rc<dyn Fn()>) {
        let i = &self.inner;
        for a in i.hub.borrow_mut().tick(now_ms()) {
            if matches!(a, Action::Home | Action::ToggleLeanBack) {
                leave();
                continue;
            }
            i.press(a, leave);
        }
    }

    pub fn key_released(&self, key: gdk::Key, leave: &Rc<dyn Fn()>) -> bool {
        let Some(a) = key_to_action(key, false) else { return false };
        let up = self.inner.long.borrow_mut().up(a);
        if let Some(a) = up {
            self.inner.press(a, leave);
        }
        true
    }

    /// Test hook: press an action through the same path as a key.
    #[cfg(test)]
    fn press(&self, a: Action) {
        self.inner.press(a, &(Rc::new(|| {}) as Rc<dyn Fn()>));
    }
}

impl Inner {
    fn press(self: &Rc<Self>, a: Action, leave: &Rc<dyn Fn()>) {
        let effects = self.core.borrow_mut().key(a, now_ms());
        for e in effects {
            self.apply(e, leave);
        }
        self.render();
    }

    fn backend(&self) -> Option<Arc<dyn crate::backend::MediaBackend>> {
        self.state.backend.read().clone().or_else(|| self.state.ytm.read().clone())
    }

    fn refresh_data(&self) {
        let Some(be) = self.backend() else {
            // Say so once, and keep waiting: the reconnect started at launch may simply not be done yet.
            if self.waiting_for_server.start() {
                let _ = self.tx.send(Msg::Toast("Connecting to your music server… (or pick one in Settings)".into()));
            }
            return;
        };
        self.waiting_for_server.done();
        // Your own lists are local reads: cheap, so they are built here and handed to the tile data with the rest.
        let server_id = self.state.server.read().as_ref().map(|s| s.id.clone()).unwrap_or_default();
        let mut liked = super::personal::liked(&self.state.taste);
        let mut recent = super::personal::recent(&self.state.history, &server_id);
        // The local records keep no cover, so build one from the server for each track (a URL only; the picture loads when shown).
        for t in liked.iter_mut().chain(recent.iter_mut()) {
            if t.cover_url.is_none() {
                t.cover_url = be.cover_for(&t.id);
            }
        }
        let (liked_tiles, recent_tiles): (Vec<Tile>, Vec<Tile>) = (liked.iter().map(super::personal::tile).collect(), recent.iter().map(super::personal::tile).collect());
        self.personal_tracks.borrow_mut().insert("liked", liked);
        self.personal_tracks.borrow_mut().insert("recent", recent);
        let top_artists = self.state.taste.top_artists(12).unwrap_or_default();
        let yt = self.state.ytm.read().clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let artists = be.artists().unwrap_or_default().into_iter().map(|a| Tile { id: a.id, title: a.name, subtitle: a.album_count.map(|n| format!("{n} albums")).unwrap_or_default(), art_url: a.cover_url, badge: None }).collect();
            let library: Vec<crate::model::Album> = be.albums().unwrap_or_default();
            let albums = library.iter().cloned().map(|a| Tile { id: a.id, title: a.name, subtitle: a.artist, art_url: a.cover_url, badge: Some(a.source.badge().into()) }).collect();
            // For You: albums by the artists you play and like most (the local taste profile) first, then the server's own picks
            // (daily mix, recent, frequent), each album once, capped at 24.
            let server_picks: Vec<crate::model::Album> = be.made_for_you().unwrap_or_default().into_iter().flat_map(|s| s.albums).collect();
            // The Home page's New shelf: the server's "Recently added" albums.
            let new_albums: Vec<Tile> = be
                .home_shelves()
                .unwrap_or_default()
                .into_iter()
                .filter(|sh| sh.title == "Recently added" || matches!(sh.id.as_str(), "newest" | "latest"))
                .flat_map(|sh| sh.albums)
                .take(12)
                .map(|a| Tile { id: a.id, title: a.name, subtitle: a.artist, art_url: a.cover_url, badge: Some(a.source.badge().into()) })
                .collect();
            let for_you: Vec<Tile> = super::foryou::pick(&library, &top_artists, server_picks).into_iter().map(|a| Tile { id: a.id, title: a.name, subtitle: a.artist, art_url: a.cover_url, badge: Some(a.source.badge().into()) }).collect();
            let playlists = be.playlists().unwrap_or_default().into_iter().map(|p| Tile { id: p.id, title: p.name, subtitle: p.song_count.map(|n| format!("{n} songs")).unwrap_or_default(), art_url: p.cover_url, badge: None }).collect();
            let genres = be.genres().unwrap_or_default().into_iter().map(|g| Tile { id: g.id, title: g.name, subtitle: genre_subtitle(g.album_count, g.song_count), art_url: g.cover_url, badge: None }).collect();
            // Radio: your server's own stations plus favourites and the web's most-voted (network calls; failures leave what is there).
            let server_stations: Vec<crate::radio::Station> = be.radio_stations().unwrap_or_default().iter().filter_map(crate::radio::Station::from_server).collect();
            let stations = super::radio::stations(server_stations);
            let radio_tiles = stations.iter().map(super::radio::tile).collect();
            let _ = tx.send(Msg::SectionTracks("radio", super::radio::tracks(&stations)));
            // Podcasts: your saved shows, your server's, and Apple's trending.
            let server_shows: Vec<crate::podcasts::Show> = be.podcasts().unwrap_or_default().iter().map(crate::podcasts::Show::from_server).collect();
            let shows = super::podcasts::shows(server_shows);
            let podcast_tiles = shows.iter().map(super::podcasts::tile).collect();
            let _ = tx.send(Msg::Shows(shows));
            // YouTube Music: the charts and home albums are the channels.
            let mut yt_albums: Vec<crate::model::Album> = Vec::new();
            if let Some(yt) = yt.as_ref() {
                for shelves in [yt.radio_shelves(), yt.home_shelves()].into_iter().flatten() {
                    yt_albums.extend(shelves.into_iter().flat_map(|s| s.albums));
                }
            }
            let yt_albums = super::channels::dedupe(yt_albums);
            let yt_tiles = yt_albums.iter().map(super::channels::tile).collect();
            let _ = tx.send(Msg::YtAlbums(yt_albums));
            // Songs: the first few hundred, A-Z, as a track list (a server that cannot list them leaves the tab empty).
            let song_tracks = be.songs(500).unwrap_or_else(|e| {
                tracing::warn!("songs tab: {e:#}");
                Vec::new()
            });
            tracing::info!("songs tab: {} songs", song_tracks.len());
            let song_tiles: Vec<Tile> = song_tracks.iter().map(tile_of_track).collect();
            let _ = tx.send(Msg::SectionTracks("songs", song_tracks));
            let _ = tx.send(Msg::Home(HomeData { songs: song_tiles, new_albums, artists, albums, for_you, playlists, genres, liked: liked_tiles, recent: recent_tiles, radio: radio_tiles, podcasts: podcast_tiles, youtube: yt_tiles, news: Vec::new() }));
        });
    }

    fn open_route(&self, key: &str) {
        // A headline or an alert on Happening Now: the reading card (headline, where it is from, the summary).
        if let Some(i) = key.strip_prefix("news:").map(|k| k.strip_prefix("news:").unwrap_or(k)).and_then(|n| n.parse::<usize>().ok()) {
            if let Some(it) = self.news_items.borrow().get(i) {
                self.core.borrow_mut().push_text(super::news::card(it, chrono::Utc::now().timestamp()));
                // A flight item's card also shows that aircraft's hologram.
                let focus = it.url.as_deref().and_then(|u| u.strip_prefix("aircraft:")).and_then(|hex| self.flights.borrow().iter().find(|f| f.id == hex).cloned());
                *self.card_focus.borrow_mut() = focus;
            }
            return;
        }
        // A YouTube Music channel (an album from the charts or home): its tracks, from the YouTube Music source.
        if let Some(id) = key.strip_prefix("yt:") {
            let Some(yt) = self.state.ytm.read().clone() else { return };
            let (id, key, tx) = (id.to_string(), key.to_string(), self.tx.clone());
            let name = self.yt_albums.borrow().iter().find(|a| a.id == id).map(|a| a.name.clone()).unwrap_or_else(|| "YouTube Music".into());
            self.opening.set(Some(std::time::Instant::now()));
            std::thread::spawn(move || {
                let msg = yt.album_tracks(&id).map(|t| Msg::List { key, title: name, kind: ListKind::Tracks, tiles: t.iter().map(tile_of_track).collect(), tracks: t });
                let _ = tx.send(msg.unwrap_or_else(|e| Msg::Toast(format!("Could not open: {e:#}"))));
            });
            return;
        }
        // A tile of Liked Songs / Recently played / Radio: play that list from the chosen track (no server round trip).
        if let Some((section, id)) = key.split_once(':').filter(|(s, _)| matches!(*s, "liked" | "recent" | "radio" | "songs")) {
            let list = self.personal_tracks.borrow().get(section).cloned().unwrap_or_default();
            if let Some(i) = list.iter().position(|t| t.id == id) {
                self.channel.set(None);
                self.play_queue(list, i);
            }
            return;
        }
        let Some(be) = self.backend() else {
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("No server is connected".into()), now_ms());
            return;
        };
        let (kind, id) = key.split_once(':').unwrap_or((key, ""));
        let (kind, id, key) = (kind.to_string(), id.to_string(), key.to_string());
        let show = if kind == "podcast" { self.shows.borrow().iter().find(|s| s.id == id).cloned() } else { None };
        let tx = self.tx.clone();
        self.opening.set(Some(std::time::Instant::now()));
        std::thread::spawn(move || {
            let msg = match kind.as_str() {
                "podcast" => match &show {
                    Some(show) => crate::ui::podcast_page::load_episodes(Some(&be), show).map(|eps| {
                        let tracks: Vec<Track> = eps.iter().map(|e| e.to_track(show)).collect();
                        Msg::List { key: key.clone(), title: show.title.clone(), kind: ListKind::Tracks, tiles: tracks.iter().map(tile_of_track).collect(), tracks }
                    }),
                    None => Err(anyhow::anyhow!("that show is no longer in the list")),
                },
                "artist" => be.artist_albums(&id).map(|albums| Msg::List {
                    key: key.clone(),
                    title: "Albums".into(),
                    kind: ListKind::Albums,
                    tiles: albums.into_iter().map(|a| Tile { id: a.id, title: a.name, subtitle: a.year.map(|y| y.to_string()).unwrap_or_default(), art_url: a.cover_url, badge: Some(a.source.badge().into()) }).collect(),
                    tracks: vec![],
                }),
                "genre" => be.genre_albums(&id).map(|albums| Msg::List {
                    key: key.clone(),
                    title: "Genre".into(),
                    kind: ListKind::Albums,
                    tiles: albums.into_iter().map(|a| Tile { id: a.id, title: a.name, subtitle: a.artist, art_url: a.cover_url, badge: Some(a.source.badge().into()) }).collect(),
                    tracks: vec![],
                }),
                "album" => be.album_tracks(&id).map(|t| Msg::List { key: key.clone(), title: "Album".into(), kind: ListKind::Tracks, tiles: t.iter().map(tile_of_track).collect(), tracks: t }),
                "playlist" => be.playlist_tracks(&id).map(|t| Msg::List { key: key.clone(), title: "Playlist".into(), kind: ListKind::Tracks, tiles: t.iter().map(tile_of_track).collect(), tracks: t }),
                _ => Err(anyhow::anyhow!("nothing to open")),
            };
            let _ = tx.send(msg.unwrap_or_else(|e| Msg::Toast(format!("Could not open: {e}"))));
        });
    }

    fn top_list_tracks(&self) -> Vec<Track> {
        match self.core.borrow().top() {
            Entry::List(l) => self.list_tracks.borrow().get(l.borrow().key()).cloned().unwrap_or_default(),
            _ => vec![],
        }
    }

    /// The Material icon transport row: amber for what is on (shuffle, repeat, liked, the play button), grey for what is off.
    fn build_transport(&self, playing: bool) {
        use ::leanback::material::AMBER;
        let p = &self.state.player;
        let sig = (playing as u8) | (p.shuffle() as u8) << 1 | ((p.repeat() != RepeatMode::Off) as u8) << 2 | (self.liked.get() as u8) << 3;
        if self.transport_sig.replace(sig as i32) == sig as i32 && self.now.transport.first_child().is_some() {
            return;
        }
        let t = &self.now.transport;
        Self::clear(t);
        let px = (self.metrics.get().row_h as f64 * 0.62) as i32;
        let grey = "#8a8f98";
        let pick = |on: bool| if on { AMBER } else { grey };
        for (name, colour, size) in [
            ("shuffle", pick(p.shuffle()), px),
            ("previous", "#f3f5f7", px),
            (if playing { "pause" } else { "play" }, AMBER, (px as f64 * 1.5) as i32),
            ("next", "#f3f5f7", px),
            ("repeat", pick(p.repeat() != RepeatMode::Off), px),
            ("heart", pick(self.liked.get()), px),
        ] {
            let img = ::leanback::view::material_icon(name, colour, size);
            img.set_valign(gtk::Align::Center);
            if name == "play" || name == "pause" {
                let halo = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                halo.add_css_class("mu-play");
                halo.append(&img);
                halo.set_valign(gtk::Align::Center);
                t.append(&halo);
            } else {
                t.append(&img);
            }
        }
    }

    fn apply_cover_mode(&self) {
        let m = self.cover_mode.get();
        self.now.art.set_visible(m != 2);
        self.now.stage_box.set_visible(m != 1);
        self.now.viz.set_vexpand(m == 2);
        self.now.stage_box.set_vexpand(m == 2);
    }

    fn play_queue(&self, tracks: Vec<Track>, start: usize) {
        if let Some(t) = tracks.get(start).cloned() {
            self.liked.set(t.liked);
            self.state.player.set_queue(tracks, start);
            play_track(&self.state, t);
            self.core.borrow_mut().show_now_playing();
        }
    }

    fn apply(self: &Rc<Self>, e: Effect, leave: &Rc<dyn Fn()>) {
        let p = &self.state.player;
        match e {
            Effect::LeaveLeanBack => leave(),
            Effect::TogglePause => {
                let _ = p.toggle();
            }
            Effect::Seek { seconds } => {
                let target = (p.position_secs() as i64 + seconds).max(0) as u64;
                let _ = p.seek_secs(target);
            }
            Effect::Step(n) => {
                if p.current().is_some() {
                    crate::player::request_skip(if n > 0 { crate::player::SkipRequest::Next } else { crate::player::SkipRequest::Previous });
                }
            }
            Effect::Push(Route::Other(key)) => self.open_route(&key),
            Effect::Custom(c) => self.custom(&c),
            _ => {}
        }
    }

    /// The channel (a YouTube Music album) the open list belongs to, if it is one.
    fn top_list_channel(&self) -> Option<usize> {
        let Entry::List(l) = self.core.borrow().top().clone() else { return None };
        let key = l.borrow().key().to_string();
        let id = key.strip_prefix("yt:")?;
        self.yt_albums.borrow().iter().position(|a| a.id == id)
    }

    fn custom(self: &Rc<Self>, c: &str) {
        let p = &self.state.player;
        // Playing from a list: remember whether it is a YouTube Music channel (Channel Up/Down then change channel).
        if c.starts_with("play-track:") || c == "play-all" || c == "shuffle-all" {
            self.channel.set(self.top_list_channel());
        }
        if let Some(n) = c.strip_prefix("play-track:").and_then(|n| n.parse::<usize>().ok()) {
            self.play_queue(self.top_list_tracks(), n);
        } else if let Some(n) = c.strip_prefix("play-index:").and_then(|n| n.parse::<usize>().ok()) {
            self.play_queue(p.queue(), n);
        } else if let Some(t) = super::launcher::Target::from_effect_key(c) {
            let msg = match super::launcher::launch(t) {
                Ok(()) => format!("Opening {}", t.label()),
                Err(e) => e,
            };
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(msg), now_ms());
        } else if let Some(id) = c.strip_prefix("artist-top:").or_else(|| c.strip_prefix("artist-mix:")) {
            let Some(be) = self.backend() else { return };
            let (id, top, tx) = (id.to_string(), c.starts_with("artist-top:"), self.tx.clone());
            std::thread::spawn(move || {
                let (key, title, res) = if top { (format!("artist-top:{id}"), "Top tracks", be.top_tracks(Some(&id))) } else { (format!("artist-mix:{id}"), "Radio from this artist", be.instant_mix(&id)) };
                let msg = res.map(|t| Msg::List { key, title: title.into(), kind: ListKind::Tracks, tiles: t.iter().map(tile_of_track).collect(), tracks: t });
                let _ = tx.send(msg.unwrap_or_else(|e| Msg::Toast(format!("Could not load {}: {e:#}", title.to_lowercase()))));
            });
        } else if c == "settings:outputs" {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let sinks = super::outputs::list();
                let _ = tx.send(if sinks.is_empty() { Msg::Toast("No audio outputs found (is PipeWire running?)".into()) } else { Msg::Outputs(sinks) });
            });
        } else if let Some(i) = c.strip_prefix("output:use:").and_then(|n| n.parse::<usize>().ok()) {
            let Some(sink) = self.output_choices.borrow().get(i).cloned() else { return };
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                match super::outputs::set_default(&sink.id) {
                    Ok(()) => {
                        let _ = tx.send(Msg::Toast(format!("Output: {}", sink.name)));
                        let _ = tx.send(Msg::OutputName(Some(sink.name.clone())));
                    }
                    Err(e) => {
                        let _ = tx.send(Msg::Toast(format!("Could not switch to {}: {e}", sink.name)));
                    }
                }
            });
        } else if let Some(n) = c.strip_prefix("channel:").and_then(|n| n.parse::<i32>().ok()) {
            // Channel Up/Down: the next/previous YouTube Music channel when the queue came from one, else a plain skip
            // (which, in a queue of radio stations, tunes the next/previous station).
            let len = self.yt_albums.borrow().len();
            match self.channel.get().and_then(|cur| super::channels::step(cur, n, len)) {
                Some(next) => {
                    let (album, yt) = (self.yt_albums.borrow().get(next).cloned(), self.state.ytm.read().clone());
                    if let (Some(album), Some(yt)) = (album, yt) {
                        let tx = self.tx.clone();
                        std::thread::spawn(move || {
                            let msg = yt.album_tracks(&album.id).map(|t| Msg::PlayChannel(next, album.name.clone(), t));
                            let _ = tx.send(msg.unwrap_or_else(|e| Msg::Toast(format!("Could not tune that channel: {e:#}"))));
                        });
                    }
                }
                None => {
                    if p.current().is_some() {
                        crate::player::request_skip(if n > 0 { crate::player::SkipRequest::Next } else { crate::player::SkipRequest::Previous });
                    }
                }
            }
        } else if c == "open-eq" {
            self.core.borrow_mut().push_eq(super::eq_panel::EqPanel::new(
                p.eq_bands(),
                p.eq_bypass(),
            ));
        } else if let Some(rest) = c.strip_prefix("eq:") {
            self.apply_eq(rest);
        } else if c == "cycle-volume-cap" {
            let next = super::vol_cap::next(self.core.borrow().volume_cap());
            self.core.borrow_mut().set_volume_cap(next);
            let _ = self.state.history.set_setting("lb_volume_cap", &super::vol_cap::to_setting(next));
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(super::vol_cap::label(next)), now_ms());
        } else if c == "offline:keep" || c == "offline:remove" {
            let tracks = self.top_list_tracks();
            let album = tracks.first().map(|t| t.album.clone()).unwrap_or_default();
            let tx = self.tx.clone();
            if c == "offline:remove" {
                let n = crate::offline::remove_in(&crate::offline::dir(), &tracks);
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("{album}: {n} offline file(s) removed")), now_ms());
            } else if let Some(be) = self.state.backend.read().clone() {
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("Keeping {album} offline: downloading…")), now_ms());
                std::thread::spawn(move || {
                    let url_for = |t: &Track| be.stream_url(t, crate::model::TranscodeMode::Direct).ok().filter(|u| u.contains("://"));
                    let report = crate::offline::download(&crate::offline::dir(), &tracks, &url_for, &|_, _| {});
                    let _ = tx.send(Msg::Toast(report.message(&album)));
                });
            } else {
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("No server is connected".into()), now_ms());
            }
        } else if let Some(dir) = c.strip_prefix("home-letter:") {
            let letter = self.core.borrow().home().borrow_mut().jump_letter(dir == "1");
            if let Some(l) = letter {
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(l.to_string()), now_ms());
            }
        } else if c == "cycle-rate" {
            let current = super::rates::read().map(|s| s.forced).unwrap_or(0);
            let want = super::rates::next(current);
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Rate(want, super::rates::set(want)));
            });
        } else if c == "cycle-crossfeed" {
            let next = self.crossfeed.get().next();
            self.crossfeed.set(next);
            self.apply_crossfeed();
            let key = next.label().to_lowercase();
            let _ = self.state.history.set_setting("lb_crossfeed", &key);
            let text = if self.bit_perfect.get() && next != mde_media_core::eq::crossfeed::Profile::Off {
                format!("Crossfeed: {key} (takes effect when bit-perfect mode is off)")
            } else if next == mde_media_core::eq::crossfeed::Profile::Off {
                "Crossfeed: off".to_string()
            } else {
                format!("Crossfeed: {key} (for headphones)")
            };
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(text), now_ms());
        } else if c == "cycle-replaygain" {
            let next = self.replaygain.get().next();
            self.replaygain.set(next);
            self.apply_crossfeed();
            let _ = self.state.history.set_setting("lb_replaygain", next.label());
            let text = match next {
                crate::player::ReplayGain::Off => "ReplayGain: off (tracks play at their own level)".to_string(),
                m => format!("ReplayGain: {} (from the file's tags, from the next track)", m.label().to_lowercase()),
            };
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(text), now_ms());
        } else if c == "cover-mode" {
            let m = (self.cover_mode.get() + 1) % 3;
            self.cover_mode.set(m);
            let _ = self.state.history.set_setting("lb_cover_mode", &m.to_string());
            self.apply_cover_mode();
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(["Cover and stage", "Cover only", "Stage only"][m as usize].into()), now_ms());
        } else if c == "toggle-stage-lyrics" {
            let on = !self.stage_lyrics.get();
            self.stage_lyrics.set(on);
            let _ = self.state.history.set_setting("lb_stage_lyrics", if on { "on" } else { "off" });
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(if on { "Large lyrics over the stage on" } else { "Large lyrics over the stage off" }.into()), now_ms());
            self.now.viz.queue_draw();
        } else if c == "toggle-ticker" {
            let on = !self.ticker.get();
            self.ticker.set(on);
            let _ = self.state.history.set_setting("lb_ticker", if on { "on" } else { "off" });
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(if on { "Headline ticker on" } else { "Headline ticker off" }.into()), now_ms());
            self.now.viz.queue_draw();
        } else if c == "cycle-fade" {
            let next = match self.state.player.fade_secs() { 0 => 3, 3 => 6, 6 => 10, _ => 0 };
            self.state.player.set_fade_secs(next);
            let _ = self.state.history.set_setting("lb_fade", &next.to_string());
            let text = if next == 0 { "Crossfade between albums: off".to_string() } else { format!("Crossfade between albums: {next} s overlap when the next track is from another album (never within an album)") };
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(text), now_ms());
        } else if c == "toggle-gapless" {
            let on = !self.state.player.gapless();
            self.state.player.set_gapless(on);
            let _ = self.state.history.set_setting("lb_gapless", if on { "on" } else { "off" });
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(if on { "Gapless playback on" } else { "Gapless playback off: each track starts fresh" }.into()), now_ms());
        } else if c == "cycle-look" {
            let next = self.look.get().next();
            self.look.set(next);
            let _ = self.state.history.set_setting("lb_look", next.key());
            self.apply_look();
            self.now.aircraft.set_high_contrast(next.contrast());
            self.card_panel.set_high_contrast(next.contrast());
            self.now.viz.queue_draw();
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("Look: {}", next.label())), now_ms());
        } else if c == "sleep" {
            self.sleep_fade();
        } else if c == "sleep-timer" {
            let m = super::sleep::next_timer(self.sleep_minutes.get());
            self.sleep_minutes.set(m);
            let gen = self.sleep_gen.get().wrapping_add(1);
            self.sleep_gen.set(gen);
            if m > 0 {
                let weak = Rc::downgrade(self);
                gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(m as u64 * 60), move || {
                    if let Some(i) = weak.upgrade() {
                        if i.sleep_gen.get() == gen {
                            i.sleep_minutes.set(0);
                            i.sleep_fade();
                        }
                    }
                });
            }
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("Sleep timer: {}", super::sleep::timer_label(m))), now_ms());
        } else if c == "stage:flash" {
            let on = !self.flash_cap.get();
            self.flash_cap.set(on);
            let _ = self.state.history.set_setting("lb_flash_cap", if on { "on" } else { "off" });
            let text = if on { "Flash limit on: beats brighten scenes gently, at most 3 a second" } else { "Flash limit off: scenes pulse fully with the beat (still at most 3 a second)" };
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(text.into()), now_ms());
        } else if c == "stage:full" {
            let on = !self.stage_full.get();
            self.stage_full.set(on);
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(if on { "Full-screen stage on".into() } else { "Full-screen stage off".into() }), now_ms());
        } else if c == "stage:next" {
            // Automatic, then each built-in scene, then each scene from the scenes folder, then automatic again.
            let text = {
                let mut st = self.stage.borrow_mut();
                let n = stage::SceneId::ALL.len();
                let p = st.plugins.len();
                let pos = match (st.manual_shader, st.manual_plugin, st.manual) {
                    (Some(i), _, _) => 1 + n + p + i,
                    (None, Some(i), _) => 1 + n + i,
                    (None, None, Some(s)) => 1 + stage::SceneId::ALL.iter().position(|x| *x == s).unwrap_or(0),
                    (None, None, None) => 0,
                };
                let next = (pos + 1) % (1 + n + p + st.shaders.len());
                st.manual = None;
                st.manual_plugin = None;
                st.manual_shader = None;
                if next == 0 {
                    "Visual scene: automatic (by the music and the weather)".to_string()
                } else if next <= n {
                    st.manual = Some(stage::SceneId::ALL[next - 1]);
                    format!("Visual scene: {}", stage::SceneId::ALL[next - 1].name())
                } else if next <= n + p {
                    st.manual_plugin = Some(next - 1 - n);
                    format!("Visual scene: {} (from your scenes folder)", st.plugins[next - 1 - n].name)
                } else {
                    st.manual_shader = Some(next - 1 - n - p);
                    format!("Visual scene: {} (GLSL, from your scenes folder)", st.shaders[next - 1 - n - p].0)
                }
            };
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(text), now_ms());
            self.now.viz.queue_draw();
        } else if c == "toggle-bitperfect" {
            let on = !self.bit_perfect.get();
            if on {
                let (bypass, saved) = super::signal_path::enable(p.eq_bypass());
                p.set_eq_bypass(bypass);
                self.saved_dsp.set(Some(saved));
            } else {
                p.set_eq_bypass(super::signal_path::disable(self.saved_dsp.take()));
            }
            self.bit_perfect.set(on);
            // Bit-perfect mode asks for a large playback buffer (10 s) so a slow network cannot glitch the audio (W1033).
            self.state.player.set_buffer_secs(if on { 10 } else { 0 });
            self.apply_crossfeed();
            let _ = self.state.history.set_setting("lb_bit_perfect", if on { "1" } else { "0" });
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(if on { "Bit-perfect mode on: EQ and crossfeed bypassed".into() } else { "Bit-perfect mode off".into() }), now_ms());
        } else if c == "toggle-path" {
            self.show_path.set(!self.show_path.get());
            // Learn the current default output off the UI thread, for the Output line.
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::OutputName(super::outputs::list().into_iter().find(|s| s.is_default).map(|s| s.name)));
            });
        } else if c == "open-queue" {
            let q = self.state.player.queue();
            let focus = self.state.player.index();
            self.list_tracks.borrow_mut().insert("queue".into(), q.clone());
            self.core.borrow_mut().push_list(ListScreen::new("queue", "Queue", ListKind::Tracks, q.iter().map(tile_of_track).collect()));
            self.refresh_queue_view(focus);
        } else if let Some(op) = c.strip_prefix("queue:") {
            self.edit_queue(op);
        } else if c == "settings:servers" {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(match crate::places::list_servers() {
                    Ok(list) if !list.is_empty() => Msg::Servers(list),
                    Ok(_) => Msg::Toast("No music servers found: add one on the desktop (Ctrl+L)".into()),
                    Err(e) => Msg::Toast(format!("Could not list servers: {e}")),
                });
            });
        } else if let Some(i) = c.strip_prefix("server:use:").and_then(|n| n.parse::<usize>().ok()) {
            let Some(server) = self.server_choices.borrow().get(i).cloned() else { return };
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("Connecting to {}…", super::servers::display_name(&server))), now_ms());
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(match crate::backend::connect(&server) {
                    Ok(be) => Msg::Connected(server, be),
                    Err(e) => Msg::Toast(format!("Could not connect to {}: {e:#}", super::servers::display_name(&server))),
                });
            });
        } else if c == "play-all" {
            self.play_queue(self.top_list_tracks(), 0);
        } else if c == "shuffle-all" {
            let tracks = self.top_list_tracks();
            if tracks.is_empty() {
                self.shuffle_something();
            } else {
                p.set_shuffle(true);
                let start = (now_ms() as usize) % tracks.len();
                self.play_queue(tracks, start);
            }
        } else if c == "enqueue-focused" {
            let tracks = self.top_list_tracks();
            let idx = match self.core.borrow().top() {
                Entry::List(l) => l.borrow().focused_index(),
                _ => None,
            };
            if let Some(t) = idx.and_then(|i| tracks.get(i).cloned()) {
                p.enqueue(t);
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("Added to the queue".into()), now_ms());
            }
        } else if c == "shuffle" {
            p.set_shuffle(!p.shuffle());
        } else if c == "repeat" {
            let r: RepeatMode = p.repeat().next();
            p.set_repeat(r);
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(r.label().into()), now_ms());
        } else if c == "like" {
            if let (Some(t), Some(be)) = (p.current(), self.backend()) {
                let liked = !self.liked.get();
                self.liked.set(liked);
                std::thread::spawn(move || {
                    let _ = be.set_favorite(&t.id, liked);
                });
            }
        } else if c == "cast-devices" {
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("Looking for devices\u{2026}".into()), now_ms());
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::CastDevices(mde_media_core::cast::discover(std::time::Duration::from_secs(4))));
            });
        } else if let Some(i) = c.strip_prefix("cast-to:").and_then(|n| n.parse::<usize>().ok()) {
            let (Some(dev), Some(track)) = (self.cast_devices.borrow().get(i).cloned(), p.current()) else {
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("Play a track first".into()), now_ms());
                return;
            };
            let previous = self.cast_active.borrow().clone();
            let (be, ytm, transcode) = (self.backend(), self.state.ytm.read().clone(), p.transcode());
            let tx = self.tx.clone();
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("Sending to {}\u{2026}", dev.name)), now_ms());
            std::thread::spawn(move || {
                let url = if track.source == crate::model::SourceKind::YoutubeMusic { ytm.as_ref().and_then(|b| b.stream_url(&track, transcode).ok()) } else { be.as_ref().and_then(|b| b.stream_url(&track, transcode).ok()) }.unwrap_or_else(|| track.stream_url.clone());
                if url.is_empty() {
                    let _ = tx.send(Msg::Toast(format!("{}: no stream address for this track", dev.name)));
                    return;
                }
                if let Some(prev) = previous.filter(|d| d.id != dev.id) {
                    let _ = mde_media_core::cast::cast_stop(&prev);
                }
                match mde_media_core::cast::cast_url(&dev, &url, &track.title) {
                    Ok(()) => {
                        let _ = tx.send(Msg::Toast(format!("Playing on {}", dev.name)));
                        let _ = tx.send(Msg::CastActive(Some(dev)));
                    }
                    Err(e) => {
                        let _ = tx.send(Msg::Toast(format!("{} \u{2014} failed: {e:#}", dev.name)));
                    }
                }
            });
        } else if c == "cast-stop" {
            if let Some(dev) = self.cast_active.borrow().clone() {
                let tx = self.tx.clone();
                std::thread::spawn(move || match mde_media_core::cast::cast_stop(&dev) {
                    Ok(()) => {
                        let _ = tx.send(Msg::Toast(format!("Stopped {}", dev.name)));
                        let _ = tx.send(Msg::CastActive(None));
                    }
                    Err(e) => {
                        let _ = tx.send(Msg::Toast(format!("{} did not stop: {e:#}", dev.name)));
                    }
                });
            }
        } else if c == "saver-delay" {
            let cur = self.state.history.get_setting("lb_saver_min").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            let next = ::leanback::idle::next_saver_minutes(cur);
            ::leanback::idle::set_screensaver_minutes(next);
            let _ = self.state.history.set_setting("lb_saver_min", &next.to_string());
            self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("Screensaver after {}", ::leanback::idle::saver_label(next))), now_ms());
        } else if c == "credits" {
            if let Some(t) = p.current() {
                let body = super::quality::credits(&t).iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n\n");
                let src = format!("{:?}", t.source);
                self.core.borrow_mut().push_text(super::text_panel::TextPanel::new(&t.title, &src, &body));
            } else {
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("Play a track first".into()), now_ms());
            }
        } else if let Some(id) = c.strip_prefix("mix-from:") {
            if let Some(be) = self.backend() {
                let id = id.to_string();
                let tx = self.tx.clone();
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("Building an Instant Mix\u{2026}".into()), now_ms());
                std::thread::spawn(move || {
                    let _ = tx.send(mix_message(None, be.instant_mix(&id)));
                });
            } else {
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("No server is connected".into()), now_ms());
            }
        } else if c == "instant-mix" {
            if let (Some(t), Some(be)) = (p.current(), self.backend()) {
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("Building an Instant Mix\u{2026}".into()), now_ms());
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let res = be.instant_mix(&t.id);
                    let _ = tx.send(mix_message(Some(t), res));
                });
            } else {
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("Play a track first".into()), now_ms());
            }
        } else if c == "refresh" {
            self.refresh_data();
        } else if c == "play" {
            let _ = p.play();
        } else if c == "pause" {
            let _ = p.pause();
        } else if let Some(q) = c.strip_prefix("submit:") {
            let updated = super::suggest::remember(&self.recent_searches.borrow(), q);
            if let Ok(json) = serde_json::to_string(&updated) {
                let _ = self.state.history.set_setting("lb_recent_searches", &json);
            }
            *self.recent_searches.borrow_mut() = updated;
            self.search(q);
        }
    }

    fn shuffle_something(&self) {
        let Some(be) = self.backend() else { return };
        let tx = self.tx.clone();
        std::thread::spawn(move || match be.top_tracks(None) {
            Ok(t) if !t.is_empty() => {
                let start = (now_ms() as usize) % t.len();
                let _ = tx.send(Msg::Play(t, start));
            }
            _ => {
                let _ = tx.send(Msg::Toast("Nothing to shuffle yet".into()));
            }
        });
    }

    fn search(&self, q: &str) {
        let Some(be) = self.backend() else { return };
        let (tx, q) = (self.tx.clone(), q.to_string());
        std::thread::spawn(move || {
            let msg = be.search(&q).map(|r| Msg::List { key: format!("search:{q}"), title: format!("Results for {q}"), kind: ListKind::Tracks, tiles: r.tracks.iter().map(tile_of_track).collect(), tracks: r.tracks });
            let _ = tx.send(msg.unwrap_or_else(|e| Msg::Toast(format!("Search failed: {e}"))));
        });
    }

    /// Show the player's queue on the open Queue screen (after an edit) with the focus on row `focus`.
    fn refresh_queue_view(&self, focus: usize) {
        let q = self.state.player.queue();
        self.list_tracks.borrow_mut().insert("queue".into(), q.clone());
        if let Entry::List(l) = self.core.borrow().top() {
            if l.borrow().key() == "queue" {
                l.borrow_mut().set_items(q.iter().map(tile_of_track).collect(), focus);
            }
        }
    }

    /// Queue edits from the options panel: move the focused row, remove it, clear the rest, or save the queue as a playlist.
    fn edit_queue(&self, op: &str) {
        let p = &self.state.player;
        let focused = match self.core.borrow().top() {
            Entry::List(l) if l.borrow().key() == "queue" => l.borrow().focused_index(),
            _ => None,
        };
        let Some(row) = focused else { return };
        let (queue, index) = (p.queue(), p.index());
        let toast = |m: &str| self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(m.into()), now_ms());
        let edited = match op {
            "up" => super::queue_edit::move_item(&queue, index, row, row.wrapping_sub(1)).map(|(q, i)| (q, i, row - 1)),
            "down" => super::queue_edit::move_item(&queue, index, row, row + 1).map(|(q, i)| (q, i, row + 1)),
            "remove" => match super::queue_edit::remove_item(&queue, index, row) {
                Some((q, i)) => Some((q, i, row.min(queue.len().saturating_sub(2)))),
                None => {
                    toast("The track that is playing stays in the queue");
                    return;
                }
            },
            "clear" => {
                let (q, i) = super::queue_edit::clear_others(&queue, index);
                Some((q, i, 0))
            }
            "save" => {
                let Some(be) = self.backend() else { return };
                let ids: Vec<String> = queue.iter().map(|t| t.id.clone()).collect();
                let name = super::queue_edit::playlist_name(chrono::Local::now());
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let msg = be.create_playlist(&name).and_then(|pl| be.update_playlist(&pl.id, &name, &ids)).map(|_| Msg::Toast(format!("Saved as \"{name}\" ({} tracks)", ids.len())));
                    let _ = tx.send(msg.unwrap_or_else(|e| Msg::Toast(format!("Could not save the playlist: {e:#}"))));
                });
                return;
            }
            _ => None,
        };
        if let Some((q, i, focus)) = edited {
            p.set_queue(q, i);
            self.refresh_queue_view(focus);
        }
    }

    fn tick(self: &Rc<Self>, leave: &Rc<dyn Fn()>) {
        let now = now_ms();
        let playing = self.state.player.is_playing();
        let n = self.tick_n.get().wrapping_add(1);
        self.tick_n.set(n);
        // Idle Home: do the expensive redraw / hologram path every other tick (~2 Hz) so a background Music
        // window on the appliance does not sit at ~20 % of a core with nothing playing.
        let heavy = playing || n % 2 == 0;
        {
            let cur = self.state.now.read().clone().or_else(|| self.state.player.current());
            let now_id = cur.as_ref().map(|t| t.id.clone()).unwrap_or_default();
            let seen = (now_id, playing);
            if heavy && *self.home_seen.borrow() != seen {
                if let Some(t) = cur {
                    self.liked.set(t.liked);
                }
                *self.home_seen.borrow_mut() = seen;
                self.render();
            }
        }
        // While a list is still opening, refresh at ~1 Hz (not every 250 ms tick) so Home stays honest without a CPU soak.
        if heavy {
            if let Some(t) = self.opening.get() {
                if t.elapsed() < std::time::Duration::from_secs(30) {
                    if t.elapsed().as_millis() % 1000 < 260 {
                        self.render();
                    }
                } else {
                    self.opening.set(None);
                    self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("That took too long\u{2014}try again".into()), now);
                    self.render();
                }
            }
        }
        if let Some(a) = self.long.borrow_mut().tick(now) {
            self.press(a, leave);
        }
        // The level meter: read what has left the DSP chain since the last tick while playing; clear it when not.
        if self.state.player.is_playing() {
            if let Some(r) = mde_media_core::eq::shared_meter().lock().take() {
                self.level.set(Some((r.peak_db, r.true_peak_db)));
            }
        } else if self.level.get().is_some() {
            self.level.set(None);
            let _ = mde_media_core::eq::shared_meter().lock().take();
        }
        // Ambient mode: the clock and the slow drift redraw once a second while it is showing.
        if self.ambient.is_visible() {
            let n = self.ambient_tick.get().wrapping_add(1);
            self.ambient_tick.set(n);
            if n % 4 == 0 {
                self.ambient.queue_draw();
            }
        }
        // A GLSL scene that did not compile: say so once, with the compiler's message.
        if let Some(e) = self.now.shader.error() {
            if *self.last_shader_error.borrow() != e {
                *self.last_shader_error.borrow_mut() = e.clone();
                tracing::warn!("GLSL scene: {e}");
                let first = e.lines().find(|l| !l.trim().is_empty() && !l.contains("did not compile")).unwrap_or("it did not compile");
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("GLSL scene: {first}")), now_ms());
            }
        }
        // The aircraft scene: pick the aircraft overhead and show or hide its hologram (only while that scene is the one drawn).
        // Skip the lock + nearest scan entirely when Now Playing is hidden — idle Home was burning CPU on every 250 ms tick.
        if heavy && self.now.root.is_visible() && self.now.viz.is_visible() {
            let nearest = super::overhead::nearest_focus(&self.stage.borrow().aircraft.lock());
            let (show, focus) = {
                let mut st = self.stage.borrow_mut();
                st.nearest = nearest;
                (st.current_scene == Some(stage::SceneId::Aircraft), st.nearest.clone())
            };
            match (show, focus) {
                (true, Some(f)) => self.now.aircraft.show(&f),
                _ => self.now.aircraft.hide(),
            }
        } else if self.now.aircraft.widget.is_visible() {
            self.now.aircraft.hide();
        }
        // A server that connected after Lean Back opened: load the library now (W1001).
        if self.waiting_for_server.should_load(self.backend().is_some()) {
            self.refresh_data();
        }
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Home(mut d) => {
                    self.data_loaded.set(true);
                    if d.news.is_empty() {
                        d.news = self.core.borrow().home().borrow().news_tiles();
                    }
                    // Names you can search for, for type-ahead: everything on Home except your own track lists.
                    let mut pool: Vec<String> = Vec::new();
                    for s in [Section::Artists, Section::Albums, Section::Playlists, Section::Genres, Section::Radio, Section::Podcasts] {
                        pool.extend(d.tiles(s).iter().map(|t| t.title.clone()));
                    }
                    *self.suggest_pool.borrow_mut() = pool;
                    self.core.borrow_mut().set_home_data(d);
                }
                Msg::Shows(list) => *self.shows.borrow_mut() = list,
                Msg::News(items, focuses) => {
                    *self.flights.borrow_mut() = focuses;
                    for al in self.alerts.borrow_mut().fresh(&items) {
                        self.announce_alert(&al);
                    }
                    let tiles: Vec<Tile> = items.iter().enumerate().map(|(i, it)| super::news::tile(i, it)).collect();
                    *self.news_items.borrow_mut() = items;
                    self.core.borrow().home().borrow_mut().set_news(tiles);
                }
                Msg::Rate(want, result) => {
                    let text = match result {
                        Ok(got) => {
                            let _ = self.state.history.set_setting("lb_output_rate", &want.to_string());
                            super::rates::report(want, &got)
                        }
                        Err(e) => format!("Output rate: {e}"),
                    };
                    self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(text), now_ms());
                }
                Msg::Weather(sky, temp) => {
                    let mut st = self.stage.borrow_mut();
                    st.sky = sky;
                    st.temp_f = temp;
                }
                Msg::YtAlbums(list) => *self.yt_albums.borrow_mut() = list,
                Msg::PlayChannel(i, name, tracks) => {
                    self.channel.set(Some(i));
                    let n = self.yt_albums.borrow().len();
                    self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(super::channels::announce(i, n, &name)), now);
                    self.play_queue(tracks, 0);
                }
                Msg::Outputs(list) => {
                    let items = list.iter().enumerate().map(|(i, s)| super::options::OptionItem::new(super::outputs::label(s), Effect::Custom(format!("output:use:{i}")))).collect();
                    *self.output_name.borrow_mut() = list.iter().find(|s| s.is_default).map(|s| s.name.clone());
                    *self.output_choices.borrow_mut() = list;
                    self.core.borrow_mut().push_options(items);
                }
                Msg::OutputName(n) => {
                    let changed = *self.output_name.borrow() != n;
                    *self.output_name.borrow_mut() = n;
                    if changed {
                        self.recall_eq();
                    }
                }
                Msg::SectionTracks(key, tracks) => {
                    self.personal_tracks.borrow_mut().insert(key, tracks);
                }
                Msg::Servers(list) => {
                    let current = self.state.server.read().clone();
                    let (servers, labels) = super::servers::menu(list, current.as_ref());
                    let items = labels.into_iter().enumerate().map(|(i, l)| super::options::OptionItem::new(l, Effect::Custom(format!("server:use:{i}")))).collect();
                    *self.server_choices.borrow_mut() = servers;
                    self.core.borrow_mut().push_options(items);
                }
                Msg::Connected(server, be) => {
                    let name = super::servers::display_name(&server);
                    crate::ui::adopt_server(&self.state, server, be);
                    self.waiting_for_server.done();
                    self.refresh_data();
                    self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("Connected to {name}")), now);
                }
                Msg::List { key, title, kind, tiles, tracks } => {
                    self.opening.set(None);
                    if !tracks.is_empty() {
                        self.list_tracks.borrow_mut().insert(key.clone(), tracks);
                    }
                    self.core.borrow_mut().push_list(ListScreen::new(&key, &title, kind, tiles));
                }
                Msg::Lyrics(id, raw) => self.core.borrow().now().borrow_mut().set_lyrics(&id, raw.as_deref()),
                Msg::Play(t, i) => self.play_queue(t, i),
                Msg::CastDevices(list) => {
                    if list.is_empty() {
                        self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("No cast devices found on this network".into()), now);
                    } else {
                        let mut items: Vec<super::options::OptionItem> = list.iter().enumerate().map(|(i, d)| super::options::OptionItem::new(&format!("{} ({})", d.name, d.protocol.label()), Effect::Custom(format!("cast-to:{i}")))).collect();
                        if let Some(a) = self.cast_active.borrow().as_ref() {
                            items.push(super::options::OptionItem::new(&format!("Stop casting to {}", a.name), Effect::Custom("cast-stop".into())));
                        }
                        *self.cast_devices.borrow_mut() = list;
                        self.core.borrow_mut().push_options(items);
                    }
                }
                Msg::CastActive(dev) => {
                    // The sound now comes from the other device: pause this one so it is not played twice.
                    if dev.is_some() {
                        let _ = self.state.player.pause();
                    }
                    *self.cast_active.borrow_mut() = dev;
                }
                Msg::Mix(tracks) => {
                    let n = tracks.len();
                    self.play_queue(tracks, 0);
                    self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("Instant Mix: {n} tracks")), now);
                }
                Msg::Toast(t) => {
                    self.opening.set(None);
                    self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(t), now)
                }
            }
        }
        self.core.borrow_mut().set_snapshot(self.snapshot(), now);
        self.ask_lyrics();
        self.sync_size();
        self.render();
    }

    fn snapshot(&self) -> Snapshot {
        let p = &self.state.player;
        let t = self.state.now.read().clone().or_else(|| p.current());
        let Some(t) = t else { return Snapshot::default() };
        let dur = p.duration_secs();
        Snapshot {
            track_id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            art_url: t.cover_url.clone(),
            position_secs: p.position_secs(),
            duration_secs: (dur > 0).then_some(dur),
            playing: p.is_playing(),
            queue: p.queue().into_iter().map(|q| QueueItem { title: q.title, artist: q.artist }).collect(),
            index: p.index(),
            shuffle: p.shuffle(),
            liked: self.liked.get(),
        }
    }

    fn ask_lyrics(&self) {
        let need = self.core.borrow().now().borrow().needs_lyrics().map(String::from);
        let Some(id) = need else { return };
        if self.lyrics_asked.borrow().as_deref() == Some(id.as_str()) {
            return;
        }
        *self.lyrics_asked.borrow_mut() = Some(id.clone());
        let Some(be) = self.backend() else {
            let _ = self.tx.send(Msg::Lyrics(id, None));
            return;
        };
        let alt = self.state.ytm.read().clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let raw = be.lyrics_synced(&id).ok().flatten().or_else(|| alt.and_then(|b| b.lyrics_synced(&id).ok().flatten()));
            let _ = tx.send(Msg::Lyrics(id, raw));
        });
    }

    /// Tiles per row and rows on screen follow the window size.
    fn sync_size(&self) {
        let m = self.metrics.get();
        let w = self.root.width();
        if w > 0 {
            let avail = w - 2 * m.margin_x - m.menu_w - m.gap * 3;
            let cols = (avail / (m.tile_w + m.gap)).max(1) as usize;
            let core = self.core.borrow();
            if core.home().borrow().cols() != cols {
                core.home().borrow_mut().set_cols(cols);
            }
        }
    }

    fn rows_visible(&self) -> usize {
        let m = self.metrics.get();
        let h = self.root.height();
        if h <= 0 {
            return 2;
        }
        (((h - 2 * m.margin_y - m.row_h * 2) / (m.tile_h + m.gap)).max(1)) as usize
    }

    /// Visualiser on only while Now Playing shows, music plays and motion is allowed (W871a).
    /// The Visual Stage's frame for this instant and the scene to draw it with. The scene is the one you chose, else (after a
    /// few seconds of music, so the analysis has something to read) the one the music and the weather suggest for this track.
    fn stage_frame(&self) -> (stage::Frame, stage::SceneId) {
        let bands: Vec<f32> = self.bars.borrow().levels().to_vec();
        let mut st = self.stage.borrow_mut();
        let id = self.state.player.current().map(|t| t.id).unwrap_or_default();
        if st.track != id {
            st.track = id.clone();
            st.picked = None;
            st.art = None;
            st.cover = None;
            st.beat.reset();
            st.started = std::time::Instant::now();
        }
        // The cover's colour, read once per track as soon as its picture is in the cache.
        if st.art.is_none() {
            let url = self.state.player.current().and_then(|t| t.cover_url);
            if let Some(path) = url.as_deref().and_then(crate::artwork::cached_image_path) {
                if let Some((r, g, b)) = crate::artwork::accent_from_file(std::path::Path::new(&path)) {
                    st.art = Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]);
                }
                st.cover = gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 24, 24, false).ok();
            }
        }
        let t = st.started.elapsed().as_secs_f64();
        let n = bands.len().max(1);
        let energy = bands.iter().sum::<f32>() / n as f32;
        let (lo, hi) = (bands.iter().take(n / 4).sum::<f32>() / (n / 4).max(1) as f32, bands.iter().skip(n / 2).sum::<f32>() / (n - n / 2).max(1) as f32);
        let brightness = if lo + hi > 1e-3 { hi / (lo + hi) } else { 0.5 };
        let (mood, _) = stage::mood::decide::<&str>(&[], st.beat.bpm(), Some(energy), Some(brightness));
        let tempo = stage::mood::tempo_of(st.beat.bpm());
        if st.picked.is_none() && t > 6.0 {
            st.picked = Some(stage::pick(mood, tempo, st.sky, stage::chooser::seed_of(&id)));
        }
        let mut scene = st.manual.or(st.picked).unwrap_or(stage::SceneId::Bars);
        // The album wash needs a cover; without one the weather wash stands in.
        if scene == stage::SceneId::Art && st.cover.is_none() {
            scene = stage::SceneId::Wash;
        }
        // Now and then (one track in five) the automatic choice is the aircraft overhead, when there is one to show; with none, the
        // aircraft scene gives way to the weather wash.
        if st.manual.is_none() && st.nearest.is_some() && stage::chooser::seed_of(&id) % 5 == 0 && st.picked.is_some() {
            scene = stage::SceneId::Aircraft;
        }
        if scene == stage::SceneId::Aircraft && st.nearest.is_none() {
            scene = stage::SceneId::Wash;
        }
        st.current_scene = Some(scene);
        let night = chrono::Timelike::hour(&chrono::Local::now()) < 6 || chrono::Timelike::hour(&chrono::Local::now()) >= 20;
        let calm = !gtk::Settings::default().map(|s| s.is_gtk_enable_animations()).unwrap_or(true);
        let mut frame = (stage::Frame { bands, t, beat: if self.flash_cap.get() { st.beat.pulse().min(0.5) } else { st.beat.pulse() }, mood, tempo, sky: st.sky, night, temp_f: st.temp_f, art: st.art, high_contrast: self.look.get().contrast(), trail: st.trail.iter().cloned().collect(), planes: radar_planes(&st.aircraft.lock(), &st.trails.lock()), map: radar_map(), labels: radar_labels(), pins: radar_pins(), aspect: 2.0 }, scene);
        // Reduced motion: the same scene as one still picture, nothing moving or flashing.
        if calm {
            frame.0.calm();
        }
        frame
    }

    /// An alert that interrupts: a banner, a two-note chime, and the music pulled down 12 dB for a few seconds, then restored
    /// (unless the volume was changed meanwhile).
    fn announce_alert(self: &Rc<Self>, al: &nv::cameras::chyron::Item) {
        self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast(format!("ALERT \u{b7} {}", al.text)), now_ms());
        std::thread::spawn(|| {
            let _ = std::process::Command::new("gst-launch-1.0").args(["-q", "audiotestsrc", "freq=880", "num-buffers=12", "samplesperbuffer=2205", "!", "audioconvert", "!", "autoaudiosink"]).status();
        });
        let before = self.state.player.volume();
        if before > 0.0 {
            let ducked = before * super::alerting::duck_gain();
            self.state.player.set_volume(ducked);
            let weak = Rc::downgrade(self);
            gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(super::alerting::DUCK_SECS), move || {
                if let Some(i) = weak.upgrade() {
                    if let Some(v) = super::alerting::restore_to(before, ducked, i.state.player.volume()) {
                        i.state.player.set_volume(v);
                    }
                }
            });
        }
    }

    /// Install the style layer for the chosen look over the theme (and take the old one off).
    fn apply_look(&self) {
        let Some(d) = gtk::gdk::Display::default() else { return };
        if let Some(old) = self.look_provider.borrow_mut().take() {
            gtk::style_context_remove_provider_for_display(&d, &old);
        }
        let css = super::access::css(&self.metrics.get(), self.look.get());
        if css.is_empty() {
            return;
        }
        let p = gtk::CssProvider::new();
        p.load_from_string(&css);
        gtk::style_context_add_provider_for_display(&d, &p, gtk::STYLE_PROVIDER_PRIORITY_USER + 1);
        *self.look_provider.borrow_mut() = Some(p);
    }

    /// Fade the music out over a few seconds, pause, and put the volume back (W1071).
    fn sleep_fade(self: &Rc<Self>) {
        let start = self.state.player.volume();
        self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("Sleeping: fading out".into()), now_ms());
        let (weak, began) = (Rc::downgrade(self), std::time::Instant::now());
        gtk::glib::timeout_add_local(std::time::Duration::from_millis(super::sleep::STEP_MS), move || {
            let Some(i) = weak.upgrade() else { return gtk::glib::ControlFlow::Break };
            let elapsed = began.elapsed().as_millis() as u64;
            if elapsed >= super::sleep::FADE_MS {
                let _ = i.state.player.pause();
                i.state.player.set_volume(start);
                return gtk::glib::ControlFlow::Break;
            }
            i.state.player.set_volume(super::sleep::gain_at(start, elapsed, super::sleep::FADE_MS));
            gtk::glib::ControlFlow::Continue
        });
    }

    fn set_visualiser(self: &Rc<Self>, on: bool) {
        let motion = gtk::Settings::default().map(|s| s.is_gtk_enable_animations()).unwrap_or(true);
        let on = on && motion;
        self.bars.borrow_mut().set_reduce_motion(!motion);
        let running = self.viz_timer.borrow().is_some();
        // With animations off the stage shows a still, calm picture rather than disappearing (W1070).
        self.now.viz.set_visible(true);
        if on == running {
            if !motion {
                self.now.viz.queue_draw();
            }
            return;
        }
        let tap = self.state.player.spectrum();
        if on {
            let Some(tap) = tap else { return };
            // Once ever: say that the visuals pulse with the music and where the limit is (W1070).
            if self.state.history.get_setting("lb_stage_warned").is_none() {
                let _ = self.state.history.set_setting("lb_stage_warned", "1");
                self.core.borrow_mut().show_osd(::leanback::osd::OsdModel::Toast("Photosensitivity: the visuals pulse with the music. The flash limit is on; change it in Options.".into()), now_ms());
            }
            tap.set_enabled(true);
            let weak = Rc::downgrade(self);
            let id = gtk::glib::timeout_add_local(std::time::Duration::from_millis(super::spectrum::MIN_FRAME_MS), move || {
                let Some(i) = weak.upgrade() else { return gtk::glib::ControlFlow::Break };
                let db = i.state.player.spectrum().map(|t| t.latest()).unwrap_or_default();
                if i.bars.borrow_mut().ingest(&db, now_ms()) {
                    {
                        let bars = i.bars.borrow();
                        let low = &bars.levels()[..4.min(bars.levels().len())];
                        let bass = low.iter().sum::<f32>() / low.len().max(1) as f32;
                        let mut st = i.stage.borrow_mut();
                        let t = st.started.elapsed().as_secs_f64();
                        st.beat.update(t, bass);
                        st.trail_n = st.trail_n.wrapping_add(1);
                        if st.trail_n % 3 == 0 {
                            let col: Vec<f32> = (0..24).map(|k| bars.levels().get(k * bars.levels().len().max(1) / 24).copied().unwrap_or(0.0)).collect();
                            st.trail.push_back(col);
                            while st.trail.len() > 48 {
                                st.trail.pop_front();
                            }
                        }
                    }
                    i.now.viz.queue_draw();
                }
                gtk::glib::ControlFlow::Continue
            });
            *self.viz_timer.borrow_mut() = Some(id);
        } else {
            if let Some(tap) = tap {
                tap.set_enabled(false);
            }
            if let Some(id) = self.viz_timer.borrow_mut().take() {
                id.remove();
            }
            self.bars.borrow_mut().clear();
            self.now.viz.queue_draw();
        }
    }

    fn render(self: &Rc<Self>) {
        let now = now_ms();
        let core = self.core.borrow();
        let top = core.top().clone();
        let idle = core.idle_state(now);
        let route = core.top_route();
        // Backdrop (Q16).
        let want = top.backdrop();
        if *self.backdrop_url.borrow() != want {
            bind_art(&self.backdrop, want.as_deref());
            *self.backdrop_url.borrow_mut() = want.clone();
        }
        match &top {
            Entry::Home(h) => {
                self.pages.set_visible_child_name("home");
                self.render_home(&h.borrow());
            }
            Entry::List(l) => {
                self.pages.set_visible_child_name("list");
                self.render_list(&l.borrow());
            }
            Entry::Now(n) => {
                self.pages.set_visible_child_name("now");
                self.render_now(&n.borrow(), idle);
            }
            Entry::Options(_) => {
                self.pages.set_visible_child_name("options");
                self.render_options(&top);
            }
            Entry::Eq(e) => {
                self.pages.set_visible_child_name("options");
                self.render_eq(&e.borrow());
            }
            Entry::Text(t) => {
                self.pages.set_visible_child_name("options");
                self.render_text(&t.borrow());
            }
            Entry::Keyboard(k) => {
                self.pages.set_visible_child_name("keyboard");
                self.keyboard.render(&k.borrow());
            }
        }
        let playing_now = route == Route::NowPlaying && core.now().borrow().snapshot().playing;
        drop(core);
        // The aircraft feed runs whenever Now Playing is on screen (the stage picture shows even when paused).
        self.stage.borrow().aircraft_on.store(route == Route::NowPlaying && idle != IdleState::Screensaver, std::sync::atomic::Ordering::Relaxed);
        self.set_visualiser(route == Route::NowPlaying && playing_now && idle != IdleState::Screensaver);
        let core = self.core.borrow();
        let faded = idle == IdleState::Faded;
        self.legend.widget().set_opacity(if faded { 0.0 } else { 1.0 });
        self.legend.set(&core.legend());
        // OSD.
        match core.osd(now) {
            Some(m) => {
                if self.shown_osd.borrow().as_ref() != Some(m) {
                    self.osd.show(m.clone(), now);
                    *self.shown_osd.borrow_mut() = Some(m.clone());
                }
                self.osd.refresh(now);
            }
            None => {
                *self.shown_osd.borrow_mut() = None;
                self.osd.refresh(now);
            }
        }
        // Fanart screensaver (Q33).
        let saver = idle == IdleState::Screensaver;
        if saver != self.saver.is_visible() {
            if saver {
                match &want {
                    Some(u) => bind_art(&self.saver, Some(u)),
                    None => self.saver.set_filename(None::<&str>),
                }
            }
            self.saver.set_visible(saver);
        }
        if saver != self.ambient.is_visible() {
            self.ambient.set_visible(saver);
            self.ambient.queue_draw();
        }
    }

    fn clear(b: &gtk::Box) {
        while let Some(c) = b.first_child() {
            b.remove(&c);
        }
    }

    fn tile_widget(&self, t: &Tile, focused: bool, index: usize, brands: &[::leanback::brand::Brand]) -> gtk::Box {
        let m = self.metrics.get();
        let tile = gtk::Box::new(gtk::Orientation::Vertical, 4);
        tile.add_css_class("lb-tile");
        tile.add_css_class("lb-focusable");
        if focused {
            tile.add_css_class("lb-focused");
        }
        let pic = gtk::Picture::new();
        pic.set_content_fit(gtk::ContentFit::Cover);
        pic.set_can_shrink(true);
        pic.set_size_request(m.tile_w, m.tile_w);
        bind_thumb(&pic, t.art_url.as_deref());
        tile.append(&pic);
        tile.append(&title_label(&t.title, "lb-tile-caption"));
        tile.append(&subtitle_label(&t.subtitle, "lb-small"));
        if !brands.is_empty() {
            tile.append(&::leanback::view::brand_row(brands));
        }
        tile.update_property(&[gtk::accessible::Property::Label(&format!("{}. {}, {}", index + 1, t.title, t.subtitle))]);
        tile
    }

    /// The Now Playing panel at the top of Home: the cover, the state, the title, the artist and album, and the format badge.
    fn now_panel(&self, t: &Track, brands: &[::leanback::brand::Brand], spoken: &str) -> gtk::Box {
        let panel = gtk::Box::new(gtk::Orientation::Horizontal, 20);
        // Not the tile class: that one forces the size of a whole tile.
        panel.add_css_class("lb-now-card");
        panel.set_halign(gtk::Align::Start);
        panel.set_margin_bottom(10);
        let pic = gtk::Picture::new();
        pic.set_content_fit(gtk::ContentFit::Cover);
        pic.set_can_shrink(true);
        // As big as the window allows while one row of tiles still fits under it (the key hints bar takes the bottom ~40 px).
        let m = self.metrics.get();
        let h = self.root.height();
        let side = if h <= 0 { 260 } else { (h - 2 * m.margin_y - 46 - 2 * m.gap - m.tile_h - 40 - 10).clamp(120, 520) };
        pic.set_size_request(side, side);
        pic.set_halign(gtk::Align::Start);
        pic.set_valign(gtk::Align::Center);
        pic.set_hexpand(false);
        pic.set_vexpand(false);
        bind_thumb(&pic, t.cover_url.as_deref());
        panel.append(&pic);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        col.set_valign(gtk::Align::Center);
        col.set_margin_end(24);
        col.append(&label(if self.state.player.is_playing() { "NOW PLAYING" } else { "PAUSED" }, "lb-dim"));
        let title = title_label(&t.title, "lb-heading");
        title.set_halign(gtk::Align::Start);
        col.append(&title);
        let by = subtitle_label(&format!("{} \u{b7} {}", t.artist, t.album), "lb-small");
        by.set_halign(gtk::Align::Start);
        col.append(&by);
        if !brands.is_empty() {
            col.append(&::leanback::view::brand_row(brands));
        }
        let hint = label("Yellow key: open Now Playing", "lb-dim");
        hint.set_halign(gtk::Align::Start);
        col.append(&hint);
        panel.append(&col);
        panel.update_property(&[gtk::accessible::Property::Label(spoken)]);
        panel
    }

    fn render_home(&self, h: &super::home::MusicHome) {
        let m = self.metrics.get();
        Self::clear(&self.home_menu);
        self.home_menu.set_halign(gtk::Align::Start);
        // The Home page has no tab strip (its Browse shelf opens the library, where the strip shows, Home first).
        let on_home = h.section() == Section::Home;
        if !on_home {
            // Only the tabs that fit across the window are shown; the strip scrolls to keep the focused (or chosen) tab in view.
            let current = (0..Section::ALL.len()).find(|i| h.graph().focused() == Some(MENU_BASE + *i as u32)).or_else(|| Section::ALL.iter().position(|s| *s == h.section())).unwrap_or(0);
            let fit = ((self.root.width() - 2 * m.margin_x).max(0) / 125).max(3) as usize;
            let shown = super::home::tab_window(current, Section::ALL.len(), if self.root.width() <= 0 { Section::ALL.len() } else { fit });
            if shown.start > 0 {
                self.home_menu.append(&label("‹", "lb-dim"));
            }
            for (i, s) in Section::ALL.iter().enumerate().filter(|(i, _)| shown.contains(i)) {
                let l = label(s.tab_label(), "lb-menu-item");
                l.set_valign(gtk::Align::Center);
                if h.graph().focused() == Some(MENU_BASE + i as u32) {
                    l.add_css_class("lb-focused");
                } else if *s == h.section() {
                    l.add_css_class("lb-heading");
                    l.add_css_class("mu-tab-on");
                }
                l.update_property(&[gtk::accessible::Property::Label(s.label())]);
                self.home_menu.append(&l);
            }
            if shown.end < Section::ALL.len() {
                self.home_menu.append(&label("›", "lb-dim"));
            }
        }
        Self::clear(&self.home_rows);
        // A tile was opened and the server is still answering: the amber spinner replaces the tiles (after a moment, so a quick answer
        // does not flash it).
        if self.opening.get().is_some_and(|t| t.elapsed() > std::time::Duration::from_millis(350)) {
            self.home_rows.append(&waiting_block("Opening\u{2026}", true));
            return;
        }
        let rows = h.rows();
        if rows.is_empty() || (on_home && !self.data_loaded.get()) {
            // Waiting for the library: the console's loading spinner (as in Neighbourhood Video) in amber and larger, spinning.
            // A section that really is empty gets the same ring, held still and dimmed, with what it means.
            let block = if !self.data_loaded.get() {
                waiting_block("Loading your music\u{2026}", true)
            } else {
                waiting_block(if h.section() == Section::Genres { "Genres are not available from your sources yet" } else { "Nothing here yet" }, false)
            };
            self.home_rows.append(&block);
            return;
        }
        // Home opens with Now Playing (W1003): a large cover and what is playing, ahead of the first shelf. The track is looked up the
        // way Now Playing does it (the control layer's first, then the player's). Once the focus moves down the panel scrolls away.
        let current = self.state.now.read().clone().or_else(|| self.state.player.current());
        let playing = current.as_ref().filter(|t| !t.title.trim().is_empty());
        let focus_row = h.focused_tile_index().map(|i| i / h.cols()).unwrap_or(self.top_row.get());
        let on_home_panel = on_home && playing.is_some() && focus_row == 0;
        if let (Some(t), true) = (playing, on_home_panel) {
            let brands = super::quality::brands(t);
            let spoken = super::ambient::home_now_line(&t.title, &t.artist, self.state.player.is_playing(), brands.first().map(|b| b.label)).unwrap_or_default();
            self.home_rows.append(&self.now_panel(t, &brands, &spoken));
        }
        // Only the visible rows exist as widgets (R9). With the panel showing, one row of tiles fits under it; shelf titles take a little
        // of the height too.
        let vis = if on_home_panel { 1 } else if on_home { self.rows_visible().saturating_sub(0).max(1) } else { self.rows_visible() };
        let mut top = self.top_row.get().min(rows.len() - 1);
        if on_home_panel {
            top = 0;
        } else if focus_row < top {
            top = focus_row;
        } else if focus_row >= top + vis {
            top = focus_row + 1 - vis;
        }
        self.top_row.set(top);
        let titles = h.row_titles();
        for (ri, r) in rows.iter().enumerate().skip(top).take(vis) {
            if let Some(title) = titles.get(ri).filter(|t| !t.is_empty()) {
                let l = title_label(title, "lb-heading");
                l.set_halign(gtk::Align::Start);
                l.add_css_class("mu-shelf");
                self.home_rows.append(&l);
            }
            let row = gtk::Box::new(gtk::Orientation::Horizontal, m.gap);
            for i in r.clone() {
                let tile = &h.tiles()[i];
                // Liked, Recent and Radio tiles are tracks: show their format (FLAC, MP3, AAC...). Home tiles carry "section:id".
                let (pkey, pid) = if on_home { tile.id.split_once(':').unwrap_or(("", tile.id.as_str())) } else { (h.section().key(), tile.id.as_str()) };
                let brands = self.personal_tracks.borrow().get(pkey).and_then(|ts| ts.iter().find(|x| x.id == pid).map(super::quality::brands)).unwrap_or_default();
                row.append(&self.tile_widget(tile, h.focused_tile_index() == Some(i), i, &brands));
            }
            self.home_rows.append(&row);
        }
    }

    fn render_list(&self, l: &ListScreen) {
        let m = self.metrics.get();
        Self::clear(&self.list_page);
        let vis = (((self.root.height() - 2 * m.margin_y - m.row_h * 3) / (m.row_h * 3 / 2)).max(3)) as usize;
        let focus = l.focused_index().unwrap_or(0);
        // Header: the title with a count under it, and where you are in a long list at the right.
        let head = gtk::Box::new(gtk::Orientation::Horizontal, m.gap);
        head.add_css_class("mu-head");
        let titles = gtk::Box::new(gtk::Orientation::Vertical, 0);
        titles.set_hexpand(true);
        titles.append(&label(l.title(), "lb-title"));
        titles.append(&label(&super::polish::count_label(l.kind(), l.items().len()), "mu-count"));
        head.append(&titles);
        if let Some((now, of)) = super::polish::position_label(focus, l.items().len(), vis) {
            let pos = gtk::Label::new(None);
            pos.set_markup(&format!("<span foreground=\"{}\" weight=\"bold\">{}</span>{}", ::leanback::theme::ACCENT, now, gtk::glib::markup_escape_text(&of)));
            pos.add_css_class("mu-pos");
            pos.set_valign(gtk::Align::End);
            head.append(&pos);
        }
        self.list_page.append(&head);
        let row_tracks = self.list_tracks.borrow().get(l.key()).cloned().unwrap_or_default();
        let start = focus.saturating_sub(vis / 2).min(l.items().len().saturating_sub(vis));
        for (i, t) in l.items().iter().enumerate().skip(start).take(vis) {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, m.gap);
            row.add_css_class("lb-menu-item");
            row.add_css_class("mu-row");
            if i == focus {
                row.add_css_class("lb-focused");
            }
            let pic = gtk::Picture::new();
            pic.set_size_request(m.row_h, m.row_h);
            pic.set_content_fit(gtk::ContentFit::Cover);
            pic.set_can_shrink(true);
            pic.set_overflow(gtk::Overflow::Hidden);
            pic.add_css_class("mu-art");
            bind_thumb(&pic, t.art_url.as_deref());
            let num = label(&format!("{}", i + 1), "mu-num");
            num.set_xalign(1.0);
            let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
            col.set_hexpand(true);
            col.set_valign(gtk::Align::Center);
            col.append(&title_label(&t.title, "lb-heading"));
            col.append(&subtitle_label(&t.subtitle, "lb-small"));
            row.append(&num);
            row.append(&pic);
            row.append(&col);
            // Format badges (FLAC, MP3, AAC, Hi-Res...) for track rows, from the tracks the list was built from.
            if let Some(track) = row_tracks.get(i).filter(|_| row_tracks.len() == l.items().len()) {
                let brands = super::quality::brands(track);
                if !brands.is_empty() {
                    row.append(&::leanback::view::brand_row(&brands));
                }
            }
            if let Some(b) = &t.badge {
                let bl = label(b, "mu-badge");
                bl.set_valign(gtk::Align::Center);
                row.append(&bl);
            }
            row.update_property(&[gtk::accessible::Property::Label(&format!("{}. {}, {}", i + 1, t.title, t.subtitle))]);
            self.list_page.append(&row);
        }
    }

    fn render_text(&self, t: &super::text_panel::TextPanel) {
        Self::clear(&self.options_page);
        let title = label(t.title(), "lb-title");
        title.set_wrap(true);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_max_width_chars(48);
        self.options_page.append(&title);
        if !t.byline().is_empty() {
            self.options_page.append(&label(t.byline(), "lb-dim"));
        }
        if t.is_empty() {
            self.options_page.append(&label("No more detail was provided for this item.", "lb-dim"));
        }
        for para in t.visible() {
            let l = label(para, "lb-heading");
            l.set_wrap(true);
            l.set_ellipsize(gtk::pango::EllipsizeMode::None);
            l.set_max_width_chars(60);
            l.set_xalign(0.0);
            self.options_page.append(&l);
        }
        // A flight card: the aircraft's hologram under the text (compact layout), or nothing for any other card.
        match self.card_focus.borrow().as_ref() {
            Some(f) => {
                self.options_page.append(&self.card_panel.widget);
                self.card_panel.show(f);
            }
            None => self.card_panel.hide(),
        }
    }

    fn render_eq(&self, e: &super::eq_panel::EqPanel) {
        Self::clear(&self.options_page);
        self.options_page.append(&label("EQ", "lb-title"));
        for (i, row) in e.rows().iter().enumerate() {
            let l = label(row, "lb-menu-item");
            // The gain bar's filled blocks in the amber accent (HF-Player look, W1090).
            let esc = gtk::glib::markup_escape_text(row);
            l.set_markup(&esc.replace('\u{2588}', &format!("<span foreground=\"{}\">\u{2588}</span>", ::leanback::material::AMBER)));
            if i == e.cursor() {
                l.add_css_class("lb-focused");
            }
            self.options_page.append(&l);
        }
        let note = if self.bit_perfect.get() { "Bit-perfect mode is on: the EQ is bypassed until you turn the mode off" } else { "Left/Right change a band by 0.5 dB; remembered for this output device" };
        self.options_page.append(&label(note, "lb-dim"));
    }

    fn render_options(&self, top: &Entry) {
        Self::clear(&self.options_page);
        if let Entry::Options(o) = top {
            let o = o.borrow();
            let cur = ::leanback::Screen::focused(&*o);
            self.options_page.append(&label("Options", "lb-title"));
            let items = o.items();
            let range = super::options::window(items.len(), cur.unwrap_or(0) as usize, super::options::MAX_ROWS);
            if range.start > 0 {
                self.options_page.append(&label(&format!("\u{25b2} {} more", range.start), "mu-more"));
            }
            for i in range.clone() {
                let l = label(&items[i].label, "lb-menu-item");
                l.add_css_class("mu-row");
                l.add_css_class("mu-row-tight");
                if cur == Some(i as u32) {
                    l.add_css_class("lb-focused");
                }
                self.options_page.append(&l);
            }
            if range.end < items.len() {
                self.options_page.append(&label(&format!("\u{25bc} {} more", items.len() - range.end), "mu-more"));
            }
        }
    }

    /// What the signal path is built from: the playing track's own format, the stream the decoder delivers, the EQ and the volume.
    /// The crossfeed that is actually running: the one you chose, except bit-perfect mode runs none.
    fn apply_crossfeed(&self) {
        use mde_media_core::eq::crossfeed::Profile;
        let p = if self.bit_perfect.get() { Profile::Off } else { self.crossfeed.get() };
        mde_media_core::eq::shared_crossfeed().lock().set_profile(p);
        let rg = if self.bit_perfect.get() { crate::player::ReplayGain::Off } else { self.replaygain.get() };
        self.state.player.set_replaygain(rg);
    }

    fn path_input(&self) -> super::signal_path::PathInput {
        use super::signal_path::{Decoded, PathInput};
        let p = &self.state.player;
        let t = p.current();
        PathInput {
            source_format: t.as_ref().and_then(|t| t.format.clone().or_else(|| t.content_type.clone())).map(|f| f.trim_start_matches("audio/").to_string()),
            source_bitrate: t.as_ref().and_then(|t| t.bit_rate),
            source_rate: t.as_ref().and_then(|t| t.sample_rate),
            decoded: p.stream_format().map(|(rate, channels, format)| Decoded { rate, channels, format }),
            eq_active: !p.eq_bypass() && p.eq_bands().iter().any(|b| b.abs() > 1e-6),
            volume: p.volume(),
            output: self.output_name.borrow().clone(),
            transcoded: p.transcode() == crate::model::TranscodeMode::Transcode,
            level: self.level.get(),
            buffer_secs: p.buffer_secs(),
            underruns: p.underruns(),
            crossfeed: Some(mde_media_core::eq::shared_crossfeed().lock().profile()).filter(|p| *p != mde_media_core::eq::crossfeed::Profile::Off).map(|p| p.label().to_string()),
            replaygain: Some(p.replaygain()).filter(|m| *m != crate::player::ReplayGain::Off).map(|m| m.label().to_lowercase()),
        }
    }

    /// An EQ panel change: apply it to the player and remember it for the current output device.
    fn apply_eq(&self, rest: &str) {
        let p = &self.state.player;
        let mut it = rest.split(':');
        match (it.next(), it.next(), it.next()) {
            (Some("band"), Some(b), Some(db)) => {
                if let (Ok(b), Ok(db)) = (b.parse::<usize>(), db.parse::<f64>()) {
                    p.set_eq_band(b, db);
                }
            }
            (Some("bypass"), Some(v), None) => p.set_eq_bypass(v == "1"),
            (Some("flat"), None, None) => (0..super::eq_panel::BANDS).for_each(|b| p.set_eq_band(b, 0.0)),
            _ => return,
        }
        self.remember_eq();
    }

    fn remember_eq(&self) {
        let p = &self.state.player;
        let setting = super::eq_panel::EqSetting { bypass: p.eq_bypass(), gains: p.eq_bands() };
        let key = super::eq_panel::setting_key(self.output_name.borrow().as_deref());
        let _ = self.state.history.set_setting(&key, &setting.to_json());
    }

    /// The output device changed (or became known): bring back the EQ you chose for it, if you chose one.
    fn recall_eq(&self) {
        if self.bit_perfect.get() {
            return;
        }
        let key = super::eq_panel::setting_key(self.output_name.borrow().as_deref());
        let Some(s) = self.state.history.get_setting(&key).and_then(|j| super::eq_panel::EqSetting::from_json(&j)) else { return };
        let p = &self.state.player;
        for (b, g) in s.gains.iter().enumerate() {
            p.set_eq_band(b, *g);
        }
        p.set_eq_bypass(s.bypass);
        if let Entry::Eq(e) = self.core.borrow().top() {
            e.borrow_mut().set(&s);
        }
    }

    fn render_path(&self) {
        use super::signal_path::{badge, stages, Level};
        let w = &self.now;
        w.path.set_visible(self.show_path.get());
        if !self.show_path.get() {
            return;
        }
        Self::clear(&w.path);
        let input = self.path_input();
        w.path.append(&label("SIGNAL PATH", "lb-dim"));
        for st in stages(&input) {
            let mark = match st.level {
                Level::Clean => "\u{25cf}",
                Level::Altered => "\u{25b2}",
                Level::Unknown => "\u{25cb}",
            };
            let l = label(&format!("{mark}  {:<8} {}", st.name, st.detail), if st.level == Level::Altered { "lb-heading" } else { "lb-small" });
            w.path.append(&l);
        }
        let b = badge(&input);
        if !b.is_empty() {
            w.path.append(&label(&b, "lb-small"));
        }
        let m = super::signal_path::mode_line(self.bit_perfect.get());
        if !m.is_empty() {
            w.path.append(&label(m, "lb-heading"));
        }
    }

    fn render_now(&self, n: &crate::leanback::now_playing::NowPlaying, idle: IdleState) {
        self.render_path();
        let w = &self.now;
        let s = n.snapshot();
        if s.track_id.is_empty() {
            w.title.set_text("Nothing is playing");
            w.artist.set_text("Pick something from Music home");
        } else {
            w.title.set_markup(&format!("<b>{}</b>", gtk::glib::markup_escape_text(&s.title)));
            w.artist.set_markup(&artist_album_markup(&s.artist, &s.album, " \u{2014} "));
        }
        bind_art(&w.art, s.art_url.as_deref());
        // Pass 11: no cover yet (or none at all) shows a note, not an empty box.
        let has_art = s.art_url.as_deref().map(str::trim).filter(|u| !u.is_empty()).and_then(crate::artwork::cached_image_path).is_some();
        if has_art {
            w.art.remove_css_class("mu-art-empty");
        } else {
            w.art.add_css_class("mu-art-empty");
        }
        // Pass 14: the state is a small amber chip with its own glyph.
        w.state.set_text(super::polish::status_text(s.playing, s.track_id.is_empty()));
        if s.playing {
            w.state.remove_css_class("mu-status-paused");
        } else {
            w.state.add_css_class("mu-status-paused");
        }
        Self::clear(&w.formats);
        if let Some(track) = self.state.player.current().filter(|t| t.id == s.track_id) {
            for b in super::quality::brands(&track) {
                w.formats.append(&::leanback::view::brand_label(&b));
            }
            if let Some(d) = super::quality::detail(&track) {
                w.formats.append(&label(&d, "lb-small"));
            }
        }
        w.progress.set_fraction(n.progress().unwrap_or(0.0) as f64);
        self.build_transport(s.playing);
        // Pass 12: elapsed at the left end of the bar, the length at the right end.
        w.time.set_text(&clock(s.position_secs));
        w.time_total.set_text(&s.duration_secs.map(clock).unwrap_or_default());
        Self::clear(&w.lyrics);
        let lines: Vec<ShownLine> = n.lyric_lines(2, 3);
        if lines.is_empty() && n.lyrics_visible() {
            w.lyrics.append(&label(if n.lyrics().is_empty() { "" } else { "" }, "lb-dim"));
        }
        if n.lyrics_estimated() && n.lyrics_visible() {
            w.lyrics.append(&label("Lyrics timing is estimated", "lb-dim"));
        }
        for l in lines {
            let lab = label(&l.text, if l.current { "lb-title" } else { "lb-heading" });
            lab.set_opacity(if l.current { 1.0 } else { 0.5 });
            lab.set_wrap(true);
            lab.set_ellipsize(gtk::pango::EllipsizeMode::None);
            w.lyrics.append(&lab);
        }
        // Pass 15: UP NEXT is a small amber caption, then the song.
        match n.up_next() {
            Some(u) => w.next.set_markup(&super::polish::up_next_markup(&u.title, &u.artist)),
            None => w.next.set_text(""),
        }
        Self::clear(&w.queue);
        for (i, q) in n.queue_peek() {
            // Pass 16: the queue index is a quiet number, the song reads first, the artist is dim.
            let l = label("", "lb-small");
            l.set_markup(&super::polish::queue_row_markup(i + 1, &q.title, &q.artist));
            if n.zone() == Zone::Queue && n.queue_cursor() == i {
                l.add_css_class("lb-menu-item");
                l.add_css_class("mu-row");
                l.add_css_class("lb-focused");
            }
            w.queue.append(&l);
        }
        // Full-screen stage: the picture takes the screen; the cover, lyrics, queue and path step aside.
        let full = self.stage_full.get();
        w.art.set_visible(!full);
        w.lyrics.set_visible(!full);
        w.queue.set_visible(!full);
        w.next.set_visible(!full);
        w.path.set_visible(!full && self.show_path.get());
        w.viz.set_vexpand(full);
        if let Some(col) = w.viz.parent() {
            col.set_vexpand(true);
            col.set_overflow(gtk::Overflow::Hidden);
        }
        w.root.set_overflow(gtk::Overflow::Hidden);
        let row_h = self.metrics.get().row_h as f64;
        w.viz.set_content_height(if full { (row_h * 0.5) as i32 } else { (row_h * 3.2) as i32 });
        let op = if idle == IdleState::Faded { 0.0 } else { 1.0 };
        for f in &w.fading {
            f.set_opacity(op);
        }
    }
}

thread_local! {
    /// The radar loop, oldest first, drawn by the Radar scene (set on the UI thread).
    static RADAR_PICTURE: RefCell<Vec<gtk::cairo::ImageSurface>> = const { RefCell::new(Vec::new()) };
    static RADAR_STARTED: std::time::Instant = std::time::Instant::now();
}

/// Draw the stage's primitives with cairo at the area's size.
/// Load a radar loop for the Radar scene (UI thread only).
fn set_radar_pictures(frames: Vec<super::radar_view::Picture>) {
    let surfaces: Vec<gtk::cairo::ImageSurface> = frames
        .into_iter()
        .filter_map(|(w, h, px)| gtk::cairo::ImageSurface::create_for_data(px, gtk::cairo::Format::ARgb32, w as i32, h as i32, (w * 4) as i32).ok())
        .collect();
    if !surfaces.is_empty() {
        RADAR_PICTURE.with(|r| *r.borrow_mut() = surfaces);
    }
}

/// Start fetching the radar loop now and every ten minutes (once; later calls do nothing). The worker thread fetches and a timer
/// on the UI thread hands the result to the drawing code. Used by Lean Back and by the desktop Stage tab.
pub(crate) fn start_radar_refresh() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || loop {
            if let Some(frames) = super::radar_view::fetch_loop() {
                if tx.send(frames).is_err() {
                    return;
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(600));
        });
        gtk::glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
            while let Ok(frames) = rx.try_recv() {
                set_radar_pictures(frames);
            }
            gtk::glib::ControlFlow::Continue
        });
    });
}

/// The bundled map for the Radar scene, built once.
pub(crate) fn radar_map() -> std::sync::Arc<Vec<stage::MapLine>> {
    static MAP: std::sync::OnceLock<std::sync::Arc<Vec<stage::MapLine>>> = std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Arc::new(super::radar_view::map_lines())).clone()
}

/// The camera pins for the Radar scene, built once.
pub(crate) fn radar_pins() -> std::sync::Arc<Vec<(f32, f32)>> {
    static P: std::sync::OnceLock<std::sync::Arc<Vec<(f32, f32)>>> = std::sync::OnceLock::new();
    P.get_or_init(|| std::sync::Arc::new(super::radar_view::camera_pins())).clone()
}

/// The town names for the Radar scene, built once.
pub(crate) fn radar_labels() -> std::sync::Arc<Vec<stage::MapLabel>> {
    static T: std::sync::OnceLock<std::sync::Arc<Vec<stage::MapLabel>>> = std::sync::OnceLock::new();
    T.get_or_init(|| std::sync::Arc::new(super::radar_view::town_labels())).clone()
}

/// The aircraft near Buffalo as radar markers: miles east and south of Buffalo with their heading (W1047).
fn radar_planes(list: &[nv::cameras::aircraft::Aircraft], trails: &super::radar_view::Trails) -> Vec<stage::Plane> {
    list.iter()
        .filter(|a| !a.on_ground)
        .map(|a| {
            let (east, south) = nv::cameras::geo::project(a.pos);
            stage::Plane { east: east as f32, south: south as f32, heading: a.track_deg.unwrap_or(0.0) as f32, emergency: a.emergency, trail: trails.tail(&a.hex) }
        })
        .collect()
}

pub(crate) fn draw_prims(cr: &gtk::cairo::Context, w: f64, h: f64, prims: &[stage::Prim], cover: Option<&gtk::gdk_pixbuf::Pixbuf>) {
    use stage::Prim;
    for p in prims {
        match p {
            Prim::Fill { top, bottom } => {
                let g = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
                g.add_color_stop_rgba(0.0, top[0] as f64, top[1] as f64, top[2] as f64, top[3] as f64);
                g.add_color_stop_rgba(1.0, bottom[0] as f64, bottom[1] as f64, bottom[2] as f64, bottom[3] as f64);
                let _ = cr.set_source(&g);
                let _ = cr.paint();
            }
            Prim::Rect { x, y, w: rw, h: rh, c } => {
                cr.set_source_rgba(c[0] as f64, c[1] as f64, c[2] as f64, c[3] as f64);
                cr.rectangle(*x as f64 * w, *y as f64 * h, *rw as f64 * w, *rh as f64 * h);
                let _ = cr.fill();
            }
            Prim::Circle { x, y, r, c } => {
                cr.set_source_rgba(c[0] as f64, c[1] as f64, c[2] as f64, c[3] as f64);
                cr.arc(*x as f64 * w, *y as f64 * h, *r as f64 * h.min(w), 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            }
            Prim::Ring { x, y, r, w: rw, c } => {
                cr.set_source_rgba(c[0] as f64, c[1] as f64, c[2] as f64, c[3] as f64);
                cr.set_line_width(*rw as f64 * w);
                cr.arc(*x as f64 * w, *y as f64 * h, *r as f64 * h.min(w), 0.0, std::f64::consts::TAU);
                let _ = cr.stroke();
            }
            Prim::Cover { alpha } => {
                if let Some(pb) = cover.filter(|p| p.width() > 0 && p.height() > 0) {
                    use gtk::gdk::prelude::GdkCairoContextExt;
                    let _ = cr.save();
                    cr.scale(w / pb.width() as f64, h / pb.height() as f64);
                    cr.set_source_pixbuf(pb, 0.0, 0.0);
                    cr.source().set_filter(gtk::cairo::Filter::Bilinear);
                    let _ = cr.paint_with_alpha(*alpha as f64);
                    let _ = cr.restore();
                }
            }
            Prim::Label { x, y, size, text, c } => {
                cr.select_font_face("Sans", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
                cr.set_font_size(*size as f64 * h);
                let (px, py) = (*x as f64 * w, *y as f64 * h + *size as f64 * h);
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.6 * c[3] as f64);
                cr.move_to(px + 1.0, py + 1.0);
                let _ = cr.show_text(text);
                cr.set_source_rgba(c[0] as f64, c[1] as f64, c[2] as f64, c[3] as f64);
                cr.move_to(px, py);
                let _ = cr.show_text(text);
            }
            Prim::Radar { alpha } => RADAR_PICTURE.with(|r| {
                let frames = r.borrow();
                let Some(last) = frames.last() else { return };
                // The loop steps through the frames, holds on the latest and crossfades between neighbours; with reduced motion
                // (animations off) it stays on the latest frame.
                let still = !gtk::Settings::default().map(|s| s.is_gtk_enable_animations()).unwrap_or(true);
                let pos = if still || frames.len() < 2 {
                    nv::cameras::radar::LoopPos { from: frames.len() - 1, to: frames.len() - 1, blend: 0.0 }
                } else {
                    nv::cameras::radar::LoopClock::new(frames.len()).at(RADAR_STARTED.with(|t| t.elapsed().as_millis() as u64))
                };
                let (s, ox, oy) = super::radar_view::cover_fit(last.width() as f64, last.height() as f64, w, h);
                let mut paint = |img: &gtk::cairo::ImageSurface, a: f64| {
                    if a <= 0.0 {
                        return;
                    }
                    let _ = cr.save();
                    cr.translate(ox, oy);
                    cr.scale(s, s);
                    let _ = cr.set_source_surface(img, 0.0, 0.0);
                    cr.source().set_filter(gtk::cairo::Filter::Bilinear);
                    let _ = cr.paint_with_alpha(a);
                    let _ = cr.restore();
                };
                paint(&frames[pos.from.min(frames.len() - 1)], *alpha as f64 * (1.0 - pos.blend));
                if pos.to != pos.from {
                    paint(&frames[pos.to.min(frames.len() - 1)], *alpha as f64 * pos.blend);
                }
            }),
            Prim::Line { x0, y0, x1, y1, w: lw, c } => {
                cr.set_source_rgba(c[0] as f64, c[1] as f64, c[2] as f64, c[3] as f64);
                cr.set_line_width(*lw as f64 * w);
                cr.move_to(*x0 as f64 * w, *y0 as f64 * h);
                cr.line_to(*x1 as f64 * w, *y1 as f64 * h);
                let _ = cr.stroke();
            }
        }
    }
}

use std::sync::Arc;

/// Wire Lean Back into the main window: the mode toggle (Ctrl+L and Home), the `lb-window` class,
/// fullscreen while on, and the key handling. `hide` are the desktop chrome widgets hidden while on.
/// Leaving returns to the desktop UI and never quits (Q1, W838).
pub fn install(win: &gtk::ApplicationWindow, root_stack: &gtk::Stack, hide: Vec<gtk::Widget>, state: Rc<AppState>, start_active: bool) -> Mode {
    let ui = Rc::new(LeanbackUi::new(state));
    root_stack.add_named(ui.widget(), Some("leanback"));
    let previous: Rc<RefCell<String>> = Rc::default();
    let we_fullscreened = Rc::new(Cell::new(false));
    let toggle_cell: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();

    let toggle: Rc<dyn Fn()> = {
        let (ui, win, stack, previous, fs, cell) = (ui.clone(), win.clone(), root_stack.clone(), previous.clone(), we_fullscreened.clone(), toggle_cell.clone());
        Rc::new(move || {
            if ui.is_active() {
                ui.leave();
                win.remove_css_class("lb-window");
                for w in &hide {
                    w.set_visible(true);
                }
                let prev = previous.borrow().clone();
                stack.set_visible_child_name(if prev.is_empty() { "main" } else { &prev });
                if fs.replace(false) {
                    win.unfullscreen();
                }
            } else {
                *previous.borrow_mut() = stack.visible_child_name().map(|s| s.to_string()).filter(|s| s != "leanback").unwrap_or_default();
                win.add_css_class("lb-window");
                for w in &hide {
                    w.set_visible(false);
                }
                if !win.is_fullscreen() {
                    win.fullscreen();
                    fs.set(true);
                }
                let leave = cell.borrow().clone().expect("toggle set");
                ui.enter(leave);
                stack.set_visible_child_name("leanback");
                ui.widget().grab_focus();
            }
        })
    };
    *toggle_cell.borrow_mut() = Some(toggle.clone());

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let (ui, win, toggle) = (ui.clone(), win.clone(), toggle.clone());
        keys.connect_key_pressed(move |_, key, _, mods| {
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            let is_toggle = (ctrl && (key == gdk::Key::l || key == gdk::Key::L)) || (!ctrl && key == gdk::Key::Home);
            if is_toggle {
                // Home in a text field keeps its editing meaning on the desktop.
                let editing = !ui.is_active() && gtk::prelude::GtkWindowExt::focus(&win).map(|f| f.is::<gtk::Editable>() || f.is::<gtk::TextView>()).unwrap_or(false);
                if !editing || ctrl {
                    toggle();
                    return gtk::glib::Propagation::Stop;
                }
            }
            if ui.is_active() && ui.key_pressed(key, ctrl, &toggle) {
                return gtk::glib::Propagation::Stop;
            }
            gtk::glib::Propagation::Proceed
        });
    }
    {
        let (ui, toggle) = (ui.clone(), toggle.clone());
        keys.connect_key_released(move |_, key, _, _| {
            if ui.is_active() {
                ui.key_released(key, &toggle);
            }
        });
    }
    win.add_controller(keys);
    // Remotes and gamepads through the shared InputHub (same pipeline as Video / mde-leanback host).
    {
        let (tx, rx) = std::sync::mpsc::channel::<Raw>();
        if ::leanback::evdev::start_raw(tx) > 0 {
            let (ui, toggle) = (ui.clone(), toggle.clone());
            // 40 ms is enough for remotes; 16 ms (~60 Hz) burned idle CPU with an empty channel.
            gtk::glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
                while let Ok(r) = rx.try_recv() {
                    ui.remote_raw(r, &toggle);
                }
                if ui.is_active() {
                    ui.remote_tick(&toggle);
                }
                gtk::glib::ControlFlow::Continue
            });
        }
    }
    if start_active {
        let t = toggle.clone();
        gtk::glib::idle_add_local_once(move || t());
    }
    Mode { toggle, ui }
}

/// Handle to the window's Lean Back mode.
pub struct Mode {
    toggle: Rc<dyn Fn()>,
    ui: Rc<LeanbackUi>,
}

impl Mode {
    /// Switch Lean Back on if it is off (the `--leanback` flag and the desktop-entry action).
    pub fn ensure_on(&self) {
        if !self.ui.is_active() {
            (self.toggle)();
        }
    }
}

/// Set by `--leanback` on the command line.
static START_FLAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn requested_at_start() -> bool {
    START_FLAG.load(std::sync::atomic::Ordering::Relaxed)
}

/// Register `--leanback` on the application. A second launch with the flag asks the running
/// instance (through the `leanback` app action) instead of starting another.
pub fn register_cli(app: &gtk::Application) {
    use gtk::gio::prelude::*;
    app.add_main_option("leanback", gtk::glib::Char::from(0), gtk::glib::OptionFlags::NONE, gtk::glib::OptionArg::None, "Start in Lean Back (10-foot) mode", None);
    app.connect_handle_local_options(|app, opts| {
        if opts.contains("leanback") {
            if app.is_remote() {
                app.activate_action("leanback", None);
                return 0;
            }
            START_FLAG.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        -1
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::leanback::view::on_gtk;

    #[test]
    fn thumbs_are_downscaled_and_never_enlarged_and_keys_map_to_actions() {
        // Merged from `thumbs_are_downscaled_and_never_enlarged` and `keys_map_to_actions`; each runs in its own closure.
        (|| {
        let dir = std::env::temp_dir().join(format!("mde-music-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("big.png");
        let pb = gtk::gdk_pixbuf::Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, false, 8, 1200, 900).unwrap();
        pb.savev(&big, "png", &[]).unwrap();
        let t = decode_thumb(&big, 320).unwrap();
        assert_eq!((t.width, t.height), (320, 240));
        let small = dir.join("small.png");
        gtk::gdk_pixbuf::Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, true, 8, 100, 100).unwrap().savev(&small, "png", &[]).unwrap();
        let t = decode_thumb(&small, 320).unwrap();
        assert_eq!((t.width, t.height), (100, 100), "small art is not blown up");
        assert!(decode_thumb(&dir.join("missing.png"), 320).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    })();
        (|| {
        use gdk::Key as K;
        assert_eq!(key_to_action(K::Up, false), Some(Action::Up));
        assert_eq!(key_to_action(K::Return, false), Some(Action::Ok));
        assert_eq!(key_to_action(K::Escape, false), Some(Action::Back));
        assert_eq!(key_to_action(K::_5, false), Some(Action::Digit(5)));
        assert_eq!(key_to_action(K::bracketright, false), Some(Action::ChannelUp));
        assert_eq!(key_to_action(K::AudioRaiseVolume, false), Some(Action::VolumeUp));
        assert_eq!(key_to_action(K::l, true), Some(Action::ToggleLeanBack));
        assert_eq!(key_to_action(K::Home, false), None, "Home toggles the mode before it gets here");
        assert_eq!(key_to_action(K::z, false), None);
        // Music differences from the shared map, and the shared map still reaching through.
        assert_eq!(key_to_action(K::Page_Down, false), Some(Action::PageDown));
        // W1127: every override key is found by its GTK name (a wrong name in the table would silently do nothing).
        assert_eq!(key_to_action(K::Page_Up, false), Some(Action::PageUp));
        assert_eq!(key_to_action(K::Red, false), Some(Action::Red));
        assert_eq!(key_to_action(K::Green, false), Some(Action::Green));
        assert_eq!(key_to_action(K::Yellow, false), Some(Action::Yellow));
        assert_eq!(key_to_action(K::Blue, false), Some(Action::Blue));
        for k in [K::Home, K::Page_Up, K::Page_Down, K::bracketright, K::bracketleft, K::space, K::Red, K::Green, K::Yellow, K::Blue] {
            let name = k.name().expect("a named key");
            assert!(music_overrides().lookup(name.as_str()).is_some(), "{name} is in the override table");
        }
        // Ctrl combinations skip the table, and the table never changes a key it does not list.
        assert_eq!(key_to_action(K::space, true), None);
        assert_eq!(music_overrides().lookup("Up"), None);
        assert_eq!(key_to_action(K::bracketleft, false), Some(Action::ChannelDown));
        assert_eq!(key_to_action(K::space, false), Some(Action::PlayPause));
        assert_eq!(key_to_action(K::F3, false), Some(Action::Yellow));
        assert_eq!(key_to_action(K::AudioNext, false), Some(Action::Next));
        assert_eq!(key_to_action(K::slash, false), Some(Action::Search));
        assert_eq!(key_to_action(K::minus, false), Some(Action::VolumeDown), "from the shared map");
        assert_eq!(key_to_action(K::l, true), Some(Action::ToggleLeanBack));
        assert_eq!(key_to_action(K::x, true), None);
    })();
    }

    /// Builds every widget under the real display, parses the theme CSS and renders each screen.
    #[test]
    fn the_widgets_construct_and_render_under_a_real_display() {
        let ok = on_gtk(|| {
            let errors: Rc<RefCell<Vec<String>>> = Rc::default();
            let m = Metrics::default();
            let provider = gtk::CssProvider::new();
            let e = errors.clone();
            provider.connect_parsing_error(move |_, s, err| e.borrow_mut().push(format!("{s}: {err}")));
            provider.load_from_string(&::leanback::theme::css(&m));
            assert!(errors.borrow().is_empty(), "{:?}", errors.borrow());
            let Some(state) = test_state() else { return false };
            let ui = LeanbackUi::new(state);
            let i = ui.inner.clone();
            {
                let mut c = i.core.borrow_mut();
                c.set_home_data(HomeData { artists: (0..9).map(|n| Tile { id: format!("{n}"), title: format!("Artist {n}"), ..Default::default() }).collect(), ..Default::default() });
            }
            i.render();
            ui.press(Action::Right);
            ui.press(Action::Menu);
            i.render();
            ui.press(Action::Back);
            i.core.borrow_mut().push_list(ListScreen::new("album:1", "Album", ListKind::Tracks, vec![Tile { id: "t".into(), title: "T".into(), ..Default::default() }]));
            i.render();
            ui.press(Action::Back);
            i.core.borrow_mut().show_now_playing();
            i.core.borrow_mut().set_snapshot(Snapshot { track_id: "x".into(), title: "S".into(), playing: true, queue: vec![QueueItem::default(); 3], ..Default::default() }, 0);
            i.render();
            ui.press(Action::Down);
            ui.press(Action::VolumeUp);
            ui.press(Action::Info);
            assert_eq!(i.pages.visible_child_name().as_deref(), Some("now"));
            ui.press(Action::Back);
            ui.press(Action::Search);
            assert_eq!(i.pages.visible_child_name().as_deref(), Some("keyboard"));
            true
        });
        match ok {
            None => eprintln!("no display: skipped"),
            Some(false) => eprintln!("no AppState available: skipped"),
            Some(true) => {}
        }
    }

    /// Pictures of every Music screen with made-up albums, for looking at the polish (no server, no playback). Run under a
    /// display: `gtk4-broadwayd :7 &` then `GDK_BACKEND=broadway BROADWAY_DISPLAY=:7 NV_MUSIC_GALLERY=/some/dir cargo test
    /// -p mde-music --lib music_gallery -- --nocapture`. Writes `music-<scene>.png` (1920x1080).
    #[test]
    fn music_gallery() {
        let Some(dir) = std::env::var_os("NV_MUSIC_GALLERY").map(std::path::PathBuf::from) else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let ran = on_gtk(move || {
            let Some(state) = test_state() else { return false };
            // Covers: coloured gradients, put straight into the thumbnail cache so no network is touched.
            let hues = [(232u8, 93u8, 52u8), (52, 152, 219), (155, 89, 182), (46, 204, 113), (241, 196, 15), (231, 76, 60), (26, 188, 156), (230, 126, 34)];
            for n in 0..24usize {
                let (r, g, b) = hues[n % hues.len()];
                let pb = gtk::gdk_pixbuf::Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, false, 8, 320, 320).unwrap();
                for y in 0..320u32 {
                    for x in 0..320u32 {
                        let f = (x + y) as f32 / 640.0;
                        let px = [(r as f32 * (1.0 - f * 0.7)) as u8, (g as f32 * (1.0 - f * 0.7)) as u8, (b as f32 * (1.0 - f * 0.7)) as u8, 255];
                        pb.put_pixel(x, y, px[0], px[1], px[2], px[3]);
                    }
                }
                THUMBS.with(|m| m.borrow_mut().insert(format!("cover:{n}"), gtk::gdk::Texture::for_pixbuf(&pb)));
            }
            let names = ["Midnight Echoes", "Golden Hour", "Paper Planes", "The Long Way Home", "Static Bloom", "Northern Lights", "Velvet Rain", "Hollow Crown", "Salt & Honey", "Neon Garden", "Quiet Machines", "Kingfisher"];
            let artists = ["Aria Vale", "The Hollows", "Juno Park", "Mira & the Tides", "Open Fields", "Dex Harlan"];
            let album = |n: usize| Tile { id: format!("a{n}"), title: names[n % names.len()].into(), subtitle: artists[n % artists.len()].into(), art_url: Some(format!("cover:{n}")), badge: Some("LIB".into()) };
            let artist = |n: usize| Tile { id: format!("r{n}"), title: artists[n % artists.len()].into(), subtitle: format!("{} albums", 2 + n % 5), art_url: Some(format!("cover:{}", n + 7)), badge: None };
            let ui = LeanbackUi::new(state);
            let i = ui.inner.clone();
            // What `enter` does for looks, without a server: the theme, the amber spinner and card rules, the look layer.
            {
                let d = gtk::gdk::Display::default().expect("display");
                let m = metrics_for_display(&d);
                i.metrics.set(m);
                let _theme = install_theme(&d, &m);
                std::mem::forget(_theme);
                let amber = gtk::CssProvider::new();
                amber.load_from_string(&format!("spinner.lb-amber-spinner {{ color: {a}; }} .lb-now-card {{ background: #1a1e24; border-radius: 12px; }} spinner.lb-amber-spinner.lb-still {{ opacity: 0.4; }}", a = ::leanback::material::AMBER));
                gtk::style_context_add_provider_for_display(&d, &amber, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 20);
                let polish = gtk::CssProvider::new();
                polish.load_from_string(&crate::leanback::polish::css(m.font_px, m.small_px));
                gtk::style_context_add_provider_for_display(&d, &polish, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 21);
                i.apply_look();
                i.data_loaded.set(true);
            }
            let win = gtk::Window::new();
            win.set_default_size(1920, 1080);
            win.set_child(Some(ui.widget()));
            win.present();
            let shot = |name: &str| {
                let ctx = gtk::glib::MainContext::default();
                for _ in 0..60 {
                    while ctx.iteration(false) {}
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                let paintable = gtk::WidgetPaintable::new(win.child().as_ref());
                let snap = gtk::Snapshot::new();
                snap.append_color(&gtk::gdk::RGBA::new(0.043, 0.051, 0.063, 1.0), &gtk::graphene::Rect::new(0.0, 0.0, 1920.0, 1080.0));
                paintable.snapshot(&snap, 1920.0, 1080.0);
                let node = snap.to_node().expect("drawn");
                use gtk::prelude::NativeExt;
                let tex = win.native().and_then(|n| n.renderer()).expect("renderer").render_texture(node, None);
                tex.save_to_png(dir.join(format!("music-{name}.png"))).expect("png");
            };
            {
                let mut c = i.core.borrow_mut();
                c.set_home_data(HomeData {
                    artists: (0..12).map(artist).collect(),
                    albums: (0..12).map(album).collect(),
                    for_you: (4..12).map(album).collect(),
                    new_albums: (2..10).map(album).collect(),
                    recent: (0..8).map(|n| Tile { id: format!("t{n}"), title: format!("Song number {n}"), subtitle: format!("{} \u{b7} {}", artists[n % 6], names[n % 12]), art_url: Some(format!("cover:{n}")), badge: None }).collect(),
                    ..Default::default()
                });
            }
            i.render();
            shot("1-home");
            ui.press(Action::Right);
            ui.press(Action::Menu);
            i.render();
            shot("2-menu");
            ui.press(Action::Back);
            i.core.borrow_mut().push_list(ListScreen::new(
                "album:1",
                "Midnight Echoes",
                ListKind::Tracks,
                (0..14).map(|n| Tile { id: format!("t{n}"), title: ["Intro", "Falling Slowly", "Harbour Lights", "Ghost of Spring", "Wide Awake", "Undertow", "Lanterns", "Afterglow", "Meridian", "Small Hours", "Paper Moon", "Drift", "Embers", "Outro"][n].into(), subtitle: format!("Aria Vale \u{b7} {}:{:02}", 2 + n % 4, 10 + n * 3 % 50), art_url: Some("cover:0".into()), badge: None }).collect(),
            ));
            i.render();
            shot("3-tracks");
            ui.press(Action::Back);
            i.core.borrow_mut().push_list(ListScreen::new("albums:all", "Albums", ListKind::Albums, (0..12).map(album).collect()));
            i.render();
            shot("4-albums");
            ui.press(Action::Back);
            i.core.borrow_mut().set_snapshot(
                crate::leanback::now_playing::Snapshot {
                    track_id: "t3".into(),
                    title: "Ghost of Spring".into(),
                    artist: "Aria Vale".into(),
                    album: "Midnight Echoes".into(),
                    art_url: None,
                    position_secs: 97,
                    duration_secs: Some(241),
                    playing: true,
                    queue: (0..6).map(|n| crate::leanback::now_playing::QueueItem { title: format!("Queued song {n}"), artist: artists[n % 6].into() }).collect(),
                    index: 0,
                    shuffle: false,
                    liked: true,
                },
                now_ms(),
            );
            i.core.borrow_mut().show_now_playing();
            i.render();
            shot("5-now");
            true
        });
        match ran {
            None => eprintln!("no display: skipped"),
            Some(false) => eprintln!("no AppState available: skipped"),
            Some(true) => eprintln!("gallery written"),
        }
    }

    /// A player-backed state needs GStreamer and a history database; skip where that is unavailable.
    fn test_state() -> Option<Rc<AppState>> {
        use parking_lot::RwLock;
        let dir = std::env::temp_dir().join(format!("nm-lb-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok()?;
        Some(Rc::new(AppState {
            backend: RwLock::new(None),
            ytm: RwLock::new(None),
            server: RwLock::new(None),
            player: crate::player::Player::new().ok()?,
            history: crate::history::History::open_path(&dir.join("h.sqlite3")).ok()?,
            taste: crate::taste::TasteProfile::open_path(dir.join("t.sqlite3")).ok()?,
            acquire: crate::acquire::AcquireQueue::new(),
            now: Arc::new(RwLock::new(None)),
            cast_devices: RwLock::new(Vec::new()),
            stage_open: Cell::new(false),
            mini_player: Cell::new(false),
        }))
    }
}

#[cfg(test)]
mod server_wait_tests {
    use super::ServerWait;

    #[test]
    fn it_says_so_once_loads_when_a_server_arrives_and_never_loads_unprompted() {
        let w = ServerWait::default();
        assert!(!w.should_load(true), "not waiting: a connected server needs no reload");
        assert!(w.start(), "the first missing server is announced");
        assert!(!w.start() && !w.start(), "and not again while waiting");
        assert!(!w.should_load(false), "still no server: keep waiting");
        assert!(w.should_load(true), "the server arrived: load now");
        w.done();
        assert!(!w.should_load(true), "loaded once, never again");
        assert!(w.start(), "a later disconnect is announced afresh");
    }
}

#[cfg(test)]
mod stage_gallery {
    use super::*;

    /// Draws every scene for a few skies into PNG files (only when `NV_STAGE_GALLERY` names a folder), so the scenes can be
    /// looked at without playing any music.
    #[test]
    fn the_scene_gallery_renders_every_scene_for_every_sky() {
        let Some(dir) = std::env::var_os("NV_STAGE_GALLERY") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bands: Vec<f32> = (0..32).map(|i| { let x = i as f32 / 31.0; (0.85 * (1.0 - x).powf(1.6) + 0.1 * (x * 9.0).sin().abs()).clamp(0.0, 1.0) }).collect();
        for (sky, name) in [(stage::Sky::Clear, "clear"), (stage::Sky::Rain, "rain"), (stage::Sky::Snow, "snow"), (stage::Sky::Storm, "storm"), (stage::Sky::Clear, "art")] {
            for scene in stage::SceneId::ALL {
                let f = stage::Frame { bands: bands.clone(), t: 7.3, beat: 0.6, mood: stage::Mood::Upbeat, tempo: stage::Tempo::Medium, sky, night: false, temp_f: Some(48.0), art: if name == "art" { Some([0.8, 0.12, 0.15]) } else { None }, high_contrast: false, trail: vec![], planes: vec![], map: Default::default(), labels: Default::default(), pins: Default::default(), aspect: 2.0 };
                let mut surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 640, 360).unwrap();
                let cr = gtk::cairo::Context::new(&surface).unwrap();
                draw_prims(&cr, 640.0, 360.0, &stage::render(scene, &f), None);
                drop(cr);
                surface.flush();
                let stride = surface.stride() as usize;
                let data = surface.data().unwrap();
                // Cairo's ARGB32 is BGRA bytes (little endian); write a binary PPM, which ImageMagick converts.
                let mut ppm = format!("P6\n640 360\n255\n").into_bytes();
                for y in 0..360usize {
                    for x in 0..640usize {
                        let i = y * stride + x * 4;
                        ppm.extend_from_slice(&[data[i + 2], data[i + 1], data[i]]);
                    }
                }
                std::fs::write(dir.join(format!("{name}-{scene:?}.ppm")), ppm).unwrap();
                if name == "art" && scene == stage::SceneId::Art {
                    // A synthetic cover (a warm-to-cool gradient with a bright disc) to see the blur.
                    let pb = gtk::gdk_pixbuf::Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, false, 8, 24, 24).unwrap();
                    for y in 0..24 {
                        for x in 0..24 {
                            let d = (((x as f32 - 12.0).powi(2) + (y as f32 - 12.0).powi(2)).sqrt() < 5.0) as u8;
                            let c = |v: i32| v.clamp(0, 255) as u8;
                            pb.put_pixel(x, y, c(220 - x as i32 * 7 + d as i32 * 30), c(60 + y as i32 * 6), c(40 + x as i32 * 8 + d as i32 * 120), 255);
                        }
                    }
                    let mut s2 = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 640, 360).unwrap();
                    let cr2 = gtk::cairo::Context::new(&s2).unwrap();
                    draw_prims(&cr2, 640.0, 360.0, &stage::render(scene, &f), Some(&pb));
                    drop(cr2);
                    s2.flush();
                    let stride = s2.stride() as usize;
                    let data = s2.data().unwrap();
                    let mut ppm = format!("P6\n640 360\n255\n").into_bytes();
                    for y in 0..360usize {
                        for x in 0..640usize {
                            let i = y * stride + x * 4;
                            ppm.extend_from_slice(&[data[i + 2], data[i + 1], data[i]]);
                        }
                    }
                    std::fs::write(dir.join("art-cover.ppm"), ppm).unwrap();
                }
            }
        }
    }

    /// W1072: the stage draws at 720p, 1080p and 4K with the same picture (it is in 0-1 coordinates), and the theme's sizes grow
    /// with the output so type and focus rings stay readable from the sofa.
    #[test]
    fn the_stage_draws_the_same_picture_at_720p_1080p_and_4k_and_the_theme_scales_with_the_output() {
        let bands: Vec<f32> = (0..32).map(|i| 1.0 - i as f32 / 40.0).collect();
        let f = stage::Frame { bands, t: 4.0, beat: 0.4, mood: stage::Mood::Upbeat, tempo: stage::Tempo::Medium, sky: stage::Sky::Clear, night: false, temp_f: Some(55.0), art: None, high_contrast: false, trail: vec![], planes: vec![], map: Default::default(), labels: Default::default(), pins: Default::default(), aspect: 2.0 };
        let mut lit = vec![];
        for (w, h) in [(1280, 720), (1920, 1080), (3840, 2160)] {
            let mut surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, w, h).unwrap();
            let cr = gtk::cairo::Context::new(&surface).unwrap();
            draw_prims(&cr, w as f64, h as f64, &stage::render(stage::SceneId::Bars, &f), None);
            drop(cr);
            surface.flush();
            let stride = surface.stride() as usize;
            let data = surface.data().unwrap();
            // The share of the bottom third that differs from the sky above it: where the bars are drawn.
            let px = |x: usize, y: usize| { let i = y * stride + x * 4; (data[i], data[i + 1], data[i + 2]) };
            let mut bar_cols = 0;
            for x in (0..w as usize).step_by((w as usize / 64).max(1)) {
                if px(x, h as usize - 4) != px(x, h as usize / 10) {
                    bar_cols += 1;
                }
            }
            lit.push(bar_cols);
        }
        assert!(lit.iter().all(|n| *n >= 55), "the bars are drawn across the picture at every size: {lit:?}");
        let sizes: Vec<_> = [(1280, 720), (1920, 1080), (3840, 2160)].iter().map(|(w, h)| ::leanback::metrics::Metrics::for_output(*w, *h)).collect();
        assert!(sizes[0].font_px < sizes[1].font_px && sizes[1].font_px < sizes[2].font_px, "type grows with the output");
        assert!(sizes[0].ring_px >= 3 && sizes[2].ring_px > sizes[0].ring_px, "the focus ring grows and never vanishes");
        assert!(sizes[2].tile_w == 2 * sizes[1].tile_w, "4K is exactly double 1080p");
        for (m, h) in sizes.iter().zip([720, 1080, 2160]) {
            assert!(m.margin_y as f64 >= h as f64 * 0.049, "the overscan margin is 5% of the height at {h}p");
        }
    }
}

/// The Video app's loading spinner, recoloured amber and made larger for the TV, with a caption. `spinning` false holds the ring
/// still and dim (an empty section rather than a wait).
fn waiting_block(text: &str, spinning: bool) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 16);
    b.set_halign(gtk::Align::Center);
    b.set_valign(gtk::Align::Center);
    b.set_vexpand(true);
    b.set_margin_top(80);
    let sp = gtk::Spinner::new();
    sp.add_css_class("lb-amber-spinner");
    if !spinning {
        sp.add_css_class("lb-still");
    }
    sp.set_size_request(88, 88);
    sp.set_spinning(spinning);
    b.append(&sp);
    b.append(&label(text, "lb-dim"));
    b.update_property(&[gtk::accessible::Property::Label(text)]);
    b
}

/// What an Instant Mix answer from the server becomes: the mix to play (the track you were on, if any, leading and not repeated in
/// it), or a toast saying why there is none.
fn mix_message(lead: Option<Track>, answer: anyhow::Result<Vec<Track>>) -> Msg {
    match answer {
        Ok(mut m) if !m.is_empty() => {
            if let Some(t) = lead {
                m.retain(|x| x.id != t.id);
                m.insert(0, t);
            }
            Msg::Mix(m)
        }
        Ok(_) => Msg::Toast("The server has no mix for this".into()),
        Err(e) => Msg::Toast(format!("Could not build a mix: {e:#}")),
    }
}

#[cfg(test)]
mod mix_tests {
    use super::*;

    fn t(id: &str) -> Track {
        Track { id: id.into(), title: id.into(), ..Default::default() }
    }

    #[test]
    fn the_mix_starts_with_the_track_you_were_on_and_does_not_repeat_it() {
        match mix_message(Some(t("a")), Ok(vec![t("x"), t("a"), t("y")])) {
            Msg::Mix(m) => assert_eq!(m.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["a", "x", "y"]),
            _ => panic!("expected a mix"),
        }
        // From a tile there is no lead track: the server's order stands.
        match mix_message(None, Ok(vec![t("x"), t("y")])) {
            Msg::Mix(m) => assert_eq!(m.len(), 2),
            _ => panic!("expected a mix"),
        }
    }

    #[test]
    fn no_mix_or_a_failing_server_gives_a_toast_not_an_empty_queue() {
        assert!(matches!(mix_message(Some(t("a")), Ok(vec![])), Msg::Toast(m) if m.contains("no mix")));
        assert!(matches!(mix_message(None, Err(anyhow::anyhow!("timed out"))), Msg::Toast(m) if m.contains("timed out")));
    }
}
