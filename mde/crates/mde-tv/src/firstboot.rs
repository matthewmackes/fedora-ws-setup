//! First boot (W1191): until the owner has finished setting the TV up, Home offers a "Set up this TV" entry that opens
//! Settings (network, name, PIN are all there). "Finish setup" on the System page writes a marker file and the entry goes
//! away. The marker lives next to the other per-user files and is never created by anything but that row.

use std::path::{Path, PathBuf};

pub fn marker_path() -> Option<PathBuf> {
    leanback::keymap_file::config_dir().map(|c| c.join(leanback::keymap_file::DIR).join("setup-done"))
}

pub fn is_done_at(p: &Path) -> bool {
    p.is_file()
}

pub fn mark_done_at(p: &Path) -> std::io::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(p, b"done\n")
}

/// With no resolvable config directory there is nowhere to remember it: treat setup as done so the entry never nags.
pub fn is_done() -> bool {
    marker_path().map(|p| is_done_at(&p)).unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_is_absent_until_written_and_writing_twice_is_fine() {
        let d = std::env::temp_dir().join(format!("mde-tv-fb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("sub/setup-done");
        assert!(!is_done_at(&p));
        mark_done_at(&p).unwrap();
        assert!(is_done_at(&p));
        mark_done_at(&p).unwrap();
        assert!(!is_done_at(&d), "a directory is not the marker");
        let _ = std::fs::remove_dir_all(d);
    }
}
