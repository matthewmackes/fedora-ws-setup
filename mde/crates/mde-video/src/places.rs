//! W712: find servers via Network Neighbourhood (D-Bus), never by scanning ourselves.
//! Falls back to NN's places file if the daemon is not running, and always merges
//! manually added servers.

use anyhow::{Context, Result};
use mde_media_core::model::BackendKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

const DBUS_NAME: &str = "org.mde.NetworkNeighbourhood1";
const DBUS_PATH: &str = "/org/mde/NetworkNeighbourhood1";
const SYSTEM_PLACES: &str = "/etc/network-neighbourhood/places.json";
const SYSTEM_CREDS: &str = "/etc/network-neighbourhood/creds";

/// Where a server entry came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Saved as a place in Network Neighbourhood.
    Saved,
    /// Found by a Network Neighbourhood scan, not saved yet.
    Discovered,
    /// Added by hand in this app.
    Manual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub kind: BackendKind,
    pub base_url: String,
    pub username: String,
    pub origin: Origin,
    /// NN credential file name + scope, to look the password up later.
    #[serde(default)]
    pub credential_file: String,
    #[serde(default)]
    pub credential_scope: String,
    #[serde(default)]
    pub reachable: Option<bool>,
}

fn kind_of(protocol: &str) -> Option<BackendKind> {
    match protocol {
        "video" | "jellyfin" => Some(BackendKind::Jellyfin),
        "dlna" | "upnp" => Some(BackendKind::Dlna),
        _ => None,
    }
}

fn base_url(host: &str, port: Option<u64>, url: &str, kind: BackendKind) -> String {
    if !url.is_empty() {
        return mde_media_core::jellyfin::normalize_http_url(url);
    }
    let port = port.map(|p| p as u16).unwrap_or_else(|| kind.default_port());
    // Bracket bare IPv6 literals.
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
    format!("http://{host}:{port}")
}

