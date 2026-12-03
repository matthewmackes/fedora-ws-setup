//! Boot hand-off (W1124b): Plymouth keeps the splash on screen until `mde-tv` has drawn its first
//! frame, then `plymouth quit --retain-splash` leaves the last splash image up until the window covers it,
//! so firmware, splash and Home look like one continuous picture. Off unless the session asks for it
//! (`MDE_TV_PLYMOUTH=1`, set by `mde-settop-session`), so a development run never touches Plymouth.

use std::process::{Command, Stdio};

pub const ENV: &str = "MDE_TV_PLYMOUTH";

pub fn enabled(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Program and arguments, kept in one place so the test pins the exact command.
pub fn quit_command() -> (&'static str, [&'static str; 2]) {
    ("plymouth", ["quit", "--retain-splash"])
}

/// Run the quit once, detached. A missing plymouth (not running, or not installed) is not an error.
pub fn quit_splash_if_enabled() -> bool {
    if !enabled(std::env::var(ENV).ok().as_deref()) {
        return false;
    }
    let (prog, args) = quit_command();
    Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|mut c| {
            std::thread::spawn(move || {
                let _ = c.wait();
            });
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_off_unless_the_session_turns_it_on() {
        assert!(!enabled(None));
        assert!(!enabled(Some("")));
        assert!(!enabled(Some("0")));
        assert!(!enabled(Some("yes")));
        assert!(enabled(Some("1")));
    }

    #[test]
    fn the_command_keeps_the_splash_image() {
        assert_eq!(quit_command(), ("plymouth", ["quit", "--retain-splash"]));
    }
}
