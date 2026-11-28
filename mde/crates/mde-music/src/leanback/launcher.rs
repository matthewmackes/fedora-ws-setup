//! Lean Back launcher (W880): switch from Music to the sibling app, which opens in its own Lean
//! Back mode through the `--leanback` flag. The contract, shared with Neighbourhood Video:
//!
//! * the other app is started as `<binary> --leanback`; if it is already running, the second
//!   launch forwards to the running instance (GApplication `leanback` action) instead of starting
//!   another, so repeated switching never piles up windows;
//! * the launching app keeps running (Music keeps playing); Back/Home in the other app follow its
//!   own rules (Home toggles out of Lean Back to its desktop view, never quits);
//! * a missing binary is reported as a toast, never a crash.

use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Video,
}

impl Target {
    pub fn binary(self) -> &'static str {
        match self {
            Target::Video => "neighbourhood-video",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Target::Video => "Video",
        }
    }

    /// The `Effect::Custom` string that asks the host to launch this app.
    pub fn effect_key(self) -> &'static str {
        match self {
            Target::Video => "launch:video",
        }
    }

    pub fn from_effect_key(key: &str) -> Option<Self> {
        match key {
            "launch:video" => Some(Target::Video),
            _ => None,
        }
    }

    /// Program and arguments to run.
    pub fn command(self) -> (&'static str, [&'static str; 1]) {
        (self.binary(), ["--leanback"])
    }
}

/// Start the app in Lean Back. Returns a message for a toast when it could not be started.
pub fn launch(t: Target) -> Result<(), String> {
    let (prog, args) = t.command();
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
        .map_err(|e| format!("Could not open {}: {e}", t.label()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_is_started_with_the_leanback_flag() {
        assert_eq!(Target::Video.command(), ("neighbourhood-video", ["--leanback"]));
    }

    #[test]
    fn effect_key_round_trips() {
        let t = Target::Video;
        assert_eq!(Target::from_effect_key(t.effect_key()), Some(t));
        assert_eq!(Target::from_effect_key("launch:other"), None);
    }
}
