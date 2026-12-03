//! Find a Google Takeout YouTube subscriptions export on a USB drive (W1224).

use std::path::{Path, PathBuf};

/// Prefer `subscriptions.csv`, then a `.zip` / `.tgz` / `.tar.gz` that looks like Takeout.
pub fn find_on_mounts(mounts: &[PathBuf]) -> Option<PathBuf> {
    let mut csvs = Vec::new();
    let mut archives = Vec::new();
    for m in mounts {
        walk(m, 0, &mut csvs, &mut archives);
    }
    csvs.into_iter().next().or_else(|| archives.into_iter().next())
}

fn walk(dir: &Path, depth: usize, csvs: &mut Vec<PathBuf>, archives: &mut Vec<PathBuf>) {
    if depth > 3 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            walk(&p, depth + 1, csvs, archives);
            continue;
        }
        if !p.is_file() {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        if meta.len() == 0 || meta.len() > 200 * 1024 * 1024 {
            continue;
        }
        if name == "subscriptions.csv" || (name.ends_with(".csv") && name.contains("subscription")) {
            csvs.push(p);
        } else if name.ends_with(".zip") || name.ends_with(".tgz") || name.ends_with(".tar.gz") {
            if name.contains("takeout") || name.contains("youtube") || name.contains("subscription") {
                archives.push(p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_subscriptions_csv_over_archives() {
        let d = std::env::temp_dir().join(format!("mde-tv-yttakeout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Takeout")).unwrap();
        std::fs::write(d.join("takeout-youtube.zip"), b"zip").unwrap();
        std::fs::write(d.join("Takeout").join("subscriptions.csv"), b"csv").unwrap();
        let found = find_on_mounts(&[d.clone()]).unwrap();
        assert!(found.ends_with("subscriptions.csv"), "{found:?}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
