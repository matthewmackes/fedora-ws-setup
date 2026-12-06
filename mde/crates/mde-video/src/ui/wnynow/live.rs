//! The live WNY Now tab: the canvas fed by the real layers (radar, aircraft, weather, border waits, alerts, news,
//! airport/lake/river/quake readings) instead of a scenario. Nothing is fetched until the tab is shown, and every
//! worker pauses while the canvas is off screen. All shared state lives on the UI thread; workers only send results
//! over channels (R-W6: one alert round feeds the ticker, the takeover, the shading, the pill and the tour).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use gtk4 as gtk;
use libadwaita as adw;
use gtk::glib;
use gtk::prelude::*;
use nv::cameras::{
    aircraft::Aircraft,
    alerts::Round,
    border::Crossing,
    chyron,
    chyron_feed,
    config::{default_path, CameraConfig},
    feeds, flow, history::{self, History},
    geo::{self, LatLon},
    hud as hudm, layers, live, pins,
    radar,
    sheet::Tab,
    sheet_rows, summary, theme,
    weather::{self, Conditions},
};

use super::canvas::{Canvas, TourData};
use super::hud::HudData;

/// What the last round of each layer returned, and when. `at` is monotonic seconds.
#[derive(Default)]
struct Seen {
    at: HashMap<&'static str, f64>,
    fails: HashMap<&'static str, Arc<AtomicU32>>,
}

#[derive(Default)]
struct World {
    readings: layers::Readings,
    conditions: Option<Conditions>,
    crossings: Vec<Crossing>,
    round: Round,
    have_round: bool,
    alert_items_ok: bool,
    news: Vec<chyron::Item>,
    news_down: Vec<String>,
    aircraft: Vec<Aircraft>,
    home: Option<(String, LatLon)>,
    seen: Seen,
    history: Option<Rc<History>>,
    /// The cameras the connected sources provide (none until a source is connected: W994/W995).
    cameras: Vec<nv::cameras::model::Camera>,
    /// The two sources of `cameras`: 511NY (fetched) and the user's own list (read from the config).
    cams_511: Vec<nv::cameras::model::Camera>,
    /// The Peace Bridge Authority's cameras (read from its page every 15 minutes).
    cams_pb: Vec<nv::cameras::model::Camera>,
    cams_custom: Vec<nv::cameras::model::Camera>,
    /// Why entries of the user's own list were dropped (shown nowhere yet but logged once).
    custom_dropped: Vec<String>,
    /// Stops the open camera view's picture fetching.
    camera_stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// The newest radar frame and its box, and the lake-effect band described from it.
    radar_last: Option<(radar::Frame, (f64, f64, f64, f64))>,
    lake_band: Option<String>,
    /// The stored series the cards draw (rebuilt from the history whenever a reading is recorded).
    series: HashMap<String, Vec<(i64, f64)>>,
}

/// The tab: the canvas, and what drives it.
pub struct WnyTab {
    pub widget: gtk::Widget,
    canvas: Canvas,
    panel: Rc<super::model3d::ModelPanel>,
    started: Cell<bool>,
    world: Rc<RefCell<World>>,
}

fn mono() -> f64 {
    glib::monotonic_time() as f64 / 1_000_000.0
}

/// How old a layer's answer may be before it shows stale, and before it shows down (seconds).
fn limits(layer: &str) -> (f64, f64) {
    match layer {
        "radar" => (900.0, 2400.0),
        "aircraft" => (45.0, 180.0),
        "weather" => (1500.0, 4000.0),
        "border" => (1500.0, 4000.0),
        "news" => (1200.0, 4000.0),
        _ => (f64::MAX, f64::MAX),
    }
}

impl World {
    fn health(&self, layer: &'static str) -> hudm::Health {
        let (stale, down) = limits(layer);
        let fails = self.seen.fails.get(layer).map(|f| f.load(Ordering::Relaxed)).unwrap_or(0);
        match self.seen.at.get(layer) {
            Some(t) => hudm::age_health(Some(mono() - t), stale, down),
            // Never answered: loading until a few rounds have failed, then down (never claim "live" for nothing).
            None if fails >= 2 => hudm::Health::Down,
            None => hudm::Health::Live,
        }
    }

    fn down_layers(&self) -> (Vec<&'static str>, Vec<&'static str>) {
        let (mut stale, mut down) = (vec![], vec![]);
        for (name, ..) in hudm::LAYERS {
            match self.health(name) {
                hudm::Health::Stale => stale.push(name),
                hudm::Health::Down => down.push(name),
                hudm::Health::Live => {}
            }
        }
        (stale, down)
    }
}

pub fn build() -> Rc<WnyTab> {
    let canvas = Canvas::new();
    canvas.set_hexpand(true);
    canvas.set_vexpand(true);
    canvas.set_focusable(true);
    // The canvas with the aircraft model panel floating over its corner.
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&canvas));
    let panel = super::model3d::ModelPanel::new();
    overlay.add_overlay(&panel.widget);
    Rc::new(WnyTab { widget: overlay.upcast(), canvas, panel, started: Cell::new(false), world: Rc::default() })
}

