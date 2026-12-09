//! Carbon icons (IBM Carbon Design System, Apache-2.0) for the menu, cards and key hints: small, single-colour, drawn in the
//! accent amber, with the New / In Progress / Watched ones in their status colours. The SVGs are compiled in; each is recoloured
//! by setting `fill` on its root and written once to the runtime directory, where GTK loads it.

use gtk4 as gtk;
use std::path::PathBuf;

macro_rules! icons {
    ($($variant:ident => $file:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Icon { $($variant),* }
        impl Icon {
            pub const ALL: &'static [Icon] = &[$(Icon::$variant),*];
            fn svg(self) -> &'static str {
                match self { $(Icon::$variant => include_str!(concat!("../assets/icons/", $file, ".svg"))),* }
            }
            fn slug(self) -> &'static str {
                match self { $(Icon::$variant => $file),* }
            }
        }
    };
}

icons! {
    Search => "vs-search",
    Video => "video",
    Playlist => "vs-playlist",
    Broadcast => "rss",
    Tv => "tv",
    Streaming => "airplay",
    Bell => "notification",
    Youtube => "logo--youtube",
    Music => "vs-music",
    Radio => "radio",
    Microphone => "microphone",
    Weather => "partly-cloudy",
    Settings => "vs-settings",
    Power => "power",
    Home => "home",
    Info => "vs-info",
    New => "notification--new",
    InProgress => "time--filled",
    Watched => "checkmark--filled",
    Play => "vs-play",
    Pause => "vs-pause",
    Stop => "vs-stop",
    Star => "star--filled",
    Earth => "earth",
    Calendar => "calendar",
    Download => "vs-download",
    Network => "network--3",
    List => "list",
    Recent => "recently-viewed",
    Education => "education",
    Bookmark => "vs-bookmark",
    Queued => "vs-queue-list",
    SkipBack => "vs-previous",
    SkipForward => "vs-next",
    Rewind => "vs-fast-backward",
    Forward => "vs-fast-forward",
    Back => "vs-arrow-left",
    Maximize => "vs-fullscreen",
    Bluetooth => "bluetooth",
    BluetoothOff => "bluetooth--off",
    Gamepad => "game--console",
    Headphones => "headphones",
    Keyboard => "keyboard",
    Phone => "phone",
    Laptop => "laptop",
    Speaker => "volume--up",
    Add => "add",
    Warning => "warning--filled",
    Renew => "renew",
    Trash => "trash-can",
    RemoteControl => "bt-remote",
    Mouse => "bt-mouse",
}

/// The icon for a rail or menu entry, by its label.
pub fn for_label(label: &str) -> Option<Icon> {
    let l = label.trim().to_lowercase();
    Some(match l.as_str() {
        "search" => Icon::Search,
        "movies" | "video" => Icon::Video,
        "tv" => Icon::Tv,
        "live tv" | "live" | "streaming" => Icon::Streaming,
        "youtube" => Icon::Youtube,
        "music" => Icon::Music,
        "radio" | "digital radio" => Icon::Radio,
        "podcasts" => Icon::Microphone,
        "wny now" | "weather" => Icon::Weather,
        "settings" => Icon::Settings,
        "power" => Icon::Power,
        "home" => Icon::Home,
        "set up this tv" => Icon::Info,
        "bookmarks" => Icon::Bookmark,
        _ => return None,
    })
}

/// The status icons, drawn in the status colours.
pub fn for_status(status: leanback::status::CardStatus) -> Option<Icon> {
    use leanback::status::CardStatus as S;
    match status {
        S::None => None,
        S::New => Some(Icon::New),
        S::InProgress(_) => Some(Icon::InProgress),
        S::Watched => Some(Icon::Watched),
    }
}

/// The SVG with its colour set (`color` like "#ff9a1f").
pub fn coloured_svg(icon: Icon, color: &str) -> String {
    // Some sets draw with `currentColor`: that becomes the colour. A root element that sets its own `fill` (a set whose paths carry
    // their own colour) must not get a second one.
    let svg = icon.svg().replace("currentColor", color);
    let root_has_fill = svg.find("<svg").and_then(|i| svg[i..].find('>').map(|e| svg[i..i + e].contains(" fill="))).unwrap_or(false);
    match svg.find("<svg") {
        Some(i) if !root_has_fill => format!("{}<svg fill=\"{color}\"{}", &svg[..i], &svg[i + 4..]),
        _ => svg,
    }
}

fn dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("mde-leanback-icons")
}

/// The file GTK loads for an icon in a colour; written the first time it is asked for.
pub fn file(icon: Icon, color: &str) -> Option<PathBuf> {
    let path = dir().join(format!("{}-{}.svg", icon.slug(), color.trim_start_matches('#')));
    if !path.exists() {
        std::fs::create_dir_all(dir()).ok()?;
        std::fs::write(&path, coloured_svg(icon, color)).ok()?;
    }
    Some(path)
}

/// An icon as a widget, exactly `px` square, in `color`. (An image with a fixed pixel size, not a picture: an SVG has no size of
/// its own and a picture would claim a large natural width.)
pub fn picture(icon: Icon, px: i32, color: &str) -> gtk::Image {
    use gtk::prelude::*;
    let img = match file(icon, color) {
        Some(f) => gtk::Image::from_file(f),
        None => gtk::Image::new(),
    };
    img.set_pixel_size(px);
    img.set_halign(gtk::Align::Center);
    img.set_valign(gtk::Align::Center);
    img.set_hexpand(false);
    img
}

/// The accent colour icons are drawn in.
pub const ACCENT: &str = leanback::theme::ACCENT;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_a_real_svg_that_can_be_recoloured() {
        for icon in Icon::ALL {
            let s = coloured_svg(*icon, "#ff9a1f");
            assert!(s.contains("#ff9a1f") && !s.contains("currentColor") && s.contains("viewBox=\"0 0 32 32\"") && (s.contains("<path") || s.contains("<rect") || s.contains("<polygon")), "{icon:?}");
            assert_eq!(s.matches(" fill=").count() >= 1, true);
            let root = &s[s.find("<svg").unwrap()..];
            let root = &root[..root.find('>').unwrap()];
            assert_eq!(root.matches(" fill=").count(), 1, "one fill on the root: {icon:?}");
        }
    }

    #[test]
    fn rail_labels_map_to_their_icons_and_unknown_ones_have_none() {
        assert_eq!(for_label("Movies"), Some(Icon::Video));
        assert_eq!(for_label("  YouTube "), Some(Icon::Youtube));
        assert_eq!(for_label("Live TV"), Some(Icon::Streaming));
        assert_eq!(for_label("TV"), Some(Icon::Tv));
        assert_eq!(for_label("Podcasts"), Some(Icon::Microphone));
        assert_eq!(for_label("Something else"), None);
        use leanback::status::CardStatus as S;
        assert_eq!((for_status(S::None), for_status(S::New), for_status(S::InProgress(5)), for_status(S::Watched)), (None, Some(Icon::New), Some(Icon::InProgress), Some(Icon::Watched)));
    }
}