/// Saved places. Accepts both the D-Bus shape (a JSON array) and the file shape (`{"places": [...]}`).
pub fn from_places_json(json: &str) -> Vec<Candidate> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let arr = v.as_array().or_else(|| v["places"].as_array());
    let s = |p: &Value, k: &str| p[k].as_str().unwrap_or("").to_string();
    arr.map(|a| {
        a.iter()
            .filter_map(|p| {
                let kind = kind_of(p["protocol"].as_str()?)?;
                Some(Candidate {
                    id: s(p, "id"),
                    name: s(p, "name"),
                    kind,
                    base_url: base_url(&s(p, "host"), p["port"].as_u64(), &s(p, "url"), kind),
                    username: s(p, "username"),
                    origin: Origin::Saved,
                    credential_file: s(p, "credential_file"),
                    credential_scope: s(p, "credential_scope"),
                    reachable: None,
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Scan results (`{"hosts": [...]}`), media servers only.
pub fn from_discovered_json(json: &str) -> Vec<Candidate> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let s = |p: &Value, k: &str| p[k].as_str().unwrap_or("").to_string();
    v["hosts"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let kind = kind_of(p["protocol"].as_str()?)?;
                    let host = s(p, "host");
                    Some(Candidate {
                        id: format!("discovered:{host}:{}", p["port"].as_u64().unwrap_or(0)),
                        name: s(p, "name"),
                        kind,
                        base_url: base_url(&host, p["port"].as_u64(), &s(p, "url"), kind),
                        username: String::new(),
                        origin: Origin::Discovered,
                        credential_file: String::new(),
                        credential_scope: String::new(),
                        reachable: p["reachable"].as_bool(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Saved first, then manual, then discovered; one entry per server URL.
pub fn merge(saved: Vec<Candidate>, manual: Vec<Candidate>, discovered: Vec<Candidate>) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    for c in saved.into_iter().chain(manual).chain(discovered) {
        let key = c.base_url.trim_end_matches('/').to_lowercase();
        if !out.iter().any(|e| e.base_url.trim_end_matches('/').to_lowercase() == key) {
            out.push(c);
        }
    }
    out
}

fn dbus_call(method: &str) -> Result<String> {
    let conn = zbus::blocking::connection::Builder::system()?
        .method_timeout(Duration::from_secs(8))
        .build()
        .context("connect to the system bus")?;
    let proxy = zbus::blocking::Proxy::new(&conn, DBUS_NAME, DBUS_PATH, DBUS_NAME)?;
    proxy.call::<_, _, String>(method, &()).with_context(|| format!("Network Neighbourhood {method}"))
}

fn manual_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("servers.json")
}

pub fn load_manual() -> Vec<Candidate> {
    std::fs::read_to_string(manual_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save_manual(list: &[Candidate]) -> Result<()> {
    let p = manual_path();
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(p, serde_json::to_string_pretty(list)?)?;
    Ok(())
}

/// Everything the picker shows. D-Bus first, file fallback for saved places.
pub fn discover() -> Vec<Candidate> {
    let saved = match dbus_call("ListPlaces") {
        Ok(j) => from_places_json(&j),
        Err(e) => {
            tracing::info!("Network Neighbourhood daemon unavailable ({e:#}); reading places file");
            std::fs::read_to_string(SYSTEM_PLACES).map(|t| from_places_json(&t)).unwrap_or_default()
        }
    };
    let discovered = dbus_call("ListDiscovered").map(|j| from_discovered_json(&j)).unwrap_or_default();
    merge(saved, load_manual(), discovered)
}

/// Password for a saved place, if this user may read it (machine-scope files are root-only).
pub fn read_credential(c: &Candidate) -> Option<String> {
    if c.credential_file.is_empty() {
        return None;
    }
    let path = if c.credential_file.starts_with('/') {
        PathBuf::from(&c.credential_file)
    } else if c.credential_scope == "user" {
        dirs::config_dir()?.join("network-neighbourhood").join("creds").join(&c.credential_file)
    } else {
        PathBuf::from(SYSTEM_CREDS).join(&c.credential_file)
    };
    let text = std::fs::read_to_string(path).ok()?;
    let t = text.trim_end_matches(['\n', '\r']);
    (!t.is_empty()).then(|| t.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACES: &str = r#"[
      {"id":"a","name":"fileserver","protocol":"video","host":"172.20.0.2","port":null,"username":"root","credential_file":"a.cred","credential_scope":"machine","url":""},
      {"id":"b","name":"nas ssh","protocol":"ssh","host":"nas","port":22,"username":"x"},
      {"id":"c","name":"dlna","protocol":"dlna","host":"10.0.0.9","port":8200,"username":""},
      {"id":"d","name":"v6","protocol":"jellyfin","host":"fd00::1","port":8096,"username":"u"}
    ]"#;

    #[test]
    fn saved_places_keep_only_media_servers_with_default_ports_and_the_places_file_shape_works_too() {
        // Merged from `saved_places_keep_only_media_servers_with_default_ports` and `the_places_file_shape_works_too`; each runs in its own closure.
        (|| {
        let v = from_places_json(PLACES);
        assert_eq!(v.len(), 3, "ssh is not a media server");
        assert_eq!(v[0].base_url, "http://172.20.0.2:8096", "null port uses the Jellyfin default");
        assert_eq!(v[0].kind, BackendKind::Jellyfin);
        assert_eq!((v[0].username.as_str(), v[0].credential_file.as_str()), ("root", "a.cred"));
        assert_eq!(v[1].kind, BackendKind::Dlna);
        assert_eq!(v[2].base_url, "http://[fd00::1]:8096", "IPv6 literals are bracketed");
    })();
        (|| {
        let v = from_places_json(r#"{"places":[{"id":"a","name":"x","protocol":"video","host":"h","url":"https://j.example/"}]}"#);
        assert_eq!(v[0].base_url, "https://j.example");
    })();
    }

    #[test]
    fn discovered_hosts_are_unsaved_and_unauthenticated_and_merge_prefers_saved_and_dedupes_by_url() {
        // Merged from `discovered_hosts_are_unsaved_and_unauthenticated` and `merge_prefers_saved_and_dedupes_by_url`; each runs in its own closure.
        (|| {
        let j = r#"{"hosts":[
          {"name":"ssh:1.2.3.4","host":"1.2.3.4","protocol":"ssh","port":22,"url":"","reachable":true},
          {"name":"jf","host":"172.20.0.2","protocol":"video","port":8096,"url":"http://172.20.0.2:8096","reachable":true},
          {"name":"airsonic","host":"172.20.0.2","protocol":"audio","port":4040,"url":"http://172.20.0.2:4040"}]}"#;
        let v = from_discovered_json(j);
        assert_eq!(v.len(), 1, "audio and ssh are not video servers");
        assert_eq!((v[0].origin, v[0].reachable, v[0].username.as_str()), (Origin::Discovered, Some(true), ""));
    })();
        (|| {
        let saved = from_places_json(PLACES);
        let disc = from_discovered_json(r#"{"hosts":[{"name":"jf","host":"172.20.0.2","protocol":"video","port":8096,"url":"http://172.20.0.2:8096/"}]}"#);
        let merged = merge(saved, vec![], disc);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged.iter().filter(|c| c.base_url == "http://172.20.0.2:8096").count(), 1);
        assert_eq!(merged[0].origin, Origin::Saved, "the saved entry wins over the discovered one");
    })();
    }

    #[test]
    fn garbage_input_is_not_a_crash_and_credentials_read_from_a_file_and_trim_the_newline() {
        // Merged from `garbage_input_is_not_a_crash` and `credentials_read_from_a_file_and_trim_the_newline`; each runs in its own closure.
        (|| {
        assert!(from_places_json("not json").is_empty());
        assert!(from_places_json("null").is_empty());
        assert!(from_discovered_json("{}").is_empty());
    })();
        (|| {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("x.cred");
        std::fs::write(&f, "s3cret\n").unwrap();
        let c = Candidate {
            id: "a".into(), name: "a".into(), kind: BackendKind::Jellyfin, base_url: "http://h".into(), username: "u".into(),
            origin: Origin::Saved, credential_file: f.to_string_lossy().into(), credential_scope: "machine".into(), reachable: None,
        };
        assert_eq!(read_credential(&c).as_deref(), Some("s3cret"));
        let none = Candidate { credential_file: String::new(), ..c.clone() };
        assert_eq!(read_credential(&none), None);
        let missing = Candidate { credential_file: "/nonexistent/x".into(), ..c };
        assert_eq!(read_credential(&missing), None, "unreadable machine creds mean prompt, not panic");
    })();
    }

    #[test]
    fn live_daemon_query_does_not_panic() {
        // On a box without the daemon this simply falls back; either way, no panic.
        let v = discover();
        eprintln!("discovered {} candidate(s): {:?}", v.len(), v.iter().map(|c| (&c.name, c.origin)).collect::<Vec<_>>());
    }
}
