//! Offline albums (W1027): keep an album's tracks on disk so it plays with the server off. Files live under the user's cache
//! folder, named by a stable hash of the track id; a download is written as `.part` and renamed when complete, so a broken
//! download never plays. Library tracks only: radio, podcasts and YouTube Music are not kept here.

use crate::model::{SourceKind, Track};
use std::path::{Path, PathBuf};

pub fn dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-music").join("offline")
}

/// True for tracks that come from the media server library (the only ones kept offline).
pub fn keepable(t: &Track) -> bool {
    t.source == SourceKind::default() && !t.id.is_empty() && !t.id.starts_with("rb:") && !t.id.starts_with("srv:") && !t.stream_url.starts_with("file://") && !crate::ytm::is_ytm_track(t) && !crate::podcasts::is_podcast_track(t)
}

fn extension(t: &Track) -> &'static str {
    let by = |s: &str| match s.to_ascii_lowercase().trim_start_matches("audio/") {
        "flac" | "x-flac" => Some("flac"),
        "mp3" | "mpeg" => Some("mp3"),
        "m4a" | "mp4" | "aac" | "alac" => Some("m4a"),
        "ogg" | "vorbis" => Some("ogg"),
        "opus" => Some("opus"),
        "wav" | "x-wav" | "wave" => Some("wav"),
        _ => None,
    };
    t.format.as_deref().and_then(by).or_else(|| t.content_type.as_deref().and_then(by)).unwrap_or("audio")
}

/// Where a track's offline copy lives (in `base`).
pub fn path_in(base: &Path, t: &Track) -> PathBuf {
    use md5::Digest;
    base.join(format!("{}.{}", hex::encode(md5::Md5::digest(t.id.as_bytes())), extension(t)))
}

/// The file URI to play when the track is kept offline (a non-empty finished file), else `None`.
pub fn local_uri_in(base: &Path, t: &Track) -> Option<String> {
    let p = path_in(base, t);
    (p.metadata().map(|m| m.len() > 0).unwrap_or(false)).then(|| format!("file://{}", p.display()))
}

pub fn local_uri(t: &Track) -> Option<String> {
    local_uri_in(&dir(), t)
}

/// How many of these tracks are on disk, out of how many can be kept.
pub fn count_in(base: &Path, tracks: &[Track]) -> (usize, usize) {
    let k: Vec<&Track> = tracks.iter().filter(|t| keepable(t)).collect();
    (k.iter().filter(|t| local_uri_in(base, t).is_some()).count(), k.len())
}

pub fn remove_in(base: &Path, tracks: &[Track]) -> usize {
    tracks.iter().filter(|t| std::fs::remove_file(path_in(base, t)).is_ok()).count()
}

/// What a download did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub downloaded: usize,
    pub already: usize,
    pub failed: Vec<String>,
}

impl Report {
    pub fn message(&self, album: &str) -> String {
        if self.failed.is_empty() {
            format!("{album}: {} track(s) kept offline ({} already were)", self.downloaded + self.already, self.already)
        } else {
            format!("{album}: {} kept, {} failed ({})", self.downloaded + self.already, self.failed.len(), self.failed.join(", "))
        }
    }
}

