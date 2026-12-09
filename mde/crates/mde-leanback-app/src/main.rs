//! `mde-leanback`: the set-top Lean Back host window. The GTK layer is thin: it draws the model and sends keys in.
//!
//!   mde-leanback --selftest    headless checks, prints JSON, exit 0 when ok
//!   mde-leanback --windowed    a normal window instead of fullscreen (development)
//!
//! Home shows the rail (Video, Music, Settings, Power). OK opens Video/Music **in-process**.
//! Back opens Sleep / Restart / Power off. Power commands only run in the set-top session (see `power.rs`).

mod adapters;
mod bufcover;
mod card_view;
mod series_view;
mod choice_view;
mod bt_view;
mod breaks;
mod cue;
mod icons;
mod jf;
mod live;
mod live_music;
mod live_preview;
mod media;
mod radio_card;
mod nav_view;
mod playbar_view;
mod stall;
mod autorecord;
mod warmring;
mod cache_widget;
mod nzbget_widget;
mod prowlarr_widget;
mod hero;
mod home_updates;
mod settings_look;
mod discover;
mod hints;
mod clock_view;
mod home_view;
mod cachework;
mod mediamgmt;
mod sync;
mod yt_guide;
mod mpris_host;
mod podcasts;
mod wny_saver;

use adapters::{step_radio, MusicApp, VideoApp, WnyApp};
use live_preview::LivePreview;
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

/// Height of the band at the top of Home that the big clock fills (at 1080 p).
const HOME_CLOCK_BAND: f32 = 330.0;

fn expected_rail() -> &'static [&'static str] {
    &[
        "Movies",
        "TV",
        "Live TV",
        "YouTube",
        "Music",
        "Radio",
        "Podcasts",
        "WNY Now",
    ]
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
    /// Now Playing pill in the status strip (W1143).
    chip: gtk::Label,
    clock: gtk::Label,
    /// The big Home clock (lower right, left of the PIP when it is open).
    big_clock: clock_view::ClockView,
    /// The centre column of Home under the clock: system events, what is new on the server, the Hero's new series.
    updates: Rc<home_updates::HomeUpdates>,
    /// Unread-notification count beside the clock (W1147).
    badge: gtk::Label,
    started: Instant,
    profile: Option<String>,
    /// One pipeline for every input: GTK keys, remotes and gamepads (evdev). De-duplicates a remote that shows up as both.
    hub: RefCell<InputHub>,
    /// The remap file as loaded at start, to tell which raw codes have an action.
    keymap: leanback::action::KeyMap,
    raw: Receiver<Raw>,
    held: RefCell<HashSet<leanback::Action>>,
    /// When Play/Pause went down (ms), until it is released or a long press has returned to the player.
    play_down: Cell<Option<u64>>,
    clock_tick: Cell<u64>,
    /// The Back arrow in the lower left of Home (the navigation icons are not shown there).
    home_back: home_view::BackPill,
    /// Where the Settings list started on the last frame (so it scrolls by the least it can).
    scroll_start: Cell<usize>,
    /// Window into a long hosted list (YouTube rows). Reset when the route changes.
    panel_scroll: Cell<usize>,
    panel_route: RefCell<String>,
    last_state: RefCell<String>,
    /// Messages from privileged actions that finished on a worker thread; shown by the 500 ms timer.
    finished: Arc<Mutex<Vec<String>>>,
    /// The accessibility look's CSS layer on top of the theme, and what it needs to be rebuilt when the look changes.
    idle: RefCell<leanback::idle::Idle>,
    /// A Wi-Fi scan that finished on its worker thread, waiting for the timer to show it.
    scanned: Arc<Mutex<Option<Vec<leanback::host::wifi::Network>>>>,
    kbd: leanback::keyboard_view::KeyboardView,
    win: gtk::ApplicationWindow,
    monitor: Option<(i32, i32)>,
    margins: leanback::host::layout::Margins,
    /// How many list rows fit on this screen.
    visible_rows: usize,
    /// Rows of the Home rail that fit on screen.
    home_rows: usize,
    /// Rows of the dense Settings list.
    settings_rows: usize,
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
    /// The theme provider and which look is installed, so dusk and dawn switch it.
    theme_css: gtk::CssProvider,
    theme_now: Cell<leanback::theme::Theme>,
    marquee_step: Cell<usize>,
    /// Songs liked this session, so the Like key toggles.
    liked: RefCell<std::collections::HashSet<String>>,
    /// The songs still to play after the one on now (an album or an artist's songs).
    music_queue: RefCell<std::collections::VecDeque<nm::leanback::QueuedSong>>,
    /// The song of the queue that is playing (for the Now Playing bar).
    music_now: RefCell<Option<nm::leanback::QueuedSong>>,
    /// Every song of the queue in order (for saving it), and when it was last saved; and where to resume the first song.
    music_all: RefCell<Vec<String>>,
    /// What the queue is ("Hotel California", a playlist, an artist), for the "playing from" line.
    music_source: RefCell<String>,
    queue_saved: Cell<u64>,
    music_seek: Cell<Option<u64>>,
    /// The Jellyfin movie or episode playing: what to show in the bar, and when progress was last reported.
    jf_now: RefCell<Option<jf::Ready>>,
    jf_reported: Cell<u64>,
    /// Where to resume, applied once the player knows how long the film is.
    jf_resume: Cell<Option<u64>>,
    /// The last position seen for the film that is playing, for the "stopped" report.
    jf_last_pos: Cell<u64>,
    metrics: leanback::metrics::Metrics,
    /// In-process Video + Music GStreamer pipelines + speaker arbiter.
    media: HostMedia,
    /// WNY tour stop captions for the screensaver.
    tour_saver: RefCell<TourSaver>,
    /// Live TV timeline paint (paired with [`live::LiveSlot`]).
    live_view: RefCell<Option<leanback::guide_view::TimelineView>>,
    /// Muted corner preview over the guide slot (W853).
    live_preview: LivePreview,
    /// Full-screen main video surface (Tune / Playback).
    video_pic: gtk::Picture,
    /// The Now Playing chip has the focus (Up from the top of Home).
    chip_focused: Cell<bool>,
    /// Queue-options row while the chip menu is open (`None` when it is closed).
    chip_menu: Cell<Option<usize>>,
    notes: RefCell<leanback::notify::Notifications>,
    /// Open notification list, and which row is focused.
    notes_open: Cell<Option<usize>>,
    /// WNY Now tour canvas. Held so the tour keeps running while that screen is open.
    wny_page: RefCell<Option<nv::ui::WnyPage>>,
    /// System volume (PipeWire, 5% steps) and the bar that shows it. Same controller the desktop apps use.
    volume: RefCell<leanback::volume::VolumeController<leanback::volume::Wpctl>>,
    osd: leanback::osd_view::OsdView,
    /// Full-screen buffering cover: fades, steps, and the percent, as on the desktop.
    buf: bufcover::BufCover,
    /// The full-screen Radio card: history of past tracks and the last stream title seen.
    radio: RefCell<radio_card::RadioState>,
    /// True while the full-screen Radio card is up (the Now Playing pill would sit on top of it).
    radio_full: Cell<bool>,
    /// The YouTube video playing from the guide: (channel id, video id), so the next one on that channel can follow it.
    yt_now: RefCell<Option<(String, String)>>,
    /// While a commercial is covering a YouTube load: when it started (ms), and the resolved video waiting for it to be a fair length.
    ad_cover: Cell<Option<u64>>,
    yt_pending: RefCell<Option<String>>,
    /// The next video was already resolved for this one.
    yt_prefetched: RefCell<Option<String>>,
    /// Videos skipped in a row because they would not load.
    yt_skips: Cell<u8>,
    /// What is still to play in the current break (ident, bumper, ads, ... or the outro), and whether the outro has been queued.
    break_queue: RefCell<std::collections::VecDeque<breaks::Item>>,
    break_outro: Cell<bool>,
    /// A Live TV stream waiting for the channel-change stinger and ident to finish.
    live_pending: RefCell<Option<String>>,
    /// A film or episode waiting for the stinger and ident that lead into it.
    jf_pending: RefCell<Option<jf::Ready>>,
    /// "You already have this film": the question on screen (if any), and the view that draws it.
    choice: RefCell<Option<LocalChoice>>,
    choice_view: choice_view::ChoiceView,
    /// The Bluetooth screen's painter and, while that screen is open, the running bluetoothctl.
    bt_view: bt_view::BtView,
    bt_session: RefCell<Option<leanback::host::btsession::BtSession>>,
    /// Battery watch: a look at the Bluetooth devices every five minutes (a worker), what it found, what was already announced.
    bt_found: Arc<Mutex<Option<Vec<leanback::host::bluetooth::Device>>>>,
    bt_warned: RefCell<HashSet<String>>,
    bt_checked: Cell<Option<Instant>>,
    navbar: nav_view::NavBar,
    cache_widget: cache_widget::CacheWidget,
    prowlarr_widget: prowlarr_widget::ProwlarrWidget,
    nzbget_widget: nzbget_widget::NzbgetWidget,
    /// The viewer asked for the caching widget (Stop when nothing plays); consumed by the next update.
    cache_called: Cell<bool>,
    /// The disk figures, read at most every ten seconds: (when, total, free, cached).
    disk_seen: RefCell<(u64, Option<(u64, u64, u64)>)>,
    mini: nav_view::MiniPlayer,
    /// The pages' container: it gives up the right third while the player column shows.
    page_root: gtk::Box,
    /// Holds the pages so they can be scaled into the left two thirds while the player column shows.
    page_host: gtk::Fixed,
    page_size: (i32, i32),
    page_fit: std::cell::Cell<i32>,
    /// The page the playing queue was started from (to return to it from the mini player).
    music_page: RefCell<Option<String>>,
    /// MBO Classic is tuned: what is left of the stretch, and the clip on now (for the bar).
    classic: Cell<bool>,
    classic_queue: RefCell<std::collections::VecDeque<breaks::Item>>,
    classic_now: RefCell<Option<breaks::Item>>,
    /// The playback bar: when it is open, its view and the next-up lookup (cached per video).
    bar: RefCell<leanback::playbar::BarState>,
    bar_view: playbar_view::PlayBarView,
    bar_next: RefCell<(String, Option<leanback::playbar::NextUp>)>,
}

fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// The "more above / below" cue the lists show when they scroll.
fn load_art(url: Option<&str>, pic: &gtk::Picture) {
    let Some(url) = url.filter(|u| !u.is_empty()) else { return };
    // A picture already on disk (a channel avatar) loads straight from its file.
    if let Some(path) = url.strip_prefix("file://") {
        pic.set_filename(Some(path));
        return;
    }
    let cache = mde_media_core::imaging::ImageCache::shared("mde-leanback", "MDELeanback/2026");
    if let Some(path) = cache.cached(url) {
        pic.set_filename(Some(path));
        return;
    }
    let url = url.to_string();
    let weak = pic.downgrade();
    nv::ui::bg(
        move || mde_media_core::imaging::ImageCache::shared("mde-leanback", "MDELeanback/2026").fetch(&url).ok(),
        move |path| {
            if let (Some(pic), Some(path)) = (weak.upgrade(), path) {
                pic.set_filename(Some(path));
            }
        },
    );
}

/// Cards are a fixed size, so a row never changes shape as the focus moves; the window of visible cards slides so the focused
/// card stays on screen with a neighbour or two either side. The focused card has a ring, and the row says where it is in the list.
/// Width of the text beside a poster.
const POSTER_TEXT: i32 = 190;

/// The shape of the cards in a shelf: wide (16:9), square, or a tall movie poster.
#[derive(Clone, Copy, PartialEq)]
enum CardShape {
    Wide,
    Square,
    Poster,
}

/// Width, height and how many cards fit across. Posters are 2:3 and at most three across (a poster and its text is about 420 px, three fill a 1080p panel), so the TV page stays calm and each
/// show reads as its poster.
fn card_size(shape: CardShape) -> (i32, i32, usize) {
    match shape {
        CardShape::Wide => (300, 168, 4),
        CardShape::Square => (210, 210, 5),
        CardShape::Poster => (180, 270, 3),
    }
}

fn paint_shelves(panel: &gtk::Box, shelves: &[leanback::screen::Shelf], shape: CardShape) {
    let (w, h, visible) = card_size(shape);
    let focused_row = shelves.iter().position(|s| s.focus.is_some()).unwrap_or(0);
    let has_hero = shelves.first().is_some_and(|s| s.title == hero::TITLE);
    // Posters are tall: the focused shelf and the next one fit, not three rows. With a Hero, the first shelf shows under it.
    let (from, to) = if shape == CardShape::Poster {
        let from = if has_hero && focused_row <= 1 { 0 } else { focused_row };
        (from, (from + 2).min(shelves.len()))
    } else { (focused_row.saturating_sub(1), (focused_row + 2).min(shelves.len())) };
    for shelf in shelves.iter().skip(from).take(to.saturating_sub(from)) {
        if shelf.title == hero::TITLE {
            paint_hero(panel, shelf);
            continue;
        }
        let n = shelf.cards.len();
        // A shelf that is only a notice ("No video server is set up"): one calm panel instead of an empty poster plate.
        if shape == CardShape::Poster && n == 1 && shelf.cards[0].art_url.as_deref().map_or(true, str::is_empty) && shelf.cards[0].play.is_none() {
            let c = &shelf.cards[0];
            let box_ = gtk::Box::new(gtk::Orientation::Vertical, 10);
            box_.add_css_class("lb-empty-state");
            box_.set_halign(gtk::Align::Start);
            box_.set_margin_top(24);
            let msg = gtk::Label::builder().label(&c.title).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).max_width_chars(46).build();
            msg.add_css_class("lb-heading");
            box_.append(&msg);
            if !c.subtitle.is_empty() {
                let sub = gtk::Label::builder().label(&c.subtitle).xalign(0.0).wrap(true).max_width_chars(52).build();
                sub.add_css_class("lb-home-blurb");
                box_.append(&sub);
            }
            panel.append(&box_);
            continue;
        }
        let focus = shelf.focus.unwrap_or(0).min(n.saturating_sub(1));
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        head.set_margin_top(10);
        head.set_margin_bottom(6);
        head.set_margin_start(8);
        let title = gtk::Label::builder().label(&shelf.title).xalign(0.0).build();
        title.add_css_class("lb-heading");
        title.add_css_class("lb-shelf-title");
        head.append(&title);
        if n > visible && shelf.focus.is_some() {
            let pos = gtk::Label::builder().label(format!("{} of {n}", focus + 1)).xalign(0.0).build();
            pos.add_css_class("lb-dim");
            pos.add_css_class("lb-shelf-pos");
            pos.set_valign(gtk::Align::Center);
            head.append(&pos);
        }
        panel.append(&head);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, if shape == CardShape::Poster { 28 } else { 12 });
        row.set_halign(gtk::Align::Start);
        row.set_margin_bottom(10);
        // Slide the window only as far as needed to keep the focus inside it, with two cards of context before it.
        let start = focus.saturating_sub(2).min(n.saturating_sub(visible));
        let end = (start + visible).min(n);
        for (i, card) in shelf.cards.iter().enumerate().skip(start).take(end.saturating_sub(start)) {
            let tile = gtk::Box::new(gtk::Orientation::Vertical, 6);
            tile.set_size_request(w + 22, -1);
            tile.set_hexpand(false);
            tile.set_halign(gtk::Align::Start);
            tile.add_css_class("lb-card");
            if shelf.focus == Some(i) {
                tile.add_css_class("lb-card-focus");
                tile.add_css_class("lb-row-focused");
            }
            let pic = gtk::Picture::new();
            pic.set_size_request(w, h);
            pic.set_hexpand(false);
            pic.set_halign(gtk::Align::Start);
            pic.set_content_fit(gtk::ContentFit::Cover);
            pic.set_can_shrink(true);
            pic.set_overflow(gtk::Overflow::Hidden);
            pic.add_css_class("lb-card-art");
            load_art(card.art_url.as_deref(), &pic);
            // Status: a coloured badge on the art, a bar under it, and Watched art dimmed.
            if let (Some(icon), Some(colour)) = (icons::for_status(card.status), card.status.colour()) {
                let over = gtk::Overlay::new();
                over.set_child(Some(&pic));
                let chip = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                chip.add_css_class("lb-status-chip");
                chip.set_halign(gtk::Align::Start);
                chip.set_valign(gtk::Align::Start);
                chip.set_margin_start(8);
                chip.set_margin_top(8);
                chip.append(&icons::picture(icon, 22, colour));
                if let leanback::status::CardStatus::InProgress(_) = card.status {
                    let t = gtk::Label::new(None);
                    t.set_markup(&format!("<span foreground=\"{colour}\" weight=\"bold\">{}</span>", card.status.label()));
                    chip.append(&t);
                }
                // The chip sits under the picture, in the free space below the poster, so it never covers the art.
                chip.set_margin_start(0);
                chip.set_margin_top(8);
                add_count_badge(&over, card.badge.as_deref());
                if card.status == leanback::status::CardStatus::Watched {
                    pic.set_opacity(0.55);
                }
                tile.append(&over);
                let bar = gtk::ProgressBar::new();
                bar.add_css_class(match card.status {
                    leanback::status::CardStatus::New => "lb-bar-new",
                    leanback::status::CardStatus::InProgress(_) => "lb-bar-progress",
                    _ => "lb-bar-watched",
                });
                bar.set_fraction(match card.status {
                    leanback::status::CardStatus::InProgress(p) => p as f64 / 100.0,
                    _ => 1.0,
                });
                bar.set_size_request(w, 6);
                bar.set_halign(gtk::Align::Start);
                tile.append(&bar);
                tile.append(&chip);
            } else if card.badge.is_some() {
                let over = gtk::Overlay::new();
                over.set_child(Some(&pic));
                add_count_badge(&over, card.badge.as_deref());
                tile.append(&over);
            } else {
                tile.append(&pic);
            }
            if shape == CardShape::Poster {
                // The poster with its details beside it, so four across fill the page instead of leaving it empty.
                let words = gtk::Box::new(gtk::Orientation::Vertical, 8);
                words.set_valign(gtk::Align::Start);
                words.set_size_request(POSTER_TEXT, -1);
                words.set_margin_start(6);
                words.set_margin_top(6);
                let name = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).ellipsize(gtk::pango::EllipsizeMode::End).lines(2).max_width_chars(22).build();
                name.set_markup(&format!("<span weight=\"bold\" size=\"large\" foreground=\"#ffffff\">{}</span>", gtk::glib::markup_escape_text(&card.title)));
                words.append(&name);
                if !card.subtitle.is_empty() {
                    let sub = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(24).build();
                    sub.set_markup(&format!("<span foreground=\"#ffb347\">{}</span>", gtk::glib::markup_escape_text(&card.subtitle)));
                    words.append(&sub);
                }
                if !card.facts.is_empty() {
                    let facts = gtk::Label::builder().label(&card.facts).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).ellipsize(gtk::pango::EllipsizeMode::End).lines(2).max_width_chars(26).build();
                    facts.add_css_class("lb-dim");
                    words.append(&facts);
                }
                if !card.blurb.is_empty() {
                    let blurb = gtk::Label::builder().label(&card.blurb).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).ellipsize(gtk::pango::EllipsizeMode::End).lines(6).max_width_chars(28).build();
                    blurb.add_css_class("lb-dim");
                    words.append(&blurb);
                }
                let both = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                both.add_css_class("lb-poster-pair");
                if shelf.focus != Some(i) {
                    both.add_css_class("lb-poster-idle");
                }
                both.set_halign(gtk::Align::Start);
                both.append(&tile);
                both.append(&words);
                row.append(&both);
                continue;
            }
            let chars = (w / 19).max(9);
            let name = gtk::Label::builder().label(&card.title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).width_chars(chars).max_width_chars(chars).build();
            tile.append(&name);
            let sub = gtk::Label::builder().label(&card.subtitle).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).width_chars(chars).max_width_chars(chars).build();
            sub.add_css_class("lb-dim");
            tile.append(&sub);
            row.append(&tile);
        }
        panel.append(&row);
    }
}

