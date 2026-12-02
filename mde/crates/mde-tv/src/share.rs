//! Things shared to the box from a phone (W1178, KDE Connect "Share"): a URL or a file. Only what MDE TV can play
//! is opened; everything else answers "Can't open this on the TV." and nothing is run or fetched here. Pure
//! routing: the result is an [`Effect`] the host carries out.
//!
//! * a YouTube link (watch, youtu.be, shorts, playlist, music.youtube.com) opens in Video's YouTube screen;
//! * a link to one of the user's own Jellyfin servers opens that item;
//! * a media file path (audio or video) is offered to play now;
//! * anything else, non-http(s) schemes, odd characters and over-long links are refused.

use leanback::app::AppId;
use leanback::screen::{Effect, Route};
use url::Url;

pub const CANT_OPEN: &str = "Can't open this on the TV.";
const MAX_LEN: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Share {
    YouTube { id: String, playlist: bool },
    Jellyfin { server: String, item: String },
    File { path: String, video: bool },
    Unsupported,
}

const VIDEO_EXT: [&str; 7] = ["mkv", "mp4", "avi", "mov", "m4v", "webm", "ts"];
const AUDIO_EXT: [&str; 7] = ["flac", "mp3", "m4a", "ogg", "opus", "wav", "aac"];

fn clean(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_LEN && !s.chars().any(|c| c.is_control())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Route a shared URL. `servers` are the hosts (with optional port) of the user's own Jellyfin servers.
pub fn route_url(text: &str, servers: &[String]) -> Share {
    let text = text.trim();
    if !clean(text) {
        return Share::Unsupported;
    }
    let Ok(u) = Url::parse(text) else { return Share::Unsupported };
    if !matches!(u.scheme(), "http" | "https") {
        return Share::Unsupported;
    }
    let Some(host) = u.host_str().map(|h| h.to_ascii_lowercase()) else { return Share::Unsupported };
    let query = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.to_string());

    let yt_host = matches!(host.as_str(), "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtu.be");
    if yt_host {
        if host == "youtu.be" {
            let id = u.path().trim_start_matches('/');
            return if valid_id(id) { Share::YouTube { id: id.to_string(), playlist: false } } else { Share::Unsupported };
        }
        if u.path() == "/watch" {
            if let Some(id) = query("v").filter(|i| valid_id(i)) {
                return Share::YouTube { id, playlist: false };
            }
        }
        if u.path() == "/playlist" {
            if let Some(id) = query("list").filter(|i| valid_id(i)) {
                return Share::YouTube { id, playlist: true };
            }
        }
        if let Some(id) = u.path().strip_prefix("/shorts/").filter(|i| valid_id(i)) {
            return Share::YouTube { id: id.to_string(), playlist: false };
        }
        return Share::Unsupported;
    }

    // A link into one of the user's own Jellyfin servers: host[:port] must match, and the fragment or query
    // carries `id=<item>` (the web client's `#!/details?id=...`).
    let hostport = match u.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.clone(),
    };
    if servers.iter().any(|s| s.eq_ignore_ascii_case(&hostport)) {
        let from_fragment = u.fragment().and_then(|f| f.split_once('?')).and_then(|(_, q)| q.split('&').find_map(|kv| kv.strip_prefix("id=")).map(str::to_string));
        if let Some(item) = from_fragment.or_else(|| query("id")).filter(|i| valid_id(i)) {
            return Share::Jellyfin { server: hostport, item };
        }
    }
    Share::Unsupported
}

/// Route a shared file by its extension. Only a plain absolute path with a known media extension is accepted.
pub fn route_file(path: &str) -> Share {
    if !clean(path) || !path.starts_with('/') || path.split('/').any(|p| p == "..") {
        return Share::Unsupported;
    }
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if VIDEO_EXT.contains(&ext.as_str()) {
        Share::File { path: path.to_string(), video: true }
    } else if AUDIO_EXT.contains(&ext.as_str()) {
        Share::File { path: path.to_string(), video: false }
    } else {
        Share::Unsupported
    }
}