/// Download every keepable track that is not on disk yet. `url_for` gives a track's direct stream URL (the media server's).
/// `progress` is told after each track with (done, total). Blocking: call from a thread.
pub fn download(base: &Path, tracks: &[Track], url_for: &dyn Fn(&Track) -> Option<String>, progress: &dyn Fn(usize, usize)) -> Report {
    use std::io::Read;
    let _ = std::fs::create_dir_all(base);
    let keep: Vec<&Track> = tracks.iter().filter(|t| keepable(t)).collect();
    let mut r = Report { downloaded: 0, already: 0, failed: vec![] };
    for (i, t) in keep.iter().enumerate() {
        if local_uri_in(base, t).is_some() {
            r.already += 1;
        } else {
            let target = path_in(base, t);
            let part = target.with_extension("part");
            let got = url_for(t).ok_or_else(|| "no stream URL".to_string()).and_then(|u| {
                let resp = ureq::get(&u).timeout(std::time::Duration::from_secs(900)).call().map_err(|e| e.to_string())?;
                let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
                let n = std::io::copy(&mut resp.into_reader().take(4_000_000_000), &mut out).map_err(|e| e.to_string())?;
                if n == 0 {
                    return Err("empty reply".to_string());
                }
                std::fs::rename(&part, &target).map_err(|e| e.to_string())
            });
            match got {
                Ok(()) => r.downloaded += 1,
                Err(_) => {
                    let _ = std::fs::remove_file(&part);
                    r.failed.push(t.title.clone());
                }
            }
        }
        progress(i + 1, keep.len());
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn track(id: &str, fmt: &str) -> Track {
        Track { id: id.into(), title: format!("T{id}"), format: Some(fmt.into()), stream_url: format!("http://server/{id}"), ..Default::default() }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("offline-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// A one-shot local HTTP server that answers each request with `body`, or 404 for paths containing "missing".
    fn serve(body: &'static [u8]) -> (String, std::thread::JoinHandle<()>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            l.set_nonblocking(false).unwrap();
            for _ in 0..4 {
                let Ok((mut s, _)) = l.accept() else { return };
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                if req.contains("missing") {
                    let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                } else {
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
                    let _ = s.write_all(body);
                }
            }
        });
        (addr, h)
    }

    #[test]
    fn a_track_is_named_by_hash_and_format_and_only_a_finished_file_counts() {
        let base = tmp("names");
        let (a, b) = (track("1", "flac"), track("2", "audio/mpeg"));
        assert!(path_in(&base, &a).to_string_lossy().ends_with(".flac"));
        assert!(path_in(&base, &b).to_string_lossy().ends_with(".mp3"));
        assert_ne!(path_in(&base, &a), path_in(&base, &track("1b", "flac")));
        assert!(local_uri_in(&base, &a).is_none());
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(path_in(&base, &a), b"").unwrap();
        assert!(local_uri_in(&base, &a).is_none(), "an empty file is not a copy");
        std::fs::write(path_in(&base, &a), b"data").unwrap();
        assert!(local_uri_in(&base, &a).unwrap().starts_with("file:///"));
        assert_eq!(count_in(&base, &[a.clone(), b.clone()]), (1, 2));
        assert_eq!(remove_in(&base, &[a.clone(), b]), 1);
        assert_eq!(count_in(&base, &[a]), (0, 1));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn radio_podcast_and_youtube_tracks_are_not_kept_offline() {
        let radio = track("rb:1", "mp3");
        let mut yt = track("5", "m4a");
        yt.source = SourceKind::YoutubeMusic;
        let mut file = track("3", "flac");
        file.stream_url = "file:///x.flac".into();
        assert!(!keepable(&radio) && !keepable(&yt) && !keepable(&file) && !keepable(&Track::default()));
        assert!(keepable(&track("4", "flac")));
    }

    #[test]
    fn an_album_downloads_from_a_server_skips_what_it_has_reports_failures_and_leaves_no_partial_files() {
        let base = tmp("dl");
        let (srv, handle) = serve(b"FLACDATA");
        let tracks = vec![track("1", "flac"), track("2", "flac"), track("missing", "flac")];
        let url_for = |t: &Track| Some(format!("{srv}/{}", t.id));
        let steps = std::cell::RefCell::new(vec![]);
        let r = download(&base, &tracks, &url_for, &|d, n| steps.borrow_mut().push((d, n)));
        assert_eq!((r.downloaded, r.already, r.failed.clone()), (2, 0, vec!["Tmissing".to_string()]));
        assert_eq!(*steps.borrow(), vec![(1, 3), (2, 3), (3, 3)]);
        assert_eq!(std::fs::read(path_in(&base, &tracks[0])).unwrap(), b"FLACDATA");
        assert!(std::fs::read_dir(&base).unwrap().all(|e| !e.unwrap().path().to_string_lossy().ends_with(".part")), "no partial files remain");
        assert!(local_uri_in(&base, &tracks[2]).is_none(), "the failed track is not marked as kept");
        // A second run downloads nothing new and says what was already there.
        let again = download(&base, &tracks[..2], &url_for, &|_, _| {});
        assert_eq!((again.downloaded, again.already), (0, 2));
        assert_eq!(r.message("Album"), "Album: 2 kept, 1 failed (Tmissing)");
        assert_eq!(again.message("Album"), "Album: 2 track(s) kept offline (2 already were)");
        let _ = std::fs::remove_dir_all(&base);
        drop(handle);
    }
}
