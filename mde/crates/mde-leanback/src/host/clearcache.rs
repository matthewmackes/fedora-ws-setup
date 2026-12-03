//! "Clear cached pictures and data" (W1173): empties the apps' own cache folders under `~/.cache`. Everything in them is
//! rebuilt on demand (artwork, the YouTube feed, lookups). Never touches anything outside the two named folders, never
//! follows a symlink out of them, and says how much it freed.

use std::path::{Path, PathBuf};

/// The folders that belong to the apps (relative to the cache home).
pub const FOLDERS: [&str; 2] = ["neighbourhood-video", "neighbourhood-music"];

/// Automatic-download subfolders only (Storage → Clear automatic downloads).
pub const AUTO_FOLDERS: [&str; 3] = [
    "neighbourhood-video/downloads",
    "neighbourhood-video/yt-cache",
    "neighbourhood-music/downloads",
];

fn size_of(p: &Path) -> u64 {
    let Ok(md) = std::fs::symlink_metadata(p) else { return 0 };
    if md.file_type().is_symlink() {
        0
    } else if md.is_dir() {
        std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| size_of(&e.path())).sum()).unwrap_or(0)
    } else {
        md.len()
    }
}

fn clear_listed(cache_home: &Path, folders: &[&str]) -> u64 {
    let mut freed = 0;
    for f in folders {
        let dir = cache_home.join(f);
        // A folder that is itself a symlink is not ours to empty.
        if std::fs::symlink_metadata(&dir).map(|m| !m.is_dir()).unwrap_or(true) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let n = size_of(&p);
            let md = std::fs::symlink_metadata(&p);
            let done = match md {
                Ok(m) if m.is_dir() => std::fs::remove_dir_all(&p).is_ok(),
                Ok(_) => std::fs::remove_file(&p).is_ok(),
                Err(_) => false,
            };
            if done {
                freed += n;
            }
        }
    }
    freed
}

/// Empty the contents of each app folder inside `cache_home` (the folders themselves stay). A symlink inside is unlinked,
/// not followed. Returns the bytes freed.
pub fn clear(cache_home: &Path) -> u64 {
    clear_listed(cache_home, &FOLDERS)
}

/// Empty only automatic-download folders (keeps artwork/feed caches).
pub fn clear_auto(cache_home: &Path) -> u64 {
    clear_listed(cache_home, &AUTO_FOLDERS)
}

pub fn cache_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
}

/// The message for the status line.
pub fn run() -> String {
    match cache_home() {
        Some(h) => format!("Cleared {}", crate::host::storagefacts::human(clear(&h))),
        None => "Could not find the cache folder".into(),
    }
}

/// Status-line message after clearing automatic downloads only.
pub fn run_clear_auto() -> String {
    match cache_home() {
        Some(h) => format!("Cleared {}", crate::host::storagefacts::human(clear_auto(&h))),
        None => "Could not find the cache folder".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_app_folders_are_emptied_symlinks_are_not_followed_and_the_size_is_reported() {
        let root = std::env::temp_dir().join(format!("mde-tv-clear-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (video, music, other, outside) = (root.join("neighbourhood-video"), root.join("neighbourhood-music"), root.join("something-else"), root.join("outside"));
        for d in [&video.join("art/sub"), &music, &other, &outside] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(video.join("a.json"), vec![0u8; 100]).unwrap();
        std::fs::write(video.join("art/sub/b.jpg"), vec![0u8; 400]).unwrap();
        std::fs::write(music.join("c"), vec![0u8; 50]).unwrap();
        std::fs::write(other.join("keep"), "mine").unwrap();
        std::fs::write(outside.join("precious"), "do not delete").unwrap();
        std::os::unix::fs::symlink(&outside, video.join("link-out")).unwrap();
        assert_eq!(clear(&root), 550, "files only; the link counts for nothing");
        assert!(video.is_dir() && music.is_dir(), "the folders stay");
        assert_eq!(std::fs::read_dir(&video).unwrap().count(), 0);
        assert!(other.join("keep").exists(), "other folders are not ours");
        assert!(outside.join("precious").exists(), "the link was unlinked, not followed");
        assert_eq!(clear(&root), 0, "nothing left to free");
        // An app folder that is itself a link is left alone.
        std::fs::remove_dir_all(&music).unwrap();
        std::os::unix::fs::symlink(&other, &music).unwrap();
        clear(&root);
        assert!(other.join("keep").exists());
        let _ = std::fs::remove_dir_all(root);
    }
}