/// What the host should do. A refusal becomes a toast.
pub fn to_effect(s: &Share) -> Effect {
    match s {
        Share::YouTube { id, playlist } => Effect::Open(AppId::Video, Route::Other(format!("youtube:{}:{id}", if *playlist { "playlist" } else { "watch" }))),
        Share::Jellyfin { server, item } => Effect::Open(AppId::Video, Route::Other(format!("jellyfin:{server}:{item}"))),
        Share::File { path, video } => Effect::Open(if *video { AppId::Video } else { AppId::Music }, Route::Other(format!("file:{path}"))),
        Share::Unsupported => Effect::Toast(CANT_OPEN.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn servers() -> Vec<String> {
        vec!["jelly.home:8096".into(), "192.168.1.5:8096".into()]
    }

    #[test]
    fn youtube_links_in_every_shape_open_in_video() {
        let yt = |s: &str| route_url(s, &[]);
        let id = |i: &str| Share::YouTube { id: i.into(), playlist: false };
        assert_eq!(yt("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=10"), id("dQw4w9WgXcQ"));
        assert_eq!(yt("https://youtu.be/dQw4w9WgXcQ?si=abc"), id("dQw4w9WgXcQ"));
        assert_eq!(yt("https://m.youtube.com/watch?v=abc_DEF-123"), id("abc_DEF-123"));
        assert_eq!(yt("https://music.youtube.com/watch?v=xyz"), id("xyz"));
        assert_eq!(yt("https://www.youtube.com/shorts/short1"), id("short1"));
        assert_eq!(yt("https://www.youtube.com/playlist?list=PL123"), Share::YouTube { id: "PL123".into(), playlist: true });
    }

    #[test]
    fn a_youtube_link_without_a_usable_id_is_refused() {
        for bad in ["https://www.youtube.com/", "https://www.youtube.com/watch", "https://www.youtube.com/watch?v=", "https://youtu.be/", "https://www.youtube.com/watch?v=a$b", "https://www.youtube.com/channel/UC1"] {
            assert_eq!(route_url(bad, &[]), Share::Unsupported, "{bad}");
        }
    }

    #[test]
    fn a_link_into_the_users_own_jellyfin_opens_that_item_and_a_stranger_does_not() {
        let s = servers();
        assert_eq!(route_url("http://jelly.home:8096/web/index.html#!/details?id=abc123&serverId=x", &s), Share::Jellyfin { server: "jelly.home:8096".into(), item: "abc123".into() });
        assert_eq!(route_url("http://192.168.1.5:8096/web/#!/details?id=ff00", &s), Share::Jellyfin { server: "192.168.1.5:8096".into(), item: "ff00".into() });
        assert_eq!(route_url("http://JELLY.home:8096/x?id=q1", &s), Share::Jellyfin { server: "jelly.home:8096".into(), item: "q1".into() }, "host match ignores case, an id in the query works");
        assert_eq!(route_url("http://evil.example:8096/web/#!/details?id=abc", &s), Share::Unsupported);
        assert_eq!(route_url("http://jelly.home:9999/web/#!/details?id=abc", &s), Share::Unsupported, "wrong port is another service");
        assert_eq!(route_url("http://jelly.home:8096/web/#!/home", &s), Share::Unsupported, "no item to open");
    }

    #[test]
    fn only_http_and_https_clean_short_links_are_accepted() {
        let s = servers();
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "ftp://x/y", "intent://x", "not a url", "", "   ", "https://youtu.be/ab\ncd"] {
            assert_eq!(route_url(bad, &s), Share::Unsupported, "{bad:?}");
        }
        let long = format!("https://www.youtube.com/watch?v=a&x={}", "z".repeat(3000));
        assert_eq!(route_url(&long, &s), Share::Unsupported, "over-long links are refused");
    }

    #[test]
    fn media_files_route_by_extension_to_the_right_app() {
        assert_eq!(route_file("/home/leanback/Downloads/film.MKV"), Share::File { path: "/home/leanback/Downloads/film.MKV".into(), video: true });
        assert_eq!(route_file("/tmp/song.flac"), Share::File { path: "/tmp/song.flac".into(), video: false });
        for bad in ["relative/song.flac", "/tmp/../etc/song.flac", "/tmp/readme.txt", "/tmp/noext", "", "/tmp/a\nb.mp3"] {
            assert_eq!(route_file(bad), Share::Unsupported, "{bad:?}");
        }
    }

    #[test]
    fn the_effect_names_the_app_and_a_refusal_is_a_toast() {
        let y = to_effect(&Share::YouTube { id: "abc".into(), playlist: true });
        assert_eq!(y, Effect::Open(AppId::Video, Route::Other("youtube:playlist:abc".into())));
        assert_eq!(to_effect(&Share::File { path: "/t/a.mp3".into(), video: false }), Effect::Open(AppId::Music, Route::Other("file:/t/a.mp3".into())));
        assert_eq!(to_effect(&Share::Unsupported), Effect::Toast("Can't open this on the TV.".into()));
    }
}