impl WnyTab {
    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    /// Called when the tab is first shown: starts the live layers (nothing is fetched before that).
    pub fn ensure_loaded(self: &Rc<Self>) {
        if self.started.replace(true) {
            return;
        }
        let canvas = self.canvas.clone();
        let cfg = default_path().map(|p| CameraConfig::load(&p)).unwrap_or_default();
        // Home and the remembered zoom (never closer than keeps Home in view).
        let home = cfg.home.as_ref().and_then(|h| LatLon::new(h.lat, h.lon).map(|ll| (h.label.clone(), ll)));
        let home_miles = home.as_ref().map(|(_, ll)| geo::miles_from_buffalo(*ll));
        canvas.restore_zoom(cfg.zoom, home_miles);
        self.world.borrow_mut().home = home;
        {
            // The user's own cameras (cameras.json `custom_cameras`) need no network and show at once.
            let (cams, dropped) = nv::cameras::custom::load(&cfg.custom_cameras);
            for d in &dropped {
                eprintln!("cameras.json: custom camera skipped: {d}");
            }
            let mut w = self.world.borrow_mut();
            // Plus the verified public cameras (WGRZ / WetMet): no key, no setup.
            let mut cams = cams;
            cams.extend(nv::cameras::web::cameras());
            w.cams_custom = cams;
            w.custom_dropped = dropped;
            w.cameras = w.cams_custom.iter().chain(w.cams_511.iter()).chain(w.cams_pb.iter()).cloned().collect();
        }
        canvas.connect_zoom_changed(|step| {
            if let Some(path) = default_path() {
                let mut c = CameraConfig::load(&path);
                c.zoom = Some(step);
                let _ = c.save(&path);
            }
        });
        canvas.set_ticker_visible(!cfg.chyron_off);
        canvas.set_chime_enabled(!cfg.chime_off);
        canvas.set_tint(self.tint());
        self.world.borrow_mut().history = history::default_path().and_then(|p| History::open(&p)).map(Rc::new);
        self.start_backfill();
        {
            let weak = Rc::downgrade(self);
            canvas.connect_camera_closed(move || {
                if let Some(t) = weak.upgrade() {
                    if let Some(stop) = t.world.borrow_mut().camera_stop.take() {
                        stop.store(true, Ordering::Relaxed);
                    }
                }
            });
        }
        // The 3D aircraft panel follows the focus: an aircraft stop (the tour's, or one you picked) shows its model beside the
        // card; any other stop hides it. Only the focused aircraft is ever shown.
        canvas.connect_stop_changed({
            let weak = Rc::downgrade(self);
            move |stop| {
                let Some(t) = weak.upgrade() else { return };
                match stop {
                    nv::cameras::tour::Stop::Aircraft(hex) => {
                        let ac = t.world.borrow().aircraft.iter().find(|a| &a.hex == hex).cloned();
                        match ac {
                            Some(ac) => t.panel.show(&super::model3d::focus_of(&ac)),
                            None => t.panel.hide(),
                        }
                    }
                    _ => t.panel.hide(),
                }
            }
        });
        // The tour opens each camera stop's picture in the camera window by itself.
        canvas.connect_tour_camera({
            let weak = Rc::downgrade(self);
            move |pin_id| {
                let Some(t) = weak.upgrade() else { return };
                let cam = pin_id.strip_prefix("cam:").and_then(|id| t.world.borrow().cameras.iter().find(|c| c.id == id).cloned());
                if let Some(cam) = cam {
                    let stop = open_camera_view(&t.canvas, &cam);
                    if let Some(old) = t.world.borrow_mut().camera_stop.replace(stop) {
                        old.store(true, Ordering::Relaxed);
                    }
                }
            }
        });
        canvas.connect_pin_activated({
            let weak = Rc::downgrade(self);
            move |pin| {
                if let Some(t) = weak.upgrade() {
                    t.pin_opened(pin);
                }
            }
        });
        self.wire_rows();
        self.start_workers();
        self.start_clock();
        self.refresh_all();
        canvas.grab_focus();
    }

    /// The day/night tint from the real local time and today's sun.
    fn tint(&self) -> theme::Tint {
        let now = chrono::Local::now();
        let minute = chrono::Timelike::hour(&now) as f64 * 60.0 + chrono::Timelike::minute(&now) as f64;
        theme::tint(minute, today_sun())
    }

    // ---- workers -----------------------------------------------------------------------------

    fn start_workers(self: &Rc<Self>) {
        let visible = visibility_flag(self.widget.upcast_ref());
        let fails = |name: &'static str| -> Arc<AtomicU32> {
            let f: Arc<AtomicU32> = Arc::default();
            self.world.borrow_mut().seen.fails.insert(name, f.clone());
            f
        };