/// The Hero banner: the show's poster, what it is and when it premieres, its synopsis, and the keys. The first card is the one shown.
fn paint_hero(panel: &gtk::Box, shelf: &leanback::screen::Shelf) {
    let Some(card) = shelf.cards.first() else { return };
    let tvdb = card.play.as_deref().and_then(|p| p.strip_prefix(hero::PLAY_PREFIX)).unwrap_or("");
    let all = hero::shows();
    let pos = all.iter().position(|s| s.tvdb == tvdb).map(|i| i + 1).unwrap_or(1);
    let blurb = hero::get(tvdb).map(|s| s.summary).unwrap_or_default();

    let frame = gtk::Box::new(gtk::Orientation::Horizontal, 20);
    frame.add_css_class("lb-hero");
    if shelf.focus.is_some() {
        frame.add_css_class("lb-hero-focus");
    }
    frame.set_halign(gtk::Align::Fill);
    frame.set_hexpand(true);
    frame.set_margin_end(24);
    frame.set_margin_bottom(12);

    let plate = gtk::Overlay::new();
    plate.set_size_request(150, 225);
    plate.set_overflow(gtk::Overflow::Hidden);
    plate.add_css_class("lb-tuner-plate");
    let mark = gtk::Label::builder().label(tuner_mark(&card.title)).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
    mark.add_css_class("lb-tuner-mark");
    plate.set_child(Some(&mark));
    if card.art_url.as_deref().is_some_and(|u| !u.is_empty()) {
        let pic = gtk::Picture::new();
        pic.set_size_request(150, 225);
        pic.set_content_fit(gtk::ContentFit::Cover);
        pic.set_can_shrink(true);
        load_art(card.art_url.as_deref(), &pic);
        plate.add_overlay(&pic);
    }
    frame.append(&plate);

    let words = gtk::Box::new(gtk::Orientation::Vertical, 8);
    words.set_valign(gtk::Align::Center);
    words.set_hexpand(true);
    let year = chrono::Local::now().format("%Y");
    let kicker = gtk::Label::builder().label(format!("NEW IN {year}  \u{b7}  {pos} OF {}", all.len().max(pos))).xalign(0.0).build();
    kicker.add_css_class("lb-hero-kicker");
    words.append(&kicker);
    let title = gtk::Label::builder().xalign(0.0).wrap(true).ellipsize(gtk::pango::EllipsizeMode::End).lines(2).max_width_chars(40).build();
    title.set_markup(&format!("<span size=\"xx-large\" weight=\"bold\" foreground=\"#ffffff\">{}</span>", gtk::glib::markup_escape_text(&card.title)));
    words.append(&title);
    let when = gtk::Label::builder().label(&card.subtitle).xalign(0.0).build();
    when.set_markup(&format!("<span size=\"large\" foreground=\"#ffb347\">{}</span>", gtk::glib::markup_escape_text(&card.subtitle)));
    words.append(&when);
    if !blurb.is_empty() {
        let b = gtk::Label::builder().label(&blurb).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).ellipsize(gtk::pango::EllipsizeMode::End).lines(4).max_width_chars(64).build();
        b.add_css_class("lb-dim");
        words.append(&b);
    }
    if let Some(problem) = hero::problem() {
        let p = gtk::Label::builder().label(&problem).xalign(0.0).build();
        p.add_css_class("lb-heading");
        words.append(&p);
    }
    words.append(&hints::label("OK  Details   Green  Add to Sonarr   Left/Right  Next show   Down  The shelves"));
    frame.append(&words);
    panel.append(&frame);
}

/// The amber unwatched-count pill in a poster's top-right corner.
fn add_count_badge(over: &gtk::Overlay, badge: Option<&str>) {
    if let Some(text) = badge {
        let l = gtk::Label::new(Some(text));
        l.add_css_class("lb-count-badge");
        l.set_halign(gtk::Align::End);
        l.set_valign(gtk::Align::Start);
        l.set_margin_end(8);
        l.set_margin_top(8);
        over.add_overlay(&l);
    }
}

/// Two letters, stable for the station, so a list with no artwork still reads as a dial.
fn tuner_mark(name: &str) -> String {
    let parts: Vec<&str> = name.split_whitespace().filter(|w| w.chars().any(|c| c.is_alphanumeric())).collect();
    let letter = |w: &str| w.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    match parts.as_slice() {
        [a, b, ..] => format!("{}{}", letter(a), letter(b)),
        [a] => {
            let mut chars = a.chars().filter(|c| c.is_alphanumeric());
            let first = chars.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            let second = chars.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            format!("{first}{second}")
        }
        _ => "•".into(),
    }
}

fn tuner_tint(name: &str) -> &'static str {
    const TINTS: [&str; 8] = ["lb-tuner-c0", "lb-tuner-c1", "lb-tuner-c2", "lb-tuner-c3", "lb-tuner-c4", "lb-tuner-c5", "lb-tuner-c6", "lb-tuner-c7"];
    let h = name.bytes().fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
    TINTS[(h as usize) % TINTS.len()]
}

fn more_cue(up: bool) -> gtk::Label {
    let l = gtk::Label::builder().label(if up { "\u{25B2} more" } else { "\u{25BC} more" }).xalign(0.0).build();
    l.add_css_class("lb-dim");
    l
}

/// A rail or menu row with its Carbon icon (24 px at 1080p, in the accent colour) beside the label.
/// The question asked before a streamed film that is also on the household's server.
struct LocalChoice {
    title: String,
    local: jf::LocalFilm,
    /// The channel to tune if the stream is chosen.
    channel: String,
    selected: usize,
}

/// The rail's entries with a gap between groups; Search and Set up (the last group) are drawn quietly.
fn rail_entry(label: &str, prev: Option<&str>, focused: bool, scale: f64) -> gtk::Box {
    let wrap = gtk::Box::new(gtk::Orientation::Vertical, 0);
    if let Some(p) = prev {
        if leanback::host::home::rail_group(p) != leanback::host::home::rail_group(label) {
            let gap = gtk::Box::new(gtk::Orientation::Vertical, 0);
            gap.set_height_request((8.0 * scale).round() as i32);
            wrap.append(&gap);
            let rule = gtk::Box::new(gtk::Orientation::Vertical, 0);
            rule.add_css_class("lb-home-rail-rule");
            wrap.append(&rule);
        }
    }
    let r = rail_row(label, focused, scale);
    if leanback::host::home::rail_group(label) == 4 && !focused {
        r.set_opacity(0.5);
    }
    wrap.append(&r);
    wrap
}

