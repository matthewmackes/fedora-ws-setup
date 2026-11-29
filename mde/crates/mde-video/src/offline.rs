//! Offline library (W785/W787): items downloaded from a server, stored as
//! `<root>/<id>/media.<ext>` plus `item.json` (the item as the server described it), so the app can list
//! and play them with the network off.

use crate::downloads::safe_name;
use crate::model::*;
use anyhow::Result;
use std::path::{Path, PathBuf};

/// Backend id given to items loaded from disk, so nothing reports progress to a server for them.
pub const BACKEND_ID: &str = "offline";

#[derive(Debug, Clone, PartialEq)]
pub struct Downloaded {
    pub item: Item,
    pub file: PathBuf,
    pub bytes: u64,
    /// Unix seconds the file was finished.
    pub at: i64,
}

pub fn entry_dir(root: &Path, id: &str) -> PathBuf {
    root.join(safe_name(id))
}

/// Where the media file for `id` is saved (extension from the server's container, else mkv).
pub fn media_path(root: &Path, id: &str, container: Option<&str>) -> PathBuf {
    let ext = container.map(|c| c.split(',').next().unwrap_or("mkv").trim().to_lowercase()).filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or_else(|| "mkv".into());
    entry_dir(root, id).join(format!("media.{ext}"))
}

/// Remember how the server described the item (written before the download starts, so an interrupted
/// download can still be shown and resumed).
pub fn save_meta(root: &Path, item: &Item) -> Result<()> {
    let d = entry_dir(root, &item.id);
    std::fs::create_dir_all(&d)?;
    std::fs::write(d.join("item.json"), serde_json::to_vec_pretty(item)?)?;
    Ok(())
}

/// Every completed download under `root`, newest first. Entries with only a `.part` file, no metadata,
/// or unreadable metadata are skipped.
pub fn scan(root: &Path) -> Vec<Downloaded> {
    let mut out: Vec<Downloaded> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let dir = e.path();
            let item: Item = serde_json::from_slice(&std::fs::read(dir.join("item.json")).ok()?).ok()?;
            let file = std::fs::read_dir(&dir).ok()?.flatten().map(|f| f.path()).find(|p| p.file_stem().is_some_and(|s| s == "media") && p.extension().is_some_and(|x| x != "part"))?;
            let md = std::fs::metadata(&file).ok()?;
            let at = md.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
            Some(Downloaded { item, file, bytes: md.len(), at })
        })
        .collect();
    out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.item.title.cmp(&b.item.title)));
    out
}

pub fn is_downloaded(root: &Path, id: &str) -> bool {
    scan_one(root, id).is_some()
}

pub fn scan_one(root: &Path, id: &str) -> Option<Downloaded> {
    scan(root).into_iter().find(|d| d.item.id == id)
}

/// Remove a download (media, metadata and any partial file).
pub fn delete(root: &Path, id: &str) -> Result<()> {
    let d = entry_dir(root, id);
    // Only ever delete a direct child of the downloads folder.
    anyhow::ensure!(d.parent() == Some(root) && d != root, "refusing to delete outside the downloads folder");
    if d.exists() {
        std::fs::remove_dir_all(d)?;
    }
    Ok(())
}

/// A playback plan for a file on disk: direct play, no server involved.
pub fn plan_for(d: &Downloaded) -> PlaybackPlan {
    PlaybackPlan {
        item_id: d.item.id.clone(),
        media_source_id: d.item.id.clone(),
        method: PlayMethod::DirectPlay,
        url: format!("file://{}", d.file.display()),
        audio_url: None,
        container: d.file.extension().map(|e| e.to_string_lossy().to_string()),
        play_session_id: String::new(),
        audio: vec![],
        subtitles: vec![],
        runtime_secs: d.item.runtime_secs,
        transcode_reasons: vec![],
    }
}

/// The item as shown in the Downloads shelf: same data, but owned by the offline backend.
pub fn offline_item(d: &Downloaded) -> Item {
    Item { backend_id: BACKEND_ID.into(), ..d.item.clone() }
}

