//! W1190: the cache's pieces working together against fixture servers (never a real media server).
//! policy picks -> fetch downloads -> index records -> eviction makes room -> disk and index agree.

use mediacache::evict::{self, Class};
use mediacache::fetch::{self, Request};
use mediacache::index::{Entry, Index};
use mediacache::policy::{self, Limits, Policy, Want};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

fn content(seed: u8, len: usize) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

/// A server that answers every GET with `data` (no Range support needed here).
fn serve(data: Vec<u8>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/x", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { break };
            let mut r = BufReader::new(s.try_clone().unwrap());
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                    break;
                }
            }
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len()).as_bytes());
            let _ = s.write_all(&data);
        }
    });
    url
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mediacache-e2e-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn files_on_disk(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(d).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".bin")).collect();
    v.sort();
    v
}

fn fetch_into(idx: &Index, root: &Path, key: &str, url: &str, data: &[u8], class: Class, version: &str, added: u64) {
    let dest = root.join(format!("{key}.bin"));
    let out = fetch::fetch(&Request { url, dest: &dest, expected_size: Some(data.len() as u64), expected_sha256: None }, &mut |_, _| {}).unwrap();
    idx.upsert(&Entry { key: key.into(), server_id: "srv1".into(), item_id: format!("i-{key}"), version: version.into(), quality: "orig".into(), path: dest.to_string_lossy().to_string(), size: out.size, sha256: out.sha256, added_ms: added, last_played_ms: None, pinned: false, finished: false, class, policy: String::new(), server_removed: false }).unwrap();
}

fn apply_plan(idx: &Index, root: &Path, plan: &evict::Plan) {
    for key in &plan.evict {
        std::fs::remove_file(root.join(format!("{key}.bin"))).unwrap();
        assert!(idx.remove(key).unwrap());
    }
}

