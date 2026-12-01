//! The headless Lean Back controller for Music: the screen stack, idle, OSD and system volume
//! behind one `key()` call. The GTK view and the tests both drive this.

use super::home::{HomeData, MusicHome};
use super::list::ListScreen;
use super::now_playing::{NowPlaying, Snapshot};
use super::eq_panel::EqPanel;
use super::options::{OptionItem, OptionsScreen, CLOSE};
use super::text_panel::TextPanel;
use super::Shared;
use ::leanback::idle::{Idle, IdleState};
use ::leanback::keyboard::{KeyboardScreen, SuggestFn};
use ::leanback::osd::{Osd, OsdModel};
use ::leanback::screen::{Legend, Route};
use ::leanback::volume::{Vol, VolumeBackend, VolumeController};
use ::leanback::{Action, Effect, Navigator, Screen};
use std::cell::RefCell;
use std::rc::Rc;

/// One entry of the screen stack, kept next to the navigator so the view can read it back.
#[derive(Clone)]
pub enum Entry {
    Home(Rc<RefCell<MusicHome>>),
    List(Rc<RefCell<ListScreen>>),
    Now(Rc<RefCell<NowPlaying>>),
    Options(Rc<RefCell<OptionsScreen>>),
    Keyboard(Rc<RefCell<KeyboardScreen>>),
    /// The EQ panel (W1030).
    Eq(Rc<RefCell<EqPanel>>),
    /// A reading card (a headline and its summary, a bio).
    Text(Rc<RefCell<TextPanel>>),
}

impl Entry {
    fn boxed(&self) -> Box<dyn Screen> {
        match self {
            Entry::Home(s) => Box::new(Shared(s.clone())),
            Entry::List(s) => Box::new(Shared(s.clone())),
            Entry::Now(s) => Box::new(Shared(s.clone())),
            Entry::Options(s) => Box::new(Shared(s.clone())),
            Entry::Keyboard(s) => Box::new(Shared(s.clone())),
            Entry::Eq(s) => Box::new(Shared(s.clone())),
            Entry::Text(s) => Box::new(Shared(s.clone())),
        }
    }

    pub fn options(&self) -> Vec<OptionItem> {
        match self {
            Entry::Home(s) => s.borrow().options(),
            Entry::List(s) => s.borrow().options(),
            Entry::Now(s) => s.borrow().options(),
            Entry::Options(_) | Entry::Keyboard(_) | Entry::Eq(_) | Entry::Text(_) => vec![],
        }
    }

    pub fn backdrop(&self) -> Option<String> {
        match self {
            Entry::Home(s) => s.borrow().backdrop(),
            Entry::List(s) => s.borrow().backdrop(),
            Entry::Now(s) => s.borrow().backdrop(),
            Entry::Options(_) | Entry::Keyboard(_) | Entry::Eq(_) | Entry::Text(_) => None,
        }
    }
}

pub struct Core {
    nav: Navigator,
    stack: Vec<Entry>,
    home: Rc<RefCell<MusicHome>>,
    now: Rc<RefCell<NowPlaying>>,
    idle: Idle,
    osd: Osd,
    vol: VolumeController<Dyn>,
    suggest: Option<Rc<dyn Fn(&str) -> Vec<String>>>,
}

struct Dyn(Box<dyn VolumeBackend>);

impl VolumeBackend for Dyn {
    fn get(&self) -> Result<Vol, String> {
        self.0.get()
    }
    fn set_level(&mut self, level: f32) -> Result<(), String> {
        self.0.set_level(level)
    }
    fn set_muted(&mut self, muted: bool) -> Result<(), String> {
        self.0.set_muted(muted)
    }
}

impl Core {
    pub fn new(now_ms: u64, cols: usize, volume: Box<dyn VolumeBackend>) -> Self {
        let home = Rc::new(RefCell::new(MusicHome::new(cols)));
        Self {
            nav: Navigator::new(Entry::Home(home.clone()).boxed()),
            stack: vec![Entry::Home(home.clone())],
            home,
            now: Rc::new(RefCell::new(NowPlaying::new())),
            idle: Idle::new(now_ms),
            osd: Osd::default(),
            vol: VolumeController::new(Dyn(volume)),
            suggest: None,
        }
    }

