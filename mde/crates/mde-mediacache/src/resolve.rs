//! Playback resolution (W1187): "local copy, else stream". Pure over an [`Index`] and the file system, so Video and Music
//! ask the same question and get the same answer, and the Home "On this box" shelf and the offline rail filter use the
//! same set.
//!
//! Rules:
//! - a copy is used only if its file is still there with the size the index recorded (a half-deleted or truncated file is
//!   never played);
//! - when the server is reachable and reports a different version, the copy is stale: stream (the scheduler refreshes it);
//! - when the server cannot be asked (offline), the stored copy is played whatever its version;
//! - a copy the server no longer has is still a copy: it plays (it was kept because it is pinned or recent).

use crate::index::{Entry, Index, IndexError};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// Play this file.
    Local { path: PathBuf, entry_key: String },
    /// Stream from the server; the reason is shown in Diagnostics, never to the viewer.
    Stream(Why),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    NotCached,
    FileMissing,
    SizeMismatch,
    /// The server has a newer version than the stored copy.
    Stale,
}

/// Resolve one item. `server_version` is the server's current version of the item, or `None` when the server cannot be
/// asked (offline). `root` is the cache volume's root: index paths are relative to it, an absolute path is used as is.
pub fn resolve(index: &Index, root: &Path, server_id: &str, item_id: &str, server_version: Option<&str>) -> Result<Resolution, IndexError> {
    let mut best: Option<Entry> = None;
    for e in index.all()?.into_iter().filter(|e| e.server_id == server_id && e.item_id == item_id) {
        // Prefer the copy with the newest version match, then the biggest (highest quality) one.
        let fresher = |a: &Entry, b: &Entry| (Some(a.version.as_str()) == server_version, a.size) > (Some(b.version.as_str()) == server_version, b.size);
        if best.as_ref().map_or(true, |b| fresher(&e, b)) {
            best = Some(e);
        }
    }
    let Some(e) = best else { return Ok(Resolution::Stream(Why::NotCached)) };
    let path = if Path::new(&e.path).is_absolute() { PathBuf::from(&e.path) } else { root.join(&e.path) };
    match std::fs::metadata(&path) {
        Err(_) => return Ok(Resolution::Stream(Why::FileMissing)),
        Ok(m) if !m.is_file() => return Ok(Resolution::Stream(Why::FileMissing)),
        Ok(m) if m.len() != e.size => return Ok(Resolution::Stream(Why::SizeMismatch)),
        Ok(_) => {}
    }
    if let Some(v) = server_version {
        if v != e.version {
            return Ok(Resolution::Stream(Why::Stale));
        }
    }
    Ok(Resolution::Local { path, entry_key: e.key })
}