        // Radar: the last hour for the widest view, every 5 minutes.
        let (rtx, rrx) = mpsc::channel::<(Vec<radar::Frame>, (f64, f64, f64, f64))>();
        worker(visible.clone(), rtx, Duration::from_secs(300), fails("radar"), || {
            let scope = nv::cameras::scope::Scope::new(1920.0, 1080.0, 50.0);
            let bbox = radar::view_bbox(&scope, 160.0);
            let (rw, rh) = radar::request_size(&scope);
            let times = radar::frame_times(&radar::fetch_times()?);
            let frames: Vec<radar::Frame> = times.into_iter().filter_map(|t| radar::fetch_frame(bbox, rw, rh, t)).collect();
            if frames.is_empty() { None } else { Some((frames, bbox)) }
        });

        // Aircraft, every few seconds.
        let (atx, arx) = mpsc::channel::<Vec<Aircraft>>();
        worker(visible.clone(), atx, Duration::from_secs_f64(nv::cameras::aircraft::POLL_SECS), fails("aircraft"), nv::cameras::aircraft::fetch);

        // Buffalo's conditions and the border waits, every 10 minutes.
        type Wx = (Option<Conditions>, Vec<Crossing>);
        let (wtx, wrx) = mpsc::channel::<Wx>();
        worker(visible.clone(), wtx, Duration::from_secs(600), fails("weather"), || {
            // api.weather.gov drops requests now and then and some stations report nothing: try again, and the next-nearest
            // stations, so the tour's weather stop is not missing for the next ten minutes after one bad answer.
            let mut wx = None;
            for attempt in 0..3 {
                if attempt > 0 {
                    std::thread::sleep(Duration::from_secs(4));
                }
                let stations = live::stations_near(42.8864, -78.8784);
                wx = weather::nearest_stations(&stations, geo::BUFFALO, 3).into_iter().find_map(|st| live::conditions(&st.id).filter(|c| c.temp_f.is_some() || !c.summary.is_empty()));
                if wx.is_some() {
                    break;
                }
            }
            let crossings: Vec<Crossing> = live::border_waits().into_iter().map(|(_, c)| c).collect();
            if wx.is_none() && crossings.is_empty() { None } else { Some((wx, crossings)) }
        });

        // Lake, airports, rivers, quakes.
        let (ytx, yrx) = mpsc::channel::<layers::Readings>();
        worker(visible.clone(), ytx, Duration::from_secs(600), Arc::default(), || {
            let r = layers::fetch_readings();
            if r.is_empty() { None } else { Some(r) }
        });

