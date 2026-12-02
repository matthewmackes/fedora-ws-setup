//! One remap file for every Lean Back app (W1126): `~/.config/mde-leanback/keymap.json`.
//!
//! Before this, Music and the shared evdev reader used `neighbourhood-leanback/keymap.json` and Video used
//! `neighbourhood-video/leanback-keys.json`, so a remapped button worked in one app and not the other.
//! [`migrate`] merges whichever legacy files exist into the new file once. The legacy files are left in
//! place (never deleted); once the new file exists it alone is read. Pure: the config directory is an
//! argument, so every case is tested without touching the real home directory.

use crate::action::KeyMap;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

pub const DIR: &str = "mde-leanback";
pub const FILE: &str = "keymap.json";

/// `$XDG_CONFIG_HOME`, else `~/.config`.
pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

pub fn canonical_path(cfg: &Path) -> PathBuf {
    cfg.join(DIR).join(FILE)
}

/// The older files, most shared first. On a conflict the earlier file wins.
pub fn legacy_paths(cfg: &Path) -> [PathBuf; 2] {
    [cfg.join("neighbourhood-leanback").join("keymap.json"), cfg.join("neighbourhood-video").join("leanback-keys.json")]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Migration {
    /// The new file already exists: nothing was read or changed.
    AlreadyUnified,
    /// No new file and no legacy file: defaults apply.
    NothingToMigrate,
    Migrated {
        /// Legacy files whose entries went into the new file.
        from: Vec<PathBuf>,
        entries: usize,
        /// The same key mapped to different actions in two files; the earlier file won.
        conflicts: usize,
        /// Legacy files that were not valid and were ignored (never merged).
        skipped: Vec<PathBuf>,
    },
}

/// Create the unified file from the legacy ones if it does not exist yet. Idempotent.
pub fn migrate(cfg: &Path) -> io::Result<Migration> {
    let target = canonical_path(cfg);
    if target.exists() {
        return Ok(Migration::AlreadyUnified);
    }
    let mut merged: BTreeMap<String, String> = BTreeMap::new();
    let (mut from, mut skipped, mut conflicts) = (Vec::new(), Vec::new(), 0usize);
    for path in legacy_paths(cfg) {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        // Validate exactly as the readers do, so only a file that works today is carried over.
        if KeyMap::from_json(&text).is_err() {
            skipped.push(path);
            continue;
        }
        let Ok(raw) = serde_json::from_str::<BTreeMap<String, String>>(&text) else {
            skipped.push(path);
            continue;
        };
        for (code, action) in raw {
            match merged.get(&code) {
                Some(existing) if *existing != action => conflicts += 1,
                Some(_) => {}
                None => {
                    merged.insert(code, action);
                }
            }
        }
        from.push(path);
    }
    if from.is_empty() && skipped.is_empty() {
        return Ok(Migration::NothingToMigrate);
    }
    if from.is_empty() {
        // Only broken legacy files: write nothing, so defaults apply and the files can still be fixed by hand.
        return Ok(Migration::Migrated { from, entries: 0, conflicts, skipped });
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(&merged).map_err(io::Error::other)?;
    let tmp = target.with_extension("json.tmp");
    std::fs::write(&tmp, json + "\n")?;
    std::fs::rename(&tmp, &target)?;
    Ok(Migration::Migrated { entries: merged.len(), from, conflicts, skipped })
}

/// [`migrate`] on the real config directory; a failure is reported on stderr and never stops the app
/// (the remote keeps its defaults).
pub fn migrate_default() {
    let Some(cfg) = config_dir() else { return };
    match migrate(&cfg) {
        Ok(Migration::Migrated { from, entries, conflicts, skipped }) => {
            eprintln!("leanback: unified the remap file ({entries} keys from {} file(s), {conflicts} conflict(s), {} skipped)", from.len(), skipped.len());
        }
        Ok(_) => {}
        Err(e) => eprintln!("leanback: could not unify the remap file: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("leanback-keymap-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn put(cfg: &Path, rel: &str, text: &str) {
        let p = cfg.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn read_unified(cfg: &Path) -> BTreeMap<String, String> {
        serde_json::from_str(&std::fs::read_to_string(canonical_path(cfg)).unwrap()).unwrap()
    }

    #[test]
    fn paths_are_where_the_apps_expect_them() {
        let c = Path::new("/c");
        assert_eq!(canonical_path(c), Path::new("/c/mde-leanback/keymap.json"));
        let l = legacy_paths(c);
        assert_eq!(l[0], Path::new("/c/neighbourhood-leanback/keymap.json"));
        assert_eq!(l[1], Path::new("/c/neighbourhood-video/leanback-keys.json"));
    }

    #[test]
    fn neither_file_means_nothing_to_do_and_nothing_is_created() {
        let c = dir("none");
        assert_eq!(migrate(&c).unwrap(), Migration::NothingToMigrate);
        assert!(!canonical_path(&c).exists());
        let _ = std::fs::remove_dir_all(c);
    }

    #[test]
    fn the_shared_file_alone_is_carried_over() {
        let c = dir("shared");
        put(&c, "neighbourhood-leanback/keymap.json", r#"{"402":"Next","158":"None"}"#);
        let m = migrate(&c).unwrap();
        assert!(matches!(m, Migration::Migrated { entries: 2, conflicts: 0, .. }), "{m:?}");
        assert_eq!(read_unified(&c)["402"], "Next");
        assert_eq!(KeyMap::from_json(&std::fs::read_to_string(canonical_path(&c)).unwrap()).unwrap().map(158), None);
        let _ = std::fs::remove_dir_all(c);
    }

    #[test]
    fn the_video_file_alone_is_carried_over() {
        let c = dir("video");
        put(&c, "neighbourhood-video/leanback-keys.json", r#"{"30":"Search"}"#);
        assert!(matches!(migrate(&c).unwrap(), Migration::Migrated { entries: 1, .. }));
        assert_eq!(read_unified(&c)["30"], "Search");
        let _ = std::fs::remove_dir_all(c);
    }

    #[test]
    fn both_files_merge_and_the_shared_one_wins_a_conflict() {
        let c = dir("both");
        put(&c, "neighbourhood-leanback/keymap.json", r#"{"402":"Next","30":"Search"}"#);
        put(&c, "neighbourhood-video/leanback-keys.json", r#"{"402":"Previous","31":"Info","30":"Search"}"#);
        match migrate(&c).unwrap() {
            Migration::Migrated { entries, conflicts, from, skipped } => {
                assert_eq!((entries, conflicts, from.len(), skipped.len()), (3, 1, 2, 0));
            }
            other => panic!("{other:?}"),
        }
        let u = read_unified(&c);
        assert_eq!((u["402"].as_str(), u["31"].as_str(), u["30"].as_str()), ("Next", "Info", "Search"));
        let _ = std::fs::remove_dir_all(c);
    }

    #[test]
    fn a_broken_file_is_skipped_and_the_good_one_still_migrates() {
        let c = dir("broken");
        put(&c, "neighbourhood-leanback/keymap.json", "not json");
        put(&c, "neighbourhood-video/leanback-keys.json", r#"{"30":"Search"}"#);
        match migrate(&c).unwrap() {
            Migration::Migrated { entries, skipped, from, .. } => assert_eq!((entries, skipped.len(), from.len()), (1, 1, 1)),
            other => panic!("{other:?}"),
        }
        // A file with an unknown action name is just as invalid as bad JSON (it never worked).
        let c2 = dir("badaction");
        put(&c2, "neighbourhood-leanback/keymap.json", r#"{"1":"Sideways"}"#);
        assert!(matches!(migrate(&c2).unwrap(), Migration::Migrated { entries: 0, .. }));
        assert!(!canonical_path(&c2).exists(), "only broken legacy files: nothing written");
        let _ = std::fs::remove_dir_all(c);
        let _ = std::fs::remove_dir_all(c2);
    }

    #[test]
    fn it_runs_once_leaves_the_old_files_and_never_overwrites_the_new_one() {
        let c = dir("once");
        put(&c, "neighbourhood-leanback/keymap.json", r#"{"402":"Next"}"#);
        migrate(&c).unwrap();
        // The user edits the unified file; a later run must not touch it.
        std::fs::write(canonical_path(&c), r#"{"402":"Stop"}"#).unwrap();
        assert_eq!(migrate(&c).unwrap(), Migration::AlreadyUnified);
        assert_eq!(read_unified(&c)["402"], "Stop");
        assert!(legacy_paths(&c)[0].exists(), "legacy file is kept");
        assert!(!canonical_path(&c).with_extension("json.tmp").exists(), "no temp file left behind");
        let _ = std::fs::remove_dir_all(c);
    }
}
