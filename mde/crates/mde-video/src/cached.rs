//! Play from the media cache first (W1187). The cache service (`org.mde.MediaCache`, mde-mediacache) says whether a
//! usable stored copy of an item exists; if so the player direct-plays that file, otherwise it streams as before. Any
//! trouble (service not running, bus down, no copy) simply means "stream": the cache can only make playback faster,
//! never break it.

use crate::model::Item;
use crate::offline::Downloaded;
use std::path::PathBuf;

/// A stored copy of `item`, if the cache has a usable one. `resolve(server_id, item_id)` is the cache's answer as
/// `(kind, detail)`; the real one is [`ask_service`]. The file must still be there.
pub fn local_copy(item: &Item, resolve: impl Fn(&str, &str) -> Option<(String, String)>) -> Option<Downloaded> {
    if item.id.is_empty() || item.live {
        return None;
    }
    let (kind, detail) = resolve(&item.backend_id, &item.id)?;
    if kind != "local" {
        return None;
    }
    let file = PathBuf::from(detail);
    let meta = std::fs::metadata(&file).ok().filter(|m| m.is_file())?;
    Some(Downloaded { item: item.clone(), file, bytes: meta.len(), at: 0 })
}

/// Ask the running service. An empty server version means "play what is stored": the viewer pressed Play, and a copy
/// exists only because they kept it or it was fetched for them. Errors are `None`.
pub fn ask_service(server_id: &str, item_id: &str) -> Option<(String, String)> {
    let client = mediacache::dbus::Client::connect(None).ok()?;
    client.resolve(server_id, item_id, "").ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ItemKind;

    fn item(id: &str) -> Item {
        Item { id: id.into(), backend_id: "jf".into(), title: "T".into(), kind: ItemKind::Movie, ..Default::default() }
    }

    #[test]
    fn a_local_answer_with_a_real_file_gives_a_copy_and_everything_else_streams() {
        let dir = std::env::temp_dir().join(format!("nv-cached-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.mkv");
        std::fs::write(&file, vec![0u8; 12]).unwrap();
        let f = file.to_string_lossy().into_owned();
        let local = local_copy(&item("a"), |s, i| {
            assert_eq!((s, i), ("jf", "a"), "asked about the item's own server and id");
            Some(("local".into(), f.clone()))
        })
        .expect("a copy");
        assert_eq!((local.file.clone(), local.bytes), (file.clone(), 12));
        assert_eq!(local.item.id, "a", "the item stays the server's item (progress still reports to its server)");
        assert!(local_copy(&item("a"), |_, _| Some(("stream".into(), "Stale".into()))).is_none());
        assert!(local_copy(&item("a"), |_, _| None).is_none(), "service down: stream");
        assert!(local_copy(&item("a"), |_, _| Some(("local".into(), dir.join("gone.mkv").to_string_lossy().into_owned()))).is_none(), "the file vanished since");
        assert!(local_copy(&item("a"), |_, _| Some(("local".into(), dir.to_string_lossy().into_owned()))).is_none(), "a directory is not a copy");
        assert!(local_copy(&Item { live: true, ..item("a") }, |_, _| panic!("live TV is never asked")).is_none());
        assert!(local_copy(&item(""), |_, _| panic!("no id is never asked")).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