        // 511NY traffic cameras: only with the user's saved key, re-read from the config so a key saved from Settings is
        // picked up within five minutes; the list itself is fetched at most every 30 minutes. `Some(None)` means nothing new.
        let (ctx, crx) = mpsc::channel::<Option<Vec<nv::cameras::model::Camera>>>();
        {
            let last: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
            let cam_fails = fails("cameras");
            worker(visible.clone(), ctx, Duration::from_secs(300), Arc::default(), move || {
                let key = default_path().map(|p| CameraConfig::load(&p)).and_then(|c| c.key_511().map(String::from));
                let Some(key) = key else { return Some(None) };
                if last.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_secs(1800)) {
                    return Some(None);
                }
                match nv::cameras::ny511::fetch(&key) {
                    Some(list) => {
                        *last.lock().unwrap() = Some(std::time::Instant::now());
                        cam_fails.store(0, Ordering::Relaxed);
                        Some(Some(list))
                    }
                    None => {
                        cam_fails.fetch_add(1, Ordering::Relaxed);
                        Some(None)
                    }
                }
            });
        }

        // The Peace Bridge Authority's cameras: no key; the page is read every 15 minutes because the stream ids rotate.
        let (pbtx, pbrx) = mpsc::channel::<Option<Vec<nv::cameras::model::Camera>>>();
        worker(visible.clone(), pbtx, Duration::from_secs(900), Arc::default(), || Some(nv::cameras::peacebridge::fetch()));

        // The one alert round.
        let (ltx, lrx) = mpsc::channel::<Round>();
        worker(visible.clone(), ltx, Duration::from_secs(120), Arc::default(), || Some(chyron_feed::fetch_round(chrono::Utc::now().timestamp())));

        // News, with its own back-off.
        let news_fails = fails("news");
        let (ntx, nrx) = mpsc::channel::<(Vec<chyron::Item>, Vec<(String, String)>, Vec<String>)>();
        let backoff = std::sync::Mutex::new(chyron_feed::Backoff::default());
        worker(visible, ntx, Duration::from_secs(chyron_feed::NEWS_EVERY_SECS), news_fails, move || {
            let round = chyron_feed::fetch_news(&mut backoff.lock().unwrap(), chrono::Utc::now().timestamp() as u64);
            if round.items.is_empty() && !round.failures.is_empty() { None } else { Some((round.items, round.logos, round.down)) }
        });
        // Publisher logos, once per source, off the UI thread.
        let (logo_tx, logo_rx) = mpsc::channel::<(String, u32, u32, Vec<u8>)>();
        let known_logos: Arc<std::sync::Mutex<std::collections::HashSet<String>>> = Default::default();

        let this = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(300), move || {
            let Some(t) = this.upgrade() else { return glib::ControlFlow::Break };
            let mut changed = false;
            while let Ok((frames, bbox)) = rrx.try_recv() {
                t.canvas.set_radar(&frames, bbox);
                {
                    let mut w = t.world.borrow_mut();
                    w.seen.at.insert("radar", mono());
                    w.radar_last = frames.last().cloned().map(|f| (f, bbox));
                }
                changed = true;
            }
            while let Ok(list) = arx.try_recv() {
                {
                    let mut w = t.world.borrow_mut();
                    w.seen.at.insert("aircraft", mono());
                    w.aircraft = list.clone();
                }
                t.record("aircraft", list.len() as f64);
                t.canvas.set_aircraft(list, false);
                changed = true;
            }
            while let Ok((wx, crossings)) = wrx.try_recv() {
                if let Some(f) = wx.as_ref().and_then(|c| c.temp_f) {
                    t.record("temp", f);
                }
                for c in &crossings {
                    if let nv::cameras::border::Wait::Delay { minutes, .. } = c.passenger {
                        t.record(&history::bridge_series(&c.name), minutes as f64);
                    }
                }
                let mut w = t.world.borrow_mut();
                if wx.is_some() {
                    w.conditions = wx;
                    let lake = w.lake_band.is_some();
                    if let Some(c) = w.conditions.as_ref() {
                        t.canvas.set_sky(nv::cameras::precip::infer(c, lake), c.temp_f);
                    }
                }
                if !crossings.is_empty() {
                    w.crossings = crossings;
                    w.seen.at.insert("border", mono());
                }
                w.seen.at.insert("weather", mono());
                changed = true;
            }
            while let Ok(r) = yrx.try_recv() {
                if let Some(ft) = r.lake.as_ref().and_then(|l| l.level_ft) {
                    t.record("lake", ft);
                }
                let mut w = t.world.borrow_mut();
                if r.lake.is_some() {
                    w.readings.lake = r.lake;
                }
                if !r.metars.is_empty() {
                    w.readings.metars = r.metars;
                }
                if !r.gauges.is_empty() {
                    w.readings.gauges = r.gauges;
                }
                if !r.quakes.is_empty() {
                    w.readings.quakes = r.quakes;
                }
                changed = true;
            }
            while let Ok(list) = crx.try_recv() {
                if let Some(list) = list {
                    let mut w = t.world.borrow_mut();
                    w.seen.at.insert("cameras", mono());
                    w.cams_511 = list;
                    w.cameras = w.cams_custom.iter().chain(w.cams_511.iter()).chain(w.cams_pb.iter()).cloned().collect();
                    drop(w);
                    changed = true;
                }
            }
            while let Ok(list) = pbrx.try_recv() {
                if let Some(list) = list {
                    let mut w = t.world.borrow_mut();
                    w.cams_pb = list;
                    w.cameras = w.cams_custom.iter().chain(w.cams_511.iter()).chain(w.cams_pb.iter()).cloned().collect();
                    drop(w);
                    changed = true;
                }
            }
            while let Ok(round) = lrx.try_recv() {
                t.canvas.set_alert_round(&round);
                let mut w = t.world.borrow_mut();
                w.round = round;
                w.have_round = true;
                w.alert_items_ok = true;
                changed = true;
            }
            while let Ok((items, logos, down)) = nrx.try_recv() {
                for (source, url) in logos {
                    if known_logos.lock().unwrap().insert(source.clone()) {
                        let tx = logo_tx.clone();
                        std::thread::spawn(move || {
                            if let Ok(nv::cameras::still::Fetched::Image { bytes, .. }) = nv::cameras::still::fetch(&url, None) {
                                if let Some(d) = leanback::art_view::decode_scaled(&bytes, 160, 60) {
                                    let _ = tx.send((source, d.width as u32, d.height as u32, d.rgba));
                                }
                            }
                        });
                    }
                }
                if !items.is_empty() || !down.is_empty() {
                    let mut w = t.world.borrow_mut();
                    w.seen.at.insert("news", mono());
                    w.news = items;
                    w.news_down = down;
                }
                changed = true;
            }
            while let Ok((source, w, h, rgba)) = logo_rx.try_recv() {
                t.canvas.set_ticker_logo(&source, w, h, rgba);
            }
            if changed {
                t.reload_series();
                t.refresh_all();
            }
            glib::ControlFlow::Continue
        });
    }

    /// Last day's temperature and lake level, once, so the sparklines have a line from the first minute.
    fn start_backfill(self: &Rc<Self>) {
        if self.world.borrow().history.is_none() {
            return;
        }
        let (tx, rx) = mpsc::channel::<(Vec<(i64, f64)>, Vec<(i64, f64)>)>();
        std::thread::spawn(move || {
            let stations = live::stations_near(42.8864, -78.8784);
            let temps = weather::nearest_station(&stations, geo::BUFFALO).map(|(st, _)| live::temperature_history(&st.id)).unwrap_or_default();
            let _ = tx.send((temps, layers::fetch_lake_history()));
        });
        let this = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(500), move || {
            let Some(t) = this.upgrade() else { return glib::ControlFlow::Break };
            match rx.try_recv() {
                Ok((temps, lake)) => {
                    if let Some(h) = t.world.borrow().history.clone() {
                        h.backfill("temp", &temps);
                        h.backfill("lake", &lake);
                    }
                    t.reload_series();
                    t.refresh_tour();
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(_) => glib::ControlFlow::Break,
            }
        });
    }

    /// OK or a click on a pin: a border crossing opens its card, a camera opens its view; the rest have nothing to open.
    fn pin_opened(&self, pin: &pins::Pin) {
        match pin.kind {
            pins::Kind::Border => {
                self.canvas.show_stop(&nv::cameras::tour::Stop::Bridge(pin.name.clone()), false);
                // The crossing's wait times come with its camera: the Peace Bridge's live view opens beside them.
                let cam = if pin.name.to_lowercase().contains("peace") { self.world.borrow().cameras.iter().find(|c| c.id.starts_with("pb-")).cloned() } else { None };
                if let Some(cam) = cam {
                    let stop = open_camera_view(&self.canvas, &cam);
                    if let Some(old) = self.world.borrow_mut().camera_stop.replace(stop) {
                        old.store(true, Ordering::Relaxed);
                    }
                }
            }
            pins::Kind::Camera(_) => {
                let cam = pin.id.strip_prefix("cam:").and_then(|id| self.world.borrow().cameras.iter().find(|c| c.id == id).cloned());
                if let Some(cam) = cam {
                    let stop = open_camera_view(&self.canvas, &cam);
                    if let Some(old) = self.world.borrow_mut().camera_stop.replace(stop) {
                        old.store(true, Ordering::Relaxed);
                    }
                }
            }
            _ => {}
        }
    }

    /// The HUD clock, health icons and day/night tint: once a second.
    fn start_clock(self: &Rc<Self>) {
        let this = Rc::downgrade(self);
        glib::timeout_add_seconds_local(1, move || {
            let Some(t) = this.upgrade() else { return glib::ControlFlow::Break };
            t.refresh_hud();
            glib::ControlFlow::Continue
        });
        let this = Rc::downgrade(self);
        glib::timeout_add_seconds_local(300, move || {
            let Some(t) = this.upgrade() else { return glib::ControlFlow::Break };
            t.canvas.set_tint(t.tint());
            glib::ControlFlow::Continue
        });
    }

    // ---- history ------------------------------------------------------------------------------

    fn record(&self, series: &str, value: f64) {
        if let Some(h) = &self.world.borrow().history {
            h.record(series, chrono::Utc::now().timestamp(), value);
        }
    }

    /// Re-read the series the cards draw.
    fn reload_series(&self) {
        let mut w = self.world.borrow_mut();
        let Some(h) = w.history.clone() else { return };
        let since = chrono::Utc::now().timestamp() - history::KEEP_SECS;
        let mut names: Vec<String> = vec!["temp".into(), "lake".into(), "aircraft".into()];
        names.extend(nv::cameras::border::CROSSINGS.iter().map(|c| history::bridge_series(c.1)));
        w.series = names.into_iter().map(|n| (n.clone(), h.series(&n, since))).filter(|(_, v)| !v.is_empty()).collect();
    }

    // ---- pushing the world into the canvas ----------------------------------------------------

    fn refresh_all(&self) {
        self.refresh_pins();
        self.refresh_ticker();
        self.refresh_sheet();
        self.refresh_tour();
        self.refresh_hud();
        let w = self.world.borrow();
        self.canvas.set_wind(match &w.conditions {
            Some(c) => flow::samples_from(c, &w.readings.metars),
            None => vec![],
        });
    }

    fn refresh_pins(&self) {
        let w = self.world.borrow();
        let (stale, down) = w.down_layers();
        let gone = |l: &str| stale.contains(&l) || down.contains(&l);
        // Cameras come from 511NY once the user has saved their key; until then only the crossings, feeds, airports, quakes
        // and gauges are pins.
        let mut all = pins::build(&w.cameras, &w.crossings, &w.readings.metars, &w.readings.quakes, &w.readings.gauges, chrono::Utc::now().timestamp(), &gone);
        if let Some((label, pos)) = &w.home {
            all.push(pins::home(label, *pos));
        }
        self.canvas.set_pins(all);
    }

    fn refresh_ticker(&self) {
        let w = self.world.borrow();
        let now = chrono::Utc::now().timestamp();
        let mut items = w.round.items(now);
        items.extend(w.news.iter().cloned());
        items.extend(w.news_down.iter().map(|d| chyron::down_item(d)));
        self.canvas.set_ticker_items(chyron::order(items, now));
    }

    /// Describe the lake-effect band, if there is a lake-effect alert and the radar shows one inside its area.
    fn refresh_band(&self) {
        let band = {
            let w = self.world.borrow();
            let le: Vec<_> = w.round.land.iter().filter(|a| weather::is_lake_effect(a)).cloned().collect();
            match (&w.radar_last, le.is_empty()) {
                (Some((frame, bbox)), false) => {
                    let shades = nv::cameras::alert_areas::shades(&le, nv::cameras::terrain::get());
                    let rings: Vec<Vec<[f64; 2]>> = shades.into_iter().flat_map(|s| s.rings).collect();
                    nv::cameras::band::infer(frame, *bbox, &rings).map(|b| nv::cameras::band::describe(&b))
                }
                _ => None,
            }
        };
        self.canvas.set_lake_band(band.clone());
        self.world.borrow_mut().lake_band = band;
    }

    fn refresh_tour(&self) {
        self.refresh_band();
        let w = self.world.borrow();
        self.canvas.set_tour_data(TourData {
            alerts: w.round.land.clone(),
            crossings: w.crossings.clone(),
            cameras: w.cameras.clone(),
            headlines: w.news.clone(),
            summary: self.summary(&w),
            conditions: w.conditions.clone(),
            series: w.series.clone(),
            lake_band: w.lake_band.clone(),
        });
    }

    fn summary(&self, w: &World) -> String {
        summary::summarise(&summary::Input { alerts: &w.round.land, aircraft: &w.aircraft, crossings: &w.crossings, conditions: w.conditions.as_ref(), temp_trend: None })
    }

    fn refresh_hud(&self) {
        let w = self.world.borrow();
        let local = chrono::Local::now().naive_local();
        let sun = today_sun();
        let health: Vec<hudm::Health> = hudm::LAYERS.iter().map(|(name, ..)| w.health(name)).collect();
        self.canvas.set_hud(HudData {
            now: local,
            sun,
            night: self.tint().night > 0.5,
            conditions: w.conditions.clone(),
            pill: hudm::alert_pill(&w.round.land),
            health,
            counts: (w.aircraft.len(), w.crossings.len(), w.cameras.len()),
            summary: self.summary(&w),
        });
    }

    fn refresh_sheet(&self) {
        let w = self.world.borrow();
        let cfg = default_path().map(|p| CameraConfig::load(&p)).unwrap_or_default();
        let feed_list = feeds::catalogue();
        let lake = w.readings.lake.clone().unwrap_or_default();
        let data = sheet_rows::Data {
            now_unix: chrono::Utc::now().timestamp(),
            lake: &lake,
            metars: &w.readings.metars,
            gauges: &w.readings.gauges,
            quakes: &w.readings.quakes,
            aircraft: &w.aircraft,
            crossings: &w.crossings,
            cameras: &w.cameras,
            feeds: &feed_list,
            config: &cfg,
            tour_on: self.canvas.tour_on(),
            chime_on: !cfg.chime_off,
            ticker_on: !cfg.chyron_off,
            around: self.canvas.focused_pin().map(|p| p.pos).unwrap_or(geo::BUFFALO),
        };
        for tab in Tab::ALL {
            self.canvas.set_sheet_rows(tab, sheet_rows::rows_for(tab, &data));
        }
    }

    // ---- what a sheet row does ---------------------------------------------------------------

    fn wire_rows(self: &Rc<Self>) {
        let this = Rc::downgrade(self);
        self.canvas.connect_sheet_row(move |tab, row| {
            let Some(t) = this.upgrade() else { return };
            match tab {
                Tab::Scanner => t.open_feed(row),
                Tab::Settings => t.settings_row(row),
                _ => {}
            }
        });
    }

    /// OK on a Scanner row: open that feed's Broadcastify listen page (only that site, only numeric feed ids).
    fn open_feed(&self, row: usize) {
        let around = self.canvas.focused_pin().map(|p| p.pos).unwrap_or(geo::BUFFALO);
        let list = feeds::catalogue();
        let mut near: Vec<_> = list.iter().filter_map(|f| f.pos().map(|p| (f, geo::miles_between(p, around)))).collect();
        near.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        let Some((feed, _)) = near.into_iter().take(12).nth(row) else { return };
        if let Some(url) = nv::cameras::scanner::broadcastify_page(feed) {
            let _ = gtk::gio::AppInfo::launch_default_for_uri(&url, None::<&gtk::gio::AppLaunchContext>);
        }
    }

    /// OK on a Settings row: the 511NY key opens its dialog; the switches flip. Home asks for an address.
    fn settings_row(self: &Rc<Self>, row: usize) {
        match row {
            0 => self.key_dialog(),
            2 => self.home_dialog(),
            3 => self.canvas.tour_toggle(),
            4 => {
                if let Some(path) = default_path() {
                    let mut c = CameraConfig::load(&path);
                    c.chime_off = !c.chime_off;
                    self.canvas.set_chime_enabled(!c.chime_off);
                    let _ = c.save(&path);
                }
                self.refresh_sheet();
            }
            5 => {
                let on = !self.canvas.ticker_visible();
                self.canvas.set_ticker_visible(on);
                if let Some(path) = default_path() {
                    let mut c = CameraConfig::load(&path);
                    c.chyron_off = !on;
                    let _ = c.save(&path);
                }
                self.refresh_sheet();
            }
            // W918: NITTEC's own traffic map, in the browser (one fixed address, nothing is passed to it).
            6 => {
                let _ = gtk::gio::AppInfo::launch_default_for_uri("https://www.nittec.org/", None::<&gtk::gio::AppLaunchContext>);
            }
            _ => {}
        }
    }

    fn window(&self) -> Option<gtk::Window> {
        self.widget.root().and_then(|r| r.downcast::<gtk::Window>().ok())
    }

    fn key_dialog(self: &Rc<Self>) {
        use adw::prelude::*;
        use nv::cameras::config::mask;
        let Some(path) = default_path() else { return };
        let current = CameraConfig::load(&path);
        let body = match current.key_511() {
            Some(k) => format!("A key is saved ({}). Paste a new one to replace it, or remove it. The key stays on this computer and is sent only to 511NY.", mask(k)),
            None => "511NY gives traffic cameras to people with a free developer key. Paste it here. It stays on this computer (readable only by you) and is sent only to 511NY.".to_string(),
        };
        let d = adw::AlertDialog::new(Some("511NY developer key"), Some(&body));
        let entry = gtk::PasswordEntry::new();
        entry.set_show_peek_icon(true);
        entry.set_activates_default(true);
        d.set_extra_child(Some(&entry));
        d.add_responses(&[("cancel", "Cancel"), ("remove", "Remove key"), ("save", "Save")]);
        d.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        d.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        d.set_response_enabled("remove", current.has_511());
        d.set_default_response(Some("save"));
        d.set_close_response("cancel");
        let this = self.clone();
        d.connect_response(None, move |_, id| {
            let mut cfg = CameraConfig::load(&path);
            match id {
                "save" => {
                    let k = entry.text().trim().to_string();
                    if k.is_empty() {
                        return;
                    }
                    cfg.ny511_key = Some(k);
                }
                "remove" => cfg.ny511_key = None,
                _ => return,
            }
            let _ = cfg.save(&path);
            this.refresh_sheet();
            this.canvas.grab_focus();
        });
        d.present(self.window().as_ref());
    }

    /// Home: an address, looked up once through the Census geocoder after the user presses the button. An empty box clears Home.
    fn home_dialog(self: &Rc<Self>) {
        use adw::prelude::*;
        let d = adw::AlertDialog::new(Some("Home"), Some("Enter a street address in Western New York. It is sent once to the US Census geocoder to find the spot, and is kept only on this computer. Leave the box empty and press the button to remove Home."));
        let entry = gtk::Entry::new();
        entry.set_activates_default(true);
        entry.set_placeholder_text(Some("123 Example St, Buffalo NY"));
        d.set_extra_child(Some(&entry));
        d.add_responses(&[("cancel", "Cancel"), ("save", "Look up and save")]);
        d.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        d.set_default_response(Some("save"));
        d.set_close_response("cancel");
        let this = self.clone();
        d.connect_response(None, move |_, id| {
            if id != "save" {
                return;
            }
            let text = entry.text().trim().to_string();
            let Some(path) = default_path() else { return };
            if text.is_empty() {
                let mut c = CameraConfig::load(&path);
                c.home = None;
                let _ = c.save(&path);
                this.world.borrow_mut().home = None;
                this.canvas.restore_zoom(c.zoom, None);
                this.refresh_pins();
                this.refresh_sheet();
                return;
            }
            let (tx, rx) = mpsc::channel::<Option<(f64, f64)>>();
            let q = text.clone();
            std::thread::spawn(move || {
                let _ = tx.send(nv::cameras::geocode::lookup(&q));
            });
            let this2 = this.clone();
            glib::timeout_add_local(Duration::from_millis(250), move || match rx.try_recv() {
                Ok(Some((lat, lon))) => {
                    if let (Some(ll), Some(path)) = (LatLon::new(lat, lon), default_path()) {
                        let mut c = CameraConfig::load(&path);
                        c.home = Some(nv::cameras::config::HomePlace { label: text.clone(), lat, lon });
                        let _ = c.save(&path);
                        this2.canvas.restore_zoom(c.zoom, Some(geo::miles_from_buffalo(ll)));
                        this2.world.borrow_mut().home = Some((text.clone(), ll));
                        this2.refresh_pins();
                        this2.refresh_sheet();
                    }
                    glib::ControlFlow::Break
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            });
        });
        d.present(self.window().as_ref());
    }
}

