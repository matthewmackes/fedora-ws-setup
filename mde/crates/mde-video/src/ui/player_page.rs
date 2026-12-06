//! The player: overlay controls, tracks, skip intro, progress reporting, PiP, settings.

use super::remote::Command;
use super::{bg, widgets, App};
use adw::prelude::*;
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita as adw;
use mde_media_core::model::TranscodeMode;
use nv::backend::{PlayOpts, PlaySession, VideoBackend};
use nv::model::*;
use nv::player::{PlayState, PlayerEvent};
use nv::session::{self, is_watched, should_report, PendingReport, ReportKind};
use nv::settings::{SubtitleMode, QUALITY_PRESETS};
use nv::subs;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Per-playback state.
struct Playback {
    item: Item,
    plan: PlaybackPlan,
    session: PlaySession,
    start_secs: u64,
    prerolled: bool,
    started: bool,
    last_report: Option<u64>,
    segments: Vec<Segment>,
    retried_transcode: bool,
}

pub struct PlayerView {
    picture: gtk::Picture,
    page: adw::NavigationPage,
    root: gtk::Overlay,
    title: gtk::Label,
    play_btn: gtk::Button,
    scrub: gtk::Scale,
    elapsed: gtk::Label,
    remaining: gtk::Label,
    tracks_btn: gtk::MenuButton,
    controls: gtk::Box,
    topbar: gtk::Box,
    skip: gtk::Button,
    spinner: gtk::Spinner,
    stats: gtk::Label,
    /// Live channels: "Cache 2.1s ahead · 34 Mbps", coloured by health.
    cache_badge: gtk::Label,
    /// The full-screen buffering cover.
    buf: Rc<super::bufview::BufView>,
    /// Set each tick: playback is waiting on the network (drives the cover).
    buf_waiting: Cell<bool>,
    /// A reconnect is re-beginning the same wait: keep the cover and its 12 s countdown instead of starting over.
    keep_wait: Cell<bool>,
    pb: RefCell<Option<Playback>>,
    last_motion: Cell<i64>,
    /// Bumped per playback so old timers stop themselves.
    generation: Cell<u64>,
    pip: RefCell<Option<gtk::Window>>,
    dragging: Cell<bool>,
    /// Watchdog: last observed position and when it last changed.
    wd_pos: Cell<f64>,
    wd_changed_ms: Cell<i64>,
    cast_btn: gtk::MenuButton,
    /// Trickplay sheets fetched for the current video (JPEG bytes by sheet number); cleared per playback.
    trick_sheets: RefCell<std::collections::HashMap<u32, Rc<Vec<u8>>>>,
    cast_banner: gtk::Label,
    /// Start times of sponsor segments the user chose to watch (after Undo): never auto-skipped again.
    sb_ignore: RefCell<Vec<i64>>,
    /// Active cast to a TV. While set, the controls drive the TV and local playback is paused.
    cast: RefCell<Option<CastLink>>,
    /// YouTube end-of-title: next item waiting behind a short cancellable countdown.
    autonext: gtk::Label,
    autonext_item: RefCell<Option<Item>>,
    /// Monotonic deadline (ms) for starting `autonext_item`; None when idle.
    autonext_deadline_ms: Cell<Option<u64>>,
    /// A per-frame tick is armed for the buffering cover (false = stopped to save CPU when idle).
    buf_tick: Cell<bool>,
}

struct CastLink {
    ctl: Box<dyn nv::castctl::CastControl>,
}

/// The paintable of the pipeline that is playing (the two-source one for YouTube).
fn current_paintable(app: &Rc<App>) -> gtk::gdk::Paintable {
    if app.player.is_split() { app.paintable_split.clone() } else { app.paintable.clone() }
}

fn now_ms() -> i64 {
    glib::monotonic_time() / 1000
}

fn icon_btn(name: &str, tip: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(name);
    b.add_css_class("nv-osd-btn");
    b.add_css_class("flat");
    b.set_tooltip_text(Some(tip));
    b
}