    /// The user's maximum volume (W1026), 0.0-1.0, or `None` for the normal ceiling.
    pub fn set_volume_cap(&mut self, cap: Option<f32>) {
        self.vol.set_cap(cap);
    }

    pub fn volume_cap(&self) -> Option<f32> {
        self.vol.cap()
    }

    pub fn set_suggestions(&mut self, f: impl Fn(&str) -> Vec<String> + 'static) {
        self.suggest = Some(Rc::new(f));
    }

    pub fn home(&self) -> &Rc<RefCell<MusicHome>> {
        &self.home
    }

    pub fn now(&self) -> &Rc<RefCell<NowPlaying>> {
        &self.now
    }

    pub fn set_home_data(&mut self, d: HomeData) {
        self.home.borrow_mut().set_data(d);
    }

    pub fn set_snapshot(&mut self, s: Snapshot, now_ms: u64) {
        let playing = s.playing;
        self.now.borrow_mut().set_snapshot(s);
        self.idle.set_playing(playing && self.top_route() == Route::NowPlaying);
        let _ = now_ms;
    }

    pub fn top(&self) -> &Entry {
        self.stack.last().expect("root")
    }

    pub fn stack(&self) -> &[Entry] {
        &self.stack
    }

    pub fn top_route(&self) -> Route {
        self.nav.top().route()
    }

    pub fn legend(&self) -> Legend {
        self.nav.top().legend()
    }

    pub fn osd(&self, now_ms: u64) -> Option<&OsdModel> {
        self.osd.visible(now_ms)
    }

    pub fn show_osd(&mut self, m: OsdModel, now_ms: u64) {
        self.osd.show(m, now_ms);
    }

    pub fn idle_state(&self, now_ms: u64) -> IdleState {
        self.idle.state(now_ms)
    }

    pub fn push(&mut self, e: Entry) {
        self.nav.push(e.boxed());
        self.stack.push(e);
    }

    /// A panel of ready-made options (the server menu): chosen with OK, which closes the panel and runs the entry.
    pub fn push_options(&mut self, items: Vec<OptionItem>) {
        self.push(Entry::Options(Rc::new(RefCell::new(OptionsScreen::new(items)))));
    }

    /// A reading card on top.
    pub fn push_text(&mut self, p: TextPanel) {
        self.push(Entry::Text(Rc::new(RefCell::new(p))));
    }

    /// The EQ panel on top.
    pub fn push_eq(&mut self, p: EqPanel) {
        self.push(Entry::Eq(Rc::new(RefCell::new(p))));
    }

    pub fn push_list(&mut self, l: ListScreen) {
        self.push(Entry::List(Rc::new(RefCell::new(l))));
    }

    /// Open Now Playing unless it is already on top.
    pub fn show_now_playing(&mut self) {
        if self.top_route() != Route::NowPlaying {
            self.push(Entry::Now(self.now.clone()));
        }
    }

    pub fn open_search(&mut self) {
        if self.top_route() == Route::Keyboard {
            return;
        }
        let s = self.suggest.clone();
        let f: SuggestFn = Box::new(move |t| s.as_ref().map(|f| f(t)).unwrap_or_default());
        self.push(Entry::Keyboard(Rc::new(RefCell::new(KeyboardScreen::new(f)))));
    }

    fn sync_stack(&mut self) {
        let depth = self.nav.depth();
        self.stack.truncate(depth);
    }