/// Today's sunrise and sunset in minutes after local midnight, for the HUD arc and the day/night tint.
fn today_sun() -> Option<(f64, f64)> {
    use chrono::Datelike;
    let now = chrono::Local::now();
    let off = chrono::Offset::fix(now.offset()).local_minus_utc() as f64 / 3600.0;
    layers::sun_times(now.year(), now.month(), now.day(), off)
}

/// Open the camera view for `cam` and keep its picture fresh until the returned flag is set (the view closing sets
/// it). A camera with a stream only shows its facts and says it has no still picture (R-C3: nothing is faked).
pub fn open_camera_view(canvas: &Canvas, cam: &nv::cameras::model::Camera) -> Arc<std::sync::atomic::AtomicBool> {
    use nv::cameras::model::Media;
    let pos = cam.pos().unwrap_or(geo::BUFFALO);
    let (url, every) = match &cam.media {
        Media::Still { url, every_secs } => (Some(url.clone()), (*every_secs).max(2) as f64),
        Media::Stream(_) => (None, 10.0),
    };
    let lines = vec![
        ("Kind".to_string(), cam.kind.label().to_string()),
        ("Source".to_string(), cam.source.clone()),
        ("Distance".to_string(), format!("{:.1} mi", geo::miles_from_buffalo(pos))),
        ("Bearing".to_string(), format!("{} of Buffalo", hudm::cardinal(nv::cameras::motion::bearing_deg(geo::project(pos).0, geo::project(pos).1)))),
    ];
    canvas.show_camera_view(&cam.name, lines, pos, every);
    let stop: Arc<std::sync::atomic::AtomicBool> = Arc::default();
    let Some(url) = url else { return stop };
    let (tx, rx) = mpsc::channel::<Option<Vec<u8>>>();
    {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut etag: Option<String> = None;
            while !stop.load(Ordering::Relaxed) {
                let msg = match nv::cameras::still::fetch(&url, etag.as_deref()) {
                    Ok(nv::cameras::still::Fetched::Image { bytes, etag: e }) if nv::cameras::still::looks_like_image(&bytes) => {
                        etag = e;
                        Some(Some(bytes))
                    }
                    // Nothing changed: the picture on screen is still the latest; it is not a failure.
                    Ok(nv::cameras::still::Fetched::Unchanged) => None,
                    _ => Some(None),
                };
                if let Some(m) = msg {
                    if tx.send(m).is_err() {
                        return;
                    }
                }
                // Sleep in small steps so closing the view stops the thread promptly.
                let mut slept = 0.0;
                while slept < every && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(250));
                    slept += 0.25;
                }
            }
        });
    }
    let (canvas, stop2) = (canvas.clone(), stop.clone());
    glib::timeout_add_local(Duration::from_millis(250), move || {
        if stop2.load(Ordering::Relaxed) {
            return glib::ControlFlow::Break;
        }
        while let Ok(m) = rx.try_recv() {
            let tex = m.and_then(|b| gtk::gdk::Texture::from_bytes(&glib::Bytes::from_owned(b)).ok());
            canvas.set_camera_picture(tex);
        }
        glib::ControlFlow::Continue
    });
    stop
}

