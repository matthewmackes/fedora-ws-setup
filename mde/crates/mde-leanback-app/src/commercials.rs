//! Classic commercials that cover the wait while a video loads: a library of short public-domain spots (Prelinger Archives, from
//! the Internet Archive) kept on disk by `tools/fetch-commercials.py`, played from local files so they start at once.

use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Commercial {
    pub id: String,
    pub title: String,
    pub seconds: u32,
    pub file: String,
}

/// Where the library lives (override with `MDE_COMMERCIALS_DIR`).
pub fn dir() -> PathBuf {
    std::env::var_os("MDE_COMMERCIALS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/var/lib/mde-media/commercials"))
}

/// The commercials whose files are really there.
pub fn library_in(dir: &std::path::Path) -> Vec<Commercial> {
    let list: Vec<Commercial> = std::fs::read_to_string(dir.join("index.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    list.into_iter().filter(|c| dir.join(&c.file).is_file()).collect()
}

pub fn library() -> Vec<Commercial> {
    library_in(&dir())
}

static RECENT: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A commercial that was not one of the last few played (so a run of loads never repeats an ad), and the file it plays from.
pub fn pick() -> Option<(Commercial, PathBuf)> {
    pick_from(&dir(), &library(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1))
}

pub fn pick_from(dir: &std::path::Path, lib: &[Commercial], seed: u64) -> Option<(Commercial, PathBuf)> {
    if lib.is_empty() {
        return None;
    }
    let mut recent = RECENT.lock().ok()?;
    let keep = (lib.len() / 2).min(20);
    let fresh: Vec<&Commercial> = lib.iter().filter(|c| !recent.contains(&c.id)).collect();
    let pool: Vec<&Commercial> = if fresh.is_empty() { lib.iter().collect() } else { fresh };
    // xorshift: enough to vary the pick.
    let mut x = seed | 1;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    let chosen = pool[(x % pool.len() as u64) as usize].clone();
    recent.push(chosen.id.clone());
    while recent.len() > keep {
        recent.remove(0);
    }
    let path = dir.join(&chosen.file);
    Some((chosen, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(n: usize) -> (PathBuf, Vec<Commercial>) {
        let dir = std::env::temp_dir().join(format!("mde-commercials-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let list: Vec<serde_json::Value> = (0..n).map(|i| serde_json::json!({"id": format!("a{i}"), "title": format!("Ad {i}"), "seconds": 60, "file": format!("a{i}.mp4")})).collect();
        for i in 0..n {
            if i != 2 {
                std::fs::write(dir.join(format!("a{i}.mp4")), b"x").unwrap();
            }
        }
        std::fs::write(dir.join("index.json"), serde_json::to_string(&list).unwrap()).unwrap();
        (dir.clone(), library_in(&dir))
    }

    #[test]
    fn the_library_lists_only_ads_whose_files_exist() {
        let (_, lib) = make(5);
        assert_eq!(lib.len(), 4);
        assert!(lib.iter().all(|c| c.id != "a2"));
    }

    #[test]
    fn picks_do_not_repeat_until_the_library_has_been_used_and_an_empty_library_gives_none() {
        let (dir, lib) = make(40);
        RECENT.lock().unwrap().clear();
        let mut seen = std::collections::HashSet::new();
        for i in 0..20u64 {
            let (c, path) = pick_from(&dir, &lib, i * 7919 + 13).unwrap();
            assert!(path.is_file());
            assert!(seen.insert(c.id), "an ad repeated within the first 20 picks");
        }
        assert!(pick_from(&dir, &[], 1).is_none());
    }
}
