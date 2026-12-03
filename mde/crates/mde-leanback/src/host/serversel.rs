//! Accounts & Servers (W1130 UI): the shared leanback registry, filled from Network Neighbourhood
//! places and chosen as the default for both Video and Music. Passwords never live here — Video/Music
//! still sign in from a saved session or an NN credential file.

use crate::servers::{Kind, Media, Registry, Server};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

const SYSTEM_PLACES: &str = "/etc/network-neighbourhood/places.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub label: String,
    pub is_default: bool,
}

fn cfg_dir() -> Option<PathBuf> {
    crate::keymap_file::config_dir()
}

fn registry_path() -> Option<PathBuf> {
    cfg_dir().map(|c| crate::servers::path(&c))
}

pub fn load() -> Registry {
    registry_path().map(|p| Registry::load_from(&p)).unwrap_or_default()
}

pub fn save(r: &Registry) -> bool {
    registry_path().map(|p| r.save_to(&p).is_ok()).unwrap_or(false)
}

/// Rows for Settings: name · kind, with the shared default marked.
pub fn listed(r: &Registry) -> Vec<Listed> {
    let def = r.default_for(Media::Video).map(|s| s.id.as_str());
    r.servers()
        .iter()
        .map(|s| Listed {
            id: s.id.clone(),
            label: format!("{} \u{b7} {}", s.name, kind_label(s.kind)),
            is_default: def == Some(s.id.as_str()),
        })
        .collect()
}

fn kind_label(k: Kind) -> &'static str {
    match k {
        Kind::Jellyfin => "Jellyfin",
        Kind::Subsonic => "Navidrome / Subsonic",
        Kind::Plex => "Plex",
    }
}

/// Labels for the Accounts page (`State.servers`) and the default's display name.
pub fn state_labels(r: &Registry) -> (Vec<String>, Option<String>) {
    let list = listed(r);
    let def = list.iter().find(|l| l.is_default).map(|l| format!("{} (default)", l.label));
    let labels = list
        .iter()
        .map(|l| if l.is_default { format!("{} \u{b7} Default", l.label) } else { l.label.clone() })
        .collect();
    (labels, def)
}

/// Import Jellyfin/video places from Network Neighbourhood into the registry. Returns how many were new.
pub fn import_from_places(r: &mut Registry, places_json: &str) -> usize {
    let mut n = 0;
    for c in places_candidates(places_json) {
        let video = true;
        let music = matches!(c.kind, Kind::Jellyfin); // Jellyfin serves both on this box
        match r.add(&c.name, c.kind, &c.url, video, music) {
            Ok(_) => n += 1,
            Err(crate::servers::AddError::Duplicate(_)) => {
                // Already known: keep the entry; still useful as a find result.
            }
            Err(_) => {}
        }
    }
    n
}

#[derive(Debug, Clone)]
struct PlaceCand {
    name: String,
    kind: Kind,
    url: String,
    /// Network Neighbourhood place id (also used as Video's last_server when present).
    place_id: String,
    username: String,
    credential_file: String,
    credential_scope: String,
}