/// Fetch workers pause while the widget is not on screen: a hidden tab makes no requests.
pub(crate) fn visibility_flag(widget: &gtk::Widget) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    use std::sync::atomic::{AtomicBool, Ordering};
    // Start false so workers do not fetch for ~500 ms before the first map check (leanback cameras open).
    let visible = std::sync::Arc::new(AtomicBool::new(false));
    visible.store(widget.is_mapped(), Ordering::Relaxed);
    let (flag, w) = (visible.clone(), widget.clone());
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
        flag.store(w.is_mapped(), Ordering::Relaxed);
        gtk::glib::ControlFlow::Continue
    });
    visible
}

/// A worker that waits for the widget to be visible, runs `job`, then sleeps `every`. `fails` counts failures in a row.
pub(crate) fn worker<T: Send + 'static>(visible: std::sync::Arc<std::sync::atomic::AtomicBool>, tx: std::sync::mpsc::Sender<T>, every: std::time::Duration, fails: Arc<std::sync::atomic::AtomicU32>, job: impl Fn() -> Option<T> + Send + 'static) {
    use std::sync::atomic::Ordering;
    std::thread::spawn(move || loop {
        if visible.load(Ordering::Relaxed) {
            match job() {
                Some(v) => {
                    fails.store(0, Ordering::Relaxed);
                    if tx.send(v).is_err() {
                        return;
                    }
                }
                // A job that returns nothing failed: counted so the status line can say so.
                None => {
                    fails.fetch_add(1, Ordering::Relaxed);
                }
            }
            // A failed fetch is tried again in a minute, not after a whole interval.
            std::thread::sleep(if fails.load(Ordering::Relaxed) > 0 { every.min(std::time::Duration::from_secs(60)) } else { every });
        } else {
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    });
}

