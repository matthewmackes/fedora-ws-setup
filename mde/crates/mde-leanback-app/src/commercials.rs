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

// ------------------------------------------------------------------------------------------------ transitions ---

/// The kinds of clip that make up a break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Commercial,
    Ident,
    Bumper,
    Interstitial,
    Eyecatch,
    Stinger,
}

impl Kind {
    fn folder(self) -> &'static str {
        match self {
            Kind::Commercial => "",
            Kind::Ident => "ident",
            Kind::Bumper => "bumper",
            Kind::Interstitial => "interstitial",
            Kind::Eyecatch => "eyecatch",
            Kind::Stinger => "stinger",
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Transition {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub seconds: f64,
    pub file: String,
}

/// One thing to play in a break.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub title: String,
    pub path: PathBuf,
}

/// Where the transitions live (override with `MDE_TRANSITIONS_DIR`).
pub fn transitions_dir() -> PathBuf {
    std::env::var_os("MDE_TRANSITIONS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/var/lib/mde-media/transitions"))
}

pub fn transitions_in(dir: &std::path::Path) -> Vec<Transition> {
    let list: Vec<Transition> = std::fs::read_to_string(dir.join("index.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    list.into_iter().filter(|t| dir.join(&t.file).is_file()).collect()
}

fn mix(seed: u64) -> u64 {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    x
}

/// One transition of this kind, varied by `seed`.
pub fn pick_transition(dir: &std::path::Path, lib: &[Transition], kind: Kind, seed: u64) -> Option<Item> {
    let of_kind: Vec<&Transition> = lib.iter().filter(|t| t.kind == kind.folder()).collect();
    if of_kind.is_empty() {
        return None;
    }
    let t = of_kind[(mix(seed) % of_kind.len() as u64) as usize];
    Some(Item { kind, title: t.title.clone(), path: dir.join(&t.file) })
}

fn ad_item(dir: &std::path::Path, lib: &[Commercial], seed: u64) -> Option<Item> {
    pick_from(dir, lib, seed).map(|(c, path)| Item { kind: Kind::Commercial, title: c.title, path })
}

/// The start of a break while a video loads, in running order: ident, bumper, a commercial, an interstitial, a commercial. Whatever
/// is missing from the libraries is left out.
pub fn plan_intro(ad_dir: &std::path::Path, ads: &[Commercial], tr_dir: &std::path::Path, tr: &[Transition], seed: u64) -> Vec<Item> {
    [
        pick_transition(tr_dir, tr, Kind::Ident, seed),
        pick_transition(tr_dir, tr, Kind::Bumper, seed + 1),
        ad_item(ad_dir, ads, seed + 2),
        pick_transition(tr_dir, tr, Kind::Interstitial, seed + 3),
        ad_item(ad_dir, ads, seed + 4),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The end of a break, when the video is ready: a bumper back, an eyecatch and a stinger.
pub fn plan_outro(tr_dir: &std::path::Path, tr: &[Transition], seed: u64) -> Vec<Item> {
    [Kind::Bumper, Kind::Eyecatch, Kind::Stinger].iter().enumerate().filter_map(|(i, k)| pick_transition(tr_dir, tr, *k, seed + 10 + i as u64)).collect()
}

/// A stretch of the MBO Classic channel: an ident, then pods of commercials with a bumper, eyecatch or stinger between them and an
/// interstitial in the middle. Plays on and is planned again when it runs out.
pub fn plan_classic(ad_dir: &std::path::Path, ads: &[Commercial], tr_dir: &std::path::Path, tr: &[Transition], seed: u64) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    out.extend(pick_transition(tr_dir, tr, Kind::Ident, seed));
    let between = [Kind::Bumper, Kind::Eyecatch, Kind::Stinger];
    for pod in 0..4u64 {
        for n in 0..2u64 {
            out.extend(ad_item(ad_dir, ads, seed + pod * 10 + n + 20));
        }
        out.extend(pick_transition(tr_dir, tr, between[(pod as usize) % between.len()], seed + pod + 50));
        if pod == 1 {
            out.extend(pick_transition(tr_dir, tr, Kind::Interstitial, seed + 70));
        }
    }
    out
}

pub fn seed_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The tests share the recently-played list: run them one at a time, each in a directory of its own.
    static LOCK: Mutex<()> = Mutex::new(());
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    fn unique(prefix: &str) -> PathBuf {
        std::env::temp_dir().join(format!("{prefix}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)))
    }

    fn make(n: usize) -> (PathBuf, Vec<Commercial>) {
        let dir = unique("mde-commercials");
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
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (_, lib) = make(5);
        assert_eq!(lib.len(), 4);
        assert!(lib.iter().all(|c| c.id != "a2"));
    }

    #[test]
    fn picks_do_not_repeat_until_the_library_has_been_used_and_an_empty_library_gives_none() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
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

    fn make_transitions() -> (PathBuf, Vec<Transition>) {
        let dir = unique("mde-transitions");
        let _ = std::fs::remove_dir_all(&dir);
        let mut list = Vec::new();
        for kind in ["ident", "bumper", "interstitial", "eyecatch", "stinger"] {
            std::fs::create_dir_all(dir.join(kind)).unwrap();
            for n in 0..3 {
                let file = format!("{kind}/{kind}-{n}.mp4");
                std::fs::write(dir.join(&file), b"x").unwrap();
                list.push(serde_json::json!({"id": format!("{kind}-{n}"), "kind": kind, "title": format!("{kind} {n}"), "seconds": 3.0, "file": file}));
            }
        }
        std::fs::write(dir.join("index.json"), serde_json::to_string(&list).unwrap()).unwrap();
        (dir.clone(), transitions_in(&dir))
    }

    #[test]
    fn a_break_runs_ident_bumper_ad_interstitial_ad_and_ends_with_bumper_eyecatch_stinger() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (ad_dir, ads) = make(10);
        let (tr_dir, tr) = make_transitions();
        assert_eq!(tr.len(), 15);
        let intro = plan_intro(&ad_dir, &ads, &tr_dir, &tr, 5);
        assert_eq!(intro.iter().map(|i| i.kind).collect::<Vec<_>>(), [Kind::Ident, Kind::Bumper, Kind::Commercial, Kind::Interstitial, Kind::Commercial]);
        assert!(intro.iter().all(|i| i.path.is_file()));
        let outro = plan_outro(&tr_dir, &tr, 5);
        assert_eq!(outro.iter().map(|i| i.kind).collect::<Vec<_>>(), [Kind::Bumper, Kind::Eyecatch, Kind::Stinger]);
    }

    #[test]
    fn missing_libraries_leave_their_parts_out_and_never_fail() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (ad_dir, ads) = make(5);
        let (tr_dir, _) = make_transitions();
        assert_eq!(plan_intro(&ad_dir, &ads, &tr_dir, &[], 1).iter().map(|i| i.kind).collect::<Vec<_>>(), [Kind::Commercial, Kind::Commercial]);
        assert!(plan_outro(&tr_dir, &[], 1).is_empty());
        assert!(plan_intro(&ad_dir, &[], &tr_dir, &[], 1).is_empty());
        assert!(pick_transition(&tr_dir, &[], Kind::Stinger, 1).is_none());
    }

    #[test]
    fn a_classic_stretch_opens_with_an_ident_and_alternates_commercial_pods_with_transitions() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (ad_dir, ads) = make(20);
        let (tr_dir, tr) = make_transitions();
        let plan = plan_classic(&ad_dir, &ads, &tr_dir, &tr, 9);
        assert_eq!(plan[0].kind, Kind::Ident);
        assert!(plan.iter().filter(|i| i.kind == Kind::Commercial).count() >= 8);
        assert_eq!(plan.iter().filter(|i| i.kind == Kind::Interstitial).count(), 1);
        assert!(plan.iter().any(|i| i.kind == Kind::Stinger) && plan.iter().any(|i| i.kind == Kind::Eyecatch) && plan.iter().any(|i| i.kind == Kind::Bumper));
        assert!(plan_classic(&ad_dir, &[], &tr_dir, &[], 1).is_empty());
    }
}
