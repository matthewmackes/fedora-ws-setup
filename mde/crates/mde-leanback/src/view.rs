//! The thin GTK4 layer (feature `gtk`): installs the theme and draws the legend bar. Everything
//! with logic lives in the headless modules; this only renders their models.

use crate::metrics::Metrics;
use crate::screen::Legend;
use crate::theme;
use gtk4 as gtk;
use gtk::prelude::*;

/// Install the Lean Back CSS for a display at its current size. Call again when the output changes.
pub fn install_theme(display: &gtk::gdk::Display, m: &Metrics) -> gtk::CssProvider {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&theme::css_for(m, current_theme()));
    gtk::style_context_add_provider_for_display(display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 10);
    provider
}

/// Daytime or Evening for the local time now.
pub fn current_theme() -> theme::Theme {
    use gtk::glib;
    glib::DateTime::now_local().map(|t| theme::Theme::for_hour(t.hour() as u32)).unwrap_or(theme::Theme::Evening)
}

/// Switch an installed theme provider to `theme` (the daytime / evening change at dusk and dawn).
pub fn apply_theme(provider: &gtk::CssProvider, m: &Metrics, theme: theme::Theme) {
    provider.load_from_string(&theme::css_for(m, theme));
}

/// True unless the user turned animations off (`gtk-enable-animations`): the reduced-motion signal (W1136).
pub fn animations_enabled() -> bool {
    gtk::Settings::default().map(|s| s.is_gtk_enable_animations()).unwrap_or(true)
}

/// Install the motion rules (transitions, focus grow) for the current animation setting. Call after [`install_theme`].
pub fn install_motion(display: &gtk::gdk::Display) -> gtk::CssProvider {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&crate::motion::css(&crate::motion::Motion::for_animations(animations_enabled())));
    gtk::style_context_add_provider_for_display(display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 11);
    provider
}

/// A badge for a format brand: the shared badge look in the family's colours, with the family's open-theme symbolic icon in
/// front when the icon theme has it (otherwise text only).
pub fn brand_label(b: &crate::brand::Brand) -> gtk::Box {
    let badge = gtk::Box::new(gtk::Orientation::Horizontal, 3);
    for c in b.css_classes() {
        badge.add_css_class(c);
    }
    badge.set_valign(gtk::Align::Center);
    let icon = b.family.icon_name();
    if gtk::gdk::Display::default().is_some_and(|d| gtk::IconTheme::for_display(&d).has_icon(icon)) {
        let img = gtk::Image::from_icon_name(icon);
        img.set_pixel_size(12);
        badge.append(&img);
    }
    badge.append(&gtk::Label::new(Some(b.label)));
    badge
}

/// A row of badges (empty when there are none).
pub fn brand_row(brands: &[crate::brand::Brand]) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.set_halign(gtk::Align::Start);
    for b in brands {
        row.append(&brand_label(b));
    }
    row.set_visible(!brands.is_empty());
    row
}

/// Install the badge colours for a desktop window (the Lean Back theme already has them). Call once per display.
pub fn install_badge_theme(display: &gtk::gdk::Display) -> gtk::CssProvider {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&crate::brand::desktop_css());
    gtk::style_context_add_provider_for_display(display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    provider
}

/// Metrics for the monitor a window is on (falls back to 1080p).
/// Prefer mde-comp's published HDMI size on the appliance: GDK can report a tiny/wrong geometry
/// before xdg-output settles (we have seen 800×450 / 800×800 while HDMI is 1920×1080).
pub fn monitor_size(display: &gtk::gdk::Display) -> Option<(i32, i32)> {
    if let Some((w, h)) = output_size_from_runtime() {
        return Some((w, h));
    }
    let gdk = display
        .monitors()
        .item(0)
        .and_then(|o| o.downcast::<gtk::gdk::Monitor>().ok())
        .map(|m| m.geometry())
        .filter(|g| g.width() > 0 && g.height() > 0)
        .map(|g| (g.width(), g.height()));
    if let Some((w, h)) = gdk {
        if w >= 1280 && h >= 720 {
            return Some((w, h));
        }
    }
    // Settop: never open as a postage stamp when outputs.json is missing and GDK is wrong.
    if std::env::var("MDE_SESSION_PROFILE").as_deref() == Ok("settop") {
        return Some((1920, 1080));
    }
    gdk
}

