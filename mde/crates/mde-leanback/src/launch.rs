//! Start the sibling app in Lean Back (W880), shared by Video and Music.
//!
//! Contract: the other app is started as `<binary> --leanback`; a second launch of an app that is already running
//! reaches that instance (its GApplication forwards the flag) instead of opening another window; the launching app
//! keeps running; a missing binary is reported (for a toast), never a crash. The host asks for a launch with the
//! `Effect::Custom` string from [`App::effect_key`] (`launch:video`, `launch:music`).

use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum App {
    Video,
    Music,
}

impl App {
    pub const ALL: [App; 2] = [App::Video, App::Music];

    pub fn binary(self) -> &'static str {
        match self {
            App::Video => "neighbourhood-video",
            App::Music => "neighbourhood-music",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            App::Video => "Video",
            App::Music => "Music",
        }
    }

    /// The `Effect::Custom` string that asks the host to launch this app.
    pub fn effect_key(self) -> &'static str {
        match self {
            App::Video => "launch:video",
            App::Music => "launch:music",
        }
    }

    pub fn from_effect_key(key: &str) -> Option<Self> {
        App::ALL.into_iter().find(|a| a.effect_key() == key)
    }

    /// Program and arguments to run.
    pub fn command(self) -> (&'static str, [&'static str; 1]) {
        (self.binary(), ["--leanback"])
    }
}

/// The extra arguments that open one item, from a route key like `youtube:watch:dQw4w9WgXcQ`. Only a plain 11-character
/// YouTube video id is accepted today (Video's own `--open-youtube` takes nothing else); anything else is `None` and the app
/// just opens normally. Music has no deep link yet.
pub fn deep_link_args(app: App, route_key: &str) -> Option<Vec<String>> {
    match (app, route_key.strip_prefix("youtube:watch:")) {
        (App::Video, Some(id)) if id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') => Some(vec!["--open-youtube".into(), id.into()]),
        _ => None,
    }
}

/// The `Effect::Custom` string that asks the host to launch `app` on one item: `launch:video:youtube:watch:<id>`.
pub fn deep_link_key(app: App, route_key: &str) -> Option<String> {
    deep_link_args(app, route_key).map(|_| format!("{}:{route_key}", app.effect_key()))
}

/// Split a `launch:<app>:<route>` key back into the app and its deep-link arguments.
pub fn from_deep_link_key(key: &str) -> Option<(App, Vec<String>)> {
    App::ALL.into_iter().find_map(|a| {
        let rest = key.strip_prefix(a.effect_key())?.strip_prefix(':')?;
        deep_link_args(a, rest).map(|args| (a, args))
    })
}

/// Start `app` with extra arguments (after `--leanback`), detached.
pub fn launch_with(app: App, extra: &[String]) -> Result<(), String> {
    let (prog, args) = app.command();
    Command::new(prog)
        .args(args)
        .args(extra)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|mut child| {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        })
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { format!("Neighbourhood {} is not installed", app.label()) } else { format!("Could not open Neighbourhood {}: {e}", app.label()) })
}

/// Start `app` detached. The error is a sentence for a toast.
pub fn launch(app: App) -> Result<(), String> {
    let (prog, args) = app.command();
    Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|mut child| {
            // Reap it in the background so it never lingers as a zombie.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        })
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { format!("Neighbourhood {} is not installed", app.label()) } else { format!("Could not open Neighbourhood {}: {e}", app.label()) })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_youtube_route_becomes_video_deep_link_arguments_and_round_trips_through_the_effect_key() {
        let key = deep_link_key(App::Video, "youtube:watch:dQw4w9WgXcQ").unwrap();
        assert_eq!(key, "launch:video:youtube:watch:dQw4w9WgXcQ");
        assert_eq!(from_deep_link_key(&key), Some((App::Video, vec!["--open-youtube".to_string(), "dQw4w9WgXcQ".to_string()])));
        // Nothing else rides along.
        for bad in ["youtube:watch:short", "youtube:watch:dQw4w9WgXcQ;x", "youtube:playlist:PL1234567890", "jellyfin:h:1", "file:/x", "youtube:watch:"] {
            assert_eq!(deep_link_key(App::Video, bad), None, "{bad}");
        }
        assert_eq!(deep_link_key(App::Music, "youtube:watch:dQw4w9WgXcQ"), None, "Music has no deep link");
        assert_eq!(from_deep_link_key("launch:video"), None, "the plain launch key is not a deep link");
        assert_eq!(from_deep_link_key("launch:video:youtube:watch:bad"), None);
    }

    use super::*;

    #[test]
    fn each_app_starts_in_lean_back_and_keys_round_trip_and_the_two_keys_differ() {
        // Merged from `each_app_starts_in_lean_back_and_keys_round_trip` and `the_two_keys_differ`; each runs in its own closure.
        (|| {
        for a in App::ALL {
            assert_eq!(a.command().1, ["--leanback"]);
            assert_eq!(App::from_effect_key(a.effect_key()), Some(a));
            assert!(a.binary().starts_with("neighbourhood-"));
        }
        assert_eq!(App::from_effect_key("launch:other"), None);
        assert_eq!(App::from_effect_key("launch:rm -rf"), None);
        assert_eq!(App::from_effect_key(""), None);
    })();
        (|| {
        assert_ne!(App::Video.effect_key(), App::Music.effect_key());
    })();
    }
}