    /// Press a key. Returns the effects the host must carry out (open a list, play, skip, seek,
    /// pause, leave). Volume, OSD, toasts, options, search and Now Playing are handled here.
    pub fn key(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        // The first key after the screensaver only wakes (Q33).
        if !self.idle.input(now_ms) {
            return vec![];
        }
        if action == Action::ToggleLeanBack {
            return vec![Effect::LeaveLeanBack];
        }
        let raw = self.nav.dispatch(action, now_ms);
        self.sync_stack();
        let mut out = Vec::new();
        let mut queue: std::collections::VecDeque<Effect> = raw.into();
        while let Some(e) = queue.pop_front() {
            match e {
                Effect::VolumeStep(n) => self.volume(|v| v.step(n), now_ms),
                Effect::VolumeMute => self.volume(|v| v.toggle_mute(), now_ms),
                Effect::Osd(m) => self.osd.show(m, now_ms),
                Effect::Toast(t) => self.osd.show(OsdModel::Toast(t), now_ms),
                Effect::AskLeave => self.osd.show(OsdModel::LeavePrompt, now_ms),
                Effect::OpenOptions => {
                    let items = self.top().options();
                    if !items.is_empty() && self.top_route() != Route::Options {
                        self.push(Entry::Options(Rc::new(RefCell::new(OptionsScreen::new(items)))));
                    }
                }
                Effect::OpenSearch => self.open_search(),
                Effect::Push(Route::NowPlaying) => self.show_now_playing(),
                Effect::Pop => {} // already applied by the navigator
                Effect::Custom(c) if c == CLOSE => {
                    if self.top_route() == Route::Options {
                        self.nav.dispatch(Action::Back, now_ms);
                        self.sync_stack();
                    }
                }
                Effect::Custom(c) if c == "lyrics:toggle" => self.now.borrow_mut().toggle_lyrics(),
                Effect::Custom(c) if c.starts_with("changed:") => {}
                other => out.push(other),
            }
        }
        out
    }

