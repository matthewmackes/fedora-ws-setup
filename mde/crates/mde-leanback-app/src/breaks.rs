//! What plays between media: the MBO station ident, then one nature clip (public-domain / CC0 hi-def footage with a music bed),
//! kept on disk by `tools/fetch-nature.py` and played from local files so it starts at once. The viewer can skip a clip, and
//! Settings > Display > "Nature clips between videos" switches the whole thing off.

use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Nature {
    pub id: String,
    pub title: String,
    pub seconds: f64,
    pub file: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Transition {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub seconds: f64,
    pub file: String,
}

/// The kinds of clip in a break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ident,
    Nature,
}

/// One thing to play in a break.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub title: String,
    pub path: PathBuf,
}

/// Are between-media clips on? Yes unless the owner switched them off in Settings.
pub fn enabled() -> bool {
    leanback::host::rowprefs::nature_breaks_on(&leanback::host::rowprefs::load())
}

/// Where the nature library lives (override with `MDE_NATURE_DIR`).
pub fn nature_dir() -> PathBuf {
    std::env::var_os("MDE_NATURE_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/var/lib/mde-media/nature"))
}

/// Where the station idents live (override with `MDE_TRANSITIONS_DIR`).
pub fn transitions_dir() -> PathBuf {
    std::env::var_os("MDE_TRANSITIONS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/var/lib/mde-media/transitions"))
}