/// Total bytes used by completed downloads.
pub fn used_bytes(root: &Path) -> u64 {
    scan(root).iter().map(|d| d.bytes).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, title: &str) -> Item {
        Item { id: id.into(), title: title.into(), kind: ItemKind::Movie, runtime_secs: Some(100), ..Default::default() }
    }

    #[test]
    fn a_finished_download_is_listed_and_playable_from_disk_and_partial_and_broken_entries_are_skipped() {
        // Merged from `a_finished_download_is_listed_and_playable_from_disk` and `partial_and_broken_entries_are_skipped`; each runs in its own closure.
        (|| {
        let d = tempfile::tempdir().unwrap();
        save_meta(d.path(), &item("abc", "Sintel")).unwrap();
        assert!(scan(d.path()).is_empty(), "metadata alone (nothing downloaded yet) is not a download");
        std::fs::write(media_path(d.path(), "abc", Some("mkv,webm")), b"0123456789").unwrap();
        let all = scan(d.path());
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].item.title.as_str(), all[0].bytes), ("Sintel", 10));
        assert!(is_downloaded(d.path(), "abc") && !is_downloaded(d.path(), "zzz"));
        let plan = plan_for(&all[0]);
        assert!(plan.url.starts_with("file:///") && plan.url.ends_with("/media.mkv") && plan.method == PlayMethod::DirectPlay);
        assert_eq!(offline_item(&all[0]).backend_id, BACKEND_ID, "never reports to a server");
        assert_eq!(used_bytes(d.path()), 10);
    })();
        (|| {
        let d = tempfile::tempdir().unwrap();
        save_meta(d.path(), &item("half", "Half")).unwrap();
        std::fs::write(entry_dir(d.path(), "half").join("media.part"), b"xx").unwrap();
        std::fs::create_dir_all(entry_dir(d.path(), "nometa")).unwrap();
        std::fs::write(entry_dir(d.path(), "nometa").join("media.mkv"), b"x").unwrap();
        std::fs::create_dir_all(entry_dir(d.path(), "junk")).unwrap();
        std::fs::write(entry_dir(d.path(), "junk").join("item.json"), b"not json").unwrap();
        std::fs::write(entry_dir(d.path(), "junk").join("media.mkv"), b"x").unwrap();
        assert!(scan(d.path()).is_empty());
        assert!(scan(&d.path().join("missing")).is_empty(), "no folder yet is just empty");
    })();
    }

    #[test]
    fn extensions_are_sanitised_and_newest_comes_first_and_delete_removes_only_that_download_and_never_escapes() {
        // Merged from `extensions_are_sanitised_and_newest_comes_first` and `delete_removes_only_that_download_and_never_escapes`; each runs in its own closure.
        (|| {
        let r = Path::new("/r");
        assert_eq!(media_path(r, "a", Some("MP4,m4v")).file_name().unwrap(), "media.mp4");
        assert_eq!(media_path(r, "a", Some("../../x")).file_name().unwrap(), "media.mkv", "a hostile container name cannot escape");
        assert_eq!(media_path(r, "a", None).file_name().unwrap(), "media.mkv");
        let d = tempfile::tempdir().unwrap();
        for (id, t) in [("a", "A"), ("b", "B")] {
            save_meta(d.path(), &item(id, t)).unwrap();
            std::fs::write(media_path(d.path(), id, None), b"x").unwrap();
        }
        let f = std::fs::File::options().write(true).open(media_path(d.path(), "a", None)).unwrap();
        f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60)).unwrap();
        assert_eq!(scan(d.path()).iter().map(|x| x.item.id.as_str()).collect::<Vec<_>>(), vec!["a", "b"]);
    })();
        (|| {
        let d = tempfile::tempdir().unwrap();
        for id in ["a", "b"] {
            save_meta(d.path(), &item(id, id)).unwrap();
            std::fs::write(media_path(d.path(), id, None), b"x").unwrap();
        }
        delete(d.path(), "a").unwrap();
        assert!(!is_downloaded(d.path(), "a") && is_downloaded(d.path(), "b"));
        delete(d.path(), "never-there").unwrap();
        // safe_name turns separators into underscores, so a hostile id stays inside the folder.
        std::fs::write(d.path().join("keep.txt"), b"k").unwrap();
        delete(d.path(), "../keep.txt").unwrap();
        assert!(d.path().join("keep.txt").exists());
    })();
    }
}
