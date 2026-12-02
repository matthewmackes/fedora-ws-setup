//! The cache's questions and answers (W1186), independent of any bus: the D-Bus layer (`dbus.rs`) only moves these
//! across. Everything a client may ask is here, and everything it may do is small: resolve an item, pin it, ask what is on
//! the box. Nothing a client sends reaches a path or a command: keys are looked up in the index, never opened by name.

use crate::index::{Index, IndexError};
use crate::resolve::{self, Resolution};
use std::path::PathBuf;

pub struct Api {
    index: Index,
    root: PathBuf,
}

/// What `Resolve` answers: `("local", <file>)` or `("stream", <reason>)`.
pub type Answer = (String, String);

impl Api {
    pub fn new(index: Index, root: PathBuf) -> Self {
        Api { index, root }
    }

    /// Where to play an item from. `server_version` is the server's current version of it, or empty when the server cannot
    /// be asked (offline), which plays whatever is stored.
    pub fn resolve(&self, server_id: &str, item_id: &str, server_version: &str) -> Result<Answer, IndexError> {
        let version = (!server_version.is_empty()).then_some(server_version);
        Ok(match resolve::resolve(&self.index, &self.root, server_id, item_id, version)? {
            Resolution::Local { path, .. } => ("local".into(), path.to_string_lossy().into_owned()),
            Resolution::Stream(why) => ("stream".into(), format!("{why:?}")),
        })
    }

    /// (bytes stored, items, pinned items).
    pub fn stats(&self) -> Result<(u64, u32, u32), IndexError> {
        let all = self.index.all()?;
        Ok((self.index.total_size()?, all.len() as u32, all.iter().filter(|e| e.pinned).count() as u32))
    }

    /// Keep an item on the box (never evicted) or let it go. False when no such item is stored.
    pub fn pin(&self, server_id: &str, item_id: &str, on: bool) -> Result<bool, IndexError> {
        let mut found = false;
        for e in self.index.all()?.into_iter().filter(|e| e.server_id == server_id && e.item_id == item_id) {
            found |= self.index.set_pinned(&e.key, on)?;
        }
        Ok(found)
    }

    /// Every (server, item) with a usable stored copy: the "On this box" badge and shelf.
    pub fn on_this_box(&self) -> Result<Vec<(String, String)>, IndexError> {
        let mut v: Vec<_> = resolve::on_this_box(&self.index, &self.root)?.into_iter().collect();
        v.sort();
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evict::Class;
    use crate::index::Entry;

    fn api_with(items: &[(&str, &str, u64, bool)]) -> (Api, PathBuf) {
        let dir = std::env::temp_dir().join(format!("mc-api-{}-{}", std::process::id(), items.len()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("objects")).unwrap();
        let idx = Index::open_in_memory().unwrap();
        for (server, item, size, pinned) in items {
            std::fs::write(dir.join(format!("objects/{item}")), vec![0u8; *size as usize]).unwrap();
            idx.upsert(&Entry { key: format!("{server}:{item}"), server_id: server.to_string(), item_id: item.to_string(), version: "v1".into(), quality: "original".into(), path: format!("objects/{item}"), size: *size, sha256: String::new(), added_ms: 1, last_played_ms: None, pinned: *pinned, finished: false, class: Class::Auto, policy: "t".into(), server_removed: false }).unwrap();
        }
        (Api::new(idx, dir.clone()), dir)
    }

    #[test]
    fn resolve_answers_local_with_a_path_or_stream_with_a_reason_and_empty_version_means_offline() {
        let (api, dir) = api_with(&[("jf", "a", 10, false)]);
        assert_eq!(api.resolve("jf", "a", "v1").unwrap(), ("local".into(), dir.join("objects/a").to_string_lossy().into_owned()));
        assert_eq!(api.resolve("jf", "a", "v2").unwrap(), ("stream".into(), "Stale".into()));
        assert_eq!(api.resolve("jf", "a", "").unwrap().0, "local", "offline: play what is stored");
        assert_eq!(api.resolve("jf", "zzz", "v1").unwrap(), ("stream".into(), "NotCached".into()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stats_pin_and_the_on_this_box_list() {
        let (api, dir) = api_with(&[("jf", "a", 10, false), ("jf", "b", 5, true)]);
        assert_eq!(api.stats().unwrap(), (15, 2, 1));
        assert!(api.pin("jf", "a", true).unwrap());
        assert_eq!(api.stats().unwrap().2, 2);
        assert!(api.pin("jf", "a", false).unwrap());
        assert_eq!(api.stats().unwrap().2, 1);
        assert!(!api.pin("jf", "nope", true).unwrap(), "pinning what is not stored says so");
        assert_eq!(api.on_this_box().unwrap(), vec![("jf".into(), "a".into()), ("jf".into(), "b".into())]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