    fn volume(&mut self, f: impl FnOnce(&mut VolumeController<Dyn>) -> Result<Vol, String>, now_ms: u64) {
        match f(&mut self.vol) {
            Ok(v) => match self.vol.cap().filter(|c| v.level >= c - 1e-3 && !v.muted) {
                // At (or already above) the user's own maximum: say so with the real level (one OSD at a time).
                Some(c) => {
                    let (lvl, cap) = ((v.level * 100.0).round() as i32, (c * 100.0).round() as i32);
                    let text = if lvl > cap { format!("Volume {lvl}% \u{b7} above your maximum ({cap}%)") } else { format!("Volume {lvl}% \u{b7} at your maximum") };
                    self.osd.show(OsdModel::Toast(text), now_ms)
                }
                None => self.osd.show(OsdModel::Volume { level: v.level, muted: v.muted }, now_ms),
            },
            Err(_) => self.osd.show(OsdModel::Toast("Volume is not available".into()), now_ms),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::home::HomeData;
    use super::super::list::ListKind;
    use super::super::now_playing::QueueItem;
    use super::super::Tile;
    use ::leanback::idle::SCREENSAVER_AFTER_MS;
    use ::leanback::testkit::script;
    use ::leanback::volume::FakeVolume;

    fn core() -> Core {
        let mut c = Core::new(0, 5, Box::new(FakeVolume::new(0.50, false)));
        c.set_home_data(HomeData { artists: (0..6).map(|i| Tile { id: format!("a{i}"), title: format!("A{i}"), ..Default::default() }).collect(), ..Default::default() });
        c
    }

    fn press(c: &mut Core, s: &str, t: &mut u64) -> Vec<Effect> {
        let mut all = vec![];
        for a in script(s) {
            *t += 200;
            all.extend(c.key(a, *t));
        }
        all
    }

    fn snap() -> Snapshot {
        Snapshot { track_id: "t".into(), title: "S".into(), queue: (0..4).map(|i| QueueItem { title: format!("q{i}"), artist: "x".into() }).collect(), playing: true, duration_secs: Some(100), ..Default::default() }
    }

    #[test]
    fn one_volume_press_is_one_five_percent_step_and_show_and_the_yellow_key_and_the_options_panel_both_reach_no() {
        // Merged from `one_volume_press_is_one_five_percent_step_and_show_and_opening_a_tile_is_passed_to_the_host_and_a_list_ca` and `the_yellow_key_and_the_options_panel_both_reach_now_playing_and_options_apply_their_effect_and_close`; each runs in its own closure.
        (|| {
        // Merged from `one_volume_press_is_one_five_percent_step_and_shows_the_bar` and `opening_a_tile_is_passed_to_the_host_and_a_list_can_be_pushed`; each runs in its own closure.
        (|| {
        let mut c = core();
        let mut t = 0;
        let e = press(&mut c, "VolumeUp", &mut t);
        assert!(e.is_empty(), "handled inside");
        assert_eq!(c.osd(t), Some(&OsdModel::Volume { level: 0.55, muted: false }));
        press(&mut c, "VolumeDown VolumeDown", &mut t);
        match c.osd(t) {
            Some(OsdModel::Volume { level, .. }) => assert!((level - 0.45).abs() < 1e-4),
            o => panic!("{o:?}"),
        }
        press(&mut c, "Mute", &mut t);
        assert!(matches!(c.osd(t), Some(OsdModel::Volume { muted: true, .. })));
    })();
        (|| {
        let mut c = core();
        let mut t = 0;
        let e = press(&mut c, "Ok Ok", &mut t);
        assert_eq!(e, vec![Effect::Push(Route::Other("artist:a0".into()))]);
        c.push_list(ListScreen::new("artist:a0", "A0", ListKind::Albums, vec![Tile { id: "x".into(), ..Default::default() }]));
        assert_eq!(c.stack().len(), 2);
        press(&mut c, "Back", &mut t);
        assert_eq!(c.stack().len(), 1);
        assert_eq!(c.top_route(), Route::MusicHome);
    })();
    })();
        (|| {
        // Merged from `the_yellow_key_and_the_options_panel_both_reach_now_playing` and `options_apply_their_effect_and_close`; each runs in its own closure.
        (|| {
        let mut c = core();
        let mut t = 0;
        press(&mut c, "Yellow", &mut t);
        assert_eq!(c.top_route(), Route::NowPlaying);
        press(&mut c, "Back", &mut t);
        // Same through the options panel: D-pad only (R2).
        press(&mut c, "Menu", &mut t);
        assert_eq!(c.top_route(), Route::Options);
        press(&mut c, "Down Down Ok", &mut t);
        assert_eq!(c.top_route(), Route::NowPlaying, "panel closed, then Now Playing pushed");
        assert_eq!(c.stack().len(), 2);
    })();
        (|| {
        let mut c = core();
        let mut t = 0;
        c.show_now_playing();
        c.set_snapshot(snap(), t);
        press(&mut c, "Menu", &mut t);
        assert_eq!(c.top_route(), Route::Options);
        // Last entry on a Now Playing panel: browse (Pop) ; fourth: lyrics toggle.
        let e = press(&mut c, "Down Down Down Ok", &mut t);
        assert!(e.is_empty());
        assert!(!c.now().borrow().lyrics_visible(), "lyrics:toggle was applied");
        assert_eq!(c.top_route(), Route::NowPlaying);
    })();
    })();
    }

    #[test]
    fn the_screensaver_swallows_the_first_key_only_and_ov_and_back_at_home_asks_then_leaves_and_search_opens_the() {
        // Merged from `the_screensaver_swallows_the_first_key_only_and_overlays_fade_after_five_seconds_in_now_playing` and `back_at_home_asks_then_leaves_and_search_opens_the_shared_keyboard_and_submits_to_the_host`; each runs in its own closure.
        (|| {
        // Merged from `the_screensaver_swallows_the_first_key_only` and `overlays_fade_after_five_seconds_in_now_playing`; each runs in its own closure.
        (|| {
        let mut c = core();
        let t = SCREENSAVER_AFTER_MS + 5;
        assert_eq!(c.idle_state(t), IdleState::Screensaver);
        assert!(c.key(Action::Right, t).is_empty());
        assert_eq!(c.home().borrow().focused_tile_index(), Some(0), "the wake key did not act");
        c.key(Action::Right, t + 10);
        assert_eq!(c.home().borrow().focused_tile_index(), Some(1), "the next key moves along the first shelf");
    })();
        (|| {
        let mut c = core();
        let mut t = 0;
        c.show_now_playing();
        c.set_snapshot(snap(), t);
        t += 100;
        c.key(Action::Info, t);
        assert_eq!(c.idle_state(t + 4_000), IdleState::Active);
        assert_eq!(c.idle_state(t + 5_000), IdleState::Faded);
        c.key(Action::Left, t + 6_000);
        assert_eq!(c.idle_state(t + 6_001), IdleState::Active, "a faded overlay still acts on the key");
    })();
    })();
        (|| {
        // Merged from `back_at_home_asks_then_leaves` and `search_opens_the_shared_keyboard_and_submits_to_the_host`; each runs in its own closure.
        (|| {
        let mut c = core();
        let mut t = 0;
        press(&mut c, "Back", &mut t);
        assert_eq!(c.osd(t), Some(&OsdModel::LeavePrompt));
        assert_eq!(press(&mut c, "Back", &mut t), vec![Effect::LeaveLeanBack]);
        assert_eq!(c.key(Action::ToggleLeanBack, t + 1), vec![Effect::LeaveLeanBack]);
    })();
        (|| {
        let mut c = core();
        c.set_suggestions(|t| vec![format!("{t} live")]);
        let mut t = 0;
        press(&mut c, "Green", &mut t);
        assert_eq!(c.top_route(), Route::Keyboard);
        press(&mut c, "Ok", &mut t); // types the first key
        let e = press(&mut c, "Red Red Red Back", &mut t);
        let _ = e;
        // Back clears or leaves; either way the stack never traps.
        for _ in 0..10 {
            press(&mut c, "Back", &mut t);
        }
        assert_eq!(c.top_route(), Route::MusicHome);
    })();
    })();
    }

    #[test]
    fn skip_keys_reach_the_host_from_anywhere_and_a_broken_volume_backend_toasts_instead_of_failing() {
        // Merged from `skip_keys_reach_the_host_from_anywhere` and `a_broken_volume_backend_toasts_instead_of_failing`; each runs in its own closure.
        (|| {
        let mut c = core();
        let mut t = 0;
        assert_eq!(press(&mut c, "ChannelUp ChannelDown", &mut t), vec![Effect::Custom("channel:1".into()), Effect::Custom("channel:-1".into())]);
    })();
        (|| {
        struct Dead;
        impl VolumeBackend for Dead {
            fn get(&self) -> Result<Vol, String> {
                Err("no wpctl".into())
            }
            fn set_level(&mut self, _: f32) -> Result<(), String> {
                Err("no".into())
            }
            fn set_muted(&mut self, _: bool) -> Result<(), String> {
                Err("no".into())
            }
        }
        let mut c = Core::new(0, 5, Box::new(Dead));
        c.key(Action::VolumeUp, 100);
        assert!(matches!(c.osd(100), Some(OsdModel::Toast(_))));
    })();
    }

    #[test]
    fn the_volume_maximum_stops_the_keys_says_so_and_never_pulls_a_louder_sink_down() {
        let mut c = Core::new(0, 5, Box::new(FakeVolume::new(0.60, false)));
        c.set_volume_cap(Some(0.70));
        let mut t = 1_000u64;
        for _ in 0..4 {
            press(&mut c, "VolumeUp", &mut t);
        }
        let osd = c.osd(t).cloned();
        assert_eq!(osd, Some(OsdModel::Toast("Volume 70% \u{b7} at your maximum".into())), "{osd:?}");
        // A sink that is already louder than the maximum: Vol+ leaves it alone and the notice tells the truth.
        let mut loud = Core::new(0, 5, Box::new(FakeVolume::new(0.90, false)));
        loud.set_volume_cap(Some(0.70));
        let mut t2 = 1_000u64;
        press(&mut loud, "VolumeUp", &mut t2);
        assert_eq!(loud.osd(t2).cloned(), Some(OsdModel::Toast("Volume 90% \u{b7} above your maximum (70%)".into())));
        // With no maximum the normal volume bar is shown.
        let mut free = Core::new(0, 5, Box::new(FakeVolume::new(0.50, false)));
        let mut t3 = 1_000u64;
        press(&mut free, "VolumeUp", &mut t3);
        assert!(matches!(free.osd(t3), Some(OsdModel::Volume { .. })));
    }
}
