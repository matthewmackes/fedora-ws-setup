//! Play from the media cache first (W1187), as Neighbourhood Video does. A track from the library server whose copy the
//! cache holds plays from that file; anything else, or any trouble (service not running, no copy, file gone), streams as
//! before. The cache can only make playback faster, never break it.

use crate::model::{SourceKind, Track};
use std::path::PathBuf;

/// The cache's name for Music's library server. Music has one library backend, so one fixed id.
pub const SERVER_ID: &str = "music";

/// `file://` URI of the cached copy of `t`, if there is a usable one. `resolve(server_id, item_id)` is the cache's answer
/// as `(kind, detail)`; the real one is [`ask_service`].
pub fn local_uri(t: &Track, resolve: impl Fn(&str, &str) -> Option<(String, String)>) -> Option<String> {
    if t.id.is_empty() || t.source != SourceKind::Server {
        return None;
    }
    let (kind, detail) = resolve(SERVER_ID, &t.id)?;
    if kind != "local" {
        return None;
    }
    let file = PathBuf::from(detail);
    std::fs::metadata(&file).ok().filter(|m| m.is_file() && m.len() > 0)?;
    Some(format!("file://{}", file.display()))
}

/// Ask the running cache service. Errors are `None`.
pub fn ask_service(server_id: &str, item_id: &str) -> Option<(String, String)> {
    mediacache::dbus::Client::connect(None).ok()?.resolve(server_id, item_id, "").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, source: SourceKind) -> Track {
        Track { id: id.into(), source, ..Default::default() }
    }

    #[test]
    fn a_local_answer_with_a_real_file_gives_a_uri_and_everything_else_streams() {
        let dir = std::env::temp_dir().join(format!("mm-cached-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.flac");
        std::fs::write(&file, b"fLaC").unwrap();
        let f = file.to_string_lossy().into_owned();
        let uri = local_uri(&track("a", SourceKind::Server), |s, i| {
            assert_eq!((s, i), (SERVER_ID, "a"));
            Some(("local".into(), f.clone()))
        });
        assert_eq!(uri, Some(format!("file://{f}")));
        assert!(local_uri(&track("a", SourceKind::Server), |_, _| Some(("stream".into(), "x".into()))).is_none());
        assert!(local_uri(&track("a", SourceKind::Server), |_, _| None).is_none(), "service down");
        assert!(local_uri(&track("a", SourceKind::Server), |_, _| Some(("local".into(), dir.join("gone").to_string_lossy().into_owned()))).is_none());
        assert!(local_uri(&track("a", SourceKind::Server), |_, _| Some(("local".into(), dir.to_string_lossy().into_owned()))).is_none(), "a directory");
        std::fs::write(dir.join("empty"), b"").unwrap();
        assert!(local_uri(&track("a", SourceKind::Server), |_, _| Some(("local".into(), dir.join("empty").to_string_lossy().into_owned()))).is_none(), "empty file");
        for other in [SourceKind::YoutubeMusic, SourceKind::Local, SourceKind::Merged] {
            assert!(local_uri(&track("a", other), |_, _| panic!("only library tracks are asked")).is_none());
        }
        assert!(local_uri(&track("", SourceKind::Server), |_, _| panic!("no id is never asked")).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