fn places_candidates(json: &str) -> Vec<PlaceCand> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let arr = v.as_array().or_else(|| v["places"].as_array());
    let Some(arr) = arr else { return vec![] };
    arr.iter()
        .filter_map(|p| {
            let protocol = p["protocol"].as_str()?;
            let kind = match protocol {
                "video" | "jellyfin" => Kind::Jellyfin,
                "subsonic" | "navidrome" | "airsonic" => Kind::Subsonic,
                _ => return None,
            };
            let host = p["host"].as_str().unwrap_or("").trim();
            let url = p["url"].as_str().unwrap_or("").trim();
            let url = if !url.is_empty() {
                crate::servers::normalize_url(url)?
            } else if !host.is_empty() {
                let port = p["port"].as_u64().unwrap_or(match kind {
                    Kind::Jellyfin => 8096,
                    Kind::Subsonic => 4533,
                    Kind::Plex => 32400,
                });
                crate::servers::normalize_url(&format!("http://{host}:{port}"))?
            } else {
                return None;
            };
            let name = p["name"].as_str().unwrap_or("").trim();
            let name = if name.is_empty() { host.to_string() } else { name.to_string() };
            Some(PlaceCand {
                name,
                kind,
                url,
                place_id: p["id"].as_str().unwrap_or("").to_string(),
                username: p["username"].as_str().unwrap_or("").to_string(),
                credential_file: p["credential_file"].as_str().unwrap_or("").to_string(),
                credential_scope: p["credential_scope"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect()
}

pub fn read_system_places() -> String {
    std::fs::read_to_string(SYSTEM_PLACES).unwrap_or_default()
}

/// Make `id` the default for Video and Music (when it serves them) and mirror into the apps' last-server files.
pub fn set_default(r: &mut Registry, id: &str) -> Result<String, String> {
    let Some(srv) = r.servers().iter().find(|s| s.id == id).cloned() else {
        return Err("That server is not in the list".into());
    };
    if srv.video {
        let _ = r.set_default(Media::Video, id);
    }
    if srv.music {
        let _ = r.set_default(Media::Music, id);
    }
    if !save(r) {
        return Err("Could not save the server list".into());
    }
    mirror_to_video(&srv, &read_system_places());
    mirror_to_music(&srv);
    Ok(format!("{} is the default for Video and Music", srv.name))
}

/// Video settings + manual servers.json so Lean Back auto-connects to this server.
fn mirror_to_video(srv: &Server, places_json: &str) {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let Some(home) = home else { return };
    let cfg = home.join(".config").join("neighbourhood-video");
    let _ = std::fs::create_dir_all(&cfg);

    // Prefer the Network Neighbourhood place id so discover() can find the same entry (and its credentials).
    let place = places_candidates(places_json).into_iter().find(|c| c.url == srv.url && matches!((c.kind, srv.kind), (Kind::Jellyfin, Kind::Jellyfin) | (Kind::Subsonic, Kind::Subsonic) | (Kind::Plex, Kind::Plex)));
    let (id, username, cred_file, cred_scope) = match &place {
        Some(p) if !p.place_id.is_empty() => (p.place_id.clone(), p.username.clone(), p.credential_file.clone(), p.credential_scope.clone()),
        _ => (srv.id.clone(), String::new(), String::new(), String::new()),
    };

    let cand = VideoCand {
        id: id.clone(),
        name: srv.name.clone(),
        kind: match srv.kind {
            Kind::Jellyfin => "jellyfin",
            Kind::Subsonic => "subsonic",
            Kind::Plex => "plex",
        }
        .into(),
        base_url: format!("{}/", srv.url.trim_end_matches('/')),
        username,
        origin: "manual".into(),
        credential_file: cred_file,
        credential_scope: cred_scope,
        reachable: None,
    };
    let servers_path = cfg.join("servers.json");
    let mut list: Vec<VideoCand> = std::fs::read_to_string(&servers_path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    list.retain(|c| c.base_url.trim_end_matches('/').to_ascii_lowercase() != srv.url.trim_end_matches('/').to_ascii_lowercase());
    list.insert(0, cand);
    let _ = write_json(&servers_path, &list);

    // last_server in settings.json
    let settings_path = cfg.join("settings.json");
    let mut settings: Value = std::fs::read_to_string(&settings_path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| Value::Object(Default::default()));
    if let Some(obj) = settings.as_object_mut() {
        obj.insert("last_server".into(), Value::String(id));
    }
    let _ = write_json(&settings_path, &settings);
}

fn mirror_to_music(srv: &Server) {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let Some(home) = home else { return };
    let cfg = home.join(".config").join("neighbourhood-music");
    let _ = std::fs::create_dir_all(&cfg);
    let path = cfg.join("servers.json");
    #[derive(Serialize, Deserialize)]
    struct MusicFile {
        servers: Vec<MusicCand>,
    }
    #[derive(Serialize, Deserialize, Clone)]
    struct MusicCand {
        id: String,
        name: String,
        kind: String,
        base_url: String,
        username: String,
        #[serde(default)]
        password: String,
        #[serde(default)]
        from_neighbourhood: bool,
    }
    let mut file: MusicFile = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(MusicFile { servers: vec![] });
    let kind = match srv.kind {
        Kind::Jellyfin => "jellyfin",
        Kind::Subsonic => "subsonic",
        Kind::Plex => "plex",
    };
    file.servers.retain(|c| c.base_url.trim_end_matches('/').to_ascii_lowercase() != srv.url.trim_end_matches('/').to_ascii_lowercase());
    file.servers.insert(
        0,
        MusicCand {
            id: srv.id.clone(),
            name: srv.name.clone(),
            kind: kind.into(),
            base_url: srv.url.clone(),
            username: String::new(),
            password: String::new(),
            from_neighbourhood: false,
        },
    );
    let _ = write_json(&path, &file);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VideoCand {
    id: String,
    name: String,
    kind: String,
    base_url: String,
    username: String,
    origin: String,
    #[serde(default)]
    credential_file: String,
    #[serde(default)]
    credential_scope: String,
    #[serde(default)]
    reachable: Option<bool>,
}

fn write_json<T: Serialize>(path: &Path, v: &T) -> bool {
    let Ok(text) = serde_json::to_string_pretty(v) else { return false };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text + "\n").is_err() {
        return false;
    }
    std::fs::rename(tmp, path).is_ok()
}

/// Find servers (system places), add new ones to the registry, return a toast.
pub fn find_and_import() -> (Registry, String) {
    let mut r = load();
    let json = read_system_places();
    if json.trim().is_empty() {
        return (r, "No Network Neighbourhood places file on this TV yet".into());
    }
    let n = import_from_places(&mut r, &json);
    let _ = save(&r);
    let msg = match (n, r.servers().len()) {
        (0, 0) => "No media servers in Network Neighbourhood".into(),
        (0, _) => format!("Already had {} server{}", r.servers().len(), if r.servers().len() == 1 { "" } else { "s" }),
        (n, _) => format!("Added {n} server{}", if n == 1 { "" } else { "s" }),
    };
    (r, msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACES: &str = r#"{
      "places": [
        {"id":"ffdf","name":"172.20.0.2 (Video)","protocol":"video","host":"172.20.0.2","port":null,"username":"root","credential_file":"ffdf.cred","credential_scope":"machine","url":""},
        {"id":"ssh","name":"ssh","protocol":"ssh","host":"172.20.0.2"}
      ]
    }"#;

    #[test]
    fn places_import_keeps_jellyfin_only_and_marks_a_default() {
        let mut r = Registry::default();
        assert_eq!(import_from_places(&mut r, PLACES), 1);
        assert_eq!(r.servers().len(), 1);
        assert_eq!(r.default_for(Media::Video).unwrap().url, "http://172.20.0.2:8096");
        assert!(r.default_for(Media::Music).is_some(), "Jellyfin serves music too");
        assert_eq!(import_from_places(&mut r, PLACES), 0, "duplicate address is not added again");
        let (labels, def) = state_labels(&r);
        assert!(labels[0].contains("Default"));
        assert!(def.unwrap().contains("172.20.0.2"));
    }
}