/// `$XDG_RUNTIME_DIR/mde-outputs.json` written by mde-comp (`{"outputs":[{"width":1920,"height":1080,…}]}`).
pub fn output_size_from_runtime() -> Option<(i32, i32)> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    let path = std::path::PathBuf::from(dir).join("mde-outputs.json");
    let text = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let o = v.get("outputs")?.as_array()?.first()?;
    let w = o.get("width")?.as_u64()? as i32;
    let h = o.get("height")?.as_u64()? as i32;
    (w > 0 && h > 0).then_some((w, h))
}

pub fn metrics_for_display(display: &gtk::gdk::Display) -> Metrics {
    match monitor_size(display) {
        Some((w, h)) => Metrics::for_output(w, h),
        None => Metrics::default(),
    }
}

/// Map a GTK key to an [`Action`](crate::Action) (the one shared map; Video and Music both use it).
/// `ctrl` is whether Control is held. `text_focus` is true while a text field has focus: then the
/// keyboard Home key is left alone for editing. Ctrl+L and the remote's Home always toggle.
pub fn key_to_action(key: gtk::gdk::Key, ctrl: bool, text_focus: bool) -> Option<crate::Action> {
    key_to_action_with(key, ctrl, text_focus, &crate::keyover::KeyOverrides::new())
}

/// [`key_to_action`] with an app's override table consulted first (W1127). Ctrl combinations are never overridden.
pub fn key_to_action_with(key: gtk::gdk::Key, ctrl: bool, text_focus: bool, over: &crate::keyover::KeyOverrides) -> Option<crate::Action> {
    use crate::Action as A;
    use gtk::gdk::Key as K;
    if !ctrl {
        if let Some(name) = key.name() {
            if let Some(mapped) = over.lookup(name.as_str()) {
                return mapped;
            }
        }
    }
    if ctrl {
        // Media Center keyboard shortcuts (Ctrl [+ Shift] + letter): the same chords the remote sends in keyboard mode.
        // With Shift held GTK reports the upper-case letter.
        if let Some(ch) = key.to_unicode() {
            if let Some(action) = crate::mce::chord_action(ch.is_uppercase(), ch.to_ascii_lowercase()) {
                return Some(action);
            }
        }
        return match key {
            K::l | K::L => Some(A::ToggleLeanBack),
            _ => None,
        };
    }
    Some(match key {
        K::Up | K::KP_Up => A::Up,
        K::Down | K::KP_Down => A::Down,
        K::Left | K::KP_Left => A::Left,
        K::Right | K::KP_Right => A::Right,
        K::Return | K::KP_Enter | K::space => A::Ok,
        K::Escape | K::BackSpace | K::Back => A::Back,
        K::Home | K::HomePage => {
            if text_focus && key == K::Home {
                return None;
            }
            A::ToggleLeanBack
        }
        K::Menu | K::m | K::M => A::Menu,
        K::i | K::I => A::Info,
        K::g | K::G => A::Guide,
        K::slash | K::Search => A::Search,
        K::Page_Up => A::ChannelUp,
        K::Page_Down => A::ChannelDown,
        K::plus | K::equal | K::KP_Add | K::AudioRaiseVolume => A::VolumeUp,
        K::minus | K::KP_Subtract | K::AudioLowerVolume => A::VolumeDown,
        K::AudioMute => A::Mute,
        K::AudioPlay | K::AudioPause => A::PlayPause,
        K::AudioStop => A::Stop,
        K::AudioNext => A::Next,
        K::AudioPrev => A::Previous,
        K::AudioRewind => A::SeekBack,
        K::AudioForward => A::SeekForward,
        K::F1 => A::Red,
        K::F2 => A::Green,
        K::F3 => A::Yellow,
        K::F4 => A::Blue,
        K::_0 | K::KP_0 => A::Digit(0),
        K::_1 | K::KP_1 => A::Digit(1),
        K::_2 | K::KP_2 => A::Digit(2),
        K::_3 | K::KP_3 => A::Digit(3),
        K::_4 | K::KP_4 => A::Digit(4),
        K::_5 | K::KP_5 => A::Digit(5),
        K::_6 | K::KP_6 => A::Digit(6),
        K::_7 | K::KP_7 => A::Digit(7),
        K::_8 | K::KP_8 => A::Digit(8),
        K::_9 | K::KP_9 => A::Digit(9),
        // Everything else the Media Center layout names: F8/F9/F10 volume, Delete (Clear), the Windows key (Start), ...
        _ => return key.name().and_then(|n| crate::mce::key_action(n.as_str())),
    })
}

