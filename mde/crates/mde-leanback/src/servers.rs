//! One list of media servers for Video and Music (W1130). Each server is added once and says what it serves;
//! each kind of media has a default. Replaces the two separate pickers (W1002). Passwords never live here (they
//! go to the keyring, Q44): only the name, address and kind. Pure: paths are arguments.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Jellyfin,
    Subsonic,
    Plex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Media {
    Video,
    Music,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// Normalised: scheme://host[:port], no trailing slash.
    pub url: String,
    pub video: bool,
    pub music: bool,
}

impl Server {
    pub fn serves(&self, m: Media) -> bool {
        match m {
            Media::Video => self.video,
            Media::Music => self.music,
        }
    }
}

/// `HTTP://Jelly.Home:8096/web/` -> `http://jelly.home:8096`. Only http and https, with a host, are accepted.
pub fn normalize_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let (scheme, rest) = raw.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    let host = host.rsplit_once('@').map_or(host.as_str(), |(_, h)| h).to_string();
    let (name, port) = host.rsplit_once(':').map_or((host.as_str(), None), |(n, p)| (n, Some(p)));
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') || port.is_some_and(|p| p.parse::<u16>().is_err()) {
        return None;
    }
    // A default port is the same server as no port.
    let port = port.filter(|p| !((scheme == "http" && *p == "80") || (scheme == "https" && *p == "443")));
    Some(match port {
        Some(p) => format!("{scheme}://{name}:{p}"),
        None => format!("{scheme}://{name}"),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Registry {
    servers: Vec<Server>,
    default_video: Option<String>,
    default_music: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddError {
    BadUrl,
    EmptyName,
    /// Already in the list under this name.
    Duplicate(String),
}

pub fn path(cfg: &Path) -> PathBuf {
    cfg.join(crate::keymap_file::DIR).join("servers.json")
}

impl Registry {
    pub fn servers(&self) -> &[Server] {
        &self.servers
    }

    /// Add a server. The first server of a kind of media becomes its default. A second entry for the same
    /// address and kind is refused.
    pub fn add(&mut self, name: &str, kind: Kind, url: &str, video: bool, music: bool) -> Result<String, AddError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AddError::EmptyName);
        }
        let url = normalize_url(url).ok_or(AddError::BadUrl)?;
        if let Some(s) = self.servers.iter().find(|s| s.url == url && s.kind == kind) {
            return Err(AddError::Duplicate(s.name.clone()));
        }
        let mut n = self.servers.len() + 1;
        let id = loop {
            let id = format!("srv{n}");
            if !self.servers.iter().any(|s| s.id == id) {
                break id;
            }
            n += 1;
        };
        self.servers.push(Server { id: id.clone(), name: name.to_string(), kind, url, video, music });
        if video && self.default_video.is_none() {
            self.default_video = Some(id.clone());
        }
        if music && self.default_music.is_none() {
            self.default_music = Some(id.clone());
        }
        Ok(id)
    }

    /// Remove a server; a default that pointed at it moves to the next server of that media, or to none.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.servers.len();
        self.servers.retain(|s| s.id != id);
        if self.servers.len() == before {
            return false;
        }
        for (m, slot) in [(Media::Video, 0), (Media::Music, 1)] {
            let cur = if slot == 0 { &self.default_video } else { &self.default_music };
            if cur.as_deref() == Some(id) {
                let next = self.servers.iter().find(|s| s.serves(m)).map(|s| s.id.clone());
                if slot == 0 {
                    self.default_video = next;
                } else {
                    self.default_music = next;
                }
            }
        }
        true
    }

    /// Make `id` the default for `media`. False when it is unknown or does not serve that media.
    pub fn set_default(&mut self, media: Media, id: &str) -> bool {
        if !self.servers.iter().any(|s| s.id == id && s.serves(media)) {
            return false;
        }
        match media {
            Media::Video => self.default_video = Some(id.to_string()),
            Media::Music => self.default_music = Some(id.to_string()),
        }
        true
    }

    pub fn default_for(&self, media: Media) -> Option<&Server> {
        let id = match media {
            Media::Video => self.default_video.as_deref(),
            Media::Music => self.default_music.as_deref(),
        }?;
        self.servers.iter().find(|s| s.id == id)
    }

    pub fn for_media(&self, media: Media) -> Vec<&Server> {
        self.servers.iter().filter(|s| s.serves(media)).collect()
    }

    pub fn load_from(file: &Path) -> Self {
        std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save_to(&self, file: &Path) -> io::Result<()> {
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).map_err(io::Error::other)? + "\n")?;
        std::fs::rename(&tmp, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_normalised_and_unsafe_ones_refused() {
        assert_eq!(normalize_url("HTTP://Jelly.Home:8096/web/index.html#!/home").as_deref(), Some("http://jelly.home:8096"));
        assert_eq!(normalize_url("https://media.example/").as_deref(), Some("https://media.example"));
        assert_eq!(normalize_url("http://host:80").as_deref(), Some("http://host"), "a default port is the same server");
        assert_eq!(normalize_url("https://host:443/x").as_deref(), Some("https://host"));
        assert_eq!(normalize_url("http://user:pw@host:8096/").as_deref(), Some("http://host:8096"), "credentials are dropped, never stored here");
        for bad in ["", "host", "ftp://host", "file:///x", "javascript:1", "http://", "http://host:notaport", "http://ho st", "http://:80"] {
            assert_eq!(normalize_url(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_first_server_of_each_media_becomes_its_default() {
        let mut r = Registry::default();
        let a = r.add("Home Jellyfin", Kind::Jellyfin, "http://jelly:8096", true, true).unwrap();
        let b = r.add("Navidrome", Kind::Subsonic, "http://music:4533", false, true).unwrap();
        assert_eq!(r.default_for(Media::Video).map(|s| s.id.clone()), Some(a.clone()));
        assert_eq!(r.default_for(Media::Music).map(|s| s.id.clone()), Some(a.clone()), "added first");
        assert!(r.set_default(Media::Music, &b));
        assert_eq!(r.default_for(Media::Music).map(|s| s.name.as_str()), Some("Navidrome"));
        assert!(!r.set_default(Media::Video, &b), "Navidrome does not serve video");
        assert!(!r.set_default(Media::Video, "nope"));
        assert_eq!(r.for_media(Media::Video).len(), 1);
        assert_eq!(r.for_media(Media::Music).len(), 2);
    }

    #[test]
    fn duplicates_and_bad_input_are_refused() {
        let mut r = Registry::default();
        r.add("Home", Kind::Jellyfin, "http://jelly:8096/web", true, true).unwrap();
        assert_eq!(r.add("Again", Kind::Jellyfin, "HTTP://JELLY:8096", true, true), Err(AddError::Duplicate("Home".into())));
        assert!(r.add("Same host, other kind", Kind::Subsonic, "http://jelly:8096", false, true).is_ok());
        assert_eq!(r.add("  ", Kind::Plex, "http://x", true, true), Err(AddError::EmptyName));
        assert_eq!(r.add("X", Kind::Plex, "not a url", true, true), Err(AddError::BadUrl));
    }

    #[test]
    fn removing_the_default_moves_it_to_the_next_server_that_serves_that_media() {
        let mut r = Registry::default();
        let a = r.add("A", Kind::Jellyfin, "http://a", true, true).unwrap();
        let b = r.add("B", Kind::Jellyfin, "http://b", true, false).unwrap();
        assert!(r.remove(&a));
        assert_eq!(r.default_for(Media::Video).map(|s| s.id.clone()), Some(b.clone()));
        assert!(r.default_for(Media::Music).is_none(), "B does not serve music: no default");
        assert!(!r.remove(&a), "already gone");
        assert!(r.remove(&b) && r.default_for(Media::Video).is_none());
        // Ids are not reused while one with that number still exists.
        let c = r.add("C", Kind::Plex, "http://c", true, true).unwrap();
        let d = r.add("D", Kind::Plex, "http://d", true, true).unwrap();
        assert_ne!(c, d);
    }

    #[test]
    fn it_saves_atomically_and_a_damaged_file_gives_an_empty_list() {
        let dir = std::env::temp_dir().join(format!("leanback-servers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let f = path(&dir);
        let mut r = Registry::default();
        r.add("Home", Kind::Jellyfin, "http://jelly:8096", true, true).unwrap();
        r.save_to(&f).unwrap();
        assert_eq!(Registry::load_from(&f), r);
        assert!(!f.with_extension("json.tmp").exists());
        std::fs::write(&f, "{ broken").unwrap();
        assert_eq!(Registry::load_from(&f), Registry::default());
        assert!(!std::fs::read_to_string(path(&dir)).unwrap().contains("password"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
