//! W880 (Video side): start the sibling app in Lean Back from the shared Home. A second launch of an app that is
//! already running reaches that instance (both apps forward `--leanback` through their GApplication command line).

use std::process::{Command, Stdio};

/// `Effect::Custom` key -> (program, args).
pub fn command_for(effect: &str) -> Option<(&'static str, [&'static str; 1])> {
    match effect.strip_prefix("launch:")? {
        "music" => Some(("neighbourhood-music", ["--leanback"])),
        _ => None,
    }
}

/// Start it detached. Returns a message for a toast when it could not be started.
pub fn launch(effect: &str) -> Result<(), String> {
    let (prog, args) = command_for(effect).ok_or_else(|| "Unknown app".to_string())?;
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
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { format!("{prog} is not installed") } else { format!("Could not start {prog}: {e}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_apps_launch_and_always_in_lean_back() {
        assert_eq!(command_for("launch:music"), Some(("neighbourhood-music", ["--leanback"])));
        assert_eq!(command_for("launch:video"), None, "Video does not launch itself");
        assert_eq!(command_for("launch:rm -rf"), None);
        assert_eq!(command_for("tune:1"), None);
    }

    #[test]
    fn an_unknown_app_is_an_error_not_a_panic() {
        assert!(launch("launch:zzz").is_err());
        assert!(launch("").is_err());
    }
}