/// The bottom legend bar. Update it from the active screen's [`Legend`].
pub struct LegendBar {
    root: gtk::Box,
    items: [(gtk::Box, gtk::Label); 4],
}

impl LegendBar {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.add_css_class("lb-legend");
        root.set_halign(gtk::Align::Center);
        let make = |class: &str| {
            let item = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            item.add_css_class("lb-legend-item");
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.add_css_class("lb-key");
            dot.add_css_class(class);
            dot.set_valign(gtk::Align::Center);
            let label = gtk::Label::new(None);
            item.append(&dot);
            item.append(&label);
            root.append(&item);
            (item, label)
        };
        let items = [make("lb-key-red"), make("lb-key-green"), make("lb-key-yellow"), make("lb-key-blue")];
        Self { root, items }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Show only the keys the screen uses; hide the whole bar when none.
    pub fn set(&self, legend: &Legend) {
        let labels = [&legend.red, &legend.green, &legend.yellow, &legend.blue];
        for ((item, label), text) in self.items.iter().zip(labels) {
            item.set_visible(text.is_some());
            label.set_text(text.as_deref().unwrap_or(""));
        }
        self.root.set_visible(!legend.is_empty());
    }
}

impl Default for LegendBar {
    fn default() -> Self {
        Self::new()
    }
}

/// Test helper (public so Video and Music tests use it too). Run `f` on the one thread that owns GTK
/// for the whole test process. GTK is thread-affine and the
/// test harness gives every test its own thread, so tests must not call `gtk::init()` themselves:
/// they call `on_gtk(|| { ... })` instead. Returns `None` when there is no display (callers skip).
/// Widgets must not escape the closure.
pub fn on_gtk<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    use std::sync::{mpsc, Mutex, OnceLock};
    type Job = Box<dyn FnOnce() + Send>;
    static TX: OnceLock<Mutex<Option<mpsc::Sender<Job>>>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        let (ready_tx, ready_rx) = mpsc::channel::<bool>();
        std::thread::spawn(move || {
            let ok = gtk::init().is_ok();
            let _ = ready_tx.send(ok);
            if ok {
                while let Ok(job) = rx.recv() {
                    job();
                }
            }
        });
        Mutex::new(if ready_rx.recv().unwrap_or(false) { Some(tx) } else { None })
    });
    let tx = tx.lock().unwrap().clone()?;
    let (rtx, rrx) = mpsc::channel();
    tx.send(Box::new(move || {
        let _ = rtx.send(f());
    }))
    .ok()?;
    rrx.recv().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The CSS must parse cleanly in real GTK (a bad rule is only reported at load time).
    #[test]
    fn the_theme_css_parses_without_errors_and_the_shared_gtk_key_map_and_the_legend_bar_shows_only_used_keys() {
        // Merged from `the_theme_css_parses_without_errors_and_the_shared_gtk_key_map` and `the_legend_bar_shows_only_used_keys`; each runs in its own closure.
        (|| {
        // Merged from `the_theme_css_parses_without_errors` and `the_shared_gtk_key_map`; each runs in its own closure.
        (|| {
        let _ = on_gtk(|| {
            for (w, h) in [(1920, 1080), (3840, 2160), (1366, 768)] {
                let errors: Rc<RefCell<Vec<String>>> = Rc::default();
                let provider = gtk::CssProvider::new();
                let e = errors.clone();
                provider.connect_parsing_error(move |_, section, err| e.borrow_mut().push(format!("{section}: {err}")));
                provider.load_from_string(&theme::css(&Metrics::for_output(w, h)));
                assert!(errors.borrow().is_empty(), "{w}x{h}: {:?}", errors.borrow());
            }
        });
    })();
        (|| {
        use crate::Action as A;
        use gtk::gdk::Key as K;
        assert_eq!(key_to_action(K::l, true, false), Some(A::ToggleLeanBack));
        assert_eq!(key_to_action(K::Return, false, false), Some(A::Ok));
        assert_eq!(key_to_action(K::Escape, false, false), Some(A::Back));
        assert_eq!(key_to_action(K::_5, false, false), Some(A::Digit(5)));
        assert_eq!(key_to_action(K::Page_Up, false, false), Some(A::ChannelUp));
        assert_eq!(key_to_action(K::Home, false, false), Some(A::ToggleLeanBack));
        assert_eq!(key_to_action(K::Home, false, true), None, "Home edits text in a text field");
        assert_eq!(key_to_action(K::HomePage, false, true), Some(A::ToggleLeanBack), "the remote's Home always toggles");
        assert_eq!(key_to_action(K::q, false, false), None);
    })();
    })();
        (|| {
        let _ = on_gtk(|| {
            let bar = LegendBar::new();
            bar.set(&Legend { red: Some("Guide".into()), blue: Some("Settings".into()), ..Default::default() });
            assert!(bar.widget().is_visible());
            assert!(bar.items[0].0.is_visible() && !bar.items[1].0.is_visible() && !bar.items[2].0.is_visible() && bar.items[3].0.is_visible());
            bar.set(&Legend::default());
            assert!(!bar.widget().is_visible(), "no legend, no bar");
        });
    })();
    }

    /// When a display is configured the GTK tests must actually run, not silently skip.
    #[test]
    fn gtk_tests_really_run_when_a_display_exists() {
        if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return;
        }
        assert_eq!(on_gtk(|| 7), Some(7), "a display is set but GTK could not start");
    }
}