#[test]
fn fill_then_make_room_keeps_disk_and_index_in_step_and_never_evicts_a_pin() {
    let root = dir("fill");
    let idx = Index::open(&root.join("index.db")).unwrap();
    // Policy: two next-up episodes and three recently added items are wanted; the budget fits all of them.
    let wants = vec![
        Want { key: "ep1".into(), size: 100_000, policy: Policy::NextUp, rank: 0 },
        Want { key: "ep2".into(), size: 100_000, policy: Policy::NextUp, rank: 1 },
        Want { key: "new1".into(), size: 100_000, policy: Policy::RecentlyAdded, rank: 0 },
        Want { key: "new2".into(), size: 100_000, policy: Policy::RecentlyAdded, rank: 1 },
        Want { key: "pod1".into(), size: 100_000, policy: Policy::Podcasts, rank: 0 },
    ];
    let picks = policy::select(wants, &Limits::default(), 600_000, &[]);
    assert_eq!(picks.len(), 5);
    for (n, w) in picks.iter().enumerate() {
        let data = content(n as u8, 100_000);
        fetch_into(&idx, &root, &w.key, &serve(data.clone()), &data, w.policy.class(), "v1", 1000 + n as u64);
    }
    assert_eq!(files_on_disk(&root), ["ep1.bin", "ep2.bin", "new1.bin", "new2.bin", "pod1.bin"]);
    assert_eq!(idx.total_size().unwrap(), 500_000);
    // The viewer keeps one podcast episode on the box.
    idx.set_pinned("pod1", true).unwrap();

    let disk_total = |root: &Path| -> u64 { files_on_disk(root).iter().map(|f| std::fs::metadata(root.join(f)).unwrap().len()).sum() };

    // Stage 1: the disk fills up and the budget drops to 300 kB. The pin and the two next-up episodes (300 kB) fit
    // exactly, so only the two recently-added items go, oldest first.
    let plan = evict::plan(&idx.eviction_items().unwrap(), 300_000);
    assert_eq!(plan.evict, ["new1", "new2"], "recently-added before next-up, oldest first");
    assert_eq!(plan.still_over, 0);
    apply_plan(&idx, &root, &plan);
    assert_eq!(files_on_disk(&root), ["ep1.bin", "ep2.bin", "pod1.bin"]);
    assert_eq!(disk_total(&root), idx.total_size().unwrap(), "the index agrees with the disk, byte for byte");

    // Stage 2: 150 kB. The pin (100 kB) stays; both next-up episodes must go, the earlier one first.
    let plan = evict::plan(&idx.eviction_items().unwrap(), 150_000);
    assert_eq!(plan.evict, ["ep1", "ep2"]);
    assert!(!plan.evict.contains(&"pod1".to_string()), "a pin is never evicted");
    apply_plan(&idx, &root, &plan);
    assert_eq!(files_on_disk(&root), ["pod1.bin"]);
    assert_eq!(disk_total(&root), idx.total_size().unwrap());

    // Stage 3: a 50 kB budget is smaller than the pinned item alone. Nothing else is left to evict, the pin stays,
    // and the shortfall is reported rather than hidden.
    let plan = evict::plan(&idx.eviction_items().unwrap(), 50_000);
    assert!(plan.evict.is_empty());
    assert_eq!(plan.still_over, 50_000);
    assert_eq!(files_on_disk(&root), ["pod1.bin"]);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_changed_server_version_marks_the_copy_stale_and_a_refetch_replaces_it_in_place() {
    let root = dir("stale");
    let idx = Index::open(&root.join("index.db")).unwrap();
    let v1 = content(1, 60_000);
    fetch_into(&idx, &root, "film", &serve(v1.clone()), &v1, Class::NextUp, "2026-01-01", 1);
    assert_eq!(std::fs::read(root.join("film.bin")).unwrap(), v1);

    // The server re-encoded the film: same key, new version string.
    assert_eq!(idx.stale(&[("film".into(), "2026-01-01".into())]).unwrap(), Vec::<String>::new(), "unchanged");
    assert_eq!(idx.stale(&[("film".into(), "2026-06-01".into())]).unwrap(), ["film"]);

    let v2 = content(2, 80_000);
    fetch_into(&idx, &root, "film", &serve(v2.clone()), &v2, Class::NextUp, "2026-06-01", 2);
    let e = idx.get("film").unwrap().unwrap();
    assert_eq!((e.version.as_str(), e.size), ("2026-06-01", 80_000));
    assert_eq!(std::fs::read(root.join("film.bin")).unwrap(), v2, "the file was replaced");
    assert_eq!(idx.all().unwrap().len(), 1, "still one row for it");
    assert_eq!(files_on_disk(&root), ["film.bin"], "no leftover part file");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_item_the_server_removed_survives_only_while_pinned() {
    let root = dir("removed");
    let idx = Index::open(&root.join("index.db")).unwrap();
    for (key, n) in [("gone-kept", 1u8), ("gone-loose", 2)] {
        let d = content(n, 10_000);
        fetch_into(&idx, &root, key, &serve(d.clone()), &d, Class::Recent, "v", 5);
    }
    idx.set_pinned("gone-kept", true).unwrap();
    assert_eq!(idx.mark_server_removed("srv1", "i-gone-kept").unwrap(), 1);
    assert_eq!(idx.mark_server_removed("srv1", "i-gone-loose").unwrap(), 1);
    // The caller drops every removed item that is not pinned.
    for e in idx.all().unwrap().into_iter().filter(|e| e.server_removed && !e.pinned) {
        std::fs::remove_file(&e.path).unwrap();
        idx.remove(&e.key).unwrap();
    }
    assert_eq!(files_on_disk(&root), ["gone-kept.bin"]);
    assert!(idx.get("gone-kept").unwrap().unwrap().server_removed, "kept, and still flagged so the UI can say so");
    let _ = std::fs::remove_dir_all(root);
}