/// The nature clips whose files are really there.
pub fn nature_in(dir: &std::path::Path) -> Vec<Nature> {
    let list: Vec<Nature> = std::fs::read_to_string(dir.join("index.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    list.into_iter().filter(|c| dir.join(&c.file).is_file()).collect()
}

pub fn nature_library() -> Vec<Nature> {
    nature_in(&nature_dir())
}

/// The idents whose files are really there (only the `ident` kind is used).
pub fn transitions_in(dir: &std::path::Path) -> Vec<Transition> {
    let list: Vec<Transition> = std::fs::read_to_string(dir.join("index.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    list.into_iter().filter(|t| t.kind == "ident" && dir.join(&t.file).is_file()).collect()
}

fn mix(seed: u64) -> u64 {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    x
}

static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A nature clip not yet shown in this cycle: every clip plays once before any repeats.
pub fn pick_nature(dir: &std::path::Path, lib: &[Nature], seed: u64) -> Option<Item> {
    if lib.is_empty() {
        return None;
    }
    let mut seen = SEEN.lock().ok()?;
    seen.retain(|id| lib.iter().any(|c| &c.id == id));
    let mut pool: Vec<&Nature> = lib.iter().filter(|c| !seen.contains(&c.id)).collect();
    if pool.is_empty() {
        seen.clear();
        pool = lib.iter().collect();
    }
    let c = pool[(mix(seed) % pool.len() as u64) as usize];
    seen.push(c.id.clone());
    Some(Item { kind: Kind::Nature, title: c.title.clone(), path: dir.join(&c.file) })
}

/// The station ident, varied by `seed`.
pub fn pick_ident(dir: &std::path::Path, lib: &[Transition], seed: u64) -> Option<Item> {
    if lib.is_empty() {
        return None;
    }
    let t = &lib[(mix(seed) % lib.len() as u64) as usize];
    Some(Item { kind: Kind::Ident, title: t.title.clone(), path: dir.join(&t.file) })
}

/// A break between media: the ident, then one nature clip. Whatever is missing from the libraries is left out.
pub fn plan_break(tr_dir: &std::path::Path, tr: &[Transition], nat_dir: &std::path::Path, nat: &[Nature], seed: u64) -> Vec<Item> {
    [pick_ident(tr_dir, tr, seed), pick_nature(nat_dir, nat, seed + 1)].into_iter().flatten().collect()
}

/// A channel change: the ident only, so the picture is not kept waiting.
pub fn plan_channel_change(tr_dir: &std::path::Path, tr: &[Transition], seed: u64) -> Vec<Item> {
    pick_ident(tr_dir, tr, seed).into_iter().collect()
}

/// A stretch of the MBO Nature channel: an ident, then nature clips, planned again when it runs out.
pub fn plan_channel(tr_dir: &std::path::Path, tr: &[Transition], nat_dir: &std::path::Path, nat: &[Nature], seed: u64) -> Vec<Item> {
    let mut out: Vec<Item> = pick_ident(tr_dir, tr, seed).into_iter().collect();
    out.extend((0..8u64).filter_map(|i| pick_nature(nat_dir, nat, seed + 10 + i)));
    out
}

/// Fetch the first 24 MB of a stream in the background while a clip plays, so the server has the file open and warm and the
/// connection is established when the player asks. Best effort: it fails quietly and never blocks the UI.
pub fn warm_up(url: &str) {
    if !url.starts_with("http") {
        return;
    }
    let url = url.to_string();
    std::thread::spawn(move || {
        let _ = std::process::Command::new("curl")
            .args(["-s", "-o", "/dev/null", "--max-time", "45", "-r", "0-25165823", &url])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    });
}

pub fn seed_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static LOCK: Mutex<()> = Mutex::new(());
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    fn unique(prefix: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("{prefix}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn make_nature(n: usize) -> (PathBuf, Vec<Nature>) {
        let dir = unique("mde-nature");
        let list: Vec<serde_json::Value> = (0..n).map(|i| serde_json::json!({"id": format!("n{i}"), "title": format!("Nature {i}"), "seconds": 30.0, "file": format!("n{i}.mp4")})).collect();
        for i in 0..n {
            if i != 2 {
                std::fs::write(dir.join(format!("n{i}.mp4")), b"x").unwrap();
            }
        }
        std::fs::write(dir.join("index.json"), serde_json::to_string(&list).unwrap()).unwrap();
        (dir.clone(), nature_in(&dir))
    }

    fn make_idents() -> (PathBuf, Vec<Transition>) {
        let dir = unique("mde-idents");
        let mut list = Vec::new();
        for kind in ["ident", "stinger"] {
            for n in 0..3 {
                let file = format!("{kind}-{n}.mp4");
                std::fs::write(dir.join(&file), b"x").unwrap();
                list.push(serde_json::json!({"id": format!("{kind}-{n}"), "kind": kind, "title": format!("{kind} {n}"), "seconds": 3.0, "file": file}));
            }
        }
        std::fs::write(dir.join("index.json"), serde_json::to_string(&list).unwrap()).unwrap();
        (dir.clone(), transitions_in(&dir))
    }

    #[test]
    fn the_library_lists_only_clips_whose_files_exist() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (_, lib) = make_nature(5);
        assert_eq!(lib.len(), 4);
        assert!(lib.iter().all(|c| c.id != "n2"));
    }

    #[test]
    fn every_clip_plays_once_before_any_repeats() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (dir, lib) = make_nature(9);
        SEEN.lock().unwrap().clear();
        let mut seen = std::collections::HashSet::new();
        for i in 0..lib.len() as u64 {
            let it = pick_nature(&dir, &lib, i * 7919 + 13).unwrap();
            assert!(it.path.is_file());
            assert!(seen.insert(it.title), "a clip repeated before the cycle finished");
        }
        assert!(pick_nature(&dir, &lib, 1).is_some(), "a new cycle starts");
        assert!(pick_nature(&dir, &[], 1).is_none());
    }

    #[test]
    fn a_break_is_an_ident_then_one_nature_clip_and_only_idents_are_used() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (nd, nat) = make_nature(6);
        let (td, tr) = make_idents();
        assert_eq!(tr.len(), 3, "stingers and other kinds are ignored");
        let plan = plan_break(&td, &tr, &nd, &nat, 5);
        assert_eq!(plan.iter().map(|i| i.kind).collect::<Vec<_>>(), [Kind::Ident, Kind::Nature]);
        assert!(plan.iter().all(|i| i.path.is_file()));
        assert_eq!(plan_channel_change(&td, &tr, 5).iter().map(|i| i.kind).collect::<Vec<_>>(), [Kind::Ident]);
    }

    #[test]
    fn missing_libraries_leave_their_parts_out_and_never_fail() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (nd, nat) = make_nature(5);
        let (td, _) = make_idents();
        assert_eq!(plan_break(&td, &[], &nd, &nat, 1).iter().map(|i| i.kind).collect::<Vec<_>>(), [Kind::Nature]);
        assert!(plan_break(&td, &[], &nd, &[], 1).is_empty());
        assert!(plan_channel_change(&td, &[], 1).is_empty());
    }

    #[test]
    fn the_channel_stretch_opens_with_an_ident_then_nature() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (nd, nat) = make_nature(20);
        let (td, tr) = make_idents();
        let plan = plan_channel(&td, &tr, &nd, &nat, 9);
        assert_eq!(plan[0].kind, Kind::Ident);
        assert_eq!(plan.iter().filter(|i| i.kind == Kind::Nature).count(), 8);
    }
}
