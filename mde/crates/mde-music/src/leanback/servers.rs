//! The Lean Back server menu (W1002): which servers to offer and how to name them. Discovery returns the same server
//! several times (Network Neighbourhood places, saved and manual entries), so the list is reduced to one entry per
//! server (address + kind + user), only music servers are kept, and the one in use is marked and listed first.

use crate::model::{BackendKind, ServerTarget};

/// What makes two entries the same server: its address (scheme, case and a trailing slash do not matter), kind and user.
fn key(s: &ServerTarget) -> (String, BackendKind, String) {
    let url = crate::urlfix::normalize_http_url(&s.base_url).trim_end_matches('/').to_ascii_lowercase();
    let url = url.trim_start_matches("https://").trim_start_matches("http://").to_string();
    (url, s.kind, s.username.trim().to_ascii_lowercase())
}

fn host_of(url: &str) -> String {
    let u = crate::urlfix::normalize_http_url(url);
    u.trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/').to_string()
}

fn kind_label(k: BackendKind) -> &'static str {
    match k {
        BackendKind::Jellyfin => "Jellyfin",
        BackendKind::Subsonic => "Airsonic / Navidrome",
        BackendKind::YoutubeMusic => "YouTube Music",
        BackendKind::Dlna => "DLNA",
    }
}

/// A readable name: the server's own name unless that is just an address, then the host.
pub fn display_name(s: &ServerTarget) -> String {
    friendly(s)
}

fn friendly(s: &ServerTarget) -> String {
    let n = s.name.trim();
    if n.is_empty() || n.starts_with("http://") || n.starts_with("https://") {
        host_of(&s.base_url)
    } else {
        n.to_string()
    }
}

/// One entry per server, music servers only, the one in use first. Returns the servers and their labels (same order).
pub fn menu(list: Vec<ServerTarget>, current: Option<&ServerTarget>) -> (Vec<ServerTarget>, Vec<String>) {
    let cur_key = current.map(key);
    let mut out: Vec<ServerTarget> = Vec::new();
    for s in list.into_iter().filter(|s| matches!(s.kind, BackendKind::Jellyfin | BackendKind::Subsonic)) {
        let k = key(&s);
        match out.iter().position(|o| key(o) == k) {
            // Keep the friendlier of two duplicates (a real name beats an address), never replace the one in use.
            Some(i) => {
                let better = friendly(&out[i]).contains('.') && !friendly(&s).contains('.') && !out[i].name.is_empty() && out[i].name.starts_with("http");
                if better && current.map(|c| c.id.as_str()) != Some(out[i].id.as_str()) {
                    out[i] = s;
                }
            }
            None => out.push(s),
        }
    }
    // The one in use first (stable otherwise).
    if let Some(ck) = &cur_key {
        out.sort_by_key(|s| key(s) != *ck);
    }
    let labels = out
        .iter()
        .map(|s| {
            let mark = if cur_key.as_ref() == Some(&key(s)) { "  \u{2713} in use" } else { "" };
            format!("{} \u{b7} {}{mark}", friendly(s), kind_label(s.kind))
        })
        .collect();
    (out, labels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str, name: &str, url: &str, kind: BackendKind, user: &str) -> ServerTarget {
        ServerTarget { id: id.into(), name: name.into(), kind, base_url: url.into(), username: user.into(), password: String::new(), from_neighbourhood: false }
    }

    #[test]
    fn duplicates_collapse_to_one_entry_a_real_name_beats_an_address_and_other_kinds_are_dropped() {
        let list = vec![
            s("1", "http://172.20.0.2:4040", "http://172.20.0.2:4040", BackendKind::Subsonic, "me"),
            s("2", "Navidrome", "http://172.20.0.2:4040/", BackendKind::Subsonic, "me"),
            s("3", "172.20.0.2:4040", "172.20.0.2:4040", BackendKind::Subsonic, "ME"),
            s("4", "Home Jellyfin", "http://172.20.0.2:8096", BackendKind::Jellyfin, "me"),
            s("5", "Living room", "http://172.20.0.9:8200", BackendKind::Dlna, ""),
            s("6", "YT", "", BackendKind::YoutubeMusic, ""),
        ];
        let (servers, labels) = menu(list, None);
        assert_eq!(servers.len(), 2, "{labels:?}");
        assert_eq!(labels, vec!["Navidrome \u{b7} Airsonic / Navidrome".to_string(), "Home Jellyfin \u{b7} Jellyfin".to_string()]);
    }

    #[test]
    fn the_one_in_use_is_first_and_marked_and_is_never_swapped_for_a_duplicate() {
        let cur = s("4", "Home Jellyfin", "http://172.20.0.2:8096", BackendKind::Jellyfin, "me");
        let list = vec![s("1", "Navidrome", "http://172.20.0.2:4040", BackendKind::Subsonic, "me"), cur.clone(), s("9", "http://172.20.0.2:8096", "http://172.20.0.2:8096/", BackendKind::Jellyfin, "me")];
        let (servers, labels) = menu(list, Some(&cur));
        assert_eq!(servers[0].id, "4");
        assert!(labels[0].ends_with("\u{2713} in use") && !labels[1].contains("in use"), "{labels:?}");
        assert_eq!(servers.len(), 2);
    }

    #[test]
    fn a_name_that_is_only_an_address_is_shown_as_the_host() {
        let (_, l) = menu(vec![s("1", "https://music.example.org/", "https://music.example.org/", BackendKind::Subsonic, "u")], None);
        assert_eq!(l[0], "music.example.org \u{b7} Airsonic / Navidrome");
    }
}
