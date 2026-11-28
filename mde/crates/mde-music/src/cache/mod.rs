//! Aggressive LAN library + artwork cache.

use crate::backend::MediaBackend;
use crate::model::{Album, Artist, Playlist, Track};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct LibrarySnapshot {
    pub server_id: String,
    pub fetched_unix: u64,
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
    pub playlists: Vec<Playlist>,
}

pub use mde_media_core::cache::is_lan_host;
use mde_media_core::cache::CacheDir;

fn dir() -> CacheDir {
    CacheDir::new("neighbourhood-music")
}

pub fn load_snapshot(server_id: &str) -> Option<LibrarySnapshot> {
    dir().load_snapshot(server_id)
}

pub fn save_snapshot(snap: &LibrarySnapshot) -> Result<()> {
    dir().save_snapshot(&snap.server_id, snap)
}

pub fn artwork_path(server_id: &str, key: &str) -> PathBuf {
    dir().artwork_path(server_id, key)
}

pub fn cache_artwork(server_id: &str, key: &str, url: &str) -> Result<PathBuf> {
    dir().cache_artwork(server_id, key, url)
}

/// Full catalog pull when on LAN.
pub fn refresh_full(server_id: &str, base_url: &str, backend: Arc<dyn MediaBackend>) -> Result<LibrarySnapshot> {
    if !is_lan_host(base_url) {
        if let Some(existing) = load_snapshot(server_id) {
            return Ok(existing);
        }
    }
    let artists = backend.artists().unwrap_or_default();
    let playlists = backend.playlists().unwrap_or_default();
    let mut albums = Vec::new();
    let mut tracks = Vec::new();
    // Cap aggressive crawl to keep UI responsive on huge libraries
    for a in artists.iter().take(200) {
        if let Ok(al) = backend.artist_albums(&a.id) {
            for album in al {
                if let Ok(ts) = backend.album_tracks(&album.id) {
                    tracks.extend(ts);
                }
                if let Some(ref url) = album.cover_url {
                    let _ = cache_artwork(server_id, &album.id, url);
                }
                albums.push(album);
            }
        }
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    let snap = LibrarySnapshot {
        server_id: server_id.into(),
        fetched_unix: now,
        artists,
        albums,
        tracks,
        playlists,
    };
    save_snapshot(&snap)?;
    Ok(snap)
}

pub fn cache_bytes() -> u64 {
    dir().cache_bytes()
}

pub fn clear_web_art() -> Result<()> {
    dir().clear_web_art()
}

pub fn ensure_dirs() -> Result<()> {
    dir().ensure_dirs()
}
