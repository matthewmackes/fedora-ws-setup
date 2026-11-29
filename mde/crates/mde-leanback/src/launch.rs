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