impl PlayerView {
    fn build(app: &Rc<App>) -> Rc<Self> {
        let picture = gtk::Picture::new();
        picture.set_paintable(Some(&app.paintable));
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_hexpand(true);
        picture.set_vexpand(true);
        picture.add_css_class("nv-bg");
        let root = gtk::Overlay::new();
        root.set_child(Some(&picture));
        root.add_css_class("nv-bg");

        // top bar
        let topbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        topbar.add_css_class("nv-topbar");
        topbar.set_valign(gtk::Align::Start);
        // The network bar sits above this one, full width.
        topbar.set_margin_top(34);
        let back = icon_btn("go-previous-symbolic", "Back");
        let title = widgets::label("", &["nv-title-2"]);
        title.set_hexpand(true);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        topbar.append(&back);
        topbar.append(&title);
        let tracks_btn = gtk::MenuButton::new();
        tracks_btn.set_icon_name("media-view-subtitles-symbolic");
        tracks_btn.add_css_class("nv-osd-btn");
        tracks_btn.set_tooltip_text(Some("Audio and subtitles"));
        topbar.append(&tracks_btn);
        let cast_btn = gtk::MenuButton::new();
        cast_btn.set_icon_name("video-display-symbolic");
        cast_btn.add_css_class("nv-osd-btn");
        cast_btn.set_tooltip_text(Some("Cast to a TV"));
        topbar.append(&cast_btn);
        let pip_btn = icon_btn("view-restore-symbolic", "Picture-in-picture (P)");
        topbar.append(&pip_btn);
        root.add_overlay(&topbar);

        // bottom controls
        let controls = gtk::Box::new(gtk::Orientation::Vertical, 4);
        controls.add_css_class("nv-controls");
        controls.set_valign(gtk::Align::End);
        let scrub = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.001);
        scrub.set_draw_value(false);
        scrub.add_css_class("nv-scrub");
        scrub.set_hexpand(true);
        controls.append(&scrub);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let play_btn = icon_btn("media-playback-start-symbolic", "Play / pause (Space)");
        let back10 = icon_btn("media-seek-backward-symbolic", "Back 10 s (←)");
        let fwd30 = icon_btn("media-seek-forward-symbolic", "Forward 30 s (→)");
        let next = icon_btn("media-skip-forward-symbolic", "Next episode (N)");
        let elapsed = widgets::label("0:00", &["nv-dim"]);
        let remaining = widgets::label("-0:00", &["nv-dim"]);
        remaining.set_hexpand(true);
        remaining.set_halign(gtk::Align::End);
        let mute = icon_btn("audio-volume-high-symbolic", "Mute (M)");
        let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.02);
        volume.set_draw_value(false);
        volume.set_width_request(110);
        volume.set_value(app.player.volume().min(1.0));
        let fs = icon_btn("view-fullscreen-symbolic", "Fullscreen (F)");
        for w in [play_btn.upcast_ref::<gtk::Widget>(), back10.upcast_ref(), fwd30.upcast_ref(), next.upcast_ref(), elapsed.upcast_ref(), remaining.upcast_ref(), mute.upcast_ref(), volume.upcast_ref(), fs.upcast_ref()] {
            row.append(w);
        }
        controls.append(&row);
        root.add_overlay(&controls);

        let skip = gtk::Button::with_label("Skip Intro");
        skip.add_css_class("nv-skip");
        skip.set_halign(gtk::Align::End);
        skip.set_valign(gtk::Align::End);
        skip.set_margin_end(32);
        skip.set_margin_bottom(120);
        skip.set_visible(false);
        root.add_overlay(&skip);

        let spinner = gtk::Spinner::new();
        spinner.set_halign(gtk::Align::Center);
        spinner.set_valign(gtk::Align::Center);
        spinner.set_size_request(56, 56);
        spinner.set_visible(false); // the buffering cover replaces it
        root.add_overlay(&spinner);

        let cast_banner = gtk::Label::new(None);
        cast_banner.add_css_class("nv-banner");
        cast_banner.set_halign(gtk::Align::Center);
        cast_banner.set_valign(gtk::Align::Center);
        cast_banner.set_visible(false);
        root.add_overlay(&cast_banner);

        let buf = super::bufview::BufView::new();
        root.add_overlay(&buf.root);

        let stats = gtk::Label::new(None);
        stats.add_css_class("nv-stats");
        stats.set_halign(gtk::Align::Start);
        stats.set_valign(gtk::Align::Start);
        stats.set_margin_start(24);
        stats.set_margin_top(120);
        stats.set_visible(false);
        root.add_overlay(&stats);

        let cache_badge = gtk::Label::new(None);
        cache_badge.add_css_class("nv-cache-badge");
        cache_badge.set_halign(gtk::Align::Fill);
        cache_badge.set_hexpand(true);
        cache_badge.set_xalign(0.0);
        cache_badge.set_ellipsize(gtk::pango::EllipsizeMode::End);
        cache_badge.set_valign(gtk::Align::Start);
        cache_badge.set_visible(false);
        cache_badge.set_can_target(false);
        root.add_overlay(&cache_badge);

        let autonext = gtk::Label::new(None);
        autonext.add_css_class("nv-banner");
        autonext.set_justify(gtk::Justification::Center);
        autonext.set_halign(gtk::Align::Center);
        autonext.set_valign(gtk::Align::End);
        autonext.set_margin_bottom(96);
        autonext.set_visible(false);
        autonext.set_can_target(false);
        root.add_overlay(&autonext);

        let page = adw::NavigationPage::new(&root, "Player");
        page.set_tag(Some("player"));

        let v = Rc::new(PlayerView {
            picture: picture.clone(),
            page, root: root.clone(), title, play_btn: play_btn.clone(), scrub: scrub.clone(), elapsed, remaining, tracks_btn,
            controls, topbar, skip: skip.clone(), spinner, stats, cache_badge, buf, buf_waiting: Cell::new(true), keep_wait: Cell::new(false),
            pb: RefCell::new(None), last_motion: Cell::new(now_ms()), generation: Cell::new(0), pip: RefCell::new(None), dragging: Cell::new(false), wd_pos: Cell::new(-1.0), wd_changed_ms: Cell::new(now_ms()),
            cast_btn: cast_btn.clone(), trick_sheets: RefCell::new(Default::default()), cast_banner, sb_ignore: RefCell::new(Vec::new()), cast: RefCell::new(None),
            autonext, autonext_item: RefCell::new(None), autonext_deadline_ms: Cell::new(None),
            buf_tick: Cell::new(false),
        });
        arm_buf_tick(app, &v);

        // --- wiring ---
        let (a, vv) = (app.clone(), v.clone());
        back.connect_clicked(move |_| leave(&a, &vv));
        let a = app.clone();
        play_btn.connect_clicked(move |_| toggle_play(&a));
        let a = app.clone();
        back10.connect_clicked(move |_| seek_by(&a, -10.0));
        let a = app.clone();
        fwd30.connect_clicked(move |_| seek_by(&a, 30.0));
        let a = app.clone();
        next.connect_clicked(move |_| play_adjacent(&a, 1));
        let a = app.clone();
        mute.connect_clicked(move |b| {
            let m = !a.player.is_muted();
            a.player.set_mute(m);
            b.set_icon_name(if m { "audio-volume-muted-symbolic" } else { "audio-volume-high-symbolic" });
        });
        let a = app.clone();
        volume.connect_value_changed(move |s| a.player.set_volume(s.value()));
        let a = app.clone();
        fs.connect_clicked(move |_| toggle_fullscreen(&a));
        let a = app.clone();
        pip_btn.connect_clicked(move |_| open_pip(&a));
        let (a, vv) = (app.clone(), v.clone());
        let pop = gtk::Popover::new();
        cast_btn.set_popover(Some(&pop));
        pop.connect_show(move |p| fill_cast_popover(&a, &vv, p));

        // scrubbing (user-driven only: change-value is not emitted by set_value)
        let (a, vv) = (app.clone(), v.clone());
        scrub.connect_change_value(move |_, _, val| {
            let dur = a.player.duration_secs().unwrap_or(0.0);
            let _ = a.player.seek_secs((val.clamp(0.0, 1.0)) * dur);
            vv.dragging.set(false);
            glib::Propagation::Proceed
        });

        // Hovering the scrubber shows the time under the pointer, with a preview frame when the server
        // generated trickplay images for this video.
        {
            let pop = gtk::Popover::new();
            pop.set_autohide(false);
            pop.set_has_arrow(true);
            pop.set_position(gtk::PositionType::Top);
            pop.add_css_class("nv-trickplay");
            let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
            let pic = gtk::Picture::new();
            pic.set_content_fit(gtk::ContentFit::Contain);
            pic.set_visible(false);
            let when = widgets::label("0:00", &["nv-dim"]);
            when.set_halign(gtk::Align::Center);
            col.append(&pic);
            col.append(&when);
            pop.set_child(Some(&col));
            pop.set_parent(&scrub);
            let motion = gtk::EventControllerMotion::new();
            let (a, vv, pop2, pic2, when2) = (app.clone(), v.clone(), pop.clone(), pic.clone(), when.clone());
            motion.connect_motion(move |_, x, _| {
                let width = vv.scrub.width().max(1) as f64;
                let dur = a.player.duration_secs().or_else(|| vv.pb.borrow().as_ref().and_then(|p| p.plan.runtime_secs.map(|d| d as f64))).unwrap_or(0.0);
                if dur <= 0.0 || vv.pb.borrow().as_ref().map(|p| is_live(&p.item)).unwrap_or(true) {
                    pop2.popdown();
                    return;
                }
                let secs = (x / width).clamp(0.0, 1.0) * dur;
                when2.set_text(&session::format_clock(secs as u64));
                pop2.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, 0, 1, 1)));
                show_trick_frame(&a, &vv, &pic2, secs);
                if !pop2.is_visible() {
                    pop2.popup();
                }
            });
            let pop3 = pop.clone();
            motion.connect_leave(move |_| pop3.popdown());
            scrub.add_controller(motion);
        }

        // skip intro / credits
        let (a, vv) = (app.clone(), v.clone());
        skip.connect_clicked(move |_| {
            let seg = vv.pb.borrow().as_ref().and_then(|p| current_segment(p, a.player.position_secs()));
            if let Some(s) = seg {
                let _ = a.player.seek_secs(s.end_secs);
            }
        });

        // reveal controls on motion
        let motion = gtk::EventControllerMotion::new();
        let vv = v.clone();
        motion.connect_motion(move |_, _, _| {
            vv.last_motion.set(now_ms());
            vv.set_controls_visible(true);
        });
        root.add_controller(motion);

        // double-click fullscreen, single click play/pause
        let g = gtk::GestureClick::new();
        let (a, last) = (app.clone(), Rc::new(Cell::new(0i64)));
        g.connect_released(move |_, n, _, _| {
            if n >= 2 {
                last.set(0);
                toggle_fullscreen(&a);
            } else {
                let stamp = now_ms();
                last.set(stamp);
                let (a2, last2) = (a.clone(), last.clone());
                glib::timeout_add_local_once(Duration::from_millis(280), move || {
                    if last2.get() == stamp {
                        toggle_play(&a2);
                    }
                });
            }
        });
        picture.add_controller(g);

        // keyboard
        let key = gtk::EventControllerKey::new();
        let (a, vv) = (app.clone(), v.clone());
        key.connect_key_pressed(move |_, k, _, mods| {
            if a.nav.visible_page().as_ref() != Some(&vv.page) || super::LEAN.load(std::sync::atomic::Ordering::Relaxed) {
                return glib::Propagation::Proceed;
            }
            if vv.buf.is_active() {
                if buf_key(&a, &vv, k) {
                    return glib::Propagation::Stop;
                }
            }
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            match k {
                gdk::Key::space | gdk::Key::k => toggle_play(&a),
                gdk::Key::Left | gdk::Key::j => seek_by(&a, if shift { -60.0 } else { -10.0 }),
                gdk::Key::Right | gdk::Key::l => seek_by(&a, if shift { 60.0 } else { 10.0 }),
                gdk::Key::Up => a.player.set_volume(a.player.volume() + 0.05),
                gdk::Key::Down => a.player.set_volume(a.player.volume() - 0.05),
                gdk::Key::m => a.player.set_mute(!a.player.is_muted()),
                gdk::Key::f => toggle_fullscreen(&a),
                gdk::Key::n | gdk::Key::Page_Down => play_adjacent(&a, 1),
                gdk::Key::Page_Up => play_adjacent(&a, -1),
                gdk::Key::p => open_pip(&a),
                gdk::Key::i => vv.stats.set_visible(!vv.stats.is_visible()),
                gdk::Key::c => cycle_subtitles(&a, &vv),
                gdk::Key::Escape => {
                    if a.window.is_fullscreen() {
                        a.window.set_fullscreened(false);
                    } else {
                        leave(&a, &vv);
                    }
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        app.window.add_controller(key);
        v
    }

    fn set_controls_visible(&self, on: bool) {
        // Lean Back draws its own bottom info bar (W865); the desktop controls stay hidden.
        let on = on && !super::LEAN.load(std::sync::atomic::Ordering::Relaxed);
        self.controls.set_visible(on);
        self.topbar.set_visible(on);
        self.root.set_cursor_from_name(if on { None } else { Some("none") });
    }
}

/// A key from an IR / CEC remote. In the player it controls playback; elsewhere it moves focus, activates
/// the focused item, or goes back.
pub fn handle_remote_key(app: &Rc<App>, key: nv::ir::RemoteKey) {
    use leanback::Action as A;
    use nv::ir::RemoteKey as K;
    if super::LEAN.load(std::sync::atomic::Ordering::Relaxed) {
        return; // Lean Back has its own input path (ui/lb.rs)
    }
    {
        let act = match key {
            K::Back | K::Stop => Some(A::Back),
            K::Select | K::Play | K::PlayPause => Some(A::Ok),
            K::Next | K::Up => Some(A::ChannelUp),
            K::Previous | K::Down => Some(A::ChannelDown),
            K::Menu => Some(A::Info),
            _ => None,
        };
        if let Some(a) = act {
            if buf_action(app, a) {
                return; // the buffering cover used it
            }
        }
    }
    let view = app.player_view.borrow().clone();
    let in_player = view.as_ref().is_some_and(|v| app.nav.visible_page().as_ref() == Some(&v.page));
    if in_player {
        let v = view.unwrap();
        v.last_motion.set(now_ms());
        v.set_controls_visible(true);
        // End-of-YouTube countdown owns the remote until it fires or is cancelled.
        if v.autonext_deadline_ms.get().is_some() {
            match key.to_action() {
                A::Ok | A::Play | A::PlayPause => {
                    if let Some(it) = take_autonext(&v) {
                        start_youtube(app, &it);
                    }
                }
                A::Stop | A::Back => leave(app, &v),
                _ => {}
            }
            return;
        }
        match key.to_action() {
            // W1222: when the Skip chip is up (SponsorBlock intro/outro/etc.), OK skips that segment.
            A::Play | A::Pause | A::PlayPause | A::Ok => {
                if v.skip.is_visible() {
                    let seg = v.pb.borrow().as_ref().and_then(|p| current_segment(p, app.player.position_secs()));
                    if let Some(s) = seg {
                        let _ = app.player.seek_secs(s.end_secs);
                        return;
                    }
                }
                toggle_play(app);
            }
            A::Left | A::SeekBack => seek_by(app, -10.0),
            A::Right | A::SeekForward => seek_by(app, 30.0),
            A::Up | A::VolumeUp => app.player.set_volume(app.player.volume() + 0.05),
            A::Down | A::VolumeDown => app.player.set_volume(app.player.volume() - 0.05),
            A::Next | A::ChannelUp => play_adjacent(app, 1),
            A::Previous | A::ChannelDown => play_adjacent(app, -1),
            A::Stop | A::Back => leave(app, &v),
            A::Menu | A::Info => cycle_subtitles(app, &v),
            _ => {}
        }
        return;
    }
    let dir = |d: gtk::DirectionType| {
        app.window.child_focus(d);
    };
    match key {
        K::Up => dir(gtk::DirectionType::Up),
        K::Down => dir(gtk::DirectionType::Down),
        K::Left => dir(gtk::DirectionType::Left),
        K::Right => dir(gtk::DirectionType::Right),
        K::Select | K::Play | K::PlayPause => {
            if let Some(f) = gtk::prelude::GtkWindowExt::focus(&app.window) {
                f.activate();
            }
        }
        K::Back | K::Stop => {
            app.nav.pop();
        }
        _ => {}
    }
}

fn current_segment(p: &Playback, pos: f64) -> Option<Segment> {
    p.segments.iter().copied().find(|s| !matches!(s.kind, SegmentKind::Commercial | SegmentKind::Preview) && pos >= s.start_secs && pos < s.end_secs - 1.0)
}

fn skip_label(k: SegmentKind) -> &'static str {
    match k {
        SegmentKind::Intro => "Skip Intro",
        SegmentKind::Recap | SegmentKind::Preview => "Skip Recap",
        SegmentKind::Sponsor => "Skip Sponsor",
        SegmentKind::SelfPromo => "Skip Self-promotion",
        SegmentKind::Interaction => "Skip Reminder",
        SegmentKind::OffTopic => "Skip Non-music",
        _ => "Skip Credits",
    }
}

/// While casting, play/pause and seek go to the TV.
fn with_cast<R>(app: &Rc<App>, f: impl FnOnce(&CastLink) -> R) -> Option<R> {
    let v = app.player_view.borrow().clone()?;
    let c = v.cast.borrow();
    c.as_ref().map(f)
}

/// In a SyncPlay group, a local pause/play/seek is a request to the group, not an action: the server
/// answers with a command that every member (including us) applies together.
fn group_request(app: &Rc<App>, what: impl FnOnce(&mde_media_core::jellyfin::Client) -> anyhow::Result<()> + Send + 'static) -> bool {
    if app.group.borrow().is_none() {
        return false;
    }
    if let Some(a) = app.backend() {
        let c = a.be.client().clone();
        bg(move || what(&c).is_ok(), |_| {});
    }
    true
}

pub(super) fn toggle_play(app: &Rc<App>) {
    if group_request(app, {
        let playing = app.player.state() == PlayState::Playing;
        move |c| if playing { nv::syncplay::request_pause(c) } else { nv::syncplay::request_unpause(c) }
    }) {
        return;
    }
    if with_cast(app, |c| {
        if c.ctl.state().player_state == "PLAYING" { c.ctl.pause() } else { c.ctl.play() }
    }).is_some() {
        return;
    }
    let _ = if app.player.state() == PlayState::Playing { app.player.pause() } else { app.player.play() };
}

pub(super) fn seek_by(app: &Rc<App>, delta: f64) {
    if let Some(v) = app.player_view.borrow().as_ref() {
        v.wd_changed_ms.set(now_ms() + RESUME_GRACE_MS); // a seek is not a network wait either
    }
    if group_request(app, {
        let target = (app.player.position_secs() + delta).max(0.0);
        move |c| nv::syncplay::request_seek(c, target)
    }) {
        return;
    }
    if with_cast(app, |c| {
        let st = c.ctl.state();
        c.ctl.seek((st.current_time + delta).clamp(0.0, st.duration.unwrap_or(f64::MAX)));
    }).is_some() {
        return;
    }
    if app.player_view.borrow().as_ref().and_then(|v| v.pb.borrow().as_ref().map(|p| is_live(&p.item))).unwrap_or(false) {
        return;
    }
    let dur = app.player.duration_secs().unwrap_or(f64::MAX);
    let _ = app.player.seek_secs((app.player.position_secs() + delta).clamp(0.0, dur - 0.5));
}

fn toggle_fullscreen(app: &Rc<App>) {
    app.window.set_fullscreened(!app.window.is_fullscreen());
}

/// Entry point: ask the server how to play, then show the player.
pub fn start(app: &Rc<App>, item: &Item, start_secs: u64) {
    start_inner(app, item, start_secs, false);
}

/// Play a downloaded file: direct play from disk, nothing reported to any server.
pub fn begin_local(app: &Rc<App>, item: Item, plan: PlaybackPlan, start_secs: u64) {
    begin(app, item, plan, vec![], start_secs, true);
}

fn start_inner(app: &Rc<App>, item: &Item, start_secs: u64, force_transcode: bool) {
    // A downloaded item plays from its file, signed in or not.
    if item.backend_id == nv::offline::BACKEND_ID {
        if let Some(d) = nv::offline::scan_one(&app.settings.borrow().download_path(), &item.id) {
            begin_local(app, nv::offline::offline_item(&d), nv::offline::plan_for(&d), start_secs);
        } else {
            app.toast("That download is no longer on disk");
        }
        return;
    }
    // A copy kept on this box (the media cache) plays from disk, instantly and with the network off. Playback still
    // reports to the item's own server like any other, so Continue Watching stays right.
    if !force_transcode {
        if let Some(d) = nv::cached::local_copy(item, nv::cached::ask_service) {
            begin(app, item.clone(), nv::offline::plan_for(&d), vec![], start_secs, true);
            return;
        }
    }
    let Some(a) = app.backend() else { return };
    let st = app.settings.borrow().clone();
    let opts = PlayOpts {
        mode: if force_transcode { TranscodeMode::Transcode } else { st.mode },
        max_bitrate: super::lb::lean_max_bitrate(app).unwrap_or_else(|| st.max_bitrate()),
        start_secs: 0,
        audio_index: None,
        subtitle_index: None,
    };
    let (be, profile, id) = (a.be.clone(), app.profile.clone(), item.id.clone());
    let (app2, item2) = (app.clone(), item.clone());
    bg(move || {
        let plan = be.playback_info(&id, &profile, &opts).map_err(|e| format!("{e:#}"))?;
        let segs = be.segments(&id).unwrap_or_default();
        Ok::<_, String>((plan, segs))
    }, move |res| match res {
        Ok((plan, segs)) => {
            maybe_nudge_tuning(&app2, &item2, &plan);
            begin(&app2, item2, plan, segs, start_secs, force_transcode)
        }
        Err(e) => app2.toast(&format!("Can't play this: {e}")),
    });
}

/// Tuning on demand: the first time an HDR title is being converted by a server that has tone-mapping
/// off, say so and offer the fix right now (not buried in Settings).
fn maybe_nudge_tuning(app: &Rc<App>, item: &Item, plan: &PlaybackPlan) {
    if app.tuning_nudged.get() || !app.settings.borrow().tuning_nudge || !reports_to_server(app, item) {
        return;
    }
    let hdr_transcode = plan.method == PlayMethod::Transcode && plan.transcode_reasons.iter().any(|r| r.contains("VideoRangeType"));
    if !hdr_transcode {
        return;
    }
    let Some(a) = app.backend() else { return };
    app.tuning_nudged.set(true);
    let client = a.be.client().clone();
    let app2 = app.clone();
    bg(move || nv::tuning::audit(&client).ok(), move |state| {
        let Some(state) = state else { return };
        let needs = nv::tuning::recommend(&state, nv::tuning::ServerGpu::Unknown).iter().any(|r| r.id == "tonemapping" && !r.changes.is_empty());
        if needs {
            let a3 = app2.clone();
            app2.toast_action("This HDR video is being converted by your server, but its tone-mapping is off, so the picture may look grey.", "Fix…", move || super::tuning_dialog::open(&a3));
        }
    });
}

fn begin(app: &Rc<App>, item: Item, plan: PlaybackPlan, segments: Vec<Segment>, start_secs: u64, retried: bool) {
    // The recording buffer belongs to a Pluto channel; any other playback releases it.
    if item.backend_id != nv::pluto::BACKEND_ID {
        let mut l = app.live.borrow_mut();
        l.recorder = None;
        l.health = Some(nv::plutocache::Health::new(now_ms() as u64)); // a new video starts a clean record
    }
    // A previous playback (e.g. autoplay) must be reported before this one replaces it.
    finish_playback(app, false);
    // Always Null the pipeline between titles. finish_playback(false) only reports; leaving a
    // YouTube split pipeline at EOS/Playing made the next set_av_uris hang on the buffering cover.
    app.player.stop();
    // stop() restores fade_gain; set it again so a new title never inherits a mid-cover mute.
    app.player.set_fade_gain(1.0);

    let view = {
        let mut slot = app.player_view.borrow_mut();
        slot.get_or_insert_with(|| PlayerView::build(app)).clone()
    };
    clear_autonext(&view);
    if app.nav.visible_page().as_ref() != Some(&view.page) {
        app.nav.push(&view.page);
    }
    if !view.keep_wait.replace(false) {
        // A new playback is a new wait: fresh cover, fresh countdown (the page was hidden while the old one faded).
        *view.buf.model.borrow_mut() = nv::bufscreen::BufferScreen::default();
        view.buf.reconnect.set(None);
        view.buf_waiting.set(true);
    }
    arm_buf_tick(app, &view);
    view.title.set_text(&item.display_title());
    view.spinner.set_spinning(true);
    view.generation.set(view.generation.get() + 1);
    view.wd_pos.set(-1.0);
    view.wd_changed_ms.set(now_ms());
    view.sb_ignore.borrow_mut().clear();
    view.trick_sheets.borrow_mut().clear();
    let gen = view.generation.get();
    view.set_controls_visible(true);

    // Subtitle / audio defaults from preferences.
    #[allow(unused_mut)]
    let mut st = app.settings.borrow().clone();
    // Developer hook (debug builds only): NV_DEV_CAPTIONS=1 forces captions on for this run (settings untouched).
    #[cfg(debug_assertions)]
    if std::env::var("NV_DEV_CAPTIONS").is_ok() {
        st.subtitle_mode = SubtitleMode::Always;
        st.subtitle_lang = "eng".into();
        st.audio_lang = "xxx".into();
    }
    let audio_pick = subs::pick_audio(&plan.audio, &st.audio_lang, st.prefer_audio_description);
    let audio_lang = plan.audio.iter().find(|t| Some(t.index) == audio_pick).and_then(|t| t.language.clone());
    // W1223: YouTube captions on when available in the owner's language (Forced would never pick a VTT).
    let sub_pick = if item.backend_id == nv::youtube::BACKEND_ID && st.subtitle_mode != SubtitleMode::Off {
        subs::pick_youtube_caption(&plan.subtitles, &st.subtitle_lang)
    } else {
        subs::pick_subtitle(&plan.subtitles, st.subtitle_mode, &st.subtitle_lang, audio_lang.as_deref())
    };
    let sub = sub_pick.and_then(|i| plan.subtitles.iter().find(|s| s.index == i)).cloned();

    tracing::info!("begin playback: {} via {:?} ({} audio / {} subtitle tracks) split={}", item.display_title(), plan.method, plan.audio.len(), plan.subtitles.len(), plan.audio_url.is_some());
    app.player.set_live(is_live(&item));
    // Services that serve video and audio separately (YouTube) use the two-source pipeline.
    match &plan.audio_url {
        Some(audio) => {
            if let Err(e) = app.player.set_av_uris(&plan.url, audio) {
                app.toast(&format!("Can't play this: {e}"));
                return;
            }
        }
        None => app.player.set_uri(&plan.url),
    }
    view.picture.set_paintable(Some(&current_paintable(app)));
    if app.player.is_split() {
        // Captions (YouTube): chosen up front, before the pipeline prerolls.
        let st = app.settings.borrow().clone();
        let _ = app.player.set_caption(sub.as_ref().and_then(|s| s.external_url.as_deref()));
        app.player.apply_subtitle_style(&st.subtitle_style);
    }
    if let Some(url) = sub.as_ref().and_then(|s| s.external_url.clone()) {
        app.player.set_suburi(&url);
    }
    app.player.apply_subtitle_style(&st.subtitle_style);
    app.player.set_downmix(st.downmix);
    app.player.set_night_mode(st.night_mode);
    let _ = app.player.pause();

    let session = PlaySession { item_id: item.id.clone(), media_source_id: plan.media_source_id.clone(), play_session_id: plan.play_session_id.clone(), method: plan.method };
    {
        let mut n = app.now.lock();
        n.title = item.display_title();
        n.subtitle = item.series_name.clone().unwrap_or_default();
        n.item_id = item.id.clone();
        n.duration_secs = plan.runtime_secs.map(|d| d as f64);
        n.art_file = None;
    }
    build_tracks_menu(app, &view, &plan, audio_pick, sub.as_ref().map(|s| s.index));
    view.scrub.set_value(0.0);
    // Live: nothing to scrub, no remaining time.
    let live = is_live(&item);
    view.scrub.set_visible(!live);
    view.remaining.set_visible(!live);
    *view.pb.borrow_mut() = Some(Playback {
        item, plan, session, start_secs, prerolled: false, started: false, last_report: None, segments,
        retried_transcode: retried,
    });

    // Developer hook (debug builds only): open the cast popover (read-only discovery; selects nothing).
    #[cfg(debug_assertions)]
    if std::env::var("NV_DEV_CAST_POPOVER").is_ok() {
        let (btn, v2) = (view.cast_btn.clone(), view.clone());
        glib::timeout_add_local_once(Duration::from_secs(5), move || {
            v2.last_motion.set(now_ms());
            v2.set_controls_visible(true);
            btn.popup();
        });
    }

    // The heartbeat: events, UI, progress reports. Stops when a newer playback starts.
    let (app2, view2) = (app.clone(), view.clone());
    glib::timeout_add_local(Duration::from_millis(250), move || {
        if view2.generation.get() != gen {
            return glib::ControlFlow::Break;
        }
        tick(&app2, &view2);
        glib::ControlFlow::Continue
    });
}

/// Put the trickplay frame for `secs` into `pic`, fetching its sheet first if needed.
fn show_trick_frame(app: &Rc<App>, v: &Rc<PlayerView>, pic: &gtk::Picture, secs: f64) {
    let (Some(tp), Some(a)) = (v.pb.borrow().as_ref().and_then(|p| p.item.trickplay.clone().map(|t| (t, p.item.id.clone()))), app.backend()) else {
        pic.set_visible(false);
        return;
    };
    let (tp, item_id) = tp;
    let spot = nv::trickplay::locate(&tp, secs);
    let cached = v.trick_sheets.borrow().get(&spot.sheet).cloned();
    match cached {
        Some(bytes) => match nv::trickplay::crop(&bytes, &tp, spot) {
            Some((rgba, w, h)) => {
                let tex = gtk::gdk::MemoryTexture::new(w as i32, h as i32, gtk::gdk::MemoryFormat::R8g8b8a8, &gtk::glib::Bytes::from_owned(rgba), (w * 4) as usize);
                pic.set_paintable(Some(&tex));
                pic.set_size_request(w as i32, h as i32);
                pic.set_visible(true);
            }
            None => pic.set_visible(false),
        },
        None => {
            // First time on this sheet: fetch it once; the next motion event draws the frame.
            let c = a.be.client();
            let url = format!("{}{}&api_key={}", c.base(), nv::trickplay::sheet_path(&item_id, &tp, spot.sheet), c.token());
            let v2 = v.clone();
            let marker: Rc<Vec<u8>> = Rc::new(Vec::new());
            v.trick_sheets.borrow_mut().insert(spot.sheet, marker); // placeholder so we do not fetch twice
            bg(move || {
                let mut buf = Vec::new();
                ureq::get(&url).timeout(Duration::from_secs(8)).call().ok().and_then(|r| std::io::Read::read_to_end(&mut std::io::Read::take(r.into_reader(), 8_000_000), &mut buf).ok()).map(|_| buf)
            }, move |res| match res {
                Some(bytes) if !bytes.is_empty() => {
                    v2.trick_sheets.borrow_mut().insert(spot.sheet, Rc::new(bytes));
                }
                _ => {
                    v2.trick_sheets.borrow_mut().remove(&spot.sheet);
                }
            });
            pic.set_visible(false);
        }
    }
}

/// After play resumes or a seek lands, the cover waits this much longer for the picture to move.
const RESUME_GRACE_MS: i64 = 800;

fn tick(app: &Rc<App>, v: &Rc<PlayerView>) {
    if tick_cast(app, v) {
        v.buf_waiting.set(false); // the TV is in charge: never leave the buffering cover up over a cast
        return;
    }
    if tick_autonext(app, v) {
        return;
    }
    // Awake while (and only while) playing locally.
    app.set_idle_inhibit(app.player.state() == PlayState::Playing && v.cast.borrow().is_none());
    for ev in app.player.poll_events() {
        match ev {
            PlayerEvent::State(PlayState::Paused) => on_paused(app, v),
            PlayerEvent::State(PlayState::Playing) => {
                // Pressing play after a pause (or a seek landing) is not a network wait: give the position a
                // moment to start moving before the buffering cover may appear.
                v.wd_changed_ms.set(v.wd_changed_ms.get().max(now_ms() + RESUME_GRACE_MS));
                on_playing(app, v)
            }
            // Live streams report partial buffers forever: only show the spinner until they play.
            PlayerEvent::Buffering(p) => v.spinner.set_spinning(p < 100 && !(app.player.is_live() && app.player.state() == PlayState::Playing)),
            PlayerEvent::Error(e) => {
                on_error(app, v, &e);
                return;
            }
            PlayerEvent::Eos => {
                on_eos(app, v);
                return;
            }
            _ => {}
        }
    }
    let pos = app.player.position_secs();
    // Watchdog: "playing" with a frozen position and no buffering is a silent failure (for example a
    // decoder whose frames never reach the sink). Do not leave a dead player on screen.
    if (pos - v.wd_pos.get()).abs() > 0.05 {
        v.wd_pos.set(pos);
        v.wd_changed_ms.set(now_ms());
    } else if session::is_stalled(app.player.state() == PlayState::Playing, app.player.is_buffering(), v.wd_changed_ms.get(), now_ms(), 12_000) {
        v.wd_changed_ms.set(now_ms());
        on_error(app, v, "no video frames were produced (stalled)");
        return;
    }
    // Ten seconds of real progress means the connection is healthy again: restore the retry allowance.
    if app.net_retries.get() > 0 && app.player.state() == PlayState::Playing && v.pb.borrow().as_ref().is_some_and(|p| pos > p.start_secs as f64 + 10.0) {
        app.net_retries.set(0);
    }
    let dur = app.player.duration_secs().or_else(|| v.pb.borrow().as_ref().and_then(|p| p.plan.runtime_secs.map(|d| d as f64))).unwrap_or(0.0);
    if dur > 0.0 && !v.dragging.get() {
        v.scrub.set_value((pos / dur).clamp(0.0, 1.0));
    }
    let live = v.pb.borrow().as_ref().map(|p| is_live(&p.item)).unwrap_or(false);
    if live {
        v.elapsed.set_text("● LIVE");
        refresh_live_title(app, v);
    } else {
        v.elapsed.set_text(&session::format_clock(pos as u64));
        v.remaining.set_text(&format!("-{}", session::format_clock((dur - pos).max(0.0) as u64)));
    }
    v.play_btn.set_icon_name(if app.player.state() == PlayState::Playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" });
    app.now.lock().duration_secs = Some(dur);

    // auto-hide controls, but never while a menu (tracks, cast) is open: it would vanish with them
    let menu_open = v.tracks_btn.popover().is_some_and(|p| p.is_visible()) || v.cast_btn.popover().is_some_and(|p| p.is_visible());
    if menu_open {
        v.last_motion.set(now_ms());
    }
    if app.player.state() == PlayState::Playing && now_ms() - v.last_motion.get() > 3000 {
        v.set_controls_visible(false);
    }

    // skip intro / credits
    let (seg, autoskip) = {
        let pb = v.pb.borrow();
        (pb.as_ref().and_then(|p| current_segment(p, pos)), app.settings.borrow().auto_skip_intro)
    };
    match seg {
        Some(s) => {
            v.skip.set_label(skip_label(s.kind));
            v.skip.set_visible(true);
            if autoskip && s.kind == SegmentKind::Intro {
                let _ = app.player.seek_secs(s.end_secs);
            }
            // SponsorBlock sponsors skip by themselves, with an Undo (and never again once undone).
            if s.kind == SegmentKind::Sponsor && !v.sb_ignore.borrow().contains(&(s.start_secs as i64)) && app.settings.borrow().sponsorblock {
                let _ = app.player.seek_secs(s.end_secs);
                let (a2, v2, start) = (app.clone(), v.clone(), s.start_secs);
                app.toast_action("Skipped a sponsor segment", "Undo", move || {
                    v2.sb_ignore.borrow_mut().push(start as i64);
                    let _ = a2.player.seek_secs(start);
                });
            }
        }
        None => v.skip.set_visible(false),
    }

    // progress report every 10 s while playing
    let due = {
        let pb = v.pb.borrow();
        pb.as_ref().map(|p| p.started && should_report(p.last_report, pos as u64, false)).unwrap_or(false)
    };
    if due && app.player.state() == PlayState::Playing {
        report(app, v, ReportKind::Progress, pos as u64, false);
    }

    tick_live_health(app, v, pos);
    update_buffer_signals(app, v);
    if v.stats.is_visible() {
        v.stats.set_text(&stats_text(app, v, pos, dur));
    }
}

/// Every playback: measure the buffer and the network, fill the top bar, and (Pluto) deepen the buffer after a
/// stall, log what happened and re-tune early when a stall drags on.
fn tick_live_health(app: &Rc<App>, v: &Rc<PlayerView>, pos: f64) {
    let item = v.pb.borrow().as_ref().map(|p| (p.item.clone(), p.plan.method, p.plan.url.clone()));
    let Some((item, method, url)) = item else {
        v.cache_badge.set_visible(false);
        return;
    };
    let is_pluto = item.backend_id == nv::pluto::BACKEND_ID;
    let live = app.player.is_live();

    // Point the network probe at the stream's host (the recording buffer is local: probe Pluto's boot host).
    let target = if is_pluto { Some(("boot.pluto.tv".to_string(), 443)) } else { nv::netinfo::host_port(&url) };
    if let Some((h, p)) = target {
        app.live.borrow().net.set_target(&h, p);
    }

    // Walking the pipeline for queue levels is not free: twice a second is plenty for a bar.
    let mut st = {
        let mut l = app.live.borrow_mut();
        if now_ms() - l.stats_at.0 >= 500 {
            l.stats_at = (now_ms(), app.player.live_stats());
        }
        l.stats_at.1
    };
    let recording = app.live.borrow().recorder.as_ref().and_then(|r| r.ahead_secs(pos));
    if let Some(a) = recording {
        st.ahead = Some(a);
    }
    let playing = app.player.state() == PlayState::Playing;
    let now = now_ms() as u64;
    let give_up_stall;
    {
        let mut l = app.live.borrow_mut();
        let root = l.cache.root().to_path_buf();
        let net = l.net.snapshot();
        let h = l.health.get_or_insert_with(|| nv::plutocache::Health::new(now));
        h.set_on_demand(!live);
        let before = h.stalls;
        h.sample(pos, playing, st.ahead, st.to_live, st.bandwidth_bps, now);
        let decoders = if app.player.hw_decode() { "VA-API" } else { "software" };
        if h.stalls > before {
            if is_pluto && live {
                // A stall deepens the next buffer (applies to the running demuxer at once).
                app.player.set_live_target_secs(h.target_secs);
            }
            let line = format!("STALL #{} on \"{}\" at {:.1}s: ahead {:?} to_live {:?} {:.1} Mbps decode {decoders} goal {}s | {} | {}", h.stalls, item.title, pos, st.ahead, st.to_live, h.bandwidth_bps as f64 / 1e6, h.target_secs, net.link_text(), net.rtt_text());
            tracing::warn!("{line}");
            nv::plutocache::append_health_log(&root, &line);
        }
        // A Pluto stall that is still going after 5 s will not fix itself: re-tune now rather than wait for the 12 s watchdog.
        give_up_stall = is_pluto && live && h.stalled_for_ms(now) >= 5000 && h.can_reconnect();
        let source = if is_pluto {
            "Pluto TV · Live".to_string()
        } else if item.backend_id == "youtube" || nv::youtube::video_id(&item.id).is_some() {
            if live { "YouTube · Live".into() } else { "YouTube".into() }
        } else {
            format!("Jellyfin · {}", match method { PlayMethod::DirectPlay => "Direct Play", PlayMethod::DirectStream => "Direct Stream", _ => "Transcode" })
        };
        let (text, class) = nv::plutocache::bar_text(&source, h, recording, &net);
        // Touch the widget only when something changed (every set_text re-measures the label).
        if !v.cache_badge.has_css_class(class) {
            for c in ["nv-cache-good", "nv-cache-low", "nv-cache-bad"] {
                v.cache_badge.remove_css_class(c);
            }
            v.cache_badge.add_css_class(class);
        }
        if v.cache_badge.text() != text {
            v.cache_badge.set_text(&text);
            v.cache_badge.set_tooltip_text(Some(&text.replace("   ·   ", "\n"))); // the bar is cut off on a narrow window
        }
        let show = app.settings.borrow().show_net_bar;
        if v.cache_badge.is_visible() != show {
            v.cache_badge.set_visible(show);
            v.topbar.set_margin_top(if show { 34 } else { 0 }); // no gap when the bar is off
        }
        if playing && now.saturating_sub(h.last_summary_ms()) >= 30_000 {
            h.mark_summary(now);
            let rec = l.recorder.as_ref().map(|r| {
                let st = r.stats();
                format!(" | recording {:.0}s kept, {} ok / {} failed, gaps {}", st.recorded_secs, st.upstream_ok, st.upstream_fail, st.gaps)
            });
            nv::plutocache::append_health_log(&root, &format!("ok \"{}\" {text}{}", item.title, rec.unwrap_or_default()));
        }
    }
    if give_up_stall {
        {
            let l = app.live.borrow();
            nv::plutocache::append_health_log(l.cache.root(), &format!("stall >5s on \"{}\": re-tuning", item.title));
        }
        if reconnect_pluto(app, &item, "The picture froze") {
            v.wd_changed_ms.set(now_ms());
        }
    }
}

// -------------------------------------------------------- buffering cover ---

/// Work out whether playback is waiting on the network and what step it is on, and feed the cover.
fn update_buffer_signals(app: &Rc<App>, v: &Rc<PlayerView>) {
    let (started, prerolled, item) = match v.pb.borrow().as_ref() {
        Some(p) => (p.started, p.prerolled, p.item.clone()),
        None => {
            v.buf_waiting.set(false); // nothing is loaded: nothing to wait for
            return;
        }
    };
    let state = app.player.state();
    let playing = state == PlayState::Playing;
    // Position moved within the last 0.7 s.
    let advancing = playing && (now_ms() - v.wd_changed_ms.get()) < 700;
    let buffering = app.player.is_buffering();
    // Paused by the viewer once it has started: not a wait.
    let user_paused = started && state == PlayState::Paused && !buffering;
    // A stale buffering flag must not cover a picture that is already moving (seen when starting a
    // second YouTube video without tearing the split pipeline down first).
    let waiting = !user_paused && !advancing && (buffering || !playing || !started);
    let l = app.live.borrow();
    let buffered = l.health.as_ref().and_then(|h| h.buffered_secs);
    let is_pluto = item.backend_id == nv::pluto::BACKEND_ID;
    let reconnect = if waiting { v.buf.reconnect.get() } else { None };
    if !waiting {
        v.buf.reconnect.set(None);
    }
    v.buf.signals.set(nv::bufscreen::Signals { reconnect, prerolled, started, buffered, stalled: started && waiting });
    v.buf_waiting.set(waiting);
    if waiting || v.buf.is_active() {
        arm_buf_tick(app, v);
    }
    v.buf.reduce_setting.set(app.settings.borrow().reduced_motion);
    if let Some((h, _)) = match is_pluto { true => Some(("boot.pluto.tv".to_string(), 443u16)), false => v.pb.borrow().as_ref().and_then(|p| nv::netinfo::host_port(&p.plan.url)) } {
        if *v.buf.host.borrow() != h {
            *v.buf.host.borrow_mut() = h;
        }
    }
    let goal = if is_pluto && l.recorder.is_some() { Some(app.settings.borrow().pluto_buffer_secs) } else { None };
    v.buf.goal.set(goal);
    let back_to = if is_live(&item) { l.prev_channel.as_ref().and_then(|id| l.channels.iter().find(|c| &c.id == id)).map(|c| c.name.clone()) } else { None };
    *v.buf.back_to.borrow_mut() = back_to;
    *v.buf.net_hint.borrow_mut() = if waiting { l.net.snapshot().hint() } else { None };
    if v.buf.show_info.get() {
        let net = l.net.snapshot();
        let mut t = String::new();
        if let Some(h) = &l.health {
            t.push_str(&h.lines(now_ms() as u64).join("\n"));
        }
        t.push_str(&format!("\n{}\n{}", net.link_text(), net.rtt_text()));
        *v.buf.info_text.borrow_mut() = t;
    }
}

fn buf_active(app: &Rc<App>) -> Option<Rc<PlayerView>> {
    let v = app.player_view.borrow().clone()?;
    (app.nav.visible_page().as_ref() == Some(&v.page) && v.buf.is_active()).then_some(v)
}

/// Lean Back / remote: is the cover up, and if so handle the action. Returns true when it was used.
pub(super) fn buf_action(app: &Rc<App>, a: leanback::Action) -> bool {
    use leanback::Action as A;
    let Some(v) = buf_active(app) else { return false };
    match a {
        A::Back | A::Stop => buf_cancel(app, &v),
        A::Ok | A::Play | A::PlayPause => buf_retry(app, &v),
        A::ChannelUp | A::PageUp | A::Next | A::Up => buf_switch(app, &v, 1),
        A::ChannelDown | A::PageDown | A::Previous | A::Down => buf_switch(app, &v, -1),
        A::Info | A::Menu => v.buf.show_info.set(!v.buf.show_info.get()),
        _ => {}
    }
    true
}

fn buf_key(app: &Rc<App>, v: &Rc<PlayerView>, k: gdk::Key) -> bool {
    match k {
        gdk::Key::Escape | gdk::Key::BackSpace => buf_cancel(app, v),
        gdk::Key::Return | gdk::Key::KP_Enter => buf_retry(app, v),
        gdk::Key::Page_Up | gdk::Key::Up => buf_switch(app, v, -1),
        gdk::Key::Page_Down | gdk::Key::Down | gdk::Key::n => buf_switch(app, v, 1),
        gdk::Key::i => v.buf.show_info.set(!v.buf.show_info.get()),
        _ => return false,
    }
    true
}

fn buf_now(v: &Rc<PlayerView>) -> u64 {
    v.buf.model_now()
}

/// OK: try again right now with a fresh connection.
fn buf_retry(app: &Rc<App>, v: &Rc<PlayerView>) {
    let item = v.pb.borrow().as_ref().map(|p| (p.item.clone(), app.player.position_secs().max(p.start_secs as f64) as u64));
    let Some((item, pos)) = item else { return };
    v.buf.model.borrow_mut().retry(buf_now(v));
    v.buf.reconnect.set(None);
    v.keep_wait.set(true);
    if item.backend_id == nv::pluto::BACKEND_ID {
        if let Some(ch) = nv::pluto::channel_id(&item.id).and_then(|id| super::live::find(app, id)) {
            start_live_inner(app, &ch, true);
        }
    } else {
        super::detail::play_item(app, &item, Some(pos));
    }
}

/// Channel up/down (or next/previous): leave the stuck one for its neighbour.
fn buf_switch(app: &Rc<App>, v: &Rc<PlayerView>, delta: i32) {
    v.buf.model.borrow_mut().retry(buf_now(v));
    v.buf.reconnect.set(None);
    v.keep_wait.set(true);
    play_adjacent(app, delta);
}

/// Back: cancel the wait and go back at once.
fn buf_cancel(app: &Rc<App>, v: &Rc<PlayerView>) {
    buf_give_up(app, v, "was cancelled");
}

/// The countdown ran out (or Back): re-tune the previous channel with a notice, or leave the player.
fn buf_give_up(app: &Rc<App>, v: &Rc<PlayerView>, why: &str) {
    let item = v.pb.borrow().as_ref().map(|p| p.item.clone());
    let Some(item) = item else { return };
    v.buf.model.borrow_mut().cancel();
    v.buf.reconnect.set(None);
    let is_channel = item.backend_id == nv::pluto::BACKEND_ID;
    let prev = app.live.borrow().prev_channel.clone();
    let name = item.title.split(" — ").next().unwrap_or(&item.title).to_string();
    match nv::bufscreen::give_up_action(is_channel, prev.as_deref()) {
        nv::bufscreen::GiveUp::PreviousChannel(id) => {
            if let Some(ch) = super::live::find(app, &id) {
                app.toast(&format!("{name} {why}. Back to {}", ch.name));
                app.live.borrow_mut().prev_channel = None; // do not bounce between two dead channels
                start_live(app, &ch);
                return;
            }
            app.toast(&format!("{name} {why}"));
            leave(app, v);
        }
        nv::bufscreen::GiveUp::LeavePlayer => {
            app.toast(&format!("{name} {why}"));
            leave(app, v);
        }
    }
}

/// Casting heartbeat. Returns true when the TV is in charge (the local pipeline is idle).
fn tick_cast(app: &Rc<App>, v: &Rc<PlayerView>) -> bool {
    let snapshot = v.cast.borrow().as_ref().map(|c| (c.ctl.state(), c.ctl.name().to_string()));
    let Some((st, name)) = snapshot else { return false };
    app.player.poll_events();
    v.spinner.set_spinning(st.player_state == "BUFFERING");
    v.cast_banner.set_text(&format!("Casting to {name}  ·  {}", match st.player_state.as_str() { "PLAYING" => "playing", "PAUSED" => "paused", "BUFFERING" => "buffering", _ => "starting" }));
    v.cast_banner.set_visible(true);
    let dur = st.duration.unwrap_or(0.0);
    if dur > 0.0 && !v.dragging.get() {
        v.scrub.set_value((st.current_time / dur).clamp(0.0, 1.0));
    }
    v.elapsed.set_text(&session::format_clock(st.current_time as u64));
    v.remaining.set_text(&format!("-{}", session::format_clock((dur - st.current_time).max(0.0) as u64)));
    v.play_btn.set_icon_name(if st.player_state == "PLAYING" { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" });
    v.set_controls_visible(true);
    if let Some(e) = &st.error {
        app.toast(&format!("The TV could not play this: {e}"));
        stop_cast(app, v, true);
    } else if st.player_state == "IDLE" && st.idle_reason.as_deref() == Some("FINISHED") {
        stop_cast(app, v, false);
        on_eos(app, v);
    } else if st.player_state == "IDLE" && st.idle_reason.as_deref() == Some("ERROR") {
        app.toast("The TV stopped with an error");
        stop_cast(app, v, true);
    }
    true
}

fn stats_text(app: &Rc<App>, v: &Rc<PlayerView>, pos: f64, dur: f64) -> String {
    let pb = v.pb.borrow();
    let Some(p) = pb.as_ref() else { return String::new() };
    let m = &p.item.media;
    let mut extra = String::new();
    if p.item.backend_id == nv::pluto::BACKEND_ID {
        let l = app.live.borrow();
        if let Some(h) = &l.health {
            extra.push('\n');
            extra.push_str(&h.lines(now_ms() as u64).join("\n"));
        }
        if let Some(r) = &l.recorder {
            let st = r.stats();
            extra.push_str(&format!("\nRecording     {:.0}s kept · {:.0}s held back · {:.1} MB · upstream {} ok / {} failed · gaps {}", st.recorded_secs, st.held_back_secs, st.bytes as f64 / 1e6, st.upstream_ok, st.upstream_fail, st.gaps));
        } else {
            extra.push_str("\nRecording     off (playing the channel directly)");
        }
        let age = if l.loaded_at > 0 { chrono::Utc::now().timestamp() - l.loaded_at } else { 0 };
        extra.push('\n');
        extra.push_str(&l.stats.report(age).lines().join("\n"));
        extra.push_str(&format!("\nSession       {}", l.session.as_ref().map(|s| format!("{} old", nv::plutocache::fmt_age(chrono::Utc::now().timestamp() - s.started_at))).unwrap_or_else(|| "none".into())));
    }
    format!(
        "Method   {:?}{}\nFormat   {}\nContainer {}\nVideo    {} {}\nAudio    {} {}ch\nDecode   {}\nBuffer   {}\nTime     {:.1} / {:.1} s",
        p.plan.method,
        if p.plan.transcode_reasons.is_empty() { String::new() } else { format!(" ({})", p.plan.transcode_reasons.join(", ")) },
        { let l: Vec<&str> = m.brands().iter().map(|b| b.label).collect(); if l.is_empty() { "not reported".to_string() } else { l.join(" \u{b7} ") } },
        p.plan.container.clone().unwrap_or_default(),
        m.video_codec.clone().unwrap_or_default(),
        m.resolution_label().unwrap_or(""),
        m.audio_codec.clone().unwrap_or_default(),
        m.channels.unwrap_or(0),
        if app.player.hw_decode() { "hardware (VA-API)" } else { "software" },
        if app.player.is_buffering() { "buffering" } else { "ok" },
        pos,
        dur,
    ) + &extra
}

fn on_paused(app: &Rc<App>, v: &Rc<PlayerView>) {
    tracing::info!("preroll reached (paused), engine ready");
    // Preroll done: jump to the resume point, then play.
    let start = {
        let mut pb = v.pb.borrow_mut();
        let Some(p) = pb.as_mut() else { return };
        if p.prerolled {
            return;
        }
        p.prerolled = true;
        p.start_secs
    };
    if start > 0 {
        let _ = app.player.seek_secs(start as f64);
    }
    // In a SyncPlay group, wait for the group's go: report that we are loaded and ready instead of playing.
    if app.group.borrow().is_some() {
        if let Some(a) = app.backend() {
            let (c, pos, item) = (a.be.client().clone(), start as f64, app.group_item.borrow().clone());
            bg(move || nv::syncplay::ready(&c, pos, false, &item).is_ok(), |_| {});
        }
        return;
    }
    let _ = app.player.play();
}

/// Apply something another client or the SyncPlay group asked of us.
pub fn handle_socket_action(app: &Rc<App>, a: nv::syncplay::Action) {
    use nv::syncplay::Action as A;
    let view = app.player_view.borrow().clone();
    let playing_page = view.as_ref().is_some_and(|v| v.pb.borrow().is_some());
    let fetch_and_play = |item_id: String, pos: f64| {
        let Some(b) = app.backend() else { return };
        let (be, app2) = (b.be.clone(), app.clone());
        bg(move || be.item(&item_id).ok(), move |it| match it {
            Some(it) => start(&app2, &it, pos as u64),
            None => app2.toast("Could not open the requested video"),
        });
    };
    match a {
        A::PlayItem { item_id, start_secs } => {
            app.toast("Another device asked this one to play");
            fetch_and_play(item_id, start_secs);
        }
        A::Pause if playing_page => {
            let _ = app.player.pause();
        }
        A::Unpause if playing_page => {
            let _ = app.player.play();
        }
        A::Seek(p) if playing_page => {
            let _ = app.player.seek_secs(p);
        }
        A::Stop if playing_page => {
            if let Some(v) = view {
                leave(app, &v);
            }
        }
        A::GroupPause { position } if playing_page => {
            let _ = app.player.pause();
            let _ = app.player.seek_secs(position);
        }
        A::GroupSeek { position } if playing_page => {
            let _ = app.player.pause();
            let _ = app.player.seek_secs(position);
        }
        A::GroupUnpause { position, at } if playing_page => {
            let _ = app.player.seek_secs(position);
            let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.0;
            let wait = nv::syncplay::start_delay(at, now, 0.0);
            let app2 = app.clone();
            glib::timeout_add_local_once(Duration::from_millis((wait * 1000.0) as u64), move || {
                let _ = app2.player.play();
            });
        }
        A::GroupStop if playing_page => {
            if let Some(v) = view {
                leave(app, &v);
            }
        }
        A::GroupPlay { item_id, playlist_item_id, position, .. } => {
            *app.group_item.borrow_mut() = playlist_item_id;
            fetch_and_play(item_id, position);
        }
        A::GroupJoined { name } => {
            app.toast(&format!("Watching together: {name}"));
            *app.group.borrow_mut() = Some(name);
        }
        A::GroupLeft => {
            if app.group.borrow_mut().take().is_some() {
                app.toast("Left the group");
            }
        }
        _ => {}
    }
}

fn on_playing(app: &Rc<App>, v: &Rc<PlayerView>) {
    v.spinner.set_spinning(false);
    let first = {
        let mut pb = v.pb.borrow_mut();
        match pb.as_mut() {
            Some(p) if !p.started => {
                p.started = true;
                true
            }
            _ => false,
        }
    };
    if first {
        // Neighbourhood Music listens on 3847: hand the speakers over to the video.
        if app.settings.borrow().pause_other_app {
            std::thread::spawn(|| {
                mde_media_core::control::pause_sibling(3847);
            });
        }
        report(app, v, ReportKind::Start, app.player.position_secs() as u64, false);
        // Select defaults now that streams exist.
        apply_default_tracks(app, v);
    }
}

fn apply_default_tracks(app: &Rc<App>, v: &Rc<PlayerView>) {
    if app.player.is_split() {
        return; // captions were set before preroll; there are no embedded tracks to pick
    }
    let st = app.settings.borrow().clone();
    let pb = v.pb.borrow();
    let Some(p) = pb.as_ref() else { return };
    if let Some(i) = subs::pick_audio(&p.plan.audio, &st.audio_lang, st.prefer_audio_description) {
        if let Some(pos) = p.plan.audio.iter().position(|t| t.index == i) {
            if (pos as i32) < app.player.n_audio() {
                app.player.select_audio(pos as i32);
            }
        }
    }
    let audio_lang = subs::pick_audio(&p.plan.audio, &st.audio_lang, false).and_then(|i| p.plan.audio.iter().find(|t| t.index == i)).and_then(|t| t.language.clone());
    match subs::pick_subtitle(&p.plan.subtitles, st.subtitle_mode, &st.subtitle_lang, audio_lang.as_deref()) {
        Some(i) => select_subtitle(app, &p.plan, Some(i)),
        None => app.player.select_text(None),
    }
}

/// Switch to a subtitle track by Jellyfin stream index (or off).
pub(super) fn select_subtitle(app: &Rc<App>, plan: &PlaybackPlan, idx: Option<i32>) {
    if app.player.is_split() {
        // YouTube captions are a separate source: swap it and preroll again from the same position.
        let url = idx.and_then(|i| plan.subtitles.iter().find(|s| s.index == i)).and_then(|s| s.external_url.clone());
        let pos = app.player.position_secs();
        if let Some(v) = app.player_view.borrow().clone() {
            if let Some(pb) = v.pb.borrow_mut().as_mut() {
                pb.start_secs = pos as u64;
                pb.prerolled = false;
            }
        }
        if let Err(e) = app.player.change_caption(url.as_deref()) {
            app.toast(&format!("Could not change the captions: {e}"));
        }
        return;
    }
    let Some(i) = idx else {
        app.player.select_text(None);
        return;
    };
    let Some(t) = plan.subtitles.iter().find(|s| s.index == i) else { return };
    // Embedded tracks come first in playbin's list, in container order; the sidecar comes last.
    let pos = if t.external_url.is_some() {
        app.player.n_text() - 1
    } else {
        plan.subtitles.iter().filter(|s| s.external_url.is_none()).position(|s| s.index == i).unwrap_or(0) as i32
    };
    if pos >= 0 && pos < app.player.n_text().max(1) {
        app.player.select_text(Some(pos));
    }
}

fn cycle_subtitles(app: &Rc<App>, v: &Rc<PlayerView>) {
    let pb = v.pb.borrow();
    let Some(p) = pb.as_ref() else { return };
    if p.plan.subtitles.is_empty() {
        app.toast("No subtitles for this video");
        return;
    }
    let n = app.player.n_text();
    let cur_idx = app.player.current_text_index();
    let next = if cur_idx.map(|c| c + 1).unwrap_or(0) < n { cur_idx.map(|c| c + 1).or(Some(0)) } else { None };
    match next {
        Some(i) => {
            app.player.select_text(Some(i));
            app.toast(&format!("Subtitles: track {}", i + 1));
        }
        None => {
            app.player.select_text(None);
            app.toast("Subtitles off");
        }
    }
}

fn build_tracks_menu(app: &Rc<App>, v: &Rc<PlayerView>, plan: &PlaybackPlan, audio_pick: Option<i32>, sub_pick: Option<i32>) {
    let pop = gtk::Popover::new();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
    col.set_margin_start(12);
    col.set_margin_end(12);
    col.set_margin_top(12);
    col.set_margin_bottom(12);
    col.set_width_request(260);

    col.append(&widgets::label("Audio", &["nv-title-2"]));
    let mut group: Option<gtk::CheckButton> = None;
    for (pos, t) in plan.audio.iter().enumerate() {
        let name = if t.title.is_empty() { t.language.clone().unwrap_or_else(|| format!("Track {}", pos + 1)) } else { t.title.clone() };
        let b = gtk::CheckButton::with_label(&name);
        b.set_group(group.as_ref());
        b.set_active(Some(t.index) == audio_pick);
        let a = app.clone();
        b.connect_toggled(move |c| {
            if c.is_active() {
                a.player.select_audio(pos as i32);
            }
        });
        group.get_or_insert_with(|| b.clone());
        col.append(&b);
    }
    if plan.audio.is_empty() {
        col.append(&widgets::label("Default", &["nv-dim"]));
    }

    col.append(&widgets::label("Subtitles", &["nv-title-2"]));
    let off = gtk::CheckButton::with_label("Off");
    off.set_active(sub_pick.is_none());
    let (a, plan2) = (app.clone(), plan.clone());
    off.connect_toggled(move |c| {
        if c.is_active() {
            select_subtitle(&a, &plan2, None);
        }
    });
    col.append(&off);
    for t in &plan.subtitles {
        let name = if t.title.is_empty() { t.language.clone().unwrap_or_else(|| "Subtitle".into()) } else { t.title.clone() };
        let b = gtk::CheckButton::with_label(&format!("{}{}", name, if t.forced { " (forced)" } else { "" }));
        b.set_group(Some(&off));
        b.set_active(Some(t.index) == sub_pick);
        let (a, plan2, idx) = (app.clone(), plan.clone(), t.index);
        b.connect_toggled(move |c| {
            if c.is_active() {
                select_subtitle(&a, &plan2, Some(idx));
            }
        });
        col.append(&b);
    }
    // Online subtitles through the server's own provider (only for the signed-in server's items).
    if let Some(item) = v.pb.borrow().as_ref().map(|p| p.item.clone()).filter(|i| reports_to_server(app, i) && !is_live(i)) {
        let find = gtk::Button::with_label("Search subtitles online…");
        find.add_css_class("flat");
        let (a, p2) = (app.clone(), pop.clone());
        find.connect_clicked(move |_| {
            p2.popdown();
            subtitle_search_dialog(&a, &item);
        });
        col.append(&find);
    }
    // YouTube videos can be saved as one MP4 (the same streams the player would pick).
    if let Some(item) = v.pb.borrow().as_ref().map(|p| p.item.clone()).filter(|i| i.backend_id == nv::youtube::BACKEND_ID && !i.live) {
        let dl = gtk::Button::with_label("Download this video");
        dl.add_css_class("flat");
        let (a, p2) = (app.clone(), pop.clone());
        dl.connect_clicked(move |b| {
            p2.popdown();
            b.set_sensitive(false);
            download_youtube(&a, &item);
        });
        col.append(&dl);
    }
    pop.set_child(Some(&col));
    v.tracks_btn.set_popover(Some(&pop));
}

/// Save a YouTube video into the downloads folder; progress as toasts, a notification at the end.
pub(super) fn download_youtube(app: &Rc<App>, item: &Item) {
    let Some(video_id) = nv::youtube::video_id(&item.id).map(str::to_string) else { return };
    let policy = nv::youtube::HwPolicy::from_caps(&app.caps, app.settings.borrow().youtube_cap);
    let (cache, title, dir) = (app.yt_cache.clone(), item.title.clone(), app.settings.borrow().download_path().join("YouTube"));
    app.toast(&format!("Downloading “{title}”…"));
    let (app2, title2) = (app.clone(), item.title.clone());
    let progress = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let p2 = progress.clone();
    // Report progress at most every 25 %, so toasts do not pile up.
    let (app3, last) = (app.clone(), Rc::new(Cell::new(0u32)));
    glib::timeout_add_local(Duration::from_secs(2), move || {
        let p = progress.load(std::sync::atomic::Ordering::Relaxed);
        if p >= 100 || last.get() >= 100 {
            return glib::ControlFlow::Break;
        }
        if p / 25 > last.get() / 25 {
            app3.toast(&format!("Download {p}%"));
            last.set(p);
        }
        glib::ControlFlow::Continue
    });
    bg(move || -> Result<std::path::PathBuf, String> {
        let r = nv::youtube::resolve(&cache, &video_id, &policy).map_err(|e| e.message())?;
        let path = nv::ytdownload::download(&video_id, &r.choice, &title, &dir, move |p| p2.store(p as u32, std::sync::atomic::Ordering::Relaxed), || false).map_err(|e| format!("{e:#}"))?;
        Ok(path)
    }, move |res| match res {
        Ok(path) => {
            app2.toast(&format!("Saved {}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
            nv::notify::send("Download finished", &title2);
        }
        Err(e) => app2.toast(&format!("Download failed: {e}")),
    });
}

/// List subtitles the server's provider offers, best first; choosing one has the server save it, then
/// playback restarts at the same position so the new track is available.
fn subtitle_search_dialog(app: &Rc<App>, item: &Item) {
    let Some(a) = app.backend() else { return };
    let lang = app.settings.borrow().subtitle_lang.clone();
    let d = adw::Dialog::new();
    d.set_title("Subtitles online");
    d.set_content_width(560);
    d.set_content_height(460);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.set_margin_start(12);
    list.set_margin_end(12);
    list.set_margin_bottom(12);
    let status = gtk::Label::new(Some("Searching…"));
    status.add_css_class("nv-dim");
    status.set_margin_top(12);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
    col.append(&status);
    col.append(&list);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&col));
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&scroller));
    d.set_child(Some(&tv));
    d.present(Some(&app.window));

    let (client, id) = (a.be.client().clone(), item.id.clone());
    let (app2, item2, d2, lang2) = (app.clone(), item.clone(), d.clone(), lang.clone());
    bg(move || client.get(&nv::subsearch::search_path(&id, &lang2)).map(|v| nv::subsearch::rank(nv::subsearch::parse_results(&v))).map_err(|e| format!("{e:#}")), move |res| match res {
        Err(e) => status.set_text(&format!("The server could not search: {e}")),
        Ok(results) if results.is_empty() => status.set_text("No subtitles found for this language. Set another under Settings → Subtitles"),
        Ok(results) => {
            status.set_text(&format!("{} found. The best match is first. Choosing one saves it on your server", results.len()));
            for r in results.into_iter().take(15) {
                let row = adw::ActionRow::new();
                row.set_title(&gtk::glib::markup_escape_text(&r.name));
                let mut tags = vec![format!("{} · ★ {:.1} · {} downloads", r.provider, r.rating, r.downloads)];
                if r.hash_match { tags.push("exact match".into()); }
                if r.hearing_impaired { tags.push("SDH".into()); }
                if r.machine_translated { tags.push("machine translated".into()); }
                if r.forced { tags.push("forced only".into()); }
                row.set_subtitle(&tags.join(" · "));
                row.set_activatable(true);
                let (a3, it3, d3, sid) = (app2.clone(), item2.clone(), d2.clone(), r.id.clone());
                row.connect_activated(move |_| {
                    d3.close();
                    let Some(b) = a3.backend() else { return };
                    let (client, path) = (b.be.client().clone(), nv::subsearch::download_path(&it3.id, &sid));
                    let pos = a3.player.position_secs() as u64;
                    a3.toast("Saving the subtitle on your server…");
                    let (a4, it4) = (a3.clone(), it3.clone());
                    bg(move || client.post_empty(&path).map_err(|e| format!("{e:#}")), move |res| match res {
                        Ok(()) => {
                            a4.toast("Subtitle added. Restarting at the same place");
                            finish_playback(&a4, true);
                            start_inner(&a4, &it4, pos, false);
                        }
                        Err(e) => a4.toast(&format!("The server could not save it: {e}")),
                    });
                });
                list.append(&row);
            }
        }
    });
}

// ------------------------------------------------------------- reporting ---

/// Debug builds only: `NV_DEV_NO_REPORT=1` keeps test runs from touching the server's watch state.
fn dev_no_report() -> bool {
    cfg!(debug_assertions) && std::env::var("NV_DEV_NO_REPORT").is_ok()
}

/// Only the signed-in server's own items are reported. Pluto channels and YouTube videos never are.
fn reports_to_server(app: &Rc<App>, item: &Item) -> bool {
    app.backend().map(|a| a.cand.id == item.backend_id).unwrap_or(false)
}

pub(super) fn is_live(item: &Item) -> bool {
    item.kind == ItemKind::Channel || item.live
}

fn report(app: &Rc<App>, v: &Rc<PlayerView>, kind: ReportKind, pos: u64, paused: bool) {
    if dev_no_report() {
        return;
    }
    if !v.pb.borrow().as_ref().map(|p| reports_to_server(app, &p.item) && !is_live(&p.item)).unwrap_or(false) {
        return;
    }
    let (be, sess, server) = {
        let mut pb = v.pb.borrow_mut();
        let Some(p) = pb.as_mut() else { return };
        p.last_report = Some(pos);
        (app.backend().map(|a| a.be), p.session.clone(), app.backend().map(|a| a.cand.id).unwrap_or_default())
    };
    let Some(be) = be else { return };
    let queue = app.queue.clone();
    std::thread::spawn(move || {
        // Replay anything that piled up while the server was unreachable, oldest first.
        let _ = queue.lock().replay(&server, |r| send_pending(&*be, r));
        let res = match kind {
            ReportKind::Start => be.report_start(&sess, pos),
            ReportKind::Progress => be.report_progress(&sess, pos, paused),
            ReportKind::Stop => be.report_stop(&sess, pos),
        };
        if res.is_err() {
            let _ = queue.lock().push(&PendingReport {
                id: 0, server, item_id: sess.item_id.clone(), media_source_id: sess.media_source_id.clone(),
                play_session_id: sess.play_session_id.clone(), method: sess.method, kind, position_secs: pos, paused,
                at: chrono::Utc::now().timestamp(),
            });
        }
    });
}

fn send_pending(be: &nv::backend::JellyfinVideo, r: &PendingReport) -> anyhow::Result<()> {
    let s = PlaySession { item_id: r.item_id.clone(), media_source_id: r.media_source_id.clone(), play_session_id: r.play_session_id.clone(), method: r.method };
    match r.kind {
        ReportKind::Start => be.report_start(&s, r.position_secs),
        ReportKind::Progress => be.report_progress(&s, r.position_secs, r.paused),
        ReportKind::Stop => be.report_stop(&s, r.position_secs),
    }
}

/// Report stop + watched state for the current playback and clear it. `halt` also stops the pipeline.
fn finish_playback(app: &Rc<App>, halt: bool) {
    app.set_idle_inhibit(false);
    let Some(v) = app.player_view.borrow().clone() else { return };
    // Never leave the TV playing after the user has left the player.
    if halt || v.cast.borrow().is_some() {
        stop_cast(app, &v, false);
    }
    let (pos, dur, started, item_id, credits) = {
        let pb = v.pb.borrow();
        let Some(p) = pb.as_ref() else { return };
        let pos = app.player.position_secs();
        let dur = app.player.duration_secs().or(p.plan.runtime_secs.map(|d| d as f64)).unwrap_or(0.0);
        (pos, dur, p.started, p.item.id.clone(), p.segments.iter().find(|s| s.kind == SegmentKind::Outro).map(|s| s.start_secs))
    };
    if started {
        report(app, &v, ReportKind::Stop, pos as u64, false);
        let serverish = v.pb.borrow().as_ref().map(|p| reports_to_server(app, &p.item) && !is_live(&p.item)).unwrap_or(false);
        if serverish && is_watched(pos, dur, credits) && !dev_no_report() {
            if let Some(a) = app.backend() {
                let be = a.be.clone();
                bg(move || be.set_watched(&item_id, true).is_ok(), |_| {});
            }
        }
    }
    // YouTube has no server to remember where we were: keep it locally.
    let yt = v.pb.borrow().as_ref().filter(|p| p.item.backend_id == nv::youtube::BACKEND_ID && !is_live(&p.item)).map(|p| p.item.id.clone());
    if let (Some(item_id), Some(vid)) = (yt.as_ref(), yt.as_deref().and_then(nv::youtube::video_id)) {
        let _ = item_id;
        if dur > 0.0 && pos > 0.0 {
            let mut store = nv::ytresume::Store::load(&nv::ytresume::path());
            store.record(vid, pos as u64, dur as u64, chrono::Utc::now().timestamp());
            let _ = store.save(&nv::ytresume::path());
        }
    }
    v.pb.borrow_mut().take();
    v.generation.set(v.generation.get() + 1);
    if halt {
        app.player.stop();
        app.now.lock().item_id.clear();
    }
}

pub(super) fn leave(app: &Rc<App>, v: &Rc<PlayerView>) {
    if v.pip.borrow().is_some() {
        // Keep playing in the PiP window while the user browses.
        if !super::LEAN.load(std::sync::atomic::Ordering::Relaxed) {
            app.window.set_fullscreened(false);
        }
        app.nav.pop();
        return;
    }
    // Drop the buffering cover and restore full volume before the page is popped: the frame tick
    // only updates fade_gain while this page is visible, so a mid-fade leave would stick quiet.
    clear_autonext(v);
    v.buf.model.borrow_mut().cancel();
    v.buf_waiting.set(false);
    v.keep_wait.set(false);
    app.player.set_fade_gain(1.0);
    finish_playback(app, true);
    {
        let mut l = app.live.borrow_mut();
        l.recorder = None;
        l.net.clear_target(); // no playback, no probing
    }
    // Lean Back stays fullscreen between videos; the desktop UI leaves it.
    if !super::LEAN.load(std::sync::atomic::Ordering::Relaxed) {
        app.window.set_fullscreened(false);
    }
    v.root.set_cursor_from_name(None);
    app.nav.pop();
}

fn on_error(app: &Rc<App>, v: &Rc<PlayerView>, err: &str) {
    tracing::warn!("playback error: {}", redact(err));
    // Pluto: a stale or rejected session is the usual cause. Re-boot once and retry.
    let pluto_item = v.pb.borrow().as_ref().filter(|p| p.item.backend_id == nv::pluto::BACKEND_ID).map(|p| p.item.clone());
    if let Some(item) = pluto_item {
        if reconnect_pluto(app, &item, "The stream failed") {
            return;
        }
    }
    let retry = {
        let pb = v.pb.borrow();
        pb.as_ref().filter(|p| p.plan.method == PlayMethod::DirectPlay && !p.retried_transcode && app.settings.borrow().mode != TranscodeMode::Direct).map(|p| (p.item.clone(), app.player.position_secs().max(p.start_secs as f64) as u64))
    };
    match retry {
        Some((item, pos)) => {
            // Direct play failed (unsupported codec/container): fall back to a server transcode, same position.
            app.toast("Direct play failed; switching to transcode");
            finish_playback(app, true);
            start_inner(app, &item, pos, true);
        }
        None => {
            // A lost connection is retried with backoff, at the same position, before giving up.
            let attempt = app.net_retries.get();
            let again = v.pb.borrow().as_ref().filter(|p| !is_live(&p.item) && session::is_network_error(err)).map(|p| (p.item.clone(), app.player.position_secs().max(p.start_secs as f64) as u64));
            if let (Some((item, pos)), true) = (again, attempt < session::MAX_NET_RETRIES) {
                let wait = session::retry_delay_secs(attempt);
                app.net_retries.set(attempt + 1);
                app.toast(&format!("Connection lost. Retrying in {wait} s ({}/{})", attempt + 1, session::MAX_NET_RETRIES));
                finish_playback(app, true);
                let app2 = app.clone();
                glib::timeout_add_seconds_local_once(wait as u32, move || start_inner(&app2, &item, pos, false));
                return;
            }
            app.net_retries.set(0);
            app.toast(&format!("Playback failed: {}", err.split(" (").next().unwrap_or(err)));
            leave(app, v);
        }
    }
}

/// Re-tune a Pluto channel after a failure: up to `MAX_RECONNECTS` times in a row with growing waits, the first
/// on the same session and later ones on a new session. Returns false when it gave up (the error is then shown).
fn reconnect_pluto(app: &Rc<App>, item: &Item, why: &str) -> bool {
    let Some(ch) = nv::pluto::channel_id(&item.id).and_then(|id| super::live::find(app, id)) else { return false };
    let (n, delay) = {
        let mut l = app.live.borrow_mut();
        let h = l.health.get_or_insert_with(|| nv::plutocache::Health::new(now_ms() as u64));
        if !h.can_reconnect() {
            drop(l);
            app.toast("Pluto TV keeps failing on this channel. Try another channel or check your connection.");
            return false;
        }
        let n = h.reconnects;
        h.note_reconnect(now_ms() as u64);
        (n, nv::plutocache::reconnect_delay_ms(n))
    };
    if let Some(v) = app.player_view.borrow().as_ref() {
        v.buf.reconnect.set(Some((n + 1, nv::plutocache::MAX_RECONNECTS)));
        v.keep_wait.set(true);
    }
    tracing::info!("{why}: reconnecting to {} (try {}/{})", ch.name, n + 1, nv::plutocache::MAX_RECONNECTS);
    let app2 = app.clone();
    // First retry reuses the session (a network blip); later ones boot a new one (a rejected session).
    let new_session = n >= 1;
    let item_id = item.id.clone();
    glib::timeout_add_local_once(Duration::from_millis(delay), move || {
        // The viewer may have left the player or changed channel during the wait: then there is nothing to reconnect.
        let still_here = app2.player_view.borrow().as_ref().is_some_and(|v| {
            app2.nav.visible_page().as_ref() == Some(&v.page) && v.pb.borrow().as_ref().is_some_and(|p| p.item.id == item_id)
        });
        if still_here {
            start_live_inner(&app2, &ch, new_session);
        }
    });
    true
}

fn clear_autonext(v: &PlayerView) {
    v.autonext_deadline_ms.set(None);
    v.autonext_item.borrow_mut().take();
    v.autonext.set_visible(false);
    v.autonext.set_text("");
}

/// Drive the buffering cover on the frame clock only while it needs frames. Leaving this running
/// after Back (player page hidden) burned ~40 % CPU on the set-top with nothing playing.
fn arm_buf_tick(app: &Rc<App>, v: &Rc<PlayerView>) {
    if v.buf_tick.replace(true) {
        return;
    }
    let (a, vv) = (app.clone(), v.clone());
    let root = vv.root.clone();
    root.add_tick_callback(move |_, clock| {
        if a.nav.visible_page().as_ref() != Some(&vv.page) {
            a.player.set_fade_gain(1.0);
            vv.buf_tick.set(false);
            return glib::ControlFlow::Break;
        }
        let waiting = vv.buf_waiting.get();
        if !waiting && !vv.buf.is_active() {
            a.player.set_fade_gain(1.0);
            vv.buf_tick.set(false);
            return glib::ControlFlow::Break;
        }
        let _ = clock;
        let (_, give_up) = vv.buf.frame(vv.buf.model_now(), waiting);
        a.player.set_fade_gain(vv.buf.gain());
        if give_up {
            buf_give_up(&a, &vv, "could not be reached");
        }
        glib::ControlFlow::Continue
    });
}

fn arm_autonext(v: &Rc<PlayerView>, next: Item) {
    let now = now_ms() as u64;
    let deadline = now + nv::yt_autonext::COUNTDOWN_SECS * 1000;
    v.autonext.set_text(&nv::yt_autonext::prompt_text(&next.display_title(), nv::yt_autonext::COUNTDOWN_SECS));
    v.autonext.set_visible(true);
    *v.autonext_item.borrow_mut() = Some(next);
    v.autonext_deadline_ms.set(Some(deadline));
}

fn take_autonext(v: &Rc<PlayerView>) -> Option<Item> {
    let item = v.autonext_item.borrow_mut().take();
    clear_autonext(v);
    item
}

fn tick_autonext(app: &Rc<App>, v: &Rc<PlayerView>) -> bool {
    let Some(deadline) = v.autonext_deadline_ms.get() else { return false };
    let now = now_ms() as u64;
    if let Some(it) = v.autonext_item.borrow().as_ref() {
        let left = nv::yt_autonext::secs_left(now, deadline).max(1);
        let text = nv::yt_autonext::prompt_text(&it.display_title(), if nv::yt_autonext::due(now, deadline) { 0 } else { left });
        if v.autonext.text() != text {
            v.autonext.set_text(&text);
        }
    }
    if nv::yt_autonext::due(now, deadline) {
        if let Some(it) = take_autonext(v) {
            start_youtube(app, &it);
        }
    }
    true
}

fn on_eos(app: &Rc<App>, v: &Rc<PlayerView>) {
    // A live stream should never end: treat it as a hiccup and reconnect.
    let live_item = v.pb.borrow().as_ref().filter(|p| is_live(&p.item) && p.item.backend_id == nv::pluto::BACKEND_ID).map(|p| p.item.clone());
    if let Some(item) = live_item {
        if reconnect_pluto(app, &item, "The stream ended") {
            return;
        }
    }
    // A YouTube video ends: offer the channel's next unwatched video with a short countdown, else leave.
    let yt = v.pb.borrow().as_ref().filter(|p| p.item.kind == ItemKind::YouTube).map(|p| p.item.clone());
    if let Some(cur) = yt {
        if let Some(vid) = nv::youtube::video_id(&cur.id).map(str::to_string) {
            let mut acct = nv::ytaccount::load(&nv::ytaccount::path());
            if acct.set_watched(&vid, true) {
                let _ = nv::ytaccount::save(&nv::ytaccount::path(), &acct);
            }
            let entries = nv::ytfeed::load_cache(&nv::ytfeed::cache_path()).map(|c| c.entries).unwrap_or_default();
            let watched: std::collections::HashSet<String> = acct.watched.iter().cloned().collect();
            if let Some(next) = nv::ytfeed::next_on_channel(&entries, &watched, &vid) {
                if let Some(it) = nv::ytfeed::to_items(std::slice::from_ref(next), &watched).into_iter().next() {
                    // Stop the ended stream so the countdown is silent; keep the player page up.
                    finish_playback(app, true);
                    arm_autonext(v, it);
                    // Keep a heartbeat alive so the countdown can fire (begin would start a new one).
                    let gen = v.generation.get().wrapping_add(1);
                    v.generation.set(gen);
                    let (app2, view2) = (app.clone(), v.clone());
                    glib::timeout_add_local(Duration::from_millis(250), move || {
                        if view2.generation.get() != gen {
                            return glib::ControlFlow::Break;
                        }
                        let _ = tick_autonext(&app2, &view2);
                        glib::ControlFlow::Continue
                    });
                    return;
                }
            }
        }
        leave(app, v);
        return;
    }
    let (item, next_ok) = {
        let pb = v.pb.borrow();
        let Some(p) = pb.as_ref() else { return };
        (p.item.clone(), p.item.kind == ItemKind::Episode && app.settings.borrow().autoplay_next)
    };
    if next_ok {
        play_adjacent_from(app, &item, 1, true);
    } else {
        leave(app, v);
    }
}

pub(super) fn play_adjacent(app: &Rc<App>, delta: i32) {
    if let Some(item) = app.player_view.borrow().as_ref().and_then(|v| v.pb.borrow().as_ref().map(|p| p.item.clone())) {
        if item.backend_id == nv::pluto::BACKEND_ID {
            if let Some(ch) = nv::pluto::channel_id(&item.id).and_then(|id| super::live::adjacent(app, id, delta)) {
                start_live(app, &ch);
            }
            return;
        }
    }
    let item = app.player_view.borrow().as_ref().and_then(|v| v.pb.borrow().as_ref().map(|p| p.item.clone()));
    if let Some(it) = item {
        play_adjacent_from(app, &it, delta, false);
    }
}

fn play_adjacent_from(app: &Rc<App>, it: &Item, delta: i32, leave_if_none: bool) {
    let (Some(a), Some(series)) = (app.backend(), it.series_id.clone()) else {
        if leave_if_none {
            if let Some(v) = app.player_view.borrow().clone() { leave(app, &v) }
        }
        return;
    };
    let (be, cur, app2) = (a.be.clone(), it.id.clone(), app.clone());
    bg(move || {
        let eps = be.episodes(&series, None).unwrap_or_default();
        let i = eps.iter().position(|e| e.id == cur)?;
        eps.get((i as i32 + delta) as usize).cloned()
    }, move |next| match next {
        Some(n) => start(&app2, &n, 0),
        None => {
            if leave_if_none {
                if let Some(v) = app2.player_view.borrow().clone() { leave(&app2, &v) }
            } else {
                app2.toast(if delta > 0 { "That was the last episode" } else { "This is the first episode" });
            }
        }
    });
}

pub fn handle_command(app: &Rc<App>, c: Command) {
    if super::lb::mpris_command(app, &c) {
        return;
    }
    match c {
        Command::Next => play_adjacent(app, 1),
        Command::Previous => play_adjacent(app, -1),
        Command::Raise => app.window.present(),
        Command::Quit => app.window.close(),
        Command::Stop => {
            if let Some(v) = app.player_view.borrow().clone() {
                leave(app, &v);
            }
        }
        Command::SeekTo(secs) => {
            if let Err(e) = app.player.seek_secs(secs as f64) {
                tracing::warn!("seek to {secs}s failed: {e}");
            }
        }
    }
}

// ------------------------------------------------------------------ cast ---

/// Fill the popover: discover TVs (Chromecast over mDNS, resolved right now), or offer to stop.
fn fill_cast_popover(app: &Rc<App>, v: &Rc<PlayerView>, pop: &gtk::Popover) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
    col.set_margin_start(12);
    col.set_margin_end(12);
    col.set_margin_top(12);
    col.set_margin_bottom(12);
    col.set_width_request(260);
    col.append(&widgets::label("Cast to", &["nv-title-2"]));
    if let Some(name) = v.cast.borrow().as_ref().map(|c| c.ctl.name().to_string()) {
        col.append(&widgets::label(&format!("Casting to {name}"), &["nv-dim"]));
        let stop = gtk::Button::with_label("Stop casting");
        let (a, vv, p) = (app.clone(), v.clone(), pop.clone());
        stop.connect_clicked(move |_| {
            p.popdown();
            stop_cast(&a, &vv, true);
        });
        col.append(&stop);
        pop.set_child(Some(&col));
        return;
    }
    col.append(&widgets::spinner_page("Looking for devices…"));
    pop.set_child(Some(&col));
    let (app, v, pop) = (app.clone(), v.clone(), pop.clone());
    let client = app.backend().map(|a| a.be.client().clone());
    let my_device = nv::auth::client_info().device_id;
    // Both lookups run together: Chromecasts over mDNS (addresses resolved now), Jellyfin clients from the server.
    bg(move || {
        let tvs = mde_media_core::cast::mdns::chromecasts(Duration::from_secs(3));
        let aps = mde_media_core::cast::mdns::airplay(Duration::from_secs(2));
        let jf = client.map(|c| nv::sessions::list(&c, &my_device).unwrap_or_default()).unwrap_or_default();
        (tvs, aps, jf)
    }, move |(tvs, aps, jf)| {
        let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
        col.set_margin_start(12);
        col.set_margin_end(12);
        col.set_margin_top(12);
        col.set_margin_bottom(12);
        col.set_width_request(280);
        col.append(&widgets::label("Cast to", &["nv-title-2"]));
        if !jf.is_empty() {
            col.append(&widgets::label("Jellyfin devices  ·  play straight from your server", &["nv-dim"]));
        }
        for r in jf {
            let b = gtk::Button::with_label(&r.label());
            b.add_css_class("flat");
            let (a, vv, p) = (app.clone(), v.clone(), pop.clone());
            b.connect_clicked(move |_| {
                p.popdown();
                start_jellyfin_cast(&a, &vv, r.clone());
            });
            col.append(&b);
        }
        if !tvs.is_empty() {
            col.append(&widgets::label("TVs (Chromecast)", &["nv-dim"]));
        }
        for dev in &tvs {
            let b = gtk::Button::with_label(&dev.name);
            b.add_css_class("flat");
            let (a, vv, p, dev) = (app.clone(), v.clone(), pop.clone(), dev.clone());
            b.connect_clicked(move |_| {
                p.popdown();
                start_cast(&a, &vv, dev.clone());
            });
            col.append(&b);
        }
        if !aps.is_empty() {
            col.append(&widgets::label("AirPlay (legacy, older receivers only)", &["nv-dim"]));
        }
        for dev in &aps {
            let b = gtk::Button::with_label(&dev.name);
            b.add_css_class("flat");
            let (a, vv, p, dev) = (app.clone(), v.clone(), pop.clone(), dev.clone());
            b.connect_clicked(move |_| {
                p.popdown();
                start_airplay(&a, &vv, dev.clone());
            });
            col.append(&b);
        }
        if col.observe_children().n_items() <= 1 {
            col.append(&widgets::label("No devices found. Is the TV on, or the Jellyfin app open?", &["nv-dim"]));
        }
        pop.set_child(Some(&col));
    });
}

/// Hand the video to a legacy AirPlay receiver: it fetches the stream straight from the server.
fn start_airplay(app: &Rc<App>, v: &Rc<PlayerView>, dev: mde_media_core::cast::mdns::Found) {
    let (item, pos) = match v.pb.borrow().as_ref() {
        Some(p) => (p.item.clone(), app.player.position_secs()),
        None => return,
    };
    if is_live(&item) || item.backend_id == nv::youtube::BACKEND_ID {
        app.toast("AirPlay can cast videos from your Jellyfin server only");
        return;
    }
    let Some(a) = app.backend() else { return };
    let (be, id, max_bitrate, base) = (a.be.clone(), item.id.clone(), app.settings.borrow().max_bitrate(), a.cand.base_url.clone());
    app.toast(&format!("Casting to {} (AirPlay)…", dev.name));
    let (app2, v2) = (app.clone(), v.clone());
    bg(move || -> Result<Box<dyn nv::castctl::CastControl>, String> {
        let plan = be.playback_info(&id, &nv::profile::chromecast_profile(max_bitrate), &PlayOpts::default()).map_err(|e| format!("{e:#}"))?;
        if !nv::castctl::is_direct(&plan.url, &base) {
            return Err("refusing to cast: the stream is not served by your Jellyfin server".to_string());
        }
        let ctl = nv::airplay::AirPlayCtl::start(&dev.name, &dev.addr.to_string(), dev.port, &plan.url, pos, plan.runtime_secs.map(|r| r as f64)).map_err(|e| format!("{e:#}"))?;
        Ok(Box::new(ctl))
    }, move |res| match res {
        Ok(ctl) => {
            let _ = app2.player.pause();
            *v2.cast.borrow_mut() = Some(CastLink { ctl });
            app2.toast("Casting. Local playback is paused");
        }
        Err(e) => app2.toast(&format!("Could not cast: {e}")),
    });
}

/// Hand the current video to a TV at the current position.
fn start_cast(app: &Rc<App>, v: &Rc<PlayerView>, dev: mde_media_core::cast::mdns::Found) {
    let (item, pos) = match v.pb.borrow().as_ref() {
        Some(p) => (p.item.clone(), app.player.position_secs()),
        None => return,
    };
    // YouTube plays on the TV's OWN YouTube app: the TV pulls the video from YouTube, nothing passes through here.
    if item.backend_id == nv::youtube::BACKEND_ID {
        let Some(video_id) = nv::youtube::video_id(&item.id).map(str::to_string) else { return };
        app.toast(&format!("Opening YouTube on {}…", dev.name));
        let (app2, v2, host, name) = (app.clone(), v.clone(), dev.addr.to_string(), dev.name.clone());
        bg(move || -> Result<Box<dyn nv::castctl::CastControl>, String> {
            // The address came from mDNS just now. Launch the TV's YouTube app, pair with it, play the video.
            let screen = mde_media_core::cast::youtube::launch_and_get_screen_id(&host).map_err(|e| format!("{e:#}"))?;
            let lounge = nv::ytlounge::Lounge::connect(&name, &host, &screen).map_err(|e| format!("{e:#}"))?;
            lounge.play_video(&video_id, pos).map_err(|e| format!("{e:#}"))?;
            Ok(Box::new(lounge))
        }, move |res| match res {
            Ok(ctl) => {
                let _ = app2.player.pause();
                *v2.cast.borrow_mut() = Some(CastLink { ctl });
                app2.toast("Playing on the TV's YouTube app. Local playback is paused");
            }
            Err(e) => app2.toast(&format!("Could not cast to the TV: {e}")),
        });
        return;
    }
    if is_live(&item) {
        // A Pluto channel's stream is tied to this session and its ads.
        app.toast("Live channels can't be cast yet");
        return;
    }
    let Some(a) = app.backend() else { return };
    let (be, id, max_bitrate, base) = (a.be.clone(), item.id.clone(), app.settings.borrow().max_bitrate(), a.cand.base_url.clone());
    app.toast(&format!("Casting to {}…", dev.name));
    let (app2, v2, name) = (app.clone(), v.clone(), dev.name.clone());
    bg(move || -> Result<_, String> {
        // The TV can't decode what this machine can: ask the server for a Chromecast-safe stream.
        let plan = be.playback_info(&id, &nv::profile::chromecast_profile(max_bitrate), &PlayOpts::default()).map_err(|e| format!("{e:#}"))?;
        // This app is a remote, never a relay: the TV must fetch straight from the Jellyfin server.
        if !nv::castctl::is_direct(&plan.url, &base) {
            return Err("refusing to cast: the stream is not served by your Jellyfin server".to_string());
        }
        let ct = mde_media_core::cast::chromecast::content_type_for(&plan.url);
        let title = item.display_title();
        // Resolve nothing from cache: the device address came from mDNS just now.
        let session = mde_media_core::cast::chromecast::Session::start(&dev.addr.to_string(), &plan.url, ct, &title, pos).map_err(|e| format!("{e:#}"))?;
        Ok(nv::castctl::ChromecastCtl { name: dev.name.clone(), session })
    }, move |res| match res {
        Ok(ctl) => {
            let _ = app2.player.pause();
            let _ = &name;
            *v2.cast.borrow_mut() = Some(CastLink { ctl: Box::new(ctl) });
            app2.toast("Casting. Local playback is paused");
        }
        Err(e) => app2.toast(&format!("Could not cast: {e}")),
    });
}

/// Hand the video to another Jellyfin client (a TV app, a phone). The server tells it to play the
/// item itself, so the media never passes through this machine.
fn start_jellyfin_cast(app: &Rc<App>, v: &Rc<PlayerView>, remote: nv::sessions::Remote) {
    let (item, pos) = match v.pb.borrow().as_ref() {
        Some(p) => (p.item.clone(), app.player.position_secs()),
        None => return,
    };
    let Some(a) = app.backend() else { return };
    if item.backend_id != a.cand.id || is_live(&item) {
        app.toast("Only videos from your Jellyfin server can be sent to a Jellyfin device");
        return;
    }
    let client = a.be.client().clone();
    app.toast(&format!("Sending to {}…", remote.label()));
    let (app2, v2) = (app.clone(), v.clone());
    bg(move || nv::sessions::JfCast::start(&client, &remote, &item.id, pos).map_err(|e| format!("{e:#}")), move |res| match res {
        Ok(ctl) => {
            let _ = app2.player.pause();
            *v2.cast.borrow_mut() = Some(CastLink { ctl: Box::new(ctl) });
            app2.toast("Playing on the other device. Local playback is paused");
        }
        Err(e) => app2.toast(&format!("Could not send it: {e}")),
    });
}

/// End the cast (the TV returns to its home screen). `resume_local` continues here from where the TV was.
fn stop_cast(app: &Rc<App>, v: &Rc<PlayerView>, resume_local: bool) {
    let Some(c) = v.cast.borrow_mut().take() else { return };
    let at = c.ctl.state().current_time;
    v.cast_banner.set_visible(false);
    c.ctl.stop();
    if resume_local {
        let _ = app.player.seek_secs(at);
        let _ = app.player.pause();
        app.toast("Casting stopped. Press play to continue here");
    }
}

// --------------------------------------------------------------- youtube ---

/// Play a YouTube video: resolve streams under this machine's decoder policy, then the shared player.
pub fn start_youtube(app: &Rc<App>, item: &Item) {
    let policy = nv::youtube::HwPolicy::from_caps(&app.caps, app.settings.borrow().youtube_cap);
    let (cache, it) = (app.yt_cache.clone(), item.clone());
    let sponsorblock = app.settings.borrow().sponsorblock;
    // W1225: count the play (local only) so the favourite channels can be worked out.
    if let Some(id) = nv::youtube::video_id(&item.id) {
        let p = nv::ytwatchcount::path();
        let mut plays = nv::ytwatchcount::Store::load(&p);
        plays.record(id);
        let _ = plays.save(&p);
    }
    // Local resume: pick up where this video was left.
    let resume = nv::youtube::video_id(&item.id).and_then(|id| nv::ytresume::Store::load(&nv::ytresume::path()).resume_at(id)).unwrap_or(0);
    let gen = {
        let g = app.yt_play_gen.get().wrapping_add(1);
        app.yt_play_gen.set(g);
        g
    };
    let (app2, item2) = (app.clone(), item.clone());
    bg(move || {
        let plan = nv::youtube::plan(&cache, &it, &PlayOpts::default(), &policy).map_err(|e| format!("{e:#}"))?;
        // SponsorBlock is best-effort: a failure just means no skips.
        let segs = if sponsorblock && !plan.container.as_deref().is_some_and(|c| c == "hls") {
            nv::youtube::video_id(&it.id).and_then(|id| nv::sponsorblock::fetch(id).ok()).map(|s| nv::sponsorblock::to_segments(&s)).unwrap_or_default()
        } else {
            vec![]
        };
        Ok::<_, String>((plan, segs))
    }, move |res| {
        if app2.yt_play_gen.get() != gen {
            tracing::info!("dropping a stale YouTube resolve (a newer video was chosen)");
            return;
        }
        match res {
            Ok((plan, segs)) => begin(&app2, item2, plan, segs, resume, false),
            Err(e) if e.contains("yt-dlp needs updating") => {
                // YouTube changed: offer the fix right where it is needed.
                let a3 = app2.clone();
                app2.toast_action("YouTube changed and yt-dlp needs updating.", "Update now", move || update_ytdlp(&a3));
            }
            Err(e) => app2.toast(&e),
        }
    });
}

/// One-click, user-level, checksum-verified yt-dlp update.
pub fn update_ytdlp(app: &Rc<App>) {
    app.toast("Updating yt-dlp…");
    let app2 = app.clone();
    bg(move || {
        let rel = nv::ytupkeep::latest().map_err(|e| format!("{e:#}"))?;
        let bin = nv::ytupkeep::install(&rel, &nv::ytupkeep::local_dir()).map_err(|e| format!("{e:#}"))?;
        Ok::<_, String>((rel.tag, nv::ytupkeep::version_of(&bin)))
    }, move |res| match res {
        Ok((tag, v)) => {
            app2.yt_cache.forget_all();
            app2.toast(&format!("yt-dlp updated to {}. Try the video again.", v.unwrap_or(tag)));
        }
        Err(e) => app2.toast(&format!("Could not update yt-dlp: {e}")),
    });
}

// ------------------------------------------------------------------ live ---

/// Strip anything that looks like a credential before an error reaches a log.
fn redact(s: &str) -> String {
    let mut out = String::new();
    for part in s.split_inclusive(['&', '?', ' ']) {
        let lower = part.to_ascii_lowercase();
        if lower.starts_with("jwt=") || lower.starts_with("api_key=") || lower.starts_with("token=") || lower.contains("bearer") {
            out.push_str("<redacted>");
            if part.ends_with(['&', ' ']) {
                out.push(part.chars().last().unwrap());
            }
        } else {
            out.push_str(part);
        }
    }
    out
}

fn refresh_live_title(app: &Rc<App>, v: &Rc<PlayerView>) {
    let id = v.pb.borrow().as_ref().and_then(|p| nv::pluto::channel_id(&p.item.id).map(str::to_string));
    if let Some(ch) = id.and_then(|id| super::live::find(app, &id)) {
        let t = super::live::title_for(app, &ch);
        if v.title.text() != t {
            v.title.set_text(&t);
            app.now.lock().title = t;
        }
    }
}

/// Play a Pluto TV channel.
pub fn start_live(app: &Rc<App>, ch: &nv::pluto::Channel) {
    {
        // A tune by the user starts a clean health record; the buffer goal learned from stalls carries over.
        let mut l = app.live.borrow_mut();
        if l.cur_channel.as_deref() != Some(ch.id.as_str()) {
            l.prev_channel = l.cur_channel.replace(ch.id.clone());
        }
        let next = l.health.as_ref().map(|h| h.next_channel(now_ms() as u64)).unwrap_or_else(|| nv::plutocache::Health::new(now_ms() as u64));
        app.player.set_live_target_secs(next.target_secs);
        l.health = Some(next);
    }
    start_live_inner(app, ch, false);
}

fn start_live_inner(app: &Rc<App>, ch: &nv::pluto::Channel, force_new_session: bool) {
    let item = Item {
        id: nv::pluto::item_id(&ch.id),
        backend_id: nv::pluto::BACKEND_ID.into(),
        kind: ItemKind::Channel,
        title: super::live::title_for(app, ch),
        overview: ch.summary.clone(),
        ..Default::default()
    };
    app.toast(&format!("Tuning to {}…", ch.name));
    let app2 = app.clone();
    let tune_gen = {
        let mut l = app.live.borrow_mut();
        l.tune_gen += 1;
        l.tune_gen
    };
    super::live::stream_url(app, &ch.id, force_new_session, move |res| match res {
        // A newer tune started while this one was still waiting: this answer is out of date.
        _ if app2.live.borrow().tune_gen != tune_gen => {}
        Ok(url) => {
            // A hand-edited settings file must not ask for more than Pluto keeps (about 25 s).
            let secs = app2.settings.borrow().pluto_buffer_secs.min(25);
            let finish = move |app2: Rc<App>, item: Item, url: String| {
                let plan = PlaybackPlan {
                    item_id: item.id.clone(), media_source_id: String::new(), method: PlayMethod::DirectPlay, url, audio_url: None,
                    container: Some("hls".into()), play_session_id: String::new(), audio: vec![], subtitles: vec![], runtime_secs: None, transcode_reasons: vec![],
                };
                // `retried` is set after a forced re-boot so a second failure is reported, not looped.
                begin(&app2, item, plan, vec![], 0, force_new_session);
            };
            if secs == 0 {
                app2.live.borrow_mut().recorder = None;
                finish(app2, item, url);
                return;
            }
            // Start the recording buffer (a few seconds of network work), then play from it. Anything it cannot
            // record (or a failure) falls back to the channel itself.
            let direct = url.clone();
            bg(move || nv::timeshift::Recorder::start(&url, nv::timeshift::Config { delay_secs: secs, ..Default::default() }).map_err(|e| format!("{e:#}")), move |res| match res {
                // Overtaken by a newer tune while the recorder was starting: drop it (its threads stop).
                _ if app2.live.borrow().tune_gen != tune_gen => {}
                Ok(rec) => {
                    let local = rec.url().to_string();
                    app2.live.borrow_mut().recorder = Some(rec);
                    finish(app2, item, local);
                }
                Err(e) => {
                    tracing::warn!("recording buffer unavailable, playing directly: {e}");
                    app2.live.borrow_mut().recorder = None;
                    finish(app2, item, direct);
                }
            });
        }
        Err(e) => app2.toast(&format!("Can't reach Pluto TV: {e}")),
    });
}

// ------------------------------------------------------------------- PiP ---

fn open_pip(app: &Rc<App>) {
    let Some(v) = app.player_view.borrow().clone() else { return };
    if let Some(w) = v.pip.borrow().as_ref() {
        w.present();
        return;
    }
    let pic = gtk::Picture::new();
    pic.set_paintable(Some(&current_paintable(app)));
    pic.set_content_fit(gtk::ContentFit::Contain);
    let ov = gtk::Overlay::new();
    ov.set_child(Some(&pic));
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    bar.set_halign(gtk::Align::End);
    bar.set_valign(gtk::Align::Start);
    bar.set_margin_top(6);
    bar.set_margin_end(6);
    let play = icon_btn("media-playback-start-symbolic", "Play / pause");
    let full = icon_btn("view-fullscreen-symbolic", "Back to full view");
    let close = icon_btn("window-close-symbolic", "Close");
    for b in [&play, &full, &close] {
        bar.append(b);
    }
    ov.add_overlay(&bar);
    let win = gtk::Window::builder().title("Neighbourhood Video — PiP").default_width(420).default_height(236).decorated(false).child(&ov).build();
    win.add_css_class("nv-window");
    *v.pip.borrow_mut() = Some(win.clone());

    let a = app.clone();
    play.connect_clicked(move |_| toggle_play(&a));
    let (a, vv, w2) = (app.clone(), v.clone(), win.clone());
    full.connect_clicked(move |_| {
        *vv.pip.borrow_mut() = None;
        w2.close();
        if a.nav.visible_page().as_ref() != Some(&vv.page) {
            a.nav.push(&vv.page);
        }
    });
    let (a, vv, w2) = (app.clone(), v.clone(), win.clone());
    close.connect_clicked(move |_| {
        *vv.pip.borrow_mut() = None;
        w2.close();
        finish_playback(&a, true);
    });
    win.present();
    // The main window goes back to browsing while the PiP keeps playing.
    app.nav.pop();
}

// -------------------------------------------------------------- settings ---

pub fn settings_dialog(app: &Rc<App>) {
    // A restricted profile with an app PIN must enter it to change settings.
    if let Some(a) = app.backend() {
        let has_pin = nv::profiles::PinStore::load(&nv::profiles::pin_path()).has_pin(&a.cand.base_url, &a.cand.username);
        if a.restrictions.is_restricted() && has_pin && !app.settings_unlocked.get() {
            let (app2, user) = (app.clone(), a.cand.username.clone());
            super::profile_ui::ask_pin_then(app, "Settings are locked", &user, Box::new(move || {
                app2.settings_unlocked.set(true);
                settings_dialog(&app2);
            }));
            return;
        }
    }
    let allow_external = app.external_sources_allowed();
    let allow_tuning = app.backend().map(|a| a.restrictions.allows_server_tuning()).unwrap_or(true);
    let d = adw::PreferencesDialog::new();
    d.set_title("Settings");
    let page = adw::PreferencesPage::new();

    let play = adw::PreferencesGroup::new();
    play.set_title("Playback");
    let mode = adw::ComboRow::new();
    mode.set_title("Play method");
    mode.set_subtitle("Auto direct-plays when this machine can decode it");
    mode.set_model(Some(&gtk::StringList::new(&["Direct", "Auto", "Transcode"])));
    mode.set_selected(match app.settings.borrow().mode { TranscodeMode::Direct => 0, TranscodeMode::Auto => 1, TranscodeMode::Transcode => 2 });
    let a = app.clone();
    mode.connect_selected_notify(move |r| {
        a.settings.borrow_mut().mode = match r.selected() { 0 => TranscodeMode::Direct, 2 => TranscodeMode::Transcode, _ => TranscodeMode::Auto };
        a.save_settings();
    });
    play.add(&mode);
    let q = adw::ComboRow::new();
    q.set_title("Maximum quality");
    let names: Vec<&str> = QUALITY_PRESETS.iter().map(|p| p.0).collect();
    q.set_model(Some(&gtk::StringList::new(&names)));
    q.set_selected(app.settings.borrow().quality as u32);
    let a = app.clone();
    q.connect_selected_notify(move |r| {
        a.settings.borrow_mut().quality = r.selected() as usize;
        a.save_settings();
        a.toast("Quality applies to the next video you start");
    });
    play.add(&q);
    let sw = |title: &str, sub: &str, on: bool, f: Box<dyn Fn(&Rc<App>, bool)>| {
        let r = adw::SwitchRow::new();
        r.set_title(title);
        r.set_subtitle(sub);
        r.set_active(on);
        let a = app.clone();
        r.connect_active_notify(move |r| {
            f(&a, r.is_active());
            a.save_settings();
        });
        r
    };
    play.add(&sw("Autoplay next episode", "Continue with the next episode when one ends", app.settings.borrow().autoplay_next, Box::new(|a, v| a.settings.borrow_mut().autoplay_next = v)));
    play.add(&sw("Skip intros automatically", "Uses the server's detected intro markers", app.settings.borrow().auto_skip_intro, Box::new(|a, v| a.settings.borrow_mut().auto_skip_intro = v)));
    page.add(&play);

    let subs_g = adw::PreferencesGroup::new();
    subs_g.set_title("Subtitles and audio");
    let sm = adw::ComboRow::new();
    sm.set_title("Subtitles");
    sm.set_model(Some(&gtk::StringList::new(&["Off", "Only forced", "Always"])));
    sm.set_selected(match app.settings.borrow().subtitle_mode { SubtitleMode::Off => 0, SubtitleMode::Forced => 1, SubtitleMode::Always => 2 });
    let a = app.clone();
    sm.connect_selected_notify(move |r| {
        a.settings.borrow_mut().subtitle_mode = match r.selected() { 0 => SubtitleMode::Off, 2 => SubtitleMode::Always, _ => SubtitleMode::Forced };
        a.save_settings();
    });
    subs_g.add(&sm);
    let lang = adw::EntryRow::new();
    lang.set_title("Preferred language (e.g. eng, fra)");
    lang.set_text(&app.settings.borrow().subtitle_lang);
    let a = app.clone();
    lang.connect_changed(move |e| {
        let t = e.text().to_string();
        let mut s = a.settings.borrow_mut();
        s.subtitle_lang = t.clone();
        s.audio_lang = t;
        drop(s);
        a.save_settings();
    });
    subs_g.add(&lang);
    let dm = adw::ComboRow::new();
    dm.set_title("Surround to stereo");
    dm.set_subtitle("Fold 5.1 / 7.1 down for headphones or stereo speakers. Applies from the next video");
    dm.set_model(Some(&gtk::StringList::new(&nv::settings::Downmix::ALL.iter().map(|d| d.1).collect::<Vec<_>>())));
    let cur = app.settings.borrow().downmix;
    dm.set_selected(nv::settings::Downmix::ALL.iter().position(|d| d.0 == cur).unwrap_or(0) as u32);
    let a = app.clone();
    dm.connect_selected_notify(move |r| {
        if let Some(d) = nv::settings::Downmix::ALL.get(r.selected() as usize) {
            a.settings.borrow_mut().downmix = d.0;
            a.player.set_downmix(d.0);
            a.save_settings();
        }
    });
    subs_g.add(&dm);
    play.add(&sw("Pause Music when a video starts", "Neighbourhood Music is paused if it is playing", app.settings.borrow().pause_other_app, Box::new(|a, v| a.settings.borrow_mut().pause_other_app = v)));
    // Style: font, size preset, delay. Applies live to the running video.
    let font = adw::EntryRow::new();
    font.set_title("Subtitle font (e.g. Sans Bold)");
    font.set_text(&app.settings.borrow().subtitle_style.font);
    let a = app.clone();
    font.connect_changed(move |e| {
        a.settings.borrow_mut().subtitle_style.font = e.text().to_string();
        let st = a.settings.borrow().subtitle_style.clone();
        a.player.apply_subtitle_style(&st);
        a.save_settings();
    });
    subs_g.add(&font);
    let size = adw::ComboRow::new();
    size.set_title("Subtitle size");
    size.set_model(Some(&gtk::StringList::new(&nv::settings::SIZE_PRESETS.iter().map(|p| p.0).collect::<Vec<_>>())));
    let cur = app.settings.borrow().subtitle_style.size_pct;
    size.set_selected(nv::settings::SIZE_PRESETS.iter().position(|p| p.1 == cur).unwrap_or(1) as u32);
    let a = app.clone();
    size.connect_selected_notify(move |r| {
        if let Some(p) = nv::settings::SIZE_PRESETS.get(r.selected() as usize) {
            a.settings.borrow_mut().subtitle_style.size_pct = p.1;
            let st = a.settings.borrow().subtitle_style.clone();
            a.player.apply_subtitle_style(&st);
            a.save_settings();
        }
    });
    subs_g.add(&size);
    let delay = adw::SpinRow::with_range(-30.0, 30.0, 0.1);
    delay.set_title("Subtitle delay (seconds)");
    delay.set_value(app.settings.borrow().subtitle_style.delay_ms as f64 / 1000.0);
    let a = app.clone();
    delay.connect_value_notify(move |r| {
        a.settings.borrow_mut().subtitle_style.delay_ms = (r.value() * 1000.0).round() as i32;
        let st = a.settings.borrow().subtitle_style.clone();
        a.player.apply_subtitle_style(&st);
        a.save_settings();
    });
    subs_g.add(&delay);
    subs_g.add(&sw("Prefer audio description", "Choose descriptive audio tracks when available", app.settings.borrow().prefer_audio_description, Box::new(|a, v| a.settings.borrow_mut().prefer_audio_description = v)));
    subs_g.add(&sw("Night mode", "Compress loud scenes so dialogue stays audible", app.settings.borrow().night_mode, Box::new(|a, v| {
        a.settings.borrow_mut().night_mode = v;
        a.player.set_night_mode(v);
    })));
    page.add(&subs_g);

    let profile_g = adw::PreferencesGroup::new();
    profile_g.set_title("Profile");
    profile_g.add(&super::profile_ui::pin_row(app));
    page.add(&profile_g);

    let server_g = adw::PreferencesGroup::new();
    server_g.set_title("Server");
    let tune = adw::ActionRow::new();
    tune.set_title("Optimise this server for streaming…");
    tune.set_subtitle("Checks Jellyfin's transcoding settings (tone-mapping, throttling, hardware) and proposes changes. Nothing changes until you confirm");
    tune.set_subtitle_lines(0);
    tune.set_activatable(true);
    tune.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let a = app.clone();
    tune.connect_activated(move |_| super::tuning_dialog::open(&a));
    if allow_tuning { server_g.add(&tune); }
    server_g.add(&sw("Suggest server improvements when they would help", "For example, offering tone-mapping the first time an HDR video is converted", app.settings.borrow().tuning_nudge, Box::new(|a, v| a.settings.borrow_mut().tuning_nudge = v)));
    page.add(&server_g);

    let yt_g = adw::PreferencesGroup::new();
    yt_g.set_title("YouTube");
    yt_g.add(&sw("Show the YouTube tab", "Contacts YouTube only when you open the tab or search. Restart to apply", app.settings.borrow().youtube_enabled, Box::new(|a, v| a.settings.borrow_mut().youtube_enabled = v)));
    yt_g.add(&sw("Refresh subscriptions in the background", "Fetches your channels' public feeds at startup so the feed is ready. Uses no cookies and no account", app.settings.borrow().youtube_preload, Box::new(|a, v| a.settings.borrow_mut().youtube_preload = v)));
    let upd = adw::ActionRow::new();
    upd.set_title("yt-dlp");
    upd.set_subtitle(&format!("Installed: {}", nv::youtube::version().unwrap_or_else(|| "not found".into())));
    let ub = gtk::Button::with_label("Check and update");
    ub.set_valign(gtk::Align::Center);
    let a = app.clone();
    ub.connect_clicked(move |b| {
        b.set_sensitive(false);
        let (a2, b2) = (a.clone(), b.clone());
        bg(|| {
            let rel = nv::ytupkeep::latest().map_err(|e| format!("{e:#}"))?;
            let have = nv::youtube::version().unwrap_or_default();
            Ok::<_, String>((nv::ytupkeep::is_older(&have, &rel.tag), rel.tag, have))
        }, move |res| {
            b2.set_sensitive(true);
            match res {
                Ok((true, tag, have)) => {
                    let a3 = a2.clone();
                    a2.toast_action(&format!("yt-dlp {tag} is available (you have {have})."), "Update", move || update_ytdlp(&a3));
                }
                Ok((false, _, have)) => a2.toast(&format!("yt-dlp {have} is up to date")),
                Err(e) => a2.toast(&format!("Could not check: {e}")),
            }
        });
    });
    upd.add_suffix(&ub);
    yt_g.add(&upd);
    yt_g.add(&sw("SponsorBlock", "Skip sponsor segments automatically (with Undo) and offer Skip for intros and outros. Only a 4-character hash of the video id is sent", app.settings.borrow().sponsorblock, Box::new(|a, v| a.settings.borrow_mut().sponsorblock = v)));
    if allow_external { page.add(&yt_g); }

    let live_g = adw::PreferencesGroup::new();
    live_g.set_title("Live");
    live_g.add(&sw("Pluto TV channels", "Free, ad-supported live channels in the Live tab. Contacts pluto.tv only when you open that tab", app.settings.borrow().pluto_enabled, Box::new(|a, v| {
        a.settings.borrow_mut().pluto_enabled = v;
        a.toast("Reopen the Live tab to apply");
    })));
    // Live recording buffer: how far behind live Pluto plays so a network hiccup is absorbed.
    let bufrow = adw::ComboRow::new();
    bufrow.set_title("Live recording buffer");
    bufrow.set_subtitle("Records the channel a little ahead of what you watch and plays that many seconds behind live, so short network drops do not freeze the picture. Off plays the channel directly");
    const BUF_CHOICES: [(u32, &str); 4] = [(0, "Off"), (10, "10 seconds"), (20, "20 seconds (recommended)"), (25, "25 seconds (the most Pluto allows)")];
    bufrow.set_model(Some(&gtk::StringList::new(&BUF_CHOICES.iter().map(|c| c.1).collect::<Vec<_>>())));
    let cur = app.settings.borrow().pluto_buffer_secs;
    bufrow.set_selected(BUF_CHOICES.iter().position(|c| c.0 == cur).unwrap_or(2) as u32);
    let a = app.clone();
    bufrow.connect_selected_notify(move |r| {
        if let Some(c) = BUF_CHOICES.get(r.selected() as usize) {
            a.settings.borrow_mut().pluto_buffer_secs = c.0;
            a.save_settings();
        }
    });
    live_g.add(&bufrow);
    // The saved channel list and guide: show what is kept and let the viewer clear it.
    let cache_row = adw::ActionRow::new();
    cache_row.set_title("Saved channel list and guide");
    cache_row.set_subtitle(&app.live.borrow().cache.summary(chrono::Utc::now().timestamp()));
    let clear = gtk::Button::with_label("Clear");
    clear.set_valign(gtk::Align::Center);
    let (a, row) = (app.clone(), cache_row.clone());
    clear.connect_clicked(move |_| {
        a.live.borrow().cache.clear();
        row.set_subtitle("Nothing saved yet");
        a.toast("Cleared. Live channels will be fetched again next time");
    });
    cache_row.add_suffix(&clear);
    live_g.add(&cache_row);
    live_g.add(&sw("Network bar in the player", "Shows the source, buffer, Wi-Fi signal and round-trip time along the top while a video plays", app.settings.borrow().show_net_bar, Box::new(|a, v| a.settings.borrow_mut().show_net_bar = v)));
    if allow_external { page.add(&live_g); }

    let disp = adw::PreferencesGroup::new();
    disp.set_title("Display");
    disp.add(&sw("TV mode", "Larger text and focus rings for couch use", app.settings.borrow().tv_mode, Box::new(|a, v| {
        a.settings.borrow_mut().tv_mode = v;
        if v { a.window.add_css_class("nv-tv") } else { a.window.remove_css_class("nv-tv") }
    })));
    disp.add(&sw("Reduce motion", "Stops the home banner rotating", app.settings.borrow().reduced_motion, Box::new(|a, v| a.settings.borrow_mut().reduced_motion = v)));
    page.add(&disp);
    d.add(&page);
    d.present(Some(&app.window));
}


// ------------------------------------------------------- Lean Back hooks ---
// Small accessors so `ui/lb.rs` can drive the existing player without touching its internals.

/// What is playing now, for Lean Back's info bar, options panel and context.
pub(super) struct LbNow {
    pub item: Item,
    pub plan: PlaybackPlan,
    pub live: bool,
    pub audio_pick: usize,
    pub sub_pick: Option<usize>,
}

pub(super) fn lb_now(app: &Rc<App>) -> Option<LbNow> {
    let v = app.player_view.borrow().clone()?;
    let pb = v.pb.borrow();
    let p = pb.as_ref()?;
    let cur_text = app.player.current_text_index();
    Some(LbNow { item: p.item.clone(), plan: p.plan.clone(), live: is_live(&p.item) || p.item.kind == ItemKind::Channel, audio_pick: app.player.current_audio().max(0) as usize, sub_pick: cur_text.map(|c| c.max(0) as usize) })
}

/// Is the player the page on screen?
pub(super) fn lb_player_visible(app: &Rc<App>) -> bool {
    app.player_view.borrow().as_ref().is_some_and(|v| app.nav.visible_page().as_ref() == Some(&v.page))
}

pub(super) fn lb_stop(app: &Rc<App>) {
    if let Some(v) = app.player_view.borrow().clone() {
        leave(app, &v);
    }
}

/// Lean Back Playback: the YouTube end-of-title countdown owns OK / Back until it fires.
/// Returns true when the action was consumed (caller must not dispatch further).
pub(super) fn lb_autonext_action(app: &Rc<App>, a: leanback::Action) -> bool {
    use leanback::Action;
    let Some(v) = app.player_view.borrow().clone() else { return false };
    if v.autonext_deadline_ms.get().is_none() || !lb_player_visible(app) {
        return false;
    }
    match a {
        Action::Ok | Action::OkLong | Action::Play | Action::PlayPause => {
            if let Some(it) = take_autonext(&v) {
                start_youtube(app, &it);
            }
            true
        }
        Action::Back | Action::Stop => {
            leave(app, &v);
            true
        }
        _ => true, // swallow seeks/etc. while the prompt is up
    }
}


/// Re-hide or re-show the desktop controls after a mode switch.
pub(super) fn lb_refresh_controls(app: &Rc<App>) {
    if let Some(v) = app.player_view.borrow().clone() {
        v.set_controls_visible(true);
    }
}
