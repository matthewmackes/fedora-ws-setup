//! What the Apps page shows (W1173): whether each app is installed. Video and Music ship in the same release as MDE
//! TV itself, so an installed app is reported with that version; the apps are never started just to ask them.

use std::path::Path;

/// True when `program` is an executable file in one of the directories of `path_var` (a `PATH`-style string).
pub fn on_path(program: &str, path_var: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path_var.split(':').filter(|d| !d.is_empty()).any(|d| {
        let p = Path::new(d).join(program);
        std::fs::metadata(&p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    })
}

/// The text for the page: the release version when installed, else empty (the page then says "Not installed").
pub fn version_if_installed(program: &str, path_var: &str, release: &str) -> String {
    if on_path(program, path_var) { release.to_string() } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn an_executable_file_on_the_path_counts_and_a_plain_file_or_a_missing_one_does_not() {
        let dir = std::env::temp_dir().join(format!("mde-tv-apps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("neighbourhood-video");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.join("neighbourhood-music"), "data").unwrap(); // not executable
        std::fs::create_dir_all(dir.join("dir-not-file")).unwrap();
        let path = format!("/nonexistent::{}", dir.display());
        assert!(on_path("neighbourhood-video", &path));
        assert!(!on_path("neighbourhood-music", &path), "not executable");
        assert!(!on_path("dir-not-file", &path), "a directory is not a program");
        assert!(!on_path("absent", &path) && !on_path("neighbourhood-video", ""));
        assert_eq!(version_if_installed("neighbourhood-video", &path, "2026.0.0"), "2026.0.0");
        assert_eq!(version_if_installed("neighbourhood-music", &path, "2026.0.0"), "");
        let _ = std::fs::remove_dir_all(dir);
    }
}