/// Every (server, item) that has a usable stored copy: what the "On this box" badge, the Home shelf and the offline rail
/// filter draw from. Entries whose file is gone or the wrong size are left out.
pub fn on_this_box(index: &Index, root: &Path) -> Result<HashSet<(String, String)>, IndexError> {
    let mut out = HashSet::new();
    for e in index.all()? {
        let path = if Path::new(&e.path).is_absolute() { PathBuf::from(&e.path) } else { root.join(&e.path) };
        if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == e.size) {
            out.insert((e.server_id, e.item_id));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evict::Class;

    fn entry(server: &str, item: &str, version: &str, path: &str, size: u64) -> Entry {
        Entry {
            key: format!("{server}:{item}:{version}"),
            server_id: server.into(),
            item_id: item.into(),
            version: version.into(),
            quality: "original".into(),
            path: path.into(),
            size,
            sha256: String::new(),
            added_ms: 1,
            last_played_ms: None,
            pinned: false,
            finished: false,
            class: Class::Auto,
            policy: "test".into(),
            server_removed: false,
        }
    }

    fn setup(name: &str) -> (PathBuf, Index) {
        let dir = std::env::temp_dir().join(format!("mc-resolve-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("objects")).unwrap();
        (dir, Index::open_in_memory().unwrap())
    }

    #[test]
    fn a_stored_matching_copy_plays_locally_and_everything_else_streams_for_a_stated_reason() {
        let (dir, idx) = setup("basic");
        std::fs::write(dir.join("objects/a.mkv"), vec![0u8; 10]).unwrap();
        idx.upsert(&entry("jf", "a", "v1", "objects/a.mkv", 10)).unwrap();
        assert_eq!(resolve(&idx, &dir, "jf", "a", Some("v1")).unwrap(), Resolution::Local { path: dir.join("objects/a.mkv"), entry_key: "jf:a:v1".into() });
        assert_eq!(resolve(&idx, &dir, "jf", "nope", Some("v1")).unwrap(), Resolution::Stream(Why::NotCached));
        assert_eq!(resolve(&idx, &dir, "other", "a", Some("v1")).unwrap(), Resolution::Stream(Why::NotCached), "same item id on another server is a different item");
        assert_eq!(resolve(&idx, &dir, "jf", "a", Some("v2")).unwrap(), Resolution::Stream(Why::Stale));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn offline_plays_the_stored_copy_whatever_its_version() {
        let (dir, idx) = setup("offline");
        std::fs::write(dir.join("objects/a.mkv"), vec![0u8; 10]).unwrap();
        idx.upsert(&entry("jf", "a", "v1", "objects/a.mkv", 10)).unwrap();
        assert!(matches!(resolve(&idx, &dir, "jf", "a", None).unwrap(), Resolution::Local { .. }), "the server cannot be asked: play what is stored");
        let mut gone = entry("jf", "b", "v1", "objects/b.mkv", 10);
        gone.server_removed = true;
        std::fs::write(dir.join("objects/b.mkv"), vec![0u8; 10]).unwrap();
        idx.upsert(&gone).unwrap();
        assert!(matches!(resolve(&idx, &dir, "jf", "b", Some("v1")).unwrap(), Resolution::Local { .. }), "a copy the server dropped still plays");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_or_truncated_file_is_never_played() {
        let (dir, idx) = setup("broken");
        idx.upsert(&entry("jf", "m", "v1", "objects/m.mkv", 10)).unwrap();
        assert_eq!(resolve(&idx, &dir, "jf", "m", None).unwrap(), Resolution::Stream(Why::FileMissing));
        std::fs::write(dir.join("objects/m.mkv"), vec![0u8; 4]).unwrap();
        assert_eq!(resolve(&idx, &dir, "jf", "m", None).unwrap(), Resolution::Stream(Why::SizeMismatch), "a half-written copy");
        std::fs::create_dir_all(dir.join("objects/d.mkv")).unwrap();
        idx.upsert(&entry("jf", "d", "v1", "objects/d.mkv", 10)).unwrap();
        assert_eq!(resolve(&idx, &dir, "jf", "d", None).unwrap(), Resolution::Stream(Why::FileMissing), "a directory is not a file");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn with_two_stored_qualities_the_one_matching_the_server_version_wins_then_the_bigger() {
        let (dir, idx) = setup("two");
        for (n, sz) in [("old", 8usize), ("new_small", 5), ("new_big", 9)] {
            std::fs::write(dir.join(format!("objects/{n}")), vec![0u8; sz]).unwrap();
        }
        let mut a = entry("jf", "x", "v1", "objects/old", 8);
        a.key = "k-old".into();
        let mut b = entry("jf", "x", "v2", "objects/new_small", 5);
        b.key = "k-new-small".into();
        let mut c = entry("jf", "x", "v2", "objects/new_big", 9);
        c.key = "k-new-big".into();
        for e in [&a, &b, &c] {
            idx.upsert(e).unwrap();
        }
        match resolve(&idx, &dir, "jf", "x", Some("v2")).unwrap() {
            Resolution::Local { entry_key, .. } => assert_eq!(entry_key, "k-new-big"),
            r => panic!("{r:?}"),
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_on_this_box_set_lists_only_usable_copies() {
        let (dir, idx) = setup("set");
        std::fs::write(dir.join("objects/ok"), vec![0u8; 3]).unwrap();
        std::fs::write(dir.join("objects/short"), vec![0u8; 1]).unwrap();
        idx.upsert(&entry("jf", "ok", "v", "objects/ok", 3)).unwrap();
        idx.upsert(&entry("jf", "short", "v", "objects/short", 3)).unwrap();
        idx.upsert(&entry("jf", "missing", "v", "objects/missing", 3)).unwrap();
        let s = on_this_box(&idx, &dir).unwrap();
        assert_eq!(s.len(), 1);
        assert!(s.contains(&("jf".to_string(), "ok".to_string())));
        let _ = std::fs::remove_dir_all(dir);
    }
}