/// A Material icon drawn at `px` pixels in `colour` (W1087); an empty image if the SVG loader is missing.
pub fn material_icon(name: &str, colour: &str, px: i32) -> gtk::Image {
    let img = gtk::Image::new();
    img.set_pixel_size(px);
    if let Some(svg) = crate::material::svg(name, colour) {
        let stream = gtk::gio::MemoryInputStream::from_bytes(&gtk::glib::Bytes::from_owned(svg.into_bytes()));
        if let Ok(pb) = gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale(&stream, px * 2, px * 2, true, gtk::gio::Cancellable::NONE) {
            img.set_paintable(Some(&gtk::gdk::Texture::for_pixbuf(&pb)));
        }
    }
    img
}

#[cfg(test)]
mod mce_keys_tests {
    use super::*;
    use crate::mce::BUTTONS;
    use gtk::gdk::Key;

    /// The keyboard path (GTK) must give every button its action, through every key name and chord the table lists.
    #[test]
    fn the_keyboard_follows_the_media_center_layout() {
        let mut tested: Vec<&str> = Vec::new();
        for b in BUTTONS {
            for name in b.keys {
                // Some `XF86...` names only exist at runtime (the keyboard layer supplies them); test every name GTK knows.
                let Some(key) = Key::from_name(*name) else { continue };
                tested.push(*name);
                assert_eq!(key_to_action(key, false, false), Some(b.action), "{} via key {name}", b.name);
            }
            if let Some((shift, letter)) = b.chord {
                let ch = if shift { letter.to_ascii_uppercase() } else { letter };
                let key = Key::from_name(ch.to_string().as_str()).unwrap_or_else(|| panic!("no key for {ch}"));
                assert_eq!(key_to_action(key, true, false), Some(b.action), "{} via Ctrl{}+{letter}", b.name, if shift { "+Shift" } else { "" });
            }
        }
        // The essential keys must all be known to GTK and tested: the test cannot quietly skip the important ones.
        for must in ["F8", "F9", "F10", "Delete", "Super_L", "Super_R", "BackSpace", "Escape", "Return", "Up", "Down", "Left", "Right", "F1", "F4"] {
            assert!(tested.contains(&must), "{must} was not exercised");
        }
        // Ctrl+L still toggles Lean Back, and an unlisted chord does nothing.
        assert_eq!(key_to_action(Key::l, true, false), Some(crate::Action::ToggleLeanBack));
        assert_eq!(key_to_action(Key::x, true, false), None);
    }
}