fn rail_row(label: &str, focused: bool, scale: f64) -> gtk::Widget {
    let text = leanback::host::home::rail_display(label);
    let Some(icon) = icons::for_label(label) else { return row(text, focused).upcast() };
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    b.add_css_class("lb-menu-item");
    if focused {
        b.add_css_class("lb-focused");
    }
    // Not hexpand: an expanding label would make the whole rail compete with the panel for width.
    b.set_hexpand(false);
    b.append(&icons::picture(icon, (30.0 * scale).round() as i32, icons::ACCENT));
    let l = gtk::Label::builder().label(text).xalign(0.0).hexpand(false).ellipsize(gtk::pango::EllipsizeMode::End).build();
    b.append(&l);
    b.upcast()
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

    /// Keep the Bluetooth session and screen in step: while the screen is on top, a bluetoothctl runs, what it said goes to the
    /// screen, the screen's commands go to it, and the screen is painted; when the screen is left, the session ends (scan off).
    fn sync_bluetooth(&self) {
        if !self.tv.borrow().bluetooth_on_top() {
            if self.bt_session.borrow_mut().take().is_some() {
                eprintln!("mde-leanback: bluetooth session closed");
            }
            self.bt_view.hide();
            return;
        }
        if self.bt_session.borrow().is_none() {
            match leanback::host::btsession::BtSession::start() {
                Some(s) => *self.bt_session.borrow_mut() = Some(s),
                None => {
                    self.tv.borrow_mut().bluetooth_event(leanback::host::bluetooth::Event::NoAdapter);
                }
            }
        }
        for _ in 0..4 {
            let events = self.bt_session.borrow().as_ref().map(|s| s.drain()).unwrap_or_default();
            for e in events {
                self.tv.borrow_mut().bluetooth_event(e);
            }
            let cmds = self.tv.borrow_mut().take_bluetooth_cmds();
            if cmds.is_empty() {
                break;
            }
            if let Some(s) = self.bt_session.borrow().as_ref() {
                s.run(cmds);
            }
        }
        if let Some(v) = self.tv.borrow().bluetooth_view() {
            self.bt_view.show(&v);
        }
    }

    /// Low batteries on connected remotes, controllers and headphones are announced even when the Bluetooth screen is closed: a
    /// look every five minutes on a worker (the first one a minute after start), one toast per device until it has been charged.
    fn watch_bluetooth_batteries(&self) {
        let due = self.bt_checked.get().is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(300));
        if due && self.bt_session.borrow().is_none() {
            self.bt_checked.set(Some(Instant::now()));
            let out = self.bt_found.clone();
            std::thread::spawn(move || {
                if let leanback::host::bluetooth::Event::Snapshot(a, d) = leanback::host::btsession::snapshot() {
                    if a.present && a.powered {
                        if let Ok(mut o) = out.lock() {
                            *o = Some(d);
                        }
                    }
                }
            });
        }
        let found = self.bt_found.lock().ok().and_then(|mut f| f.take());
        if let Some(devices) = found {
            let msgs = leanback::host::bluetooth::low_battery(&devices, &mut self.bt_warned.borrow_mut());
            for m in msgs {
                self.say(&m);
            }
        }
    }

    fn say(&self, msg: &str) {
        self.status.set_text(msg);
        self.status_at.set(self.now_ms());
    }

    /// yt-dlp on a worker, then the UI timer starts the pipeline. Failures stay on the status line.
    /// OK on a programme in the YouTube guide: play that video, and remember which channel it was on so the next one follows.
    fn play_youtube_from_guide(&self, channel: &str, video: &str) {
        *self.yt_now.borrow_mut() = Some((channel.to_string(), video.to_string()));
        let fx = self.tv.borrow_mut().open_app_route(AppId::Video, Route::Other(format!("youtube:watch:{video}")));
        self.run_effects(fx);
    }

    /// MBO Classic: play the next clip of the endless stretch, planning a new stretch when it runs out. False when there is nothing to play.
    fn next_classic(&self) -> bool {
        for _ in 0..3 {
            if self.classic_queue.borrow().is_empty() {
                let (nat_dir, tr_dir) = (breaks::nature_dir(), breaks::transitions_dir());
                let plan = breaks::plan_channel(&tr_dir, &breaks::transitions_in(&tr_dir), &nat_dir, &breaks::nature_in(&nat_dir), breaks::seed_now());
                *self.classic_queue.borrow_mut() = plan.into();
            }
            let item = self.classic_queue.borrow_mut().pop_front();
            let Some(item) = item else { return false };
            if self.media.play_video(&format!("file://{}", item.path.display()), false).is_ok() {
                self.media.announce(&item.title, "MBO Nature");
                *self.classic_now.borrow_mut() = Some(item);
                return true;
            }
        }
        false
    }

    /// Play one clip of a break; false when it could not be played.
    fn play_break_item(&self, item: &breaks::Item) -> bool {
        // What the viewer asked for keeps its name on the Now Playing chip through the ident and the nature clip.
        let (title, subtitle) = self.media.chip_lines();
        if self.media.play_video(&format!("file://{}", item.path.display()), false).is_err() {
            return false;
        }
        if !title.is_empty() && title != "Video" && title != "Live TV" {
            self.media.announce(&title, &subtitle);
        }
        self.ad_cover.set(Some(self.now_ms()));
        let line = match item.kind {
            breaks::Kind::Nature => "Your video is loading".to_string(),
            breaks::Kind::Ident => item.title.clone(),
        };
        self.say(&line);
        true
    }

    /// Play the next clip in the break queue; false when the queue is empty or nothing would play.
    fn next_break_item(&self) -> bool {
        loop {
            let item = self.break_queue.borrow_mut().pop_front();
            match item {
                Some(i) => {
                    if self.play_break_item(&i) {
                        return true;
                    }
                }
                None => return false,
            }
        }
    }

    fn begin_youtube(&self, id: &str) {
        self.classic.set(false);
        *self.jf_pending.borrow_mut() = None;
        *self.jf_now.borrow_mut() = None;
        self.break_queue.borrow_mut().clear();
        self.break_outro.set(false);
        self.bar.borrow_mut().raise(self.now_ms(), leanback::playbar::Raise::Event);
        let (title, channel) = yt_guide::describe(id).unwrap_or_else(|| ("YouTube".to_string(), id.to_string()));
        self.media.announce(&title, &channel);
        self.video_pic.set_visible(true);
        let queue = self.finished.clone();
        // Already resolved (the next video was prefetched, or this one was played before): start at once, no wait to cover.
        if let Some(msg) = media::youtube_ready_message(id) {
            // Nothing to wait for, so no clip: a clip is only there to cover loading.
            if let Ok(mut q) = queue.lock() {
                q.push(msg);
            }
            return;
        }
        // Not ready: a break covers the wait while the video is resolved: the ident, then a nature clip.
        {
            let (nat_dir, tr_dir) = (breaks::nature_dir(), breaks::transitions_dir());
            let plan = if breaks::enabled() { breaks::plan_break(&tr_dir, &breaks::transitions_in(&tr_dir), &nat_dir, &breaks::nature_in(&nat_dir), breaks::seed_now()) } else { Vec::new() };
            *self.break_queue.borrow_mut() = plan.into();
            if !self.next_break_item() {
                self.say("Loading YouTube\u{2026}");
            }
        }
        tracing::info!(%id, "resolving YouTube");
        let id = id.to_string();
        std::thread::spawn(move || {
            let msg = match media::resolve_youtube(&id) {
                Ok((video, audio, live, title)) => {
                    let body = serde_json::json!({ "video": video, "audio": audio, "live": live, "title": title });
                    format!("YTJSON:{body}")
                }
                Err(e) => {
                    tracing::warn!(%id, error = %e, "YouTube resolve failed");
                    format!("YouTube: {e}")
                }
            };
            if let Ok(mut q) = queue.lock() {
                q.push(msg);
            }
        });
    }

    /// Hand a resolved YouTube video (the `YTJSON:` body) to the player.
    fn start_youtube(&self, body: &str) {
        self.yt_skips.set(0);
        self.ad_cover.set(None);
        self.break_queue.borrow_mut().clear();
        self.bar.borrow_mut().raise(self.now_ms(), leanback::playbar::Raise::Event);
        *self.yt_pending.borrow_mut() = None;
        match serde_json::from_str::<serde_json::Value>(body) {
            Ok(v) => {
                let video = v.get("video").and_then(|s| s.as_str()).unwrap_or("");
                let audio = v.get("audio").and_then(|s| s.as_str()).unwrap_or("");
                let title = self.yt_title().unwrap_or_else(|| v.get("title").and_then(|s| s.as_str()).unwrap_or("YouTube").to_string());
                let live = v.get("live").and_then(|s| s.as_bool()).unwrap_or(false);
                match self.media.play_youtube_urls(video, audio, &title, live) {
                    Ok(m) => {
                        self.video_pic.set_visible(true);
                        self.say(&m);
                    }
                    Err(e) => self.say(&e),
                }
                self.render();
            }
            Err(e) => self.say(&format!("YouTube failed: {e}")),
        }
    }

    /// The video would not load (a stream that has not started, removed, blocked): move on to the next on its channel so the viewer
    /// is never left on nature clips. After a few failures in a row, stop and say so.
    fn youtube_failed(&self, why: &str) {
        let current = self.yt_now.borrow().clone();
        let Some((channel, video)) = current else { return };
        self.yt_skips.set(self.yt_skips.get() + 1);
        if self.yt_skips.get() <= 4 {
            if let Some((next, title)) = yt_guide::next_after(&channel, &video) {
                *self.yt_now.borrow_mut() = Some((channel, next.clone()));
                self.say(&format!("Skipping a video that will not play. Next: {title}"));
                self.begin_youtube(&next);
                return;
            }
        }
        self.ad_cover.set(None);
        self.yt_skips.set(0);
        *self.yt_now.borrow_mut() = None;
        let _ = self.media.stop_active();
        self.say(&format!("{why}. Going back to the guide"));
        if self.tv.borrow().top().route() == Route::Playback {
            let fx = self.tv.borrow_mut().handle(leanback::Action::Back, self.now_ms());
            self.run_effects(fx);
        }
        self.render();
    }

    /// The title of the video playing from the guide.
    fn yt_title(&self) -> Option<String> {
        let (_, video) = self.yt_now.borrow().clone()?;
        yt_guide::describe(&video).map(|(t, _)| t)
    }

    /// The video ended (or an ad did). A commercial covering a load is followed by the video (or another ad while it still loads);
    /// a finished video is followed by the next one on its channel, so playback never stops.
    /// Playback is over: if the player screen is still showing, go back to where the viewer came from.
    fn leave_finished_playback(&self) {
        if self.tv.borrow().top().route() == Route::Playback {
            let fx = self.tv.borrow_mut().handle(leanback::Action::Back, self.now_ms());
            self.run_effects(fx);
        }
    }

    fn on_video_end(&self) {
        // MBO Classic never ends: on to the next clip while it is still the tuned channel.
        if self.classic.get() {
            if self.tv.borrow().top().route() == Route::Playback {
                self.next_classic();
            } else {
                self.classic.set(false);
            }
            return;
        }
        if self.ad_cover.get().is_some() {
            // The rest of the break first.
            if self.next_break_item() {
                return;
            }
            if self.start_live_pending() || self.start_jf_pending() {
                return;
            }
            let pending = self.yt_pending.borrow_mut().take();
            match pending {
                Some(body) => {
                    // The video is ready: it starts the moment the current clip ends.
                    self.break_outro.set(true);
                    self.start_youtube(&body);
                }
                None => {
                    // Still loading: another nature clip.
                    let nat_dir = breaks::nature_dir();
                    if let Some(item) = breaks::pick_nature(&nat_dir, &breaks::nature_in(&nat_dir), breaks::seed_now()) {
                        self.play_break_item(&item);
                    }
                }
            }
            return;
        }
        let Some((channel, video)) = self.yt_now.borrow().clone() else {
            media::log_stall(&format!("video ended: jf_now={:?} autoplay_next={}", self.jf_now.borrow().as_ref().map(|r| (r.title.clone(), r.series.clone())), nv::settings::Settings::load().autoplay_next));
            // A film or episode (or anything else) that reached its end with nothing after it: it is over, so the pill goes.
            if let Some(r) = self.jf_now.borrow_mut().take() {
                let at = r.runtime_secs.max(self.jf_last_pos.get());
                let series = r.series.clone();
                std::thread::spawn(move || jf::report(&r, at, jf::Report::Stop));
                // Q16: with "autoplay next" on, an episode rolls into the next one on the server (missing ones are skipped); with it
                // off, playback ends and the series page is back with the next episode ready.
                if let (Some(series), true) = (series, nv::settings::Settings::load().autoplay_next) {
                    let mut it = series.split('|');
                    let (sid, s, n) = (it.next().unwrap_or("").to_string(), it.next().and_then(|x| x.parse().ok()).unwrap_or(0u32), it.next().and_then(|x| x.parse().ok()).unwrap_or(0u32));
                    let done = self.finished.clone();
                    self.say("Next episode\u{2026}");
                    std::thread::spawn(move || {
                        let msg = match jf::next_ready(&sid, s, n) {
                            Ok(Some(r)) => r.to_message(),
                            Ok(None) => "JFEND:That was the last episode".to_string(),
                            Err(e) => format!("JFEND:{e}"),
                        };
                        if let Ok(mut q) = done.lock() {
                            q.push(msg);
                        }
                    });
                    return;
                }
            }
            self.media.stop_active();
            self.leave_finished_playback();
            self.render();
            return;
        };
        if self.tv.borrow().top().route() != Route::Playback {
            return;
        }
        if let Some((next, title)) = yt_guide::next_after(&channel, &video) {
            *self.yt_now.borrow_mut() = Some((channel, next.clone()));
            self.say(&format!("Next: {title}"));
            self.begin_youtube(&next);
        } else {
            // The last video of the channel: playback is over.
            *self.yt_now.borrow_mut() = None;
            self.media.stop_active();
            self.leave_finished_playback();
            self.render();
        }
    }

    /// While a video plays: resolve the next one on its channel shortly before the end so it starts with no wait.
    fn prefetch_next_youtube(&self) {
        let Some((channel, video)) = self.yt_now.borrow().clone() else { return };
        if self.ad_cover.get().is_some() || self.media.video_remaining().is_none_or(|r| r > 75.0) {
            return;
        }
        let Some((next, _)) = yt_guide::next_after(&channel, &video) else { return };
        if self.yt_prefetched.borrow().as_deref() == Some(next.as_str()) {
            return;
        }
        *self.yt_prefetched.borrow_mut() = Some(next.clone());
        std::thread::spawn(move || {
            let _ = media::resolve_youtube(&next);
        });
    }

    /// Resolve a Pluto channel id, play it on the main surface, and push Playback above the guide.
    fn tune_live(&self, channel_id: &str) -> Result<String, String> {
        self.tune_live_ask(channel_id, false)
    }

    /// The programme on air now on this channel when it is a film you also have on your server.
    fn local_for_channel(&self, channel_id: &str) -> Option<(String, jf::LocalFilm)> {
        let guide = live::LiveSlot::with(|s| s.guide.clone())?;
        let g = guide.borrow();
        if g.focused_channel().map(|c| c.id.as_str()) != Some(channel_id) {
            return None;
        }
        let p = g.focused_programme()?;
        let now = chrono::Utc::now().timestamp();
        if !(p.start <= now && now < p.end) || (p.end - p.start) / 60 < nv::lb::guide_src::FILM_SLOT_MIN as i64 {
            return None;
        }
        jf::local_copy(&p.title, None).map(|f| (p.title.clone(), f))
    }

    /// Tune a Live channel. With `ask`, a film that is also on your server first asks which copy to play.
    fn tune_live_ask(&self, channel_id: &str, ask: bool) -> Result<String, String> {
        if ask {
            if let Some((title, local)) = self.local_for_channel(channel_id) {
                *self.choice.borrow_mut() = Some(LocalChoice { title, local, channel: channel_id.to_string(), selected: 0 });
                return Ok(String::new());
            }
        }
        self.media.duck_for_cue(cue::MS as u64 + 250);
        cue::boop();
        let _ = self.media.video_focused();
        self.live_preview.on_full_tune(self.now_ms());
        let uri = live::LiveSlot::with(|s| s.stream_uri(channel_id))
            .unwrap_or_else(|| Err("Live guide is not open".into()))?;
        self.classic.set(false);
        *self.jf_now.borrow_mut() = None;
        // A channel whose buffer is already holding its first segments starts from this machine: the picture is up at once.
        let uri = if uri == nv::mbo::STREAM {
            uri
        } else {
            let local = warmring::local_url(channel_id);
            // Counted for the Ring Cache popup: did this tune start from a buffer or from the service?
            warmring::note_tune(local.is_some());
            local.unwrap_or(uri)
        };
        if uri == nv::mbo::STREAM {
            self.classic.set(true);
            self.classic_queue.borrow_mut().clear();
            if !self.next_classic() {
                self.classic.set(false);
                return Err("The nature library is empty".into());
            }
            self.video_pic.set_visible(true);
            if self.tv.borrow().top().route() != Route::Playback {
                let fx = self.tv.borrow_mut().open_app_route(AppId::Video, Route::Playback);
                self.run_effects(fx);
            }
            return Ok("MBO Nature".into());
        }
        // A channel change is marked with the station ident before the picture (Skip cuts it short).
        let (tr_dir, seed) = (breaks::transitions_dir(), breaks::seed_now());
        let tr = breaks::transitions_in(&tr_dir);
        // A favourite starts at once: no ident in front of the picture.
        let favourite = live::load_favourites().iter().any(|f| f == channel_id);
        let intro: Vec<breaks::Item> = if favourite || !breaks::enabled() { Vec::new() } else { breaks::plan_channel_change(&tr_dir, &tr, seed) };
        self.break_queue.borrow_mut().clear();
        *self.live_pending.borrow_mut() = None;
        self.break_outro.set(true);
        let msg = if intro.is_empty() {
            self.media.play_video(&uri, true)?
        } else {
            *self.break_queue.borrow_mut() = intro.into();
            *self.live_pending.borrow_mut() = Some(uri.clone());
            if self.next_break_item() {
                "Changing channel\u{2026}".to_string()
            } else {
                *self.live_pending.borrow_mut() = None;
                self.media.play_video(&uri, true)?
            }
        };
        self.video_pic.set_visible(true);
        if self.tv.borrow().top().route() != Route::Playback {
            let fx = self.tv.borrow_mut().open_app_route(AppId::Video, Route::Playback);
            // Avoid re-entering tune: effects from open are Open-resolved inside Tv; run the rest.
            self.run_effects(fx);
        }
        self.warm_neighbours(channel_id);
        Ok(msg)
    }

    /// Queue a recording of a guide programme: `channel id, channel name, title, start, end` (record separators). Anything you already
    /// have on Jellyfin is not recorded again.
    fn record_programme(&self, rest: &str) -> String {
        let f: Vec<&str> = rest.split('\u{1e}').collect();
        let [id, name, title, start, end] = f[..] else { return "Could not record that".into() };
        let (start, end): (i64, i64) = (start.parse().unwrap_or(0), end.parse().unwrap_or(0));
        if end <= start {
            return "Could not record that".into();
        }
        let is_film = (end - start) / 60 >= nv::lb::guide_src::FILM_SLOT_MIN as i64;
        if is_film && jf::local_copy(title, None).is_some() {
            return format!("{title} is on your server: not recorded");
        }
        if nv::mbo::is_mbo(id) {
            return "House channel: nothing to record".into();
        }
        let Some(uri) = live::LiveSlot::with(|s| s.peek_uri(id)).flatten() else { return "Open the Live guide once so the channel can be found".into() };
        cachework::enqueue_recording(id, title, &uri, start, end);
        let at = chrono::DateTime::from_timestamp(start, 0).map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default();
        if start <= chrono::Utc::now().timestamp() { format!("Recording {title} from {name}") } else { format!("Recording {title} at {at}") }
    }

    /// Get the channels next to this one ready in the background so stepping to them is quick (EPIC-CACHE C1).
    fn warm_neighbours(&self, channel_id: &str) {
        let favourites = live::load_favourites();
        let urls: Vec<String> = live::LiveSlot::with(|s| s.warm_targets(channel_id, &favourites).iter().filter_map(|id| s.peek_uri(id)).collect()).unwrap_or_default();
        // The buffers: this channel first (so it keeps feeding what is playing), then the channels around it.
        let mut wanted: Vec<(String, String)> = Vec::new();
        let current = live::LiveSlot::with(|s| s.peek_uri(channel_id)).flatten();
        if let Some(u) = current {
            wanted.push((channel_id.to_string(), u));
        }
        let ids: Vec<String> = live::LiveSlot::with(|s| s.warm_targets(channel_id, &favourites)).unwrap_or_default();
        for id in ids {
            if let Some(u) = live::LiveSlot::with(|s| s.peek_uri(&id)).flatten() {
                wanted.push((id, u));
            }
        }
        let labels: Vec<(String, u32, String)> = wanted.iter().filter_map(|(id, _)| live::LiveSlot::with(|s| s.label(id)).flatten().map(|(n, name)| (id.clone(), n, name))).collect();
        warmring::set_labels(&labels);
        warmring::ensure(&wanted);
        let urls: Vec<String> = urls.into_iter().filter(|u| u.contains("m3u8") && nv::warm::due(u)).collect();
        if urls.is_empty() {
            return;
        }
        std::thread::Builder::new()
            .name("channel-warm".into())
            .spawn(move || {
                for u in urls {
                    nv::warm::prefetch(&u);
                }
            })
            .ok();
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
        self.panel.set_spacing(12);
        self.draw();
        // When there is no rail, content starts at the safe-area edge, in line with the back pill below it.
        if self.idle.borrow().state(self.now_ms()) != leanback::idle::IdleState::Screensaver {
            self.panel.set_margin_start(if self.rail.is_visible() { self.margins.gap } else { self.margins.edge_x });
        }
        self.sync_bluetooth();
        // The state file changes only when the screen does (cheap to compare, tiny to write).
        let mut snap = state::snapshot(&self.tv.borrow(), &self.status.text());
        // Where the window really is, so a window that does not fill the screen is visible from outside.
        snap["monitor"] = serde_json::json!(self.monitor.map(|(w, h)| format!("{w}x{h}")));
        snap["window"] = serde_json::json!(format!("{}x{}", self.win.width(), self.win.height()));
        if self.idle.borrow().state(self.now_ms()) == leanback::idle::IdleState::Screensaver {
            snap["screen"] = serde_json::json!("screensaver");
            snap["tour"] = serde_json::json!(self.tour_saver.borrow().label());
        }
        if let Some((_, np)) = self.media.now_playing_chip() {
            snap["now_playing"] = serde_json::json!({
                "title": np.title,
                "subtitle": np.subtitle,
                "playing": np.playing,
            });
        }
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
        // The wallpaper's attribution line is not shown on screen (the credit text is still kept for the log and the command line).
        self.credit.set_visible(false);
        let on_wny = tv.active() == AppId::Wny && tv.depth() > 1;
        if !on_wny && self.wny_page.borrow().is_some() {
            *self.wny_page.borrow_mut() = None;
        }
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
            self.big_clock.hide();
            self.badge.set_visible(false);
            self.status.set_visible(false);
            self.chip.set_visible(false);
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
        // Back to the normal layout (the screensaver hid and moved things). Radio is a full-screen card: no rail beside it.
        let card = tv.top().card();
        let series = tv.top().series_page();
        let on_radio = matches!(tv.top().route(), Route::Other(ref k) if k.contains("radio")) || card.is_some() || series.is_some();
        self.rail.set_visible(!on_radio);
        self.radio_full.set(on_radio);
        self.clock.set_visible(true);
        self.status.set_visible(true);
        self.panel.set_halign(gtk::Align::Fill);
        self.panel.set_valign(gtk::Align::Fill);
        self.panel.set_margin_start(self.margins.gap);
        self.panel.set_margin_top(self.margins.panel_top);
        if series.is_some() {
            // The series page is full-bleed: its backdrop runs to the edges.
            self.panel.set_margin_start(0);
            self.panel.set_margin_top(0);
            self.panel.set_margin_end(0);
            self.panel.set_margin_bottom(0);
        } else {
            self.panel.set_margin_end(self.margins.edge_x);
            self.panel.set_margin_bottom(0);
        }
        // The remote tester: every key and what the TV understood by it.
        // Remap buttons: choose what a button should do, then press it.
        if let Some((heading, sentence, lines, focus)) = tv.remap_view() {
            clear(&self.rail);
            let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            clear(&self.panel);
            let h = gtk::Label::builder().label(heading.as_str()).xalign(0.0).wrap(true).build();
            h.add_css_class("lb-heading");
            self.panel.append(&h);
            let hint = gtk::Label::builder().label(sentence.as_str()).xalign(0.0).wrap(true).build();
            hint.add_css_class("lb-dim");
            self.panel.append(&hint);
            let (start, end) = settings_view::window(lines.len(), focus, self.scroll_start.get(), self.visible_rows);
            self.scroll_start.set(start);
            for (i, line) in lines.iter().enumerate().skip(start).take(end - start) {
                self.panel.append(&row(line, i == focus));
            }
            return;
        }
        if let Some(lines) = tv.keytest_view() {
            clear(&self.rail);
            let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            clear(&self.panel);
            let h = gtk::Label::builder().label("Test your remote").xalign(0.0).build();
            h.add_css_class("lb-heading");
            self.panel.append(&h);
            let hint = hints::row("Press any button. Press Back twice to leave.");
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
            title.add_css_class("lb-brand");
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
            title.add_css_class("lb-brand");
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
            let pick = hints::label(&format!("Digit: {}   ({hint})", v.picker));
            self.panel.append(&pick);
            if !v.message.is_empty() {
                let msg = gtk::Label::builder().label(v.message.as_str()).xalign(0.0).build();
                msg.add_css_class("lb-heading");
                self.panel.append(&msg);
            }
            return;
        }
        // Settings: the nine categories on the left, the focused category's rows (label and value) on the right.
        if let Some(v) = tv.settings_view_from(self.scroll_start.get(), self.settings_rows) {
            clear(&self.rail);
            let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
            title.add_css_class("lb-title");
            self.rail.append(&title);
            for (i, c) in v.categories.iter().enumerate() {
                // Inside the rows the category keeps an amber bar (not the full highlight): the row holds the focus.
                let r = row(c, i == v.category && !v.in_rows);
                r.add_css_class("lb-set-cat");
                if i == v.category && v.in_rows {
                    r.add_css_class("lb-set-cat-current");
                }
                self.rail.append(&r);
            }
            clear(&self.panel);
            // One slate panel for the rows and, beside it in the dark tone, the help pane for the focused row.
            let sc = self.metrics.scale as f64;
            let both = gtk::Box::new(gtk::Orientation::Horizontal, (24.0 * sc) as i32);
            let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
            card.add_css_class("lb-set-panel");
            // One width for every page: it used to follow the longest value (875 px on System, 790 on Back End Stack).
            card.set_hexpand(false);
            // While the player column holds the right third, the rows get the room left and the help pane steps aside.
            card.set_width_request((840.0 * self.metrics.scale as f64) as i32);
            card.set_valign(gtk::Align::Start);
            let cat_name = v.categories.get(v.category).map(String::as_str).unwrap_or("");
            let h = gtk::Label::builder().label(cat_name).xalign(0.0).build();
            h.add_css_class("lb-set-title");
            card.append(&h);
            let rule = gtk::Box::new(gtk::Orientation::Vertical, 0);
            rule.add_css_class("lb-set-rule");
            rule.set_halign(gtk::Align::Start);
            card.append(&rule);
            // Scroll by the least that keeps the focused row on screen; say when there is more above or below.
            self.scroll_start.set(v.shown.0);
            if v.more_above {
                let m = gtk::Label::builder().label("\u{25B2} more").xalign(0.0).build();
                m.add_css_class("lb-dim");
                card.append(&m);
            }
            for (i, (label, value)) in v.rows.iter().enumerate().skip(v.shown.0).take(v.shown.1 - v.shown.0) {
                let shape = v.shapes.get(i).copied().unwrap_or(leanback::host::settings_view::Shape::Info);
                card.append(&settings_look::row(label, shape, value, v.in_rows && i == v.row, i));
            }
            if v.more_below {
                let m = gtk::Label::builder().label("\u{25BC} more").xalign(0.0).build();
                m.add_css_class("lb-dim");
                card.append(&m);
            }
            both.append(&card);
            let (title, what, keys) = match (v.in_rows, v.rows.get(v.row), v.helps.get(v.row)) {
                (true, Some((label, _)), Some((what, keys))) => (label.clone(), what.clone(), keys.clone()),
                _ => (cat_name.to_string(), String::new(), "Right or OK opens it. Channel up / down changes category.".to_string()),
            };
            both.append(&settings_look::help_pane(sc, &title, &what, &keys));
            self.panel.append(&both);
            self.update_clock();
            return;
        }
        // Full-screen live / VOD after Tune (Playback sits above LiveGuide on the stack).
        if tv.depth() > 1 && tv.top().route() == Route::Playback {
            clear(&self.rail);
            self.rail.set_visible(false);
            clear(&self.panel);
            self.live_preview.box_.set_visible(false);
            self.video_pic.set_visible(true);
            // The playback bar carries the title and keys now; nothing else is drawn over the picture.
            self.update_clock();
            return;
        }
        self.video_pic.set_visible(false);
        // Live TV: paint the real timeline guide when the LiveSlot is open.
        let guide_route = tv.top().route();
        if tv.depth() > 1 && matches!(guide_route, Route::LiveGuide | Route::YouTubeGuide) {
            let on_youtube = guide_route == Route::YouTubeGuide;
            clear(&self.rail);
            self.rail.set_visible(false);
            clear(&self.panel);
            self.live_preview.box_.set_visible(!on_youtube);
            if !on_youtube {
                self.live_preview.on_guide_resume();
            }
            let slot = if on_youtube { yt_guide::Slot::with(|s| s.guide.clone()) } else { live::LiveSlot::with(|s| s.guide.clone()) };
            if let Some(slot_guide) = slot {
                let mut view = self.live_view.borrow_mut();
                if view.is_none() {
                    let mut tvw = leanback::guide_view::TimelineView::new(&self.metrics);
                    tvw.set_logo_loader(|url, pic| load_art(Some(url), pic));
                    tvw.mount_preview(&self.live_preview.box_);
                    let rows = tvw.rows_fit();
                    slot_guide.borrow_mut().set_viewport(rows, 6);
                    *view = Some(tvw);
                }
                if let Some(v) = view.as_mut() {
                    // YouTube shows the focused video's picture in the well; Live TV shows its moving preview.
                    let poster = if on_youtube { slot_guide.borrow().focused_programme().and_then(|p| p.poster_url.clone()) } else { None };
                    v.set_preview_art(poster.as_deref());
                    v.update(&slot_guide.borrow());
                    v.set_preview_status(if on_youtube { None } else { self.live_preview.status(self.now_ms()) });
                    self.panel.append(v.widget());
                }
                let focused = slot_guide
                    .borrow()
                    .focused_channel()
                    .filter(|c| c.streamable)
                    .map(|c| c.id.clone());
                if on_youtube {
                    self.live_preview.follow_focus(None, true, self.now_ms());
                } else {
                    self.live_preview.follow_focus(focused.as_deref(), true, self.now_ms());
                }
            } else {
                let h = gtk::Label::builder().label("Live TV").xalign(0.0).build();
                h.add_css_class("lb-title");
                self.panel.append(&h);
                let s = gtk::Label::builder().label("Loading channels\u{2026}").xalign(0.0).build();
                s.add_css_class("lb-dim");
                self.panel.append(&s);
                self.live_preview.follow_focus(None, true, self.now_ms());
            }
            self.update_clock();
            return;
        }
        live::LiveSlot::clear_if_closed(&tv.routes());
        yt_guide::Slot::clear_if_closed(&tv.routes());
        if !tv.routes().iter().any(|r| matches!(r, Route::LiveGuide)) {
            self.live_preview.box_.unparent();
            *self.live_view.borrow_mut() = None;
            self.live_preview.follow_focus(None, false, self.now_ms());
            self.live_preview.box_.set_visible(false);
            self.rail.set_visible(!on_radio);
        }
        // Hosted Video / Music / WNY screens (in-process): host rail + browse_lines from the app screen.
        // The Power prompt is the TV's own screen even when it was opened over an app's page.
        let on_leave = tv.top().route() == Route::Other(leanback::leave::ROUTE_KEY.into());
        if tv.depth() > 1 && !on_leave && matches!(tv.active(), AppId::Video | AppId::Music | AppId::Wny) {
            // Every app screen is full width: the Home rail belongs to Home only (the back pill, lower left, is the way back).
            clear(&self.rail);
            self.rail.set_visible(false);
            clear(&self.panel);
            if matches!(tv.active(), AppId::Wny) {
                self.rail.set_visible(false);
                if self.wny_page.borrow().is_none() {
                    let display = gtk::prelude::WidgetExt::display(&self.win);
                    let h = self.monitor.map(|(_, h)| h).unwrap_or(1080);
                    *self.wny_page.borrow_mut() = Some(nv::ui::WnyPage::start(&display, h));
                }
                if let Some(page) = self.wny_page.borrow().as_ref() {
                    self.panel.append(&page.widget);
                }
                self.update_clock();
                return;
            }
            // No application title above the page: the clock sits at the top centre instead.
            if let Some(page) = series.as_ref() {
                series_view::paint(&self.panel, page);
            } else if let Some(card) = card.as_ref() {
                card_view::paint(&self.panel, card);
            } else if let Some(shelves) = tv.top().shelves() {
                if on_radio {
                    let on_air = shelves.iter().find(|s| s.focus.is_some()).or_else(|| shelves.first());
                    let mut title = self.media.stream_title();
                    if let Some(shelf) = on_air {
                        // A Live TV music channel sends no song titles: its guide's current programme stands in.
                        if title.is_none() {
                            title = shelf
                                .cards
                                .get(shelf.focus.unwrap_or(0) % shelf.cards.len().max(1))
                                .and_then(|c| c.play.as_deref())
                                .and_then(|u| u.strip_prefix(live_music::SCHEME))
                                .and_then(|id| live_music::now_title(id, chrono::Utc::now().timestamp()));
                        }
                        if let Some(card) = shelf.cards.get(shelf.focus.unwrap_or(0) % shelf.cards.len().max(1)) {
                            self.radio.borrow_mut().observe(&card.title, title.as_deref(), chrono::Utc::now().timestamp());
                        }
                        let (playing, paused, pct) = self.media.music_state();
                        let status = if paused {
                            "PAUSED".to_string()
                        } else if (0..100).contains(&pct) && !playing {
                            format!("BUFFERING {pct}%")
                        } else if !playing {
                            "TUNING\u{2026}".to_string()
                        } else {
                            "ON AIR".to_string()
                        };
                        radio_card::paint(&self.panel, shelf, title.as_deref(), &self.radio.borrow(), &status, self.media.listening_secs(self.now_ms()));
                    }
                } else {
                    let shape = match tv.top().route() {
                        Route::YouTubeGuide => CardShape::Wide,
                        Route::Shows => CardShape::Poster,
                        _ => CardShape::Square,
                    };
                    paint_shelves(&self.panel, &shelves, shape);
                }
            } else if let Some((lines, focused)) = tv.top().browse_lines() {
                let route_key = format!("{:?}", tv.top().route());
                if self.panel_route.borrow().as_str() != route_key {
                    self.panel_scroll.set(0);
                    *self.panel_route.borrow_mut() = route_key;
                }
                let focus = focused.unwrap_or(0);
                let max = self.visible_rows.max(6);
                let (start, end) = leanback::host::settings_view::window(lines.len(), focus, self.panel_scroll.get(), max);
                self.panel_scroll.set(start);
                if start > 0 {
                    self.panel.append(&more_cue(true));
                }
                for (i, line) in lines.iter().enumerate().skip(start).take(end.saturating_sub(start)) {
                    self.panel.append(&row(line, focused == Some(i)));
                }
                if end < lines.len() {
                    self.panel.append(&more_cue(false));
                }
            }
            // The keys for this screen, as one quiet line at the bottom (not under the first card).
            let radio = matches!(tv.top().route(), Route::Other(ref k) if k.contains("radio"));
            let legend = tv.top().legend();
            if !radio && card.is_none() && !legend.is_empty() {
                let bits: Vec<String> = [
                    legend.red.as_deref().map(|s| format!("Red {s}")),
                    legend.green.as_deref().map(|s| format!("Green {s}")),
                    legend.yellow.as_deref().map(|s| format!("Yellow {s}")),
                    legend.blue.as_deref().map(|s| format!("Blue {s}")),
                    Some("Back returns".to_string()),
                ]
                .into_iter()
                .flatten()
                .collect();
                let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
                spacer.set_vexpand(true);
                self.panel.append(&spacer);
                let mut bits = bits;
                if tv.top().route() == Route::Shows {
                    bits.insert(bits.len() - 1, "Channel \u{25B2}\u{25BC} next letter".to_string());
                }
                let line = hints::label(&bits.join("   \u{00B7}   "));
                line.set_wrap(true);
                // The approved panel look (as the Back pill and mini player), not a bare line of text.
                let pill = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                pill.add_css_class("lb-nav");
                pill.set_halign(gtk::Align::Start);
                pill.set_margin_bottom(64);
                pill.append(&line);
                self.panel.append(&pill);
            }
            self.update_clock();
            return;
        }
        let on_prompt = tv.top().route() == Route::Other(leanback::leave::ROUTE_KEY.into());
        let focus = tv.top().focused().unwrap_or(0) as usize;
        clear(&self.rail);
        // W1386: the name given to this TV, not the product name (the product name while it is still unnamed).
        let brand = identity::brand_line(&std::fs::read_to_string("/etc/hostname").unwrap_or_default());
        let title = gtk::Label::builder().label(brand.as_str()).xalign(0.0).build();
        title.add_css_class("lb-brand");
        self.rail.append(&title);
        // The Power prompt is full width like every other screen: no rail beside it.
        self.rail.set_visible(!on_prompt);
        // Only one thing holds the focus: not the rail while the viewer is inside the video shelf either.
        let in_shelf = tv.shelf_view().is_some_and(|(_, f)| f.is_some());
        let rail_focus = if on_prompt || in_shelf || self.updates.has_focus() { None } else { Some(focus) };
        // Full Round 3 rail is longer than the screen: scroll so the focused row stays visible (W1141).
        let labels = tv.home_labels();
        let (start, end) = if on_prompt {
            (0, labels.len())
        } else {
            let (s, e) = leanback::host::settings_view::window(labels.len(), focus, self.scroll_start.get(), self.home_rows);
            self.scroll_start.set(s);
            (s, e)
        };
        if start > 0 {
            self.rail.append(&home_view::more_cue(true));
        }
        for (i, label) in labels.iter().enumerate().skip(start).take(end.saturating_sub(start)) {
            let prev = if i > start { labels.get(i - 1).map(String::as_str) } else { None };
            self.rail.append(&rail_entry(label, prev, rail_focus == Some(i), self.metrics.scale));
        }
        if end < labels.len() {
            self.rail.append(&home_view::more_cue(false));
        }
        clear(&self.panel);
        if let Some(i) = self.chip_menu.get() {
            let h = gtk::Label::builder().label("Playing now").xalign(0.0).build();
            h.add_css_class("lb-title");
            self.panel.append(&h);
            for (n, label) in ["Pause", "Stop", "Stay here"].iter().enumerate() {
                self.panel.append(&row(label, n == i));
            }
            let hint = hints::row("OK chooses. Back closes.");
            self.panel.append(&hint);
        } else if let Some(i) = self.notes_open.get() {
            let h = gtk::Label::builder().label("Notifications").xalign(0.0).build();
            h.add_css_class("lb-title");
            self.panel.append(&h);
            let notes = self.notes.borrow();
            if notes.list().is_empty() {
                let empty = gtk::Label::builder().label("No notifications").xalign(0.0).build();
                empty.add_css_class("lb-dim");
                self.panel.append(&empty);
            }
            for (n, note) in notes.list().iter().enumerate().take(8) {
                let mark = if note.read { "" } else { "● " };
                self.panel.append(&row(&format!("{mark}{}", note.text), n == i));
            }
            drop(notes);
            let hint = hints::row("OK dismisses. Back marks them read.");
            self.panel.append(&hint);
        } else if on_prompt {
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
            // No application title here: the focused entry is already marked in the rail, and the clock owns the top.
            let name = labels.get(focus).cloned().unwrap_or_default();
            if !home_view::blurb(&name).is_empty() {
                // The updates fill the area above; the key hint sits at the bottom of the panel, under them.
                let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
                spacer.set_vexpand(true);
                self.panel.append(&spacer);
                // Only the first-run welcome keeps its line.
                if name == "Set up this TV" {
                    self.panel.append(&home_view::blurb_label(&name));
                }
                if self.updates.has_focus() {
                    self.panel.append(&home_view::updates_hint_label());
                } else {
                    self.panel.append(&home_view::hint_label(&name));
                }
            }
            // (No YouTube list here: the open field to the right belongs to the clock. YouTube's own screen has the feed.)
        }
        // While the center card has the focus the rail dims and the wallpaper lifts a little.
        let center = self.updates.has_focus();
        if center {
            self.rail.add_css_class("lb-rail-dim");
            self.scrim.add_css_class("lb-lifted");
        } else {
            self.rail.remove_css_class("lb-rail-dim");
            self.scrim.remove_css_class("lb-lifted");
        }
        self.refresh_now_playing_chip();
        self.refresh_badge();
        self.update_clock();
    }

    fn refresh_badge(&self) {
        match self.notes.borrow().badge() {
            Some(text) => {
                // Say what is new: the unread notices (the Info key lists them).
                let word = if text == "1" { "notice" } else { "notices" };
                self.badge.set_text(&format!("{text} new {word}  \u{b7}  Info"));
                self.badge.set_visible(true);
            }
            None => self.badge.set_visible(false),
        }
    }

    fn refresh_now_playing_chip(&self) {
        match self.media.now_playing_chip() {
            Some((app, np)) => {
                let chip = leanback::chip::Chip::new(app, &np);
                let mark = if np.playing { "▶" } else { "❚❚" };
                self.chip.set_text(&format!("{mark}  {}", chip.text));
                // The mini player already names what plays: the amber pill steps aside while it shows.
                self.chip.set_visible(!chip.text.is_empty() && !self.radio_full.get() && !self.mini.widget().is_visible());
                if self.chip_focused.get() {
                    self.chip.add_css_class("lb-focused");
                } else {
                    self.chip.remove_css_class("lb-focused");
                }
            }
            None => {
                self.chip.set_text("");
                self.chip.set_visible(false);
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

    /// The open part of Home the big clock fills, in the clock's own overlay coordinates: right of the rail, under the room
    /// kept for the focused entry's title and description, above the bottom strip, and left of the picture-in-picture box
    /// when it is open. Only the PIP opening or closing changes it, so the clock stays put while the viewer moves.
    /// `None` until the window has been laid out.
    fn home_open_field(&self) -> Option<clock_view::Field> {
        use gtk::prelude::WidgetExt;
        let reference = self.big_clock.widget().parent()?;
        let (w, h) = (reference.width(), reference.height());
        if w <= 0 || h <= 0 {
            return None;
        }
        let gap = self.margins.gap as f32;
        let left = if self.rail.is_visible() { self.rail.compute_bounds(&reference).map(|b| b.x() + b.width())? + gap } else { self.margins.edge_x as f32 };
        // The clock takes the place the application title used to have: the top of the panel, with the entry's description and
        // key hint underneath it (a fixed band, so the clock never moves as the focus does).
        let top = self.margins.panel_top as f32;
        let strip_top = self.status.parent().and_then(|strip| strip.compute_bounds(&reference)).map(|b| b.y() - gap / 2.0).unwrap_or(h as f32 - gap);
        let bottom = (top + HOME_CLOCK_BAND * self.metrics.scale as f32).min(strip_top);
        // The right-hand column belongs to the mini player and the fly-ins, whether or not they are showing.
        let right = w as f32 - self.margins.edge_x as f32 - (nav_view::MINI_W as f32 * self.metrics.scale as f32) - gap;
        let (fw, fh) = (right - left, bottom - top);
        (fw > 0.0 && fh > 0.0).then(|| (left.round() as i32, top.round() as i32, fw.round() as i32, fh.round() as i32))
    }

    fn update_clock(&self) {
        let Ok(now) = gtk::glib::DateTime::now_local() else { return };
        let f = clock_view::fmt_from_prefs(&leanback::host::rowprefs::load());
        let (home, saver) = {
            let tv = self.tv.borrow();
            (tv.depth() == 1 && tv.top().route() == Route::Home, self.idle.borrow().state(self.now_ms()) == leanback::idle::IdleState::Screensaver)
        };
        // One clock everywhere: huge on Home, a small one in the corner on every other screen.
        // Home has no clock any more: the updates take the whole open area. (The corner clock stays off Home too, below.)
        self.big_clock.update(false, false, 0, f, &now);
        // The updates: one large card at a time, changing every four seconds (held still while the viewer has the focus on it).
        static HERO_ONCE: std::sync::Once = std::sync::Once::new();
        HERO_ONCE.call_once(hero::start_load);
        let updates_on = home && !saver && self.notes_open.get().is_none();
        self.updates.set_visible(updates_on);
        if !updates_on && self.updates.has_focus() {
            self.updates.set_focus(false, self.now_ms());
            self.rail.remove_css_class("lb-rail-dim");
            self.scrim.remove_css_class("lb-lifted");
        }
        if updates_on {
            // With nothing playing the card takes the whole area; while the mini player shows, the card stops short of its column
            // so the player never covers the headline or the story.
            self.updates.set_wide(!self.mini.widget().is_visible());
            let (recent, resume) = home_updates::library_cards();
            let mut slides = home_updates::build_slides(self.notes.borrow().list(), &resume, &recent, &hero::shows(), &home_updates::wny_now(), chrono::Local::now().date_naive(), chrono::Local::now().timestamp());
            // The service pop-ins live on Home as orange cards, after the notices.
            let mg = mediamgmt::snapshot();
            let sv = home_updates::Services {
                cache: cachework::snapshot().iter().filter(|j| !j.state.finished() && !matches!(j.state, mde_media_core::cachejobs::State::Paused)).map(|j| (j.title.clone(), if let Some(t) = j.bytes_total.filter(|t| *t > 0) { (j.bytes_done * 100 / t).min(100) as u8 } else { 0 }, if j.speed_bps > 0 { crate::nzbget_widget::speed_text(j.speed_bps) } else { String::new() })).collect(),
                cache_failed: cachework::snapshot().iter().filter(|j| matches!(j.state, mde_media_core::cachejobs::State::Failed(_))).count(),
                prowlarr: mediamgmt::prowlarr(),
                nzb: mediamgmt::nzbget(),
                health: mg.services.clone(),
                host: mg.host.clone(),
                addresses: mg.addresses.clone(),
                checked: mg.checked.clone(),
            };
            // The first minute after boot the pods are still starting: no service or server alerts yet.
            let sv = if mediamgmt::boot_quiet() { home_updates::Services { health: Vec::new(), host: Vec::new(), cache_failed: 0, prowlarr: None, ..sv } } else { sv };
            let cards = self.updates.services(self.now_ms(), &sv);
            let at = slides.iter().take_while(|s| s.open == home_updates::Open::Settings && s.frame != home_updates::Frame::Marquee && s.tag != "NEW ON YOUR SERVER").count();
            for (i, c) in cards.into_iter().enumerate() {
                slides.insert(at + i, c);
            }
            self.updates.set_slides(slides);
            let reduced = gtk::Settings::default().map(|s| !s.is_gtk_enable_animations()).unwrap_or(false);
            self.updates.tick(self.now_ms(), reduced);
        }
        let weekday = now.format("%a").map(|s| s.to_string()).unwrap_or_default();
        let month = now.format("%b").map(|s| s.to_string()).unwrap_or_default();
        let small = format!("{}   {}", clock_view::date_text(&weekday, now.day_of_month() as u32, &month), clock_view::time_text(f, now.hour() as u32, now.minute() as u32, now.second() as u32));
        if self.clock.text() != small {
            self.clock.set_text(&small);
        }
        if !saver {
            self.clock.set_visible(!home && self.page_fit.get() == 1000);
        }
    }

    fn run_effects(&self, effects: Vec<Effect>) {
        for e in effects {
            match e {
                Effect::Toast(m) => self.say(&m),
                Effect::Custom(key) => {
                    // A screen changed something by itself (the Hero banner moved on): draw it.
                    if key == "redraw" {
                        self.render();
                        continue;
                    }
                    // Record a programme from the Live guide's options (Q18).
                    if let Some(rest) = key.strip_prefix("record\u{1e}") {
                        let msg = self.record_programme(rest);
                        self.say(&msg);
                        continue;
                    }
                    // A channel was starred or un-starred in the Live guide: keep it (it used to be forgotten at every restart).
                    if let Some(rest) = key.strip_prefix("favourite:") {
                        if let Some((id, flag)) = rest.rsplit_once(':') {
                            live::save_favourite(id, flag == "1");
                        }
                        continue;
                    }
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
                    if key == "bt:open" || key == "bt:cmds" {
                        self.sync_bluetooth();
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
                                q.push(msg.clone());
                                let note = match msg.as_str() {
                                    "Up to date" => "CLEAR\u{1e}update".into(),
                                    "Could not check for updates" => String::new(),
                                    other => format!("NOTE\u{1e}update\u{1e}update\u{1e}{other}"),
                                };
                                if !note.is_empty() {
                                    q.push(note);
                                }
                            }
                        });
                        continue;
                    }
                    if let Some(cmd) = key.strip_prefix("settings:run:").and_then(leanback::host::cecrun::test_cmd) {
                        if leanback::host::cecrun::adapter().is_none() {
                            self.say("No HDMI-CEC adapter found. Plug in a Pulse-Eight USB-CEC adapter or a DisplayPort adapter that carries CEC");
                            continue;
                        }
                        self.say("Sending to the TV\u{2026}");
                        let done = self.finished.clone();
                        std::thread::spawn(move || {
                            let msg = match leanback::host::cecrun::send(&[cmd]) {
                                Ok(m) => m,
                                Err(e) => format!("HDMI-CEC: {e}"),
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
                        if id == "storage.fill" {
                            // The share of the disk the caching may use: the worker reads it before it deletes anything.
                            if let Some(p) = slider {
                                let path = settings_view::cache_fill_path();
                                if let Some(dir) = path.parent() {
                                    let _ = std::fs::create_dir_all(dir);
                                }
                                let _ = std::fs::write(&path, p.clamp(5, 95).to_string());
                                self.say(&format!("Caching may use up to {p} % of the disk"));
                            }
                            continue;
                        }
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
                    if let Some(key) = key.strip_prefix("ytlater:") {
                        self.say(&adapters::toggle_watch_later(key));
                        continue;
                    }
                    if let Some(key) = key.strip_prefix("ytwatched:") {
                        self.say(&adapters::toggle_watched(key));
                        continue;
                    }
                    if let Some(id) = media::youtube_id_of(&key) {
                        let id = id.to_string();
                        if key.starts_with("play:youtube:") {
                            self.begin_youtube(&id);
                        } else {
                            let fx = self.tv.borrow_mut().open_app_route(AppId::Video, Route::Other(format!("youtube:watch:{id}")));
                            self.run_effects(fx);
                        }
                        continue;
                    }
                    if key == "stop:media" {
                        self.video_pic.set_visible(false);
                        let _ = self.media.stop_active();
                        self.say("");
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
                    if let Some(rest) = key.strip_prefix("radio\u{1e}") {
                        let mut parts = rest.split('\u{1e}');
                        let title = parts.next().unwrap_or("Radio");
                        let subtitle = parts.next().unwrap_or("");
                        let uri = parts.next().unwrap_or("");
                        self.play_station(title, subtitle, uri);
                        continue;
                    }
                    if let Some(rest) = key.strip_prefix(yt_guide::PLAY_PREFIX) {
                        let mut it = rest.split('\u{1e}');
                        if let (Some(channel), Some(video)) = (it.next(), it.next()) {
                            self.play_youtube_from_guide(channel, video);
                        }
                        continue;
                    }
                    if let Some(rest) = key.strip_prefix("podcast\u{1e}") {
                        let mut it = rest.split('\u{1e}');
                        if let (Some(id), Some(title), Some(show), Some(url)) = (it.next(), it.next(), it.next(), it.next()) {
                            match self.media.play_podcast(url, title, show, id) {
                                Ok(msg) => self.say(&msg),
                                Err(e) => self.say(&e),
                            }
                        }
                        continue;
                    }
                    if let Some(n) = key.strip_prefix("pc:seek\u{1e}") {
                        let msg = self.media.seek(n.parse().unwrap_or(0));
                        self.say(&msg);
                        continue;
                    }
                    if let Some(t) = key.strip_prefix("pc:seekto\u{1e}") {
                        let msg = self.media.seek_to(t.parse().unwrap_or(0));
                        self.say(&msg);
                        continue;
                    }
                    if key == "pc:speed" {
                        let msg = self.media.cycle_speed();
                        self.say(&msg);
                        continue;
                    }
                    if key == "pc:sleep" {
                        let msg = self.media.cycle_sleep();
                        self.say(&msg);
                        continue;
                    }
                    if let Some(rest) = key.strip_prefix("trailer\u{1e}") {
                        // Movies, Yellow: the film's trailer from YouTube (searched through the English-only yt-dlp path).
                        let mut it = rest.split('\u{1e}');
                        let (title, year, film_id) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string());
                        let done = self.finished.clone();
                        std::thread::spawn(move || {
                            // The trailer stored with the film on the server comes first; YouTube only when there is none.
                            if !film_id.is_empty() {
                                if let Some(r) = jf::local_trailer(&film_id) {
                                    if let Ok(mut q) = done.lock() {
                                        q.push(r.to_message());
                                    }
                                    return;
                                }
                            }
                            let query = format!("{title} {year} official trailer");
                            let msg = match nv::youtube::search(query.trim(), 5) {
                                Ok(hits) => {
                                    let pick = hits.iter().find(|h| h.runtime_secs.is_some_and(|d| d <= 600)).or_else(|| hits.first());
                                    match pick.and_then(|h| h.id.strip_prefix("yt:")) {
                                        Some(id) => format!("TRAILER\u{1e}{id}"),
                                        None => format!("Video: No trailer found for {title}"),
                                    }
                                }
                                Err(_) => format!("Video: Could not look up a trailer for {title}"),
                            };
                            if let Ok(mut q) = done.lock() {
                                q.push(msg);
                            }
                        });
                        continue;
                    }
                    if let Some(rest) = key.strip_prefix("jfplay\u{1e}") {
                        let id = rest.split('\u{1e}').next().unwrap_or("").to_string();
                        let done = self.finished.clone();
                        std::thread::spawn(move || {
                            let msg = match jf::ready(&id) {
                                Ok(r) => r.to_message(),
                                Err(e) => format!("Video: {e}"),
                            };
                            if let Ok(mut q) = done.lock() {
                                q.push(msg);
                            }
                        });
                        continue;
                    }
                    if let Some(rest) = key.strip_prefix("vodplay\u{1e}") {
                        let mut it = rest.split('\u{1e}');
                        let (source, id) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string());
                        let done = self.finished.clone();
                        std::thread::spawn(move || {
                            let msg = match jf::vod_ready(&source, &id) {
                                Ok(r) => r.to_message(),
                                Err(e) => format!("Video: {e}"),
                            };
                            if let Ok(mut q) = done.lock() {
                                q.push(msg);
                            }
                        });
                        continue;
                    }
                    if let Some(rest) = key.strip_prefix("recordvod\u{1e}") {
                        let mut it = rest.split('\u{1e}');
                        let (source, id) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string());
                        let done = self.finished.clone();
                        std::thread::spawn(move || {
                            let msg = match jf::vod_ready(&source, &id) {
                                Ok(r) => {
                                    cachework::enqueue(mde_media_core::cachejobs::Kind::OnDemand, &r.title, &r.url, None, None);
                                    format!("Video: Recording {} from {}", r.title, r.source_name)
                                }
                                Err(e) => format!("Video: {e}"),
                            };
                            if let Ok(mut q) = done.lock() {
                                q.push(msg);
                            }
                        });
                        continue;
                    }
                    if let Some(rest) = key.strip_prefix("subscribepodcast\u{1e}") {
                        let mut it = rest.split('\u{1e}');
                        let (feed, title) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
                        sync::podcast_subscribe(feed);
                        self.say(&format!("{title}: your server will subscribe"));
                        continue;
                    }
                    if let Some(rest) = key.strip_prefix("savestation\u{1e}") {
                        let mut it = rest.split('\u{1e}');
                        let (title, url) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
                        sync::station(title, url, "");
                        self.say(&format!("{title} will be saved to your server"));
                        continue;
                    }
                    if let Some(rest) = key.strip_prefix("saveplaylist\u{1e}") {
                        let mut it = rest.split('\u{1e}');
                        let (spec, title) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string());
                        let done = self.finished.clone();
                        std::thread::spawn(move || {
                            let msg = match nm::leanback::songs_for(&spec) {
                                Ok(songs) if songs.is_empty() => "Music: Nothing to save".to_string(),
                                Ok(songs) => {
                                    let ids: Vec<String> = songs.iter().map(|s| s.id.clone()).collect();
                                    sync::playlist(&format!("{title} (MDE)"), &ids);
                                    format!("Music: Saving {} songs as the playlist \"{title} (MDE)\" on your server", ids.len())
                                }
                                Err(e) => format!("Music: {e}"),
                            };
                            if let Ok(mut q) = done.lock() {
                                q.push(msg);
                            }
                        });
                        continue;
                    }
                    if let Some(rest) = key.strip_prefix("musiclist\u{1e}") {
                        let mut it = rest.split('\u{1e}');
                        let spec = it.next().unwrap_or("").to_string();
                        let title = it.next().unwrap_or("").to_string();
                        let start: usize = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                        let shuffle = it.next() == Some("shuffle");
                        if let Some(page) = it.next().filter(|p| !p.is_empty()) {
                            *self.music_page.borrow_mut() = Some(page.to_string());
                        }
                        let done = self.finished.clone();
                        std::thread::spawn(move || {
                            let msg = match nm::leanback::songs_for(&spec) {
                                Ok(songs) if songs.is_empty() => "Nothing to play there".to_string(),
                                Ok(songs) => {
                                    let list: Vec<serde_json::Value> = songs.iter().map(|s| serde_json::json!({"id": s.id, "title": s.title, "artist": s.artist, "album": s.album, "uri": s.uri, "art": s.art, "start": s.start_secs})).collect();
                                    format!("MUSICLIST:{}", serde_json::json!({"title": title, "start": start, "shuffle": shuffle, "songs": list}))
                                }
                                Err(e) => format!("Music: {e}"),
                            };
                            if let Ok(mut q) = done.lock() {
                                q.push(msg);
                            }
                        });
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
                        match self.tune_live_ask(spec, true) {
                            Ok(msg) if msg.is_empty() => {}
                            Ok(msg) => self.say(&msg),
                            Err(e) => {
                                if self.tv.borrow().top().route() != Route::LiveGuide {
                                    let fx = self.tv.borrow_mut().open_app_route(AppId::Video, Route::LiveGuide);
                                    self.run_effects(fx);
                                }
                                self.say(&format!("Tuning {spec}: {e}"));
                            }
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
                    } else if let Some(what) = key.strip_prefix("settings:run:media.") {
                        let (what, done) = (what.to_string(), self.finished.clone());
                        self.say("Working\u{2026}");
                        std::thread::spawn(move || {
                            let msg = mediamgmt::settings_action(&what);
                            if let Ok(mut q) = done.lock() {
                                q.push(format!("Video: {msg}"));
                            }
                        });
                    } else if let Some(what) = key.strip_prefix("settings:run:caching.") {
                        let msg = cachework::settings_action(what);
                        self.say(&msg);
                    } else if let Some(act) = settings_view::action_for(&key) {
                        match act {
                            // A power row in Settings opens the confirming prompt: nothing powers the TV off on one press.
                            Do::Power(_) => self.tv.borrow_mut().ask_power(),
                            Do::Search => {
                                let fx = self.tv.borrow_mut().open_app_route(AppId::Video, Route::Search);
                                self.run_effects(fx);
                            }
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
                Effect::Step(n) => self.step_channel(n),
                Effect::Tune(n) => {
                    let id = live::LiveSlot::with(|s| s.channel_for_tune(n).map(|c| c.id.clone())).flatten();
                    match id {
                        Some(id) => match self.tune_live_ask(&id, true) {
                            Ok(msg) if msg.is_empty() => {}
                            Ok(msg) => self.say(&format!("Channel {n} — {msg}")),
                            Err(e) => self.say(&e),
                        },
                        None => self.say(&format!("No channel {n}")),
                    }
                }
                Effect::VolumeStep(n) => self.volume_step(n),
                Effect::VolumeMute => self.volume_mute(),
                Effect::Osd(model) => self.show_osd(model),
                Effect::OpenOptions => {
                    // Settings is the only preferences surface (Q9). Options panels are not a second home.
                    self.say("Playback choices are in Settings");
                    let fx = self.tv.borrow_mut().open_app_route(AppId::Home, Route::Other(leanback::host::tv::ROUTE_SETTINGS.into()));
                    self.run_effects(fx);
                }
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
            // Tell the TV to go to standby first (sleep and power off only), then do it. With no adapter this is instant.
            let standby = if what == "restart" { Vec::new() } else { leanback::cec::on_sleep(&leanback::host::rowprefs::cec_prefs(&leanback::host::rowprefs::load())) };
            let args: Vec<&'static str> = args;
            std::thread::spawn(move || {
                if !standby.is_empty() {
                    if let Err(e) = leanback::host::cecrun::send(&standby) {
                        eprintln!("mde-leanback: cec: {e}");
                    }
                }
                let _ = Command::new(prog).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
            });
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
        if action == leanback::Action::PlayPause {
            self.play_down.set(if down && !repeat { Some(now) } else if down { self.play_down.get() } else { None });
        }
        let acts = self.hub.borrow_mut().gtk(action, down, repeat, now);
        self.actions(acts);
    }

    /// Every ~20 ms: events from the remote and gamepad reader threads, and the long-press timer.
    fn poll_input(&self) {
        let now = self.now_ms();
        while let Ok(r) = self.raw.try_recv() {
            // A key going down: tell the remote tester which raw code it was (it shows it beside what the TV made of it).
            // Remap buttons is waiting for a button: this press is the answer, not a command.
            if r.ev.ty == 1 && r.ev.value == 1 && self.tv.borrow().remap_waiting() {
                let fx = self.tv.borrow_mut().remap_capture(r.ev.code);
                self.run_effects(fx);
                self.render();
                continue;
            }
            if r.ev.ty == 1 && r.ev.value == 1 {
                self.tv.borrow_mut().note_raw(format!("code {}", r.ev.code));
                // A remote button nothing is assigned to would otherwise show nothing at all in the tester.
                if r.source == leanback::input::Source::Evdev && self.keymap.map(r.ev.code).is_none() {
                    self.tv.borrow_mut().note_unassigned(r.ev.code);
                    // The tester only redraws on render; no action follows an unassigned key, so draw it now.
                    self.render();
                }
            }
            if r.ev.ty == 1 && self.keymap.map(r.ev.code) == Some(leanback::Action::PlayPause) {
                match r.ev.value {
                    1 => self.play_down.set(Some(now)),
                    0 => self.play_down.set(None),
                    _ => {}
                }
            }
            let acts = self.hub.borrow_mut().raw(r, now);
            self.actions(acts);
        }
        let acts = self.hub.borrow_mut().tick(now);
        self.actions(acts);
        // Holding Play/Pause for half a second also returns to the full player (the press itself already acted).
        if self.play_down.get().is_some_and(|t| now.saturating_sub(t) >= 500) {
            self.play_down.set(None);
            if self.media.has_playback() {
                self.return_to_player();
            }
        }
        if now / 250 != self.clock_tick.get() {
            self.clock_tick.set(now / 250);
            self.update_clock();
        }
        self.media.poll_stream_title();
        let mut face = self.media.buffer_face(now);
        // Channel changes stay on the dial. The full-screen cover is for video, where there is no tuner.
        if self.media.live_radio() {
            face.waiting = false;
        }
        let (gain, timeout) = self.buf.frame(&face);
        self.media.set_buffer_gain(gain);
        if timeout {
            self.buffer_give_up();
        }
    }

    /// The cover ran out of time, or Back cancelled it. Same give-up as the desktop player.
    fn buffer_give_up(&self) {
        self.buf.cancel();
        let msg = self.media.stop_active();
        self.say(&format!("{msg}. Going back"));
        if self.tv.borrow().top().route() == Route::Playback {
            let fx = self.tv.borrow_mut().handle(leanback::Action::Back, self.now_ms());
            self.run_effects(fx);
        }
        self.render();
    }

    /// Notifications (W1147). Info on Home opens the list. The badge by the clock is the unread count.
    fn notes_key(&self, action: leanback::Action) -> bool {
        use leanback::action::Action;
        if matches!(action, Action::VolumeUp | Action::VolumeDown | Action::Mute | Action::ChannelUp | Action::ChannelDown) {
            return false;
        }
        if let Some(i) = self.notes_open.get() {
            let n = self.notes.borrow().list().len();
            match action {
                Action::Up => self.notes_open.set(Some(i.saturating_sub(1))),
                Action::Down if n > 0 => self.notes_open.set(Some((i + 1).min(n - 1))),
                Action::Back => {
                    self.notes.borrow_mut().mark_all_read();
                    self.notes_open.set(None);
                }
                Action::Ok if n > 0 => {
                    let id = self.notes.borrow().list().get(i).map(|note| note.id);
                    if let Some(id) = id {
                        self.notes.borrow_mut().dismiss(id);
                    }
                    let left = self.notes.borrow().list().len();
                    if left == 0 {
                        self.notes_open.set(None);
                    } else {
                        self.notes_open.set(Some(i.min(left - 1)));
                    }
                }
                _ => {}
            }
            return true;
        }
        let on_home = {
            let tv = self.tv.borrow();
            tv.depth() == 1 && tv.top().route() == Route::Home
        };
        if action == Action::Info && on_home {
            if self.notes.borrow().list().is_empty() {
                self.say("No notifications");
            } else {
                self.notes_open.set(Some(0));
            }
            return true;
        }
        false
    }

    /// The Home updates (the large card). Right from the rail puts the focus on the card; there Left and Right step through the
    /// updates (the first Left goes back to the rail), OK opens the one shown, Back returns to the rail.
    fn updates_key(&self, action: leanback::Action) -> bool {
        use leanback::action::Action;
        let on_home = {
            let tv = self.tv.borrow();
            tv.depth() == 1 && tv.top().route() == Route::Home
        };
        if !on_home || self.notes_open.get().is_some() || self.chip_menu.get().is_some() {
            return false;
        }
        let now = self.now_ms();
        if !self.updates.has_focus() {
            if action == Action::Right && self.updates.len() > 0 && self.updates.widget().is_visible() {
                self.updates.set_focus(true, now);
                return true;
            }
            return false;
        }
        match action {
            Action::Right => self.updates.step(1, now),
            Action::Left if self.updates.at_first() => self.updates.set_focus(false, now),
            Action::Left => self.updates.step(-1, now),
            Action::Back => self.updates.set_focus(false, now),
            Action::Ok => {
                if let Some(s) = self.updates.current() {
                    self.updates.set_focus(false, now);
                    let fx = match s.open {
                        home_updates::Open::Nothing => vec![],
                        home_updates::Open::Settings => {
                            if !s.settings_row.is_empty() {
                                self.tv.borrow_mut().focus_settings_row(s.settings_row);
                            }
                            self.tv.borrow_mut().open_app_route(AppId::Home, Route::Other(leanback::host::tv::ROUTE_SETTINGS.into()))
                        }
                        home_updates::Open::Wny => self.tv.borrow_mut().open_app_route(AppId::Wny, Route::Other("wny.root".into())),
                        home_updates::Open::Request(tvdb) => vec![Effect::Open(AppId::Video, Route::Other(format!("{}show:{tvdb}", adapters::request_screen::ROUTE_PREFIX)))],
                        home_updates::Open::Play(id, title) => vec![Effect::Toast(format!("Loading {title}\u{2026}")), Effect::Custom(format!("jfplay\u{1e}{id}\u{1e}{title}"))],
                        home_updates::Open::Show(spec, title) => vec![Effect::Open(AppId::Video, Route::Other(format!("{}{spec}\u{1f}{title}", adapters::series_screen::ROUTE_PREFIX)))],
                    };
                    self.run_effects(fx);
                }
            }
            // Up and Down wake the rail (the focus goes back to it) and move there.
            Action::Up | Action::Down => {
                self.updates.set_focus(false, now);
                return false;
            }
            _ => return false,
        }
        true
    }

    /// Now Playing chip (W1143). Up from the top of Home focuses it. OK opens the player. A long press opens Pause / Stop / Stay here.
    fn chip_key(&self, action: leanback::Action) -> bool {
        use leanback::action::Action;
        use leanback::chip::{Chip, QUEUE_OPTIONS};
        // Volume and channel always reach the host, including while the chip menu is open.
        if matches!(action, Action::VolumeUp | Action::VolumeDown | Action::Mute | Action::ChannelUp | Action::ChannelDown) {
            return false;
        }
        if let Some(i) = self.chip_menu.get() {
            match action {
                Action::Up => self.chip_menu.set(Some(i.saturating_sub(1))),
                Action::Down => self.chip_menu.set(Some((i + 1).min(2))),
                Action::Ok | Action::PlayPause => {
                    match i {
                        0 => self.say(&self.media.toggle_pause()),
                        1 => {
                            self.video_pic.set_visible(false);
                            self.say(&self.media.stop_active());
                        }
                        _ => self.say(""),
                    }
                    self.chip_menu.set(None);
                    self.chip_focused.set(false);
                }
                Action::Back => self.chip_menu.set(None),
                _ => {}
            }
            return true;
        }
        let on_home = {
            let tv = self.tv.borrow();
            tv.depth() == 1 && tv.top().route() == Route::Home
        };
        if !on_home || self.media.now_playing_chip().is_none() || self.mini.widget().is_visible() {
            self.chip_focused.set(false);
            return false;
        }
        if !self.chip_focused.get() {
            let at_top = self.tv.borrow().top().focused() == Some(0);
            if action == Action::Up && at_top {
                self.chip_focused.set(true);
                self.say("Now playing. OK opens it. Hold OK for pause and stop.");
                return true;
            }
            return false;
        }
        let Some((app, np)) = self.media.now_playing_chip() else {
            self.chip_focused.set(false);
            return false;
        };
        match action {
            Action::Down | Action::Back => {
                self.chip_focused.set(false);
                self.say("");
                true
            }
            other => {
                let fx = Chip::new(app, &np).handle(other);
                if fx.is_empty() {
                    return true;
                }
                if fx.iter().any(|e| matches!(e, Effect::Custom(k) if k == QUEUE_OPTIONS)) {
                    self.chip_menu.set(Some(0));
                    return true;
                }
                self.chip_focused.set(false);
                self.run_effects(fx);
                true
            }
        }
    }

    /// Start a movie or episode from the video server, from where it was left.
    fn start_jf(&self, r: jf::Ready) {
        // A clip covers the load: while it plays the start of the stream is fetched in the background (warm-up), so the film starts
        // with the server awake and the first megabytes already on the wire's far side cache. Skip cuts it short.
        let (tr_dir, nat_dir, seed) = (breaks::transitions_dir(), breaks::nature_dir(), breaks::seed_now());
        let intro: Vec<breaks::Item> = if breaks::enabled() { breaks::plan_break(&tr_dir, &breaks::transitions_in(&tr_dir), &nat_dir, &breaks::nature_in(&nat_dir), seed) } else { Vec::new() };
        self.classic.set(false);
        *self.yt_now.borrow_mut() = None;
        *self.music_now.borrow_mut() = None;
        self.break_queue.borrow_mut().clear();
        self.break_outro.set(true);
        if !intro.is_empty() {
            *self.break_queue.borrow_mut() = intro.into();
            *self.jf_pending.borrow_mut() = Some(r.clone());
            breaks::warm_up(&r.url);
            if self.next_break_item() {
                self.video_pic.set_visible(true);
                self.media.announce(&r.title, &r.subtitle);
                if self.tv.borrow().top().route() != Route::Playback {
                    let fx = self.tv.borrow_mut().open_app_route(AppId::Video, Route::Playback);
                    self.run_effects(fx);
                }
                return;
            }
            *self.jf_pending.borrow_mut() = None;
        }
        self.begin_jf(r);
    }

    /// Start the film or episode itself.
    fn begin_jf(&self, r: jf::Ready) {
        self.ad_cover.set(None);
        self.classic.set(false);
        *self.yt_now.borrow_mut() = None;
        self.break_queue.borrow_mut().clear();
        *self.music_now.borrow_mut() = None;
        match self.media.play_video(&r.url, false) {
            Ok(_) => {
                self.media.announce(&r.title, &r.subtitle);
                self.jf_resume.set((r.resume_secs >= 20).then_some(r.resume_secs));
                self.video_pic.set_visible(true);
                self.say(&format!("{} \u{2014} buffering\u{2026}", r.title));
                self.jf_reported.set(0);
                self.jf_last_pos.set(r.resume_secs);
                let started = r.clone();
                let at = r.resume_secs;
                std::thread::spawn(move || jf::report(&started, at, jf::Report::Start));
                *self.jf_now.borrow_mut() = Some(r);
                self.bar.borrow_mut().raise(self.now_ms(), leanback::playbar::Raise::Event);
                if self.tv.borrow().top().route() != Route::Playback {
                    let fx = self.tv.borrow_mut().open_app_route(AppId::Video, Route::Playback);
                    self.run_effects(fx);
                }
            }
            Err(e) => self.say(&e),
        }
    }

    /// While a Jellyfin item plays: every 30 s tell the server where it is, and when the viewer leaves (or something else starts) say
    /// where it stopped, so the server keeps the resume point and marks a finished film watched.
    fn jf_tick(&self) {
        let Some(r) = self.jf_now.borrow().clone() else { return };
        // Back from the player leaves the film playing (in the corner column): it is still being watched, so its record and the
        // progress reports carry on. Only stopping it, or something else taking over, ends it.
        let watching = self.media.has_playback() && self.media.active_is_video() && !self.classic.get() && self.yt_now.borrow().is_none();
        // The picture just reached its end: leave the record for `on_video_end`, which reports it and rolls into the next episode. Clearing
        // it here first (playback stops being "active" at the end) left nothing to follow.
        if !watching && self.media.video_ended() {
            return;
        }
        if !watching {
            *self.jf_now.borrow_mut() = None;
            self.jf_resume.set(None);
            let at = self.jf_last_pos.get();
            std::thread::spawn(move || jf::report(&r, at, jf::Report::Stop));
            return;
        }
        let (pos, dur, ..) = self.media.bar_numbers();
        // Resume once the player knows the length (a seek before that is lost).
        if let (Some(at), Some(_)) = (self.jf_resume.get(), dur) {
            self.jf_resume.set(None);
            let _ = self.media.seek(at as i64);
            return;
        }
        let pos = pos as u64;
        if pos >= 1 {
            self.jf_last_pos.set(pos);
        }
        if pos >= 5 && pos.abs_diff(self.jf_reported.get()) >= 30 {
            self.jf_reported.set(pos);
            let paused = self.media.is_user_paused();
            std::thread::spawn(move || jf::report(&r, pos, jf::Report::Progress { paused }));
        }
    }

    /// Save the queue and where we are in it, so another device can carry on (every 30 s while it plays, and when a song starts).
    fn save_queue(&self, position_secs: u64) {
        let Some(now) = self.music_now.borrow().as_ref().map(|s| s.id.clone()) else { return };
        let ids = self.music_all.borrow().clone();
        sync::play_queue(&ids, &now, position_secs);
        self.queue_saved.set(self.now_ms());
    }

    /// While a queue plays: apply a resume position once the song's length is known, and keep the saved queue up to date.
    fn queue_tick(&self) {
        if self.music_now.borrow().is_none() || self.media.sync_song_id().is_none() {
            return;
        }
        let (pos, dur, ..) = self.media.music_numbers();
        if let (Some(at), Some(_)) = (self.music_seek.get(), dur) {
            self.music_seek.set(None);
            let _ = self.media.seek(at as i64);
            return;
        }
        if self.now_ms().saturating_sub(self.queue_saved.get()) >= 30_000 && pos >= 10.0 {
            self.save_queue(pos as u64);
        }
    }

    /// Play the next song of the queue (an album or an artist's songs). False when the queue is empty.
    fn next_song(&self) -> bool {
        let song = self.music_queue.borrow_mut().pop_front();
        let Some(song) = song else { return false };
        match self.media.play_music(&song.uri) {
            Ok(_) => {
                self.media.announce(&song.title, &format!("{} \u{b7} {}", song.artist, song.album));
                self.music_seek.set((song.start_secs >= 5).then_some(song.start_secs));
                *self.music_now.borrow_mut() = Some(song.clone());
                self.save_queue(0);
                self.bar.borrow_mut().raise(self.now_ms(), leanback::playbar::Raise::Event);
                self.say(&format!("{} \u{2014} {}", song.title, song.artist));
                true
            }
            Err(e) => {
                self.say(&e);
                false
            }
        }
    }

    /// Like and rating for the Airsonic song that is playing (EPIC-SYNC S103). Yellow likes (a second press un-likes); 1-5 rate it, on
    /// Home and the player only, so typing a channel number or a search is never taken for a rating.
    fn sync_key(&self, action: leanback::Action) {
        use leanback::Action as A;
        let Some(id) = self.media.sync_song_id() else { return };
        match action {
            A::Yellow => {
                let on = self.liked.borrow_mut().insert(id.clone());
                if !on {
                    self.liked.borrow_mut().remove(&id);
                }
                sync::star(&id, on);
                self.say(if on { "\u{2605} Liked" } else { "Like removed" });
            }
            A::Digit(n) if (1..=5).contains(&n) => {
                let route = self.tv.borrow().top().route();
                // Home, the player and the music screens (shelves and album pages): never where a number means something else.
                if matches!(&route, Route::Home | Route::Playback | Route::NowPlaying | Route::MusicHome) || matches!(&route, Route::Other(k) if k.starts_with("music")) {
                    sync::rating(&id, n);
                    self.say(&format!("{} stars", n));
                }
            }
            _ => {}
        }
    }

    /// The "you already have this film" question: Up/Down choose, OK plays the one chosen, Back cancels. Also the Blue key, while a
    /// streamed film plays, to move over to your own copy. Returns true when the key was used.
    fn choice_key(&self, action: leanback::Action) -> bool {
        use leanback::Action as A;
        let open = self.choice.borrow().is_some();
        if !open {
            // While a streamed film that you also own is playing, Blue plays your copy instead.
            if action == A::Blue && self.tv.borrow().top().route() == Route::Playback {
                if let Some((_, local)) = self.playing_local() {
                    let fx = vec![Effect::Toast("Playing your copy\u{2026}".into()), Effect::Custom(format!("jfplay\u{1e}{}\u{1e}{}", local.id, local.title))];
                    self.run_effects(fx);
                    return true;
                }
            }
            return false;
        }
        match action {
            A::Up | A::Down | A::Left | A::Right => {
                if let Some(c) = self.choice.borrow_mut().as_mut() {
                    c.selected = 1 - c.selected.min(1);
                }
            }
            A::Back => {
                *self.choice.borrow_mut() = None;
            }
            A::Ok | A::Play | A::PlayPause => {
                let c = self.choice.borrow_mut().take();
                if let Some(c) = c {
                    if c.selected == 0 {
                        self.run_effects(vec![Effect::Custom(format!("jfplay\u{1e}{}\u{1e}{}", c.local.id, c.local.title))]);
                    } else {
                        // The stream: tune it without asking again.
                        match self.tune_live_ask(&c.channel, false) {
                            Ok(msg) => self.say(&msg),
                            Err(e) => self.say(&e),
                        }
                    }
                }
            }
            _ => {}
        }
        true
    }

    /// The film on the Live channel now playing, when you also have it on your server.
    fn playing_local(&self) -> Option<(String, jf::LocalFilm)> {
        if self.classic.get() || self.yt_now.borrow().is_some() || self.jf_now.borrow().is_some() || !self.media.is_live() {
            return None;
        }
        let guide = live::LiveSlot::with(|s| s.guide.clone())?;
        let g = guide.borrow();
        let p = g.focused_programme()?;
        let now = chrono::Utc::now().timestamp();
        if !(p.start <= now && now < p.end) || (p.end - p.start) / 60 < nv::lb::guide_src::FILM_SLOT_MIN as i64 {
            return None;
        }
        jf::local_copy(&p.title, None).map(|f| (p.title.clone(), f))
    }

    /// Red on the full-screen player of a Live channel records what is on now (to its end), under the same rules as the guide's
    /// "Record this programme": not a film you already have, nothing copy-protected.
    fn record_key(&self, action: leanback::Action) -> bool {
        if action != leanback::Action::Red || self.tv.borrow().top().route() != Route::Playback || !self.media.is_live() || self.ad_cover.get().is_some() || self.classic.get() {
            return false;
        }
        let now = chrono::Utc::now().timestamp();
        let rest = live::LiveSlot::with(|s| {
            let g = s.guide.borrow();
            let (ch, p) = (g.focused_channel()?, g.focused_programme()?);
            (p.start <= now && now < p.end).then(|| format!("{}\u{1e}{}\u{1e}{}\u{1e}{}\u{1e}{}", ch.id, ch.name, p.title, p.start, p.end))
        })
        .flatten();
        match rest {
            Some(r) => {
                let msg = self.record_programme(&r);
                self.say(&msg);
            }
            None => self.say("Nothing to record here"),
        }
        true
    }

    /// Stop, when nothing is playing, calls the caching widget in; a second press while it shows opens Settings > Caching.
    fn cache_key(&self, action: leanback::Action) -> bool {
        if action != leanback::Action::Stop || self.media.has_playback() {
            return false;
        }
        if self.cache_widget.is_shown() {
            self.say("Caching settings are not built yet");
        } else {
            self.cache_called.set(true);
        }
        true
    }

    /// Slide the caching widget in or out (twice a second).
    fn update_cache_widget(&self) {
        let now = self.now_ms();
        cachework::set_playing(self.media.has_playback());
        // A picture that is playing is attended: the screensaver must not cover it after ten quiet minutes. (Video only: music keeps its ambient
        // screen, and a pause by the viewer is not playing, so a long pause still gets the screensaver.)
        let video = self.media.now_playing_chip().is_some_and(|(app, _)| app == AppId::Video);
        self.idle.borrow_mut().set_playing(video && !self.media.is_user_paused());
        let (at, _) = *self.disk_seen.borrow();
        if at == 0 || now.saturating_sub(at) > 10_000 {
            *self.disk_seen.borrow_mut() = (now.max(1), cachework::disk_figures());
        }
        let disk = self.disk_seen.borrow().1;
        let route = self.tv.borrow().top().route();
        // Popups stay off full-screen video and off a request page, where they would cover the summary.
        let on_home = route == Route::Home && self.tv.borrow().depth() == 1;
        let over_video = on_home || route == Route::Playback || self.ad_cover.get().is_some() || matches!(&route, Route::Other(r) if r.starts_with(adapters::request_screen::ROUTE_PREFIX));
        let called = self.cache_called.replace(false);
        self.cache_widget.update(now, over_video, called, &cachework::snapshot(), disk);
        // Prowlarr's popup shares the corner and waits while the Ring Cache one is up.
        self.prowlarr_widget.update(now, over_video, self.cache_widget.is_shown(), mediamgmt::prowlarr().as_ref());
        // NZBGet's popup goes last: it waits for the Ring Cache and Prowlarr popups, then stays while downloads run.
        self.nzbget_widget.update(now, over_video, self.cache_widget.is_shown() || self.prowlarr_widget.is_shown(), mediamgmt::nzbget().as_ref());
    }

    /// Info, while the mini player is showing (anywhere but Home, where Info opens the notifications), returns to the full player.
    fn mini_key(&self, action: leanback::Action) -> bool {
        if action != leanback::Action::Info || !self.mini.widget().is_visible() {
            return false;
        }
        self.return_to_player()
    }

    /// Back on Home itself (nothing left to go back to) while media plays: open that player. False elsewhere.
    fn back_opens_player(&self) -> bool {
        let at_home_root = self.tv.borrow().top().route() == Route::Home && self.tv.borrow().depth() == 1;
        // A question owns Back while it shows (the notifications are handled earlier).
        if !at_home_root || self.choice.borrow().is_some() {
            return false;
        }
        self.open_player()
    }

    /// Open the full player for what is playing, from any screen but Home and the player itself. False when there is nothing to return to.
    fn return_to_player(&self) -> bool {
        let route = self.tv.borrow().top().route();
        if route == Route::Home || route == Route::Playback {
            return false;
        }
        self.open_player()
    }

    fn open_player(&self) -> bool {
        if self.media.active_is_video() {
            let fx = self.tv.borrow_mut().open_app_route(AppId::Video, Route::Playback);
            self.run_effects(fx);
        } else if let Some(page) = self.music_page.borrow().clone() {
            let fx = self.tv.borrow_mut().open_app_route(AppId::Music, Route::Other(format!("{}{page}", adapters::album_page_prefix())));
            self.run_effects(fx);
        } else {
            // A podcast returns to the podcast pages, a station to Radio.
            let key = if podcasts::status().is_some() { "music.podcasts" } else { "music.radio" };
            let fx = self.tv.borrow_mut().open_app_route(AppId::Music, Route::Other(key.into()));
            self.run_effects(fx);
        }
        true
    }

    /// Which of Home, Back, Previous, Play/Pause and Next do something on this screen, and the mini player.
    fn update_nav(&self) {
        let route = self.tv.borrow().top().route();
        let depth = self.tv.borrow().depth();
        let has = self.media.has_playback();
        let on_player = route == Route::Playback;
        let queue_more = !self.music_queue.borrow().is_empty();
        let music = self.music_now.borrow().is_some() && self.media.sync_song_id().is_some();
        let live = self.media.is_live() && !self.classic.get() && self.yt_now.borrow().is_none() && self.jf_now.borrow().is_none();
        let yt = self.yt_now.borrow().clone().is_some_and(|(c, v)| yt_guide::next_after(&c, &v).is_some());
        let state = nav_view::NavState {
            home: route != Route::Home,
            back: depth > 1,
            previous: has && (music || live || yt || self.classic.get()),
            play_pause: has,
            next: has && (queue_more || live || yt || self.classic.get()),
            playing: has && !self.media.is_user_paused(),
        };
        self.navbar.update(state);
        // The player's own bar carries these controls: the row steps aside while it is open.
        let on_home = route == Route::Home && depth == 1;
        let keys_visible = !on_home && !(on_player && self.bar_view.widget().is_visible());
        self.navbar.set_visible(keys_visible);
        self.mini.set_above_keys(keys_visible);
        // One back pill, lower left, on every screen (on the player only while its bar is up; never over the screensaver).
        let saver = self.idle.borrow().state(self.now_ms()) == leanback::idle::IdleState::Screensaver;
        self.home_back.update(depth, !saver && !(on_player && !self.bar_view.widget().is_visible()));
        // A commercial break (or the stinger and ident before a title) only makes sense on the player's own screen: leaving it ends it.
        if self.ad_cover.get().is_some() && !on_player {
            self.ad_cover.set(None);
            self.break_queue.borrow_mut().clear();
            *self.yt_pending.borrow_mut() = None;
            *self.live_pending.borrow_mut() = None;
            *self.jf_pending.borrow_mut() = None;
            self.media.stop_active();
            self.mini_hide();
            return;
        }
        // The mini player: something plays and its own screen is not showing (and nothing is covering the picture).
        let covered = self.ad_cover.get().is_some() || self.choice.borrow().is_some();
        // The guides show their own live picture: a second one in the corner would only cover them.
        let in_guide = matches!(route, Route::LiveGuide | Route::YouTubeGuide);
        // The Radio page is the station's own player (art, title, what is playing): a second box on top of it would repeat it.
        let on_radio_page = matches!(route, Route::Other(ref k) if k.contains("radio")) && self.media.live_radio();
        // An audio app (Music, Digital Radio, Podcasts) is open while audio plays: its own screens show what is playing, so the corner
        // box would only repeat it. A video keeps its picture-in-picture.
        let in_audio_app = matches!(route, Route::MusicHome | Route::NowPlaying) || matches!(&route, Route::Other(k) if k.starts_with("music") || k.contains("radio") || k.contains("podcast"));
        let music_app_owns = in_audio_app && !self.media.active_is_video();
        if !has || on_player || covered || in_guide || saver || on_radio_page || music_app_owns || self.media.video_dead() {
            self.mini_hide();
            return;
        }
        let video = self.media.active_is_video();
        let (position, duration, ..) = if video { self.media.bar_numbers() } else { self.media.music_numbers() };
        let (mut title, subtitle) = self.media.chip_lines();
        if title.trim().is_empty() {
            title = self.tv.borrow().now_playing().map(|(_, n)| n.title).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| if video { "Video".into() } else { "Now playing".into() });
        }
        let radio = self.media.live_radio() && !video;
        let podcast = !video && !music && !radio && podcasts::status().is_some();
        let placeholder = if radio { icons::Icon::Radio } else if podcast { icons::Icon::Microphone } else { icons::Icon::Music };
        let mut info = nav_view::MiniInfo {
            title,
            subtitle,
            video,
            placeholder,
            playing: !self.media.is_user_paused(),
            can_previous: state.previous,
            can_next: state.next,
            can_return: route != Route::Home,
            ..Default::default()
        };
        if podcast {
            info.art_url = podcasts::art();
        }
        if radio {
            // The station's logo, once one has been found (the placeholder icon until then).
            info.art_url = mde_media_core::stationart::lookup(&info.title);
        }
        if let Some(d) = duration.filter(|d| *d > 0.0) {
            info.fraction = (position / d) as f32;
        }
        if music {
            if let Some(s) = self.music_now.borrow().as_ref() {
                info.title = s.title.clone();
                info.subtitle = s.artist.clone();
                info.art_url = s.art.clone();
            }
        }
        // The column's information is what the full player bar knows: source, channel, programme or episode, synopsis, what is next.
        let pi = if video { Some(self.play_info()) } else if music { Some(self.music_info()) } else { None };
        info.live = self.media.is_live();
        if let Some(p) = pi {
            if !p.title.trim().is_empty() {
                info.title = p.title.clone();
            }
            if !p.subtitle.trim().is_empty() {
                info.subtitle = p.subtitle.clone();
            }
            info.live = p.live && !p.scheduled || (p.live && p.scheduled);
            info.source = p.source.clone();
            info.channel = p.channel.clone();
            info.aired = p.aired.clone();
            info.description = p.description.clone();
            info.next = p.next.as_ref().map(|n| n.title.clone()).unwrap_or_default();
            info.note = p.local_note.clone().unwrap_or_default();
            if info.art_url.is_none() && !video {
                info.art_url = p.art_url.clone();
            }
            if let Some(d) = p.duration.filter(|d| *d > 0.0) {
                info.fraction = p.fraction();
                info.time_text = format!("{} / {}  \u{b7}  {} left", nav_view::clock_text(p.position), nav_view::clock_text(d), nav_view::clock_text((d - p.position).max(0.0)));
            } else if p.live {
                info.time_text = match p.behind_live.filter(|b| *b > 5.0) {
                    Some(b) => format!("Live  \u{b7}  {} behind", nav_view::clock_text(b)),
                    None => "Live".into(),
                };
            }
        } else if radio {
            info.source = "Digital Radio".into();
            info.time_text = "Live".into();
            if let Some(t) = self.media.stream_title().filter(|t| !t.trim().is_empty()) {
                info.description = format!("Now playing: {t}");
            }
        } else if podcast {
            info.source = "Podcast".into();
        }
        if let Some((_, vid)) = self.yt_now.borrow().clone() {
            if info.description.is_empty() {
                info.description = yt_guide::description_cached(&vid).unwrap_or_default();
            }
        }
        if let Some(r) = self.jf_now.borrow().as_ref().filter(|_| video) {
            if let Some(f) = jf::facts_cached(&r.item_id) {
                info.facts = [f.line.clone(), f.tech.clone()].into_iter().filter(|s| !s.is_empty()).collect();
                info.credits = f.credits.clone();
            }
        }
        if info.time_text.is_empty() {
            if let Some(d) = duration.filter(|d| *d > 0.0) {
                info.time_text = format!("{} / {}  \u{b7}  {} left", nav_view::clock_text(position), nav_view::clock_text(d), nav_view::clock_text((d - position).max(0.0)));
            }
        }
        // Pages reflow into the left two thirds while the column is up.
        self.fit_pages(true);
        if video {
            self.mini.set_video_paintable(self.media.video_paintable().as_ref());
            self.mini.set_spectrum(None);
        } else {
            self.mini.set_spectrum(self.media.spectrum_tap(true));
        }
        self.mini.update(&info);
    }

    /// Scale the pages into the left two thirds while the player column shows (Home already makes room for it). The page is laid
    /// out on a canvas as wide as the screen and as tall as the scale needs, so its bottom strip stays at the bottom.
    fn fit_pages(&self, column: bool) {
        let (w, h) = self.page_size;
        let on_home = self.tv.borrow().top().route() == Route::Home;
        let shrink = column && !on_home;
        let s = if shrink { (w as f64 - nav_view::MINI_W as f64 * self.metrics.scale) / w as f64 } else { 1.0 };
        let key = (s * 1000.0) as i32;
        if self.page_fit.get() == key {
            return;
        }
        self.page_fit.set(key);
        self.page_root.set_size_request(w, (h as f64 / s).round() as i32);
        let t = if shrink { Some(gtk::gsk::Transform::new().scale(s as f32, s as f32)) } else { None };
        self.page_host.set_child_transform(&self.page_root, t.as_ref());
        // The small clock stays centred over the pages, not over the whole screen.
        self.clock.set_margin_end(if shrink { (nav_view::MINI_W as f64 * self.metrics.scale).round() as i32 } else { 0 });
    }

    fn mini_hide(&self) {
        self.mini.hide();
        self.media.spectrum_tap(false);
        self.fit_pages(false);
    }

    /// Show or hide the question.
    fn update_choice(&self) {
        match self.choice.borrow().as_ref() {
            Some(c) => {
                let options = vec![
                    (format!("Play your copy"), c.local.label()),
                    ("Watch the stream".to_string(), "Live, already under way, with ads".to_string()),
                ];
                self.choice_view.show(&c.title, "You already have this film on your server.", &options, c.selected);
            }
            None => self.choice_view.hide(),
        }
    }

    /// The playback bar's keys while a video is full screen. Returns true when the key was used.
    fn playbar_key(&self, action: leanback::Action) -> bool {
        use leanback::playbar::Raise;
        use leanback::Action as A;
        if self.tv.borrow().top().route() != Route::Playback || !self.media.has_playback() {
            return false;
        }
        let now = self.now_ms();
        // Fast-forward and rewind seek a film or an episode. (The player screen is built as a live one, whose seek keys only show
        // information, so a recording's seek keys are taken here.)
        if matches!(action, A::SeekBack | A::SeekForward) && self.ad_cover.get().is_none() && !self.media.is_live() && self.media.active_is_video() {
            self.bar.borrow_mut().raise(now, Raise::Event);
            self.transport(action);
            return true;
        }
        // During a commercial break the video is ready and waiting: OK, Right or Next skips to it.
        if self.skip_ready() && matches!(action, A::Ok | A::Right | A::Next | A::SeekForward) {
            if self.start_live_pending() || self.start_jf_pending() {
                return true;
            }
            let pending = self.yt_pending.borrow_mut().take();
            if let Some(body) = pending {
                self.start_youtube(&body);
            }
            return true;
        }
        let hold = self.bar_hold();
        let open = self.bar.borrow_mut().visible(now, hold);
        match action {
            A::Info | A::Menu => {
                self.bar.borrow_mut().raise(now, Raise::Toggle);
                return true;
            }
            A::Back if open => {
                self.bar.borrow_mut().hide();
                return true;
            }
            A::Left | A::Right if !open => {
                // The first press shows the bar and seeks.
                self.bar.borrow_mut().raise(now, Raise::Event);
                self.transport(if action == A::Left { A::SeekBack } else { A::SeekForward });
                return true;
            }
            A::Up | A::Down | A::Left | A::Right | A::Ok if !open => {
                self.bar.borrow_mut().raise(now, Raise::Event);
                return action != A::Ok;
            }
            _ => {}
        }
        if !open {
            return false;
        }
        self.bar.borrow_mut().touch(now);
        let in_controls = self.bar.borrow().in_controls;
        match action {
            A::Down => self.bar.borrow_mut().vertical(true),
            A::Up => self.bar.borrow_mut().vertical(false),
            A::Left if in_controls => {
                self.bar.borrow_mut().step(-1);
                true
            }
            A::Right if in_controls => {
                self.bar.borrow_mut().step(1);
                true
            }
            A::Left => {
                self.transport(A::SeekBack);
                true
            }
            A::Right => {
                self.transport(A::SeekForward);
                true
            }
            A::Ok if in_controls => {
                let focus = self.bar.borrow().focus;
                let a = match focus {
                    0 => A::Previous,
                    1 => A::SeekBack,
                    2 => A::PlayPause,
                    3 => A::SeekForward,
                    _ => A::Next,
                };
                self.transport(a);
                true
            }
            // Any other key (volume, play/pause, channel) acts as usual and keeps the bar up.
            _ => false,
        }
    }

    /// A commercial is on and the video behind it is loaded and ready.
    fn skip_ready(&self) -> bool {
        self.ad_cover.get().is_some() && (self.yt_pending.borrow().is_some() || self.live_pending.borrow().is_some() || self.jf_pending.borrow().is_some())
    }

    /// Start the film or episode that was waiting for its stinger and ident. False when none was waiting.
    fn start_jf_pending(&self) -> bool {
        let r = self.jf_pending.borrow_mut().take();
        let Some(r) = r else { return false };
        self.break_queue.borrow_mut().clear();
        self.begin_jf(r);
        true
    }

    /// Start the Live channel that was waiting for its stinger and ident. False when none was waiting.
    fn start_live_pending(&self) -> bool {
        let uri = self.live_pending.borrow_mut().take();
        let Some(uri) = uri else { return false };
        self.ad_cover.set(None);
        self.break_queue.borrow_mut().clear();
        match self.media.play_video(&uri, true) {
            Ok(m) => self.say(&m),
            Err(e) => self.say(&e),
        }
        self.bar.borrow_mut().raise(self.now_ms(), leanback::playbar::Raise::Event);
        true
    }

    /// The bar stays up while paused or while a commercial covers a load.
    fn bar_hold(&self) -> bool {
        self.media.is_user_paused()
    }

    /// Gather what the bar shows.
    fn play_info(&self) -> leanback::playbar::PlayInfo {
        use leanback::playbar::{NextUp, PlayInfo};
        let (position, duration, live, buffered, buffering, behind, paused) = self.media.bar_numbers();
        let (title, subtitle) = self.media.chip_lines();
        let mut i = PlayInfo { title, subtitle, position, duration, live, paused, buffered, buffering, behind_live: behind, cover: self.ad_cover.get().is_some(), ..Default::default() };
        let yt = self.yt_now.borrow().clone();
        if let Some((_, local)) = self.playing_local() {
            i.local_note = Some(format!("Also on your server \u{b7} {} \u{b7} Blue plays it", local.label()));
        }
        if let (Some(r), false) = (self.jf_now.borrow().as_ref(), self.classic.get() || yt.is_some()) {
            i.source = r.source_name.clone();
            i.title = r.title.clone();
            i.subtitle = r.subtitle.clone();
            i.description = r.overview.clone();
            i.art_url = r.art.clone();
            if i.duration.is_none() && r.runtime_secs > 0 {
                i.duration = Some(r.runtime_secs as f64);
            }
            if i.fraction() > 0.0 {
                i.status = leanback::status::CardStatus::InProgress((i.fraction() * 100.0) as u8);
            }
            return i;
        }
        if self.classic.get() {
            i.source = nv::mbo::TAG.into();
            i.channel = format!("{}  MBO Nature", nv::mbo::NUMBER);
            if let Some(item) = self.classic_now.borrow().as_ref() {
                i.title = item.title.clone();
                i.subtitle = match item.kind {
                    breaks::Kind::Ident => "Station ident".into(),
                    breaks::Kind::Nature => "Nature".into(),
                };
            }
            i.description = "Hi-def nature footage (public domain and CC0) with a music bed, and the MBO station ident.".into();
            return i;
        }
        if let Some((channel, video)) = yt {
            i.source = "YouTube".into();
            if let Some((t, ch, published, thumb)) = yt_guide::details(&video) {
                i.title = t;
                i.subtitle = ch;
                i.art_url = Some(thumb);
                if published > 0 {
                    i.aired = format!("Posted {}", nv::ytguide::ago(chrono::Utc::now().timestamp(), published));
                }
            }
            let cached = self.bar_next.borrow().0 == video;
            if !cached {
                let next = yt_guide::next_after(&channel, &video).map(|(id, title)| NextUp { title, art_url: Some(nv::ytguide::thumbnail(&id)) });
                *self.bar_next.borrow_mut() = (video.clone(), next);
            }
            i.next = self.bar_next.borrow().1.clone();
            if !i.live && i.fraction() > 0.0 {
                i.status = leanback::status::CardStatus::InProgress((i.fraction() * 100.0) as u8);
            }
        } else if i.live {
            i.source = "Live TV".into();
            // The channel and the programme on air, from the Live guide.
            let now = chrono::Utc::now().timestamp();
            let guide = live::LiveSlot::with(|s| s.guide.clone());
            if let Some(g) = guide {
                let g = g.borrow();
                if let Some(ch) = g.focused_channel() {
                    i.source = ch.source.clone();
                    i.channel = match ch.number {
                        Some(n) => format!("{n}  {}", ch.name),
                        None => ch.name.clone(),
                    };
                    i.art_url = ch.logo_url.clone();
                    i.subtitle = ch.name.clone();
                    i.title = ch.name.clone();
                }
                if let Some(p) = g.focused_programme().filter(|p| p.start <= now && now < p.end) {
                    i.title = p.title.clone();
                    i.description = p.description.clone().unwrap_or_default();
                    if p.poster_url.is_some() {
                        i.art_url = p.poster_url.clone();
                    }
                    i.scheduled = true;
                    i.position = (now - p.start) as f64;
                    i.duration = Some((p.end - p.start) as f64);
                }
                if let Some(n) = g.next_programme(now) {
                    let at = chrono::DateTime::from_timestamp(n.start, 0).map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default();
                    i.next = Some(NextUp { title: format!("{at}  {}", n.title), art_url: None });
                }
            }
        }
        i
    }

    /// Daytime (07:00-18:59) is high contrast for a lit room, Evening is soft: switch at the hour without a restart.
    fn check_theme(&self) {
        let want = leanback::view::current_theme();
        if want != self.theme_now.get() {
            self.theme_now.set(want);
            leanback::view::apply_theme(&self.theme_css, &self.metrics, want);
        }
    }

    /// What the bar shows for the song that is playing from the library.
    fn music_info(&self) -> leanback::playbar::PlayInfo {
        use leanback::playbar::{NextUp, PlayInfo};
        let (position, duration, _, buffered, buffering, _, paused) = self.media.music_numbers();
        let mut i = PlayInfo { position, duration, paused, buffered, buffering, audio_only: true, source: "Music".into(), ..Default::default() };
        if let Some(s) = self.music_now.borrow().as_ref() {
            i.title = s.title.clone();
            i.subtitle = s.artist.clone();
            // Where it came from and how far through: "Hotel California \u{b7} song 3 of 12".
            let total = self.music_all.borrow().len();
            let pos = total.saturating_sub(self.music_queue.borrow().len());
            let source = self.music_source.borrow().clone();
            i.channel = match (source.is_empty(), total) {
                (false, n) if n > 1 => format!("{source} \u{b7} song {pos} of {n}"),
                (false, _) => source,
                _ => s.album.clone(),
            };
            i.art_url = s.art.clone();
        }
        if self.liked.borrow().contains(&self.media.sync_song_id().unwrap_or_default()) {
            i.aired = "\u{2605} Liked".into();
        }
        i.next = self.music_queue.borrow().front().map(|n| NextUp { title: format!("{} \u{2014} {}", n.title, n.artist), art_url: n.art.clone() });
        i
    }

    /// Show, update or hide the playback bar (called by the half-second timer).
    fn update_playbar(&self) {
        // A song from the library that is playing: the same bar tells what it is, on whatever screen the viewer is on.
        let music = self.music_now.borrow().is_some() && self.media.sync_song_id().is_some() && self.tv.borrow().top().route() != Route::Playback;
        if music {
            let now = self.now_ms();
            if !self.bar.borrow_mut().visible(now, self.media.is_user_paused()) {
                self.bar_view.hide();
            } else {
                let secs = chrono::Local::now().time();
                use chrono::Timelike;
                self.bar_view.update(&self.music_info(), &self.bar.borrow(), secs.num_seconds_from_midnight());
            }
            return;
        }
        let playing = self.tv.borrow().top().route() == Route::Playback && self.media.has_playback();
        // A commercial break: everything but the picture is dimmed, and the Skip bubble shows once the video is ready.
        let cover = playing && self.ad_cover.get().is_some();
        let dim = if cover { 0.12 } else { 1.0 };
        self.clock.set_opacity(dim);
        self.status.set_opacity(dim);
        self.chip.set_opacity(dim);
        self.bar_view.set_skip(cover && (self.yt_pending.borrow().is_some() || self.live_pending.borrow().is_some() || self.jf_pending.borrow().is_some()));
        if cover {
            self.bar_view.hide();
            return;
        }
        if !playing {
            self.bar_view.hide();
            self.bar.borrow_mut().hide();
            return;
        }
        let now = self.now_ms();
        let hold = self.bar_hold();
        if !self.bar.borrow_mut().visible(now, hold) {
            self.bar_view.hide();
            return;
        }
        let secs = chrono::Local::now().time();
        use chrono::Timelike;
        self.bar_view.update(&self.play_info(), &self.bar.borrow(), secs.num_seconds_from_midnight());
    }

    fn key(&self, action: leanback::Action) {
        let now = self.now_ms();
        // The first key after the screensaver only wakes the screen; it must not also act.
        if !self.idle.borrow_mut().input(now) {
            self.render();
            return;
        }
        if self.buf.is_active() {
            use leanback::Action as A;
            match action {
                A::Back | A::Stop => {
                    self.buffer_give_up();
                    return;
                }
                A::Ok | A::Play | A::PlayPause => {
                    self.buf.retry();
                    self.say(&self.media.retry_current().unwrap_or_else(|e| e));
                    self.render();
                    return;
                }
                A::Info | A::Menu => {
                    self.buf.toggle_info();
                    return;
                }
                A::ChannelUp | A::ChannelDown | A::Next | A::Previous => self.buf.retry(),
                A::VolumeUp | A::VolumeDown | A::Mute => {}
                _ => return,
            }
        }
        // Moving about a guide (Live TV or YouTube) sounds the same "woo" as changing channel.
        if matches!(action, leanback::Action::Up | leanback::Action::Down | leanback::Action::Left | leanback::Action::Right | leanback::Action::ChannelUp | leanback::Action::ChannelDown | leanback::Action::PageUp | leanback::Action::PageDown) && matches!(self.tv.borrow().top().route(), Route::LiveGuide | Route::YouTubeGuide) {
            self.media.duck_for_cue(cue::MS as u64 + 250);
            cue::boop();
        }
        if self.record_key(action) {
            self.render();
            return;
        }
        if self.choice_key(action) || self.mini_key(action) || self.cache_key(action) {
            self.render();
            return;
        }
        if self.notes_key(action) {
            self.render();
            return;
        }
        if self.updates_key(action) {
            self.render();
            return;
        }
        if self.chip_key(action) {
            self.render();
            return;
        }
        if self.playbar_key(action) {
            self.render();
            return;
        }
        // Back at the very top of Home, with something playing, is the last stop before the player (not the power menu).
        if action == leanback::Action::Back && self.media.has_playback() && self.back_opens_player() {
            self.render();
            return;
        }
        let fx = self.tv.borrow_mut().handle(action, now);
        let volume_done = fx.iter().any(|e| matches!(e, Effect::VolumeStep(_) | Effect::VolumeMute));
        let channel_done = fx.iter().any(|e| match e {
            Effect::Tune(_) | Effect::Step(_) => true,
            Effect::Custom(s) => s.starts_with("radio\u{1e}"),
            _ => false,
        });
        // A transport key the screen did not use still controls whatever is playing, in every interface.
        let consumed = !fx.is_empty();
        self.run_effects(fx);
        if !consumed {
            self.transport(action);
            self.sync_key(action);
        }
        if !volume_done {
            match action {
                leanback::Action::VolumeUp => self.volume_step(1),
                leanback::Action::VolumeDown => self.volume_step(-1),
                leanback::Action::Mute => self.volume_mute(),
                _ => {}
            }
        }
        if !channel_done {
            match action {
                leanback::Action::ChannelUp => self.step_radio(1),
                leanback::Action::ChannelDown => self.step_radio(-1),
                _ => {}
            }
        }
        self.render();
    }

    /// Play, Pause, Stop, Rewind, Fast-forward, Next and Previous act on what is playing wherever the viewer is: Home, Settings, the
    /// guide, a card. A screen that wants a key for itself (the radio dial's Next, the player's seek) handles it first and this
    /// is never reached for that press.
    fn transport(&self, action: leanback::Action) {
        use leanback::Action as A;
        if !matches!(action, A::PlayPause | A::Play | A::Pause | A::Stop | A::SeekBack | A::SeekForward | A::Next | A::Previous) || !self.media.has_playback() {
            return;
        }
        // Typing a search must not be interrupted.
        if self.tv.borrow().top().route() == Route::Search {
            return;
        }
        let live = self.media.is_live();
        let paused = self.media.is_user_paused();
        let msg = match action {
            A::PlayPause => Some(self.media.toggle_pause()),
            A::Play => paused.then(|| self.media.toggle_pause()),
            A::Pause => (!paused).then(|| self.media.toggle_pause()),
            A::Stop => Some(self.media.stop_active()),
            A::SeekBack if live => Some("Live: nothing to rewind".to_string()),
            A::SeekForward if live => Some("Live: already at the latest".to_string()),
            A::SeekBack => Some(self.media.seek(-15)),
            A::SeekForward => Some(self.media.seek(30)),
            // Next and Previous: the next station or channel when one is playing, else a skip.
            A::Next | A::Previous => {
                let delta = if action == A::Next { 1 } else { -1 };
                if self.music_now.borrow().is_some() && self.media.sync_song_id().is_some() {
                    // A queue of library songs: Next goes on, Previous starts this one again.
                    if delta > 0 {
                        self.next_song();
                    } else {
                        let _ = self.media.seek(-100_000);
                    }
                    self.bar.borrow_mut().raise(self.now_ms(), leanback::playbar::Raise::Event);
                    None
                } else if self.media.live_radio() {
                    self.step_radio(delta);
                    None
                } else if live && self.tv.borrow().routes().last().cloned() == Some(Route::Playback) {
                    self.step_channel(delta);
                    None
                } else {
                    Some(self.media.seek(if delta > 0 { 30 } else { -15 }))
                }
            }
            _ => None,
        };
        if let Some(m) = msg {
            self.say(&m);
        }
        // A song from the library: any transport key shows the bar for a moment (where we are, what is next).
        if self.music_now.borrow().is_some() && self.media.sync_song_id().is_some() {
            self.bar.borrow_mut().raise(self.now_ms(), leanback::playbar::Raise::Event);
        }
    }

    fn show_osd(&self, model: leanback::osd::OsdModel) {
        self.osd.show(model, self.now_ms());
    }

    /// One remote press is 5% on the default sink, then the volume bar. Raising the volume unmutes.
    fn volume_step(&self, steps: i32) {
        let result = self.volume.borrow_mut().step(steps);
        self.show_volume(result);
    }

    fn volume_mute(&self) {
        let result = self.volume.borrow_mut().toggle_mute();
        self.show_volume(result);
    }

    fn show_volume(&self, result: Result<leanback::volume::Vol, String>) {
        match result {
            Ok(v) => {
                let pct = (v.level * 100.0).round() as i32;
                let text = if v.muted { "Muted".to_string() } else { format!("Volume {pct}%") };
                self.show_osd(leanback::osd::OsdModel::Volume { level: v.level, muted: v.muted });
                self.say(&text);
            }
            Err(e) => self.say(&e),
        }
    }

    /// Channel Up/Down while a film or the guide is up: the next Pluto channel. Elsewhere, while radio is playing, the next station.
    fn step_channel(&self, delta: i32) {
        let live = self.tv.borrow().routes().last().cloned() == Some(Route::Playback);
        if live {
            if let Some(ch) = live::LiveSlot::with(|s| s.step(delta)).flatten() {
                match self.tune_live(&ch.id) {
                    Ok(msg) => {
                        self.show_osd(leanback::osd::OsdModel::ChannelBanner { number: Some(ch.number), name: ch.name.clone() });
                        self.say(&format!("{} — {msg}", ch.name));
                    }
                    Err(e) => self.say(&e),
                }
                return;
            }
        }
        if self.media.music_is_current() {
            self.step_radio(delta);
        }
    }

    fn step_radio(&self, delta: i32) {
        if !self.media.music_is_current() {
            return;
        }
        let Some((title, subtitle, url)) = step_radio(delta) else { return };
        self.show_osd(leanback::osd::OsdModel::ChannelBanner { number: None, name: title.clone() });
        self.play_station(&title, &subtitle, &url);
    }

    /// Start a radio station. A Live TV music channel (`live-audio://<channel id>`) is resolved to its real address first and
    /// plays as sound only; a Pluto one needs a session, which starts on a worker thread.
    fn play_station(&self, title: &str, subtitle: &str, uri: &str) {
        self.media.duck_for_cue(cue::MS as u64 + 250);
        cue::boop();
        self.start_station(title, subtitle, uri);
    }

    /// [`Self::play_station`] without the tone (a tune that was already announced when it began and has just finished resolving).
    fn start_station(&self, title: &str, subtitle: &str, uri: &str) {
        // A tune still being resolved for an earlier station must not start over this one.
        if !uri.starts_with(live_music::SCHEME) || live_music::quick_url(&uri[live_music::SCHEME.len()..]).is_some() {
            live_music::cancel_pending();
        }
        let Some(id) = uri.strip_prefix(live_music::SCHEME) else {
            match self.media.play_radio(uri, title, subtitle) {
                Ok(_) => self.say(""),
                Err(e) => self.say(&e),
            }
            return;
        };
        match live_music::quick_url(id) {
            Some(real) => match self.media.play_radio(&real, title, subtitle) {
                Ok(_) => self.say(""),
                Err(e) => self.say(&e),
            },
            None => {
                self.say(&format!("Tuning {title}\u{2026}"));
                live_music::resolve_in_background(id.to_string(), title.to_string(), subtitle.to_string());
            }
        }
    }
}

/// A panic inside a GLib callback cannot unwind, so it aborts the whole shell. Record why first: the message, where,
/// and a backtrace, in the journal (stderr) and in `<state dir>/mde/leanback-panic.log`.
fn install_panic_log() {
    std::panic::set_hook(Box::new(|info| {
        let text = format!("mde-leanback panic: {info}\n{}\n", std::backtrace::Backtrace::force_capture());
        eprintln!("{text}");
        if let Some(dir) = dirs::state_dir().or_else(dirs::data_local_dir) {
            let dir = dir.join("mde");
            let _ = std::fs::create_dir_all(&dir);
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("leanback-panic.log")) {
                let _ = f.write_all(text.as_bytes());
            }
        }
    }));
}

fn main() -> gtk::glib::ExitCode {
    install_panic_log();
    sync::start();
        cachework::start();
        // The shared artwork folder is kept within 600 MB (oldest pictures first), once at start-up.
        std::thread::spawn(|| {
            let n = mde_media_core::imaging::ImageCache::shared("mde-leanback", "MDELeanback/2026").trim(600 * 1024 * 1024);
            if n > 0 {
                eprintln!("mde-leanback: removed {n} old pictures from the artwork cache");
            }
        });
        autorecord::start();
    // The films on the household's server, so the Streaming guide can say which programmes you already have.
    jf::start_local_index();
    jf::start_vod_catalogs();
    mediamgmt::start();
    nv::lb::guide_src::set_local_matcher(Box::new(|title, _minutes| jf::local_copy(title, None).is_some()));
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
        gstreamer::init().expect("initialise GStreamer");
        gstgtk4::plugin_register_static().expect("register gtk4paintablesink");
        let display = gtk::gdk::Display::default().expect("a display");
        let metrics = leanback::view::metrics_for_display(&display);
        let theme_css = leanback::view::install_theme(&display, &metrics);
        let look_css = gtk::CssProvider::new();
        look_css.load_from_string(&leanback::access::css(&metrics, leanback::access::Look::from_prefs(&leanback::host::look::load())));
        gtk::style_context_add_provider_for_display(&display, &look_css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 20);
        leanback::view::install_motion(&display);
        let win = gtk::ApplicationWindow::builder().application(app).title(identity::NAME).build();
        if !windowed {
            // Ask for the whole monitor explicitly: left to itself the window took its content's width (1366 px on a
            // 1920 px screen, leaving an empty strip down the right side). When GDK has no monitors yet, use
            // mde-comp's mde-outputs.json so we still open at HDMI size instead of a tiny 800×450 fallback.
            let (w, h) = leanback::view::monitor_size(&display).unwrap_or((1920, 1080));
            win.set_default_size(w, h);
            win.fullscreen();
        } else {
            // A development window the size of a 720p TV, so a screenshot looks like the real thing.
            win.set_default_size(1280, 720);
        }
        win.add_css_class("lb-root");

        let profile = std::env::var("MDE_SESSION_PROFILE").ok();
        let appliance = profile.as_deref() == Some("settop");
        let rail = gtk::Box::new(gtk::Orientation::Vertical, 8);
        rail.add_css_class("lb-home-rail");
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
        let chip = gtk::Label::builder().xalign(0.5).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(48).build();
        chip.add_css_class("lb-guide-chip");
        chip.add_css_class("lb-guide-chip-active");
        chip.set_visible(false);
        let clock = gtk::Label::builder().xalign(1.0).build();
        clock.add_css_class("lb-smallclock");
        let badge = gtk::Label::builder().xalign(1.0).build();
        badge.add_css_class("lb-guide-chip");
        badge.set_visible(false);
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
        let home_back = home_view::BackPill::new(metrics.scale);
        strip.append(home_back.widget());
        strip.append(&status);
        strip.append(&chip);
        strip.append(&credit);
        strip.append(&badge);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        // A page taller than the screen (a film's card, long shelves) is clipped inside its own area instead of pushing
        // the bottom strip (back pill, status, clock) off the screen. No scrollbar, no scrolling to follow focus.
        let top_clip = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vscrollbar_policy(gtk::PolicyType::External).vexpand(true).build();
        let top_view = gtk::Viewport::builder().scroll_to_focus(false).child(&top).build();
        top_clip.set_child(Some(&top_view));
        root.append(&top_clip);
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
        let live_preview = LivePreview::new();
        live_preview.box_.set_visible(false);
        let video_pic = gtk::Picture::new();
        video_pic.set_content_fit(gtk::ContentFit::Contain);
        video_pic.set_hexpand(true);
        video_pic.set_vexpand(true);
        video_pic.set_halign(gtk::Align::Fill);
        video_pic.set_valign(gtk::Align::Fill);
        video_pic.set_can_target(false);
        video_pic.set_visible(false);
        video_pic.add_css_class("lb-video");
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&wallpaper));
        overlay.add_overlay(&scrim);
        // The pages sit in a Fixed so they can be laid out at full size and scaled into the left two thirds while the player column
        // shows: every page fits, with no per-page layout work.
        let (screen_w, screen_h) = leanback::view::monitor_size(&display).unwrap_or((1920, 1080));
        root.set_size_request(screen_w, screen_h);
        let page_host = gtk::Fixed::new();
        page_host.set_hexpand(true);
        page_host.set_vexpand(true);
        page_host.set_halign(gtk::Align::Fill);
        page_host.set_valign(gtk::Align::Fill);
        page_host.put(&root, 0.0, 0.0);
        overlay.add_overlay(&page_host);
        // The small clock sits at the top centre, where the application title used to be.
        clock.set_halign(gtk::Align::Center);
        clock.set_valign(gtk::Align::Start);
        clock.set_xalign(0.5);
        clock.set_margin_top(margins.edge_y);
        clock.set_can_target(false);
        overlay.add_overlay(&clock);
        // Guide corner preview floats over the safe area; full-screen video sits above everything when tuned.
        overlay.add_overlay(&video_pic);
        let buf = bufcover::BufCover::new();
        overlay.add_overlay(buf.widget());
        let osd = leanback::osd_view::OsdView::new();
        osd.widget().set_margin_bottom(96);
        osd.widget().set_margin_start(120);
        osd.widget().set_margin_end(120);
        osd.widget().set_visible(false);
        overlay.add_overlay(osd.widget());
        let bar_view = playbar_view::PlayBarView::new(leanback::view::monitor_size(&display).map(|m| m.1).unwrap_or(1080));
        overlay.add_overlay(bar_view.widget());
        overlay.add_overlay(bar_view.skip_widget());
        let choice_view = choice_view::ChoiceView::new();
        overlay.add_overlay(choice_view.widget());
        let cache_widget = cache_widget::CacheWidget::new();
        overlay.add_overlay(cache_widget.widget());
        let prowlarr_widget = prowlarr_widget::ProwlarrWidget::new();
        overlay.add_overlay(prowlarr_widget.widget());
        let nzbget_widget = nzbget_widget::NzbgetWidget::new();
        overlay.add_overlay(nzbget_widget.widget());
        home_view::install(metrics.scale);
        settings_look::install(metrics.scale);
        let big_clock = clock_view::ClockView::new();
        overlay.add_overlay(big_clock.widget());
        // Three columns on Home: the rail, this feed (under the clock), and the right-hand column the mini player and the
        // fly-ins keep for themselves.
        let updates = {
            let sc = metrics.scale as f64;
            let start = margins.edge_x + (380.0 * sc) as i32 + margins.gap;
            let end = margins.edge_x + (nav_view::MINI_W as f64 * sc) as i32 + margins.gap;
            // From the top edge down to above the hint line and the bottom strip.
            home_updates::HomeUpdates::new(sc, start, end, margins.edge_x, margins.edge_y, (150.0 * sc) as i32)
        };
        home_updates::install(metrics.scale);
        overlay.add_overlay(updates.widget());
        let navbar = nav_view::NavBar::new(metrics.scale as f64, margins.edge_x);
        overlay.add_overlay(navbar.widget());
        let bt_view = bt_view::BtView::new();
        overlay.add_overlay(bt_view.widget());
        let mini = nav_view::MiniPlayer::new(metrics.scale as f64, margins.edge_x);
        overlay.add_overlay(mini.widget());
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
    let ui = Rc::new(Ui {
            tv: RefCell::new(build_settop(false, appliance, (appliance || std::env::var("MDE_TV_FIRSTBOOT").as_deref() == Ok("1")) && !leanback::host::firstboot::is_done())),
            rail,
            panel,
            status,
            chip,
            clock,
            big_clock,
            updates,
            badge,
            started: Instant::now(),
            profile,
            hub: RefCell::new(InputHub::new(leanback::evdev::load_keymap())),
            keymap: leanback::evdev::load_keymap(),
            raw,
            held: RefCell::new(HashSet::new()),
            play_down: Cell::new(None),
            clock_tick: Cell::new(0),
            home_back,
            scroll_start: Cell::new(0),
            panel_scroll: Cell::new(0),
            panel_route: RefCell::new(String::new()),
            last_state: RefCell::new(String::new()),
            finished: Arc::new(Mutex::new(Vec::new())),
            idle: RefCell::new(leanback::idle::Idle::new(0)),
            scanned: Arc::new(Mutex::new(None)),
            kbd: leanback::keyboard_view::KeyboardView::new(),
            win: win.clone(),
            monitor: leanback::view::monitor_size(&display),
            margins,
            visible_rows: leanback::host::layout::visible_rows(mh),
            home_rows: leanback::host::layout::home_rail_rows(mh),
            settings_rows: leanback::host::layout::settings_rows(mh),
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
            theme_css,
            theme_now: Cell::new(leanback::view::current_theme()),
            marquee_step: Cell::new(0),
            liked: RefCell::new(Default::default()),
            music_queue: RefCell::new(Default::default()),
            music_now: RefCell::new(None),
            music_all: RefCell::new(Vec::new()),
            music_source: RefCell::new(String::new()),
            queue_saved: Cell::new(0),
            music_seek: Cell::new(None),
            jf_now: RefCell::new(None),
            jf_reported: Cell::new(0),
            jf_resume: Cell::new(None),
            jf_last_pos: Cell::new(0),
            metrics,
            media: HostMedia::new(),
            tour_saver: RefCell::new(TourSaver::new()),
            live_view: RefCell::new(None),
            live_preview,
            video_pic: video_pic.clone(),
            chip_focused: Cell::new(false),
            chip_menu: Cell::new(None),
            notes: RefCell::new(leanback::notify::Notifications::new()),
            notes_open: Cell::new(None),
            wny_page: RefCell::new(None),
            volume: RefCell::new(leanback::volume::VolumeController::new(leanback::volume::Wpctl)),
            osd,
            buf,
            radio: RefCell::new(radio_card::RadioState::new()),
            radio_full: Cell::new(false),
            yt_now: RefCell::new(None),
            ad_cover: Cell::new(None),
            yt_pending: RefCell::new(None),
            yt_prefetched: RefCell::new(None),
            yt_skips: Cell::new(0),
            break_queue: RefCell::new(Default::default()),
            break_outro: Cell::new(false),
            live_pending: RefCell::new(None),
            jf_pending: RefCell::new(None),
            choice: RefCell::new(None),
            choice_view,
            bt_view,
            bt_session: RefCell::new(None),
            bt_found: Arc::new(Mutex::new(None)),
            bt_warned: RefCell::new(HashSet::new()),
            bt_checked: Cell::new(Some(Instant::now() - std::time::Duration::from_secs(240))),
            navbar,
            cache_widget,
            prowlarr_widget,
            nzbget_widget,
            cache_called: Cell::new(false),
            disk_seen: RefCell::new((0, None)),
            mini,
            page_root: root.clone(),
            page_host,
            page_size: (screen_w, screen_h),
            page_fit: std::cell::Cell::new(1000),
            music_page: RefCell::new(None),
            classic: Cell::new(false),
            classic_queue: RefCell::new(Default::default()),
            classic_now: RefCell::new(None),
            bar: RefCell::new(Default::default()),
            bar_view,
            bar_next: RefCell::new((String::new(), None)),
        });
        if let Err(e) = ui.media.bind_video_picture(&video_pic) {
            eprintln!("mde-leanback: video surface: {e}");
        }
        ui.media.ensure_mpris();
        // The box just started: wake the TV and take its input (a quiet no-op with no adapter).
        if power::allowed(ui.profile.as_deref(), std::env::var("MDE_TV_ALLOW_POWER").ok().as_deref()) {
            let cp = leanback::host::rowprefs::cec_prefs(&leanback::host::rowprefs::load());
            leanback::host::cecrun::send_background(leanback::cec::on_wake(&cp), &cp);
        }
        leanback::idle::set_screensaver_minutes(leanback::host::rowprefs::saver_minutes(leanback::host::rowprefs::load().screensaver_secs));
        eprintln!("mde-leanback: {devices} remote/gamepad device(s) opened (mpris={})", ui.media.mpris_name());
        // The session found the host crash-looping: start in safe mode instead of Home. (`MDE_TV_SAFEMODE=1` forces it in
        // development, to look at; nothing is changed until an option is confirmed.)
        let flagged = leanback::host::safeflag::flag_path().is_some_and(|p| leanback::host::safeflag::is_set_at(&p));
        if (appliance && flagged) || std::env::var("MDE_TV_SAFEMODE").as_deref() == Ok("1") {
            ui.tv.borrow_mut().open_safe_mode();
        }
        ui.load_wallpaper();
        ui.render();
        if power::allowed(ui.profile.as_deref(), std::env::var("MDE_TV_ALLOW_POWER").ok().as_deref()) {
            let done = ui.finished.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(60));
                let msg = match leanback::host::dnfupdate::run_check() {
                    leanback::host::dnfupdate::Check::UpToDate => "CLEAR\u{1e}update".into(),
                    leanback::host::dnfupdate::Check::Available(p) => format!("NOTE\u{1e}update\u{1e}update\u{1e}{}", leanback::host::dnfupdate::summary(&p)),
                    leanback::host::dnfupdate::Check::Failed(_) => String::new(),
                };
                if !msg.is_empty() {
                    if let Ok(mut q) = done.lock() {
                        q.push(msg);
                    }
                }
                let disk = leanback::host::storagefacts::read("/");
                let note = if let Some(pct) = disk.split('(').nth(1).and_then(|s| s.trim().trim_end_matches(" %)").parse::<u64>().ok()) {
                    if pct >= 90 {
                        format!("NOTE\u{1e}disk\u{1e}disk\u{1e}Disk is {pct}% full")
                    } else {
                        "CLEAR\u{1e}disk".into()
                    }
                } else {
                    String::new()
                };
                if !note.is_empty() {
                    if let Ok(mut q) = done.lock() {
                        q.push(note);
                    }
                }
            });
        }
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
                if let Some(rest) = msg.strip_prefix("NOTE\u{1e}") {
                    let mut parts = rest.split('\u{1e}');
                    let key = parts.next().unwrap_or("info").to_string();
                    let kind = match parts.next() {
                        Some("update") => leanback::notify::Kind::Update,
                        Some("disk") => leanback::notify::Kind::DiskFull,
                        Some("server") => leanback::notify::Kind::ServerOffline,
                        _ => leanback::notify::Kind::Info,
                    };
                    let text = parts.next().unwrap_or("").to_string();
                    ui3.notes.borrow_mut().post(&key, kind, &text, ui3.now_ms());
                } else if let Some(key) = msg.strip_prefix("CLEAR\u{1e}") {
                    ui3.notes.borrow_mut().resolve(key);
                } else if let Some(id) = msg.strip_prefix("TRAILER\u{1e}") {
                    let fx = ui3.tv.borrow_mut().open_app_route(AppId::Video, Route::Other(format!("youtube:watch:{id}")));
                    ui3.run_effects(fx);
                    ui3.render();
                } else if let Some(text) = msg.strip_prefix("JFEND:") {
                    // The last episode on the server was watched: playback is over.
                    ui3.media.stop_active();
                    ui3.leave_finished_playback();
                    ui3.say(text);
                    ui3.render();
                } else if let Some(body) = msg.strip_prefix("JFPLAY:") {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
                        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
                        let r = jf::Ready {
                            item_id: text("item_id"),
                            url: text("url"),
                            title: text("title"),
                            subtitle: text("subtitle"),
                            overview: text("overview"),
                            art: v["art"].as_str().map(str::to_string),
                            resume_secs: v["resume"].as_u64().unwrap_or(0),
                            runtime_secs: v["runtime"].as_u64().unwrap_or(0),
                            play_session_id: text("session"),
                            media_source_id: text("source"),
                            source_name: if text("source_name").is_empty() { "Jellyfin".into() } else { text("source_name") },
                            reports: v["reports"].as_bool().unwrap_or(true),
                            series: v["series"].as_str().map(str::to_string),
                        };
                        ui3.start_jf(r);
                    }
                } else if let Some(body) = msg.strip_prefix("MUSICLIST:") {
                    let whole: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
                    let (title, start, shuffle) = (whole["title"].as_str().unwrap_or("").to_string(), whole["start"].as_u64().unwrap_or(0) as usize, whole["shuffle"].as_bool().unwrap_or(false));
                    let mut songs: Vec<nm::leanback::QueuedSong> = whole["songs"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .filter_map(|v| {
                            Some(nm::leanback::QueuedSong {
                                id: v["id"].as_str()?.to_string(),
                                title: v["title"].as_str().unwrap_or("").to_string(),
                                artist: v["artist"].as_str().unwrap_or("").to_string(),
                                album: v["album"].as_str().unwrap_or("").to_string(),
                                uri: v["uri"].as_str()?.to_string(),
                                art: v["art"].as_str().map(str::to_string),
                                start_secs: v["start"].as_u64().unwrap_or(0),
                                duration_secs: 0,
                                number: None,
                                year: None,
                            })
                        })
                        .collect();
                    if shuffle {
                        let mut x = breaks::seed_now() | 1;
                        for i in (1..songs.len()).rev() {
                            x ^= x << 13;
                            x ^= x >> 7;
                            x ^= x << 17;
                            songs.swap(i, (x % (i as u64 + 1)) as usize);
                        }
                    }
                    *ui3.music_all.borrow_mut() = songs.iter().map(|s| s.id.clone()).collect();
                    *ui3.music_source.borrow_mut() = title;
                    // Starting part-way through: the songs before it are left out of what plays, but the whole list is what is saved.
                    let skip = if shuffle { 0 } else { start.min(songs.len().saturating_sub(1)) };
                    *ui3.music_queue.borrow_mut() = songs.into_iter().skip(skip).collect();
                    ui3.next_song();
                } else if let Some(body) = msg.strip_prefix("YTJSON:") {
                    // A commercial that is playing always finishes; the video starts when it ends (see on_video_end).
                    if ui3.ad_cover.get().is_some() {
                        *ui3.yt_pending.borrow_mut() = Some(body.to_string());
                    } else {
                        ui3.start_youtube(body);
                    }
                } else if msg.starts_with("YouTube: ") && ui3.yt_now.borrow().is_some() {
                    ui3.youtube_failed(&msg);
                } else {
                    ui3.say(&msg);
                }
            }
            if let Some(msg) = ui3.media.take_buffer_toast() {
                ui3.say(&msg);
            }
            ui3.media.drain_mpris();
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
            ui3.sync_bluetooth();
            ui3.watch_bluetooth_batteries();
            // Guide clock + reminder ticks, and the settled-focus preview start.
            if live::poll() {
                ui3.render();
            }
            if let Some(msg) = live::take_note() {
                ui3.say(&msg);
            }
            if ui3.tv.borrow().top().route() == Route::LiveGuide {
                let unix = chrono::Utc::now().timestamp();
                if let Some(guide_fx) = live::LiveSlot::with(|s| {
                    let mut g = s.guide.borrow_mut();
                    g.set_now(unix);
                    g.tick(unix)
                }) {
                    ui3.run_effects(guide_fx);
                }
                ui3.live_preview.tick(now);
            }
            ui3.media.poll_stream_title();
            ui3.media.tick_podcast();
            ui3.media.sync_tick();
            ui3.jf_tick();
            ui3.queue_tick();
            if ui3.media.take_music_eos() && !ui3.next_song() {
                // The queue (or the single song) has finished: nothing is playing, so the pill and the bar go.
                *ui3.music_now.borrow_mut() = None;
                ui3.media.stop_active();
                ui3.render();
            }
            ui3.update_playbar();
            ui3.update_choice();
            // The orange pill follows what is really playing (a song changes, playback ends, something pauses it) without waiting for a key.
            ui3.refresh_now_playing_chip();
            ui3.update_nav();
            ui3.update_cache_widget();
            warmring::idle_check();
            if ui3.tv.borrow().top().route() == Route::Settings && ui3.tv.borrow_mut().refresh_caching() {
                ui3.render();
            }
            {
                // The server's disk, update and service problems reach Home as notices whatever page is open; they clear when the
                // next check no longer reports them.
                let m = mediamgmt::snapshot();
                let now = ui3.now_ms();
                let mut notes = ui3.notes.borrow_mut();
                // Held back for the first minute after boot (the pods are still starting); judged as usual afterwards.
                let quiet = mediamgmt::boot_quiet();
                for key in ["backend-disk", "backend-updates", "backend-images", "backend-failed", "maint-running", "maint-reboot", "maint-failed", "maint-done"] {
                    if quiet {
                        continue;
                    }
                    match m.notices.iter().find(|n| n.0 == key) {
                        Some((k, kind, text)) => {
                            let kind = match *kind {
                                "disk" => leanback::notify::Kind::DiskFull,
                                "update" => leanback::notify::Kind::Update,
                                _ => leanback::notify::Kind::Info,
                            };
                            notes.post(k, kind, text, now);
                        }
                        None => {
                            notes.resolve(key);
                        }
                    }
                }
            }
            if ui3.tv.borrow().top().route() == Route::Settings {
                let m = mediamgmt::snapshot();
                if ui3.tv.borrow_mut().refresh_media(m.configured, m.host, m.services, m.paused, m.checked) {
                    ui3.render();
                }
            }
            ui3.check_theme();
            ui3.marquee_step.set(ui3.marquee_step.get().wrapping_add(1));
            if let Some(v) = ui3.live_view.borrow().as_ref() {
                v.tick_marquee(ui3.marquee_step.get());
            }
            // A resolved video waits for the commercial to end; only a commercial that never ends (a broken file) is cut off.
            let has_pending = ui3.yt_pending.borrow().is_some();
            if let (Some(at), true) = (ui3.ad_cover.get(), has_pending) {
                if ui3.now_ms().saturating_sub(at) >= 90_000 {
                    let body = ui3.yt_pending.borrow_mut().take().unwrap_or_default();
                    ui3.start_youtube(&body);
                }
            }
            if ui3.media.take_video_eos() {
                ui3.on_video_end();
            }
            if ui3.tv.borrow().top().route() == Route::Playback {
                ui3.prefetch_next_youtube();
            }
            if yt_guide::refresh_if_lengths_arrived() {
                ui3.render();
            }
            ui3.media.guard_music_volume();
            if let Some((title, subtitle, url)) = live_music::take_ready() {
                ui3.start_station(&title, &subtitle, &url);
            }
            // A commercial or transition is a local file: nothing to reconnect, so the stall watchdog stays out of a break.
            let on_playback = ui3.tv.borrow().top().route() == Route::Playback && ui3.ad_cover.get().is_none();
            if ui3.media.watch_stall(ui3.now_ms(), on_playback) {
                ui3.say("Can't reach this channel");
                ui3.buffer_give_up();
            }
            if let Some(msg) = ui3.media.take_buffer_toast() {
                ui3.show_osd(leanback::osd::OsdModel::Toast(msg.clone()));
                ui3.say(&msg);
            }
            ui3.osd.refresh(ui3.now_ms());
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
