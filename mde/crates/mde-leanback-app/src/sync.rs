//! Write-back to the household's Airsonic (EPIC-SYNC): plays, resume points and stars are put in the outbox the moment they happen and a
//! worker thread sends them whenever the server can be reached. Nothing here ever blocks the picture: `bookmark`, `scrobble` and
//! `star` only write a small file.

use nm::backend::subsonic::SubsonicBackend;
use nm::model::BackendKind;
use serde_json::json;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use mde_media_core::outbox::{Entry, Outbox, Sent};

static OUTBOX: OnceLock<Mutex<Outbox>> = OnceLock::new();

fn outbox() -> &'static Mutex<Outbox> {
    OUTBOX.get_or_init(|| Mutex::new(Outbox::open(&Outbox::default_path())))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Start the worker that sends the outbox. Call once at start-up.
pub fn start() {
    let _ = outbox();
    std::thread::Builder::new()
        .name("sync-outbox".into())
        .spawn(|| {
            let mut backend: Option<SubsonicBackend> = None;
            let mut last_sweep = std::time::Instant::now() - Duration::from_secs(6 * 3600) + Duration::from_secs(120);
            loop {
                std::thread::sleep(Duration::from_secs(5));
                if last_sweep.elapsed() > Duration::from_secs(6 * 3600) {
                    last_sweep = std::time::Instant::now();
                    if backend.is_none() {
                        backend = connect();
                    }
                    if let Some(be) = backend.as_ref() {
                        sweep_podcasts(be);
                    }
                }
                let due = outbox().lock().map(|o| !o.is_empty()).unwrap_or(false);
                if !due {
                    continue;
                }
                if backend.is_none() {
                    backend = connect();
                }
                let Some(be) = backend.as_ref() else { continue };
                let failed = std::cell::Cell::new(false);
                if let Ok(mut o) = outbox().lock() {
                    let pass = o.drain(now(), |e| {
                        let r = send(be, e);
                        if matches!(r, Sent::Retry(_)) {
                            failed.set(true);
                        }
                        r
                    });
                    if pass.sent > 0 || pass.refused > 0 || pass.waiting > 0 {
                        note(&format!("sent {}, refused {}, waiting {}", pass.sent, pass.refused, pass.waiting));
                    }
                }
                if failed.get() {
                    backend = None; // reconnect next time (the address or the login may have changed)
                }
            }
        })
        .ok();
}

/// The last thing sync did, kept beside the outbox so Settings (and a person with a shell) can see why nothing is moving.
fn note(text: &str) {
    let path = Outbox::default_path().with_file_name("sync-status.txt");
    let _ = std::fs::write(path, format!("{} {text}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S")));
}

/// The household's Airsonic: the same server the radio and podcast lists come from.
fn connect() -> Option<SubsonicBackend> {
    let servers = match nm::places::list_servers() {
        Ok(s) => s,
        Err(e) => {
            note(&format!("could not read the saved servers: {e:#}"));
            return None;
        }
    };
    // Only Subsonic servers hold stations, plays and bookmarks (a Jellyfin place is for video), then the usual startup choice.
    let servers: Vec<_> = servers.into_iter().filter(|s| s.kind == BackendKind::Subsonic).collect();
    let Some(target) = nm::places::startup_server(servers, None) else {
        note("no Airsonic server is set up");
        return None;
    };
    match SubsonicBackend::connect(&target) {
        Ok(be) => Some(be),
        Err(e) => {
            note(&format!("could not connect to {}: {e:#}", target.base_url));
            None
        }
    }
}

/// A Subsonic error code in the message ("[70] ...").
fn error_code(msg: &str) -> Option<i64> {
    let rest = msg.strip_prefix('[')?;
    rest[..rest.find(']')?].parse().ok()
}

/// Whether the server's answer to a failed call means "try again later" or "never".
pub fn classify(err: &str) -> Sent {
    match error_code(err) {
        // 70: the item is gone; 10: a missing parameter, which will not get better by waiting.
        Some(70) | Some(10) => Sent::Refused(err.to_string()),
        _ => Sent::Retry(err.to_string()),
    }
}

fn send(be: &SubsonicBackend, e: &Entry) -> Sent {
    let p = &e.payload;
    let id = p["id"].as_str().unwrap_or("");
    let result = match e.kind.as_str() {
        "bookmark" => be.create_bookmark(id, p["position_ms"].as_u64().unwrap_or(0), "MDE Leanback"),
        "scrobble" => be.scrobble_at(id, p["time_ms"].as_i64().unwrap_or(0), p["submission"].as_bool().unwrap_or(true)),
        "star" => nm::backend::MediaBackend::set_favorite(be, id, p["on"].as_bool().unwrap_or(true)),
        "rating" => be.set_rating(id, p["rating"].as_u64().unwrap_or(0) as u8),
        "queue" => {
            let ids: Vec<String> = p["ids"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
            be.save_play_queue(&ids, p["current"].as_str(), p["position_ms"].as_u64().unwrap_or(0))
        }
        "playlist" => {
            let ids: Vec<String> = p["ids"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
            be.create_playlist(p["name"].as_str().unwrap_or("MDE Leanback"), &ids)
        }
        "station" => be.create_radio_station(p["url"].as_str().unwrap_or(""), p["name"].as_str().unwrap_or(""), p["homepage"].as_str().unwrap_or("")),
        "podcast-download" => be.download_podcast_episode(id),
        "podcast-subscribe" => nm::backend::MediaBackend::subscribe_podcast(be, p["feed"].as_str().unwrap_or("")),
        other => return Sent::Refused(format!("unknown kind {other}")),
    };
    match result {
        Ok(()) => Sent::Done,
        Err(err) => classify(&format!("{err:#}")),
    }
}

fn push(kind: &str, key: Option<&str>, payload: serde_json::Value) {
    if let Ok(mut o) = outbox().lock() {
        if let Err(e) = o.push(kind, key, payload, now()) {
            tracing::warn!("could not queue a {kind}: {e:#}");
        }
    }
}

/// A new playlist on the server from song ids.
pub fn playlist(name: &str, ids: &[String]) {
    if name.is_empty() || ids.is_empty() {
        return;
    }
    push("playlist", None, json!({"name": name, "ids": ids}));
}

/// Subscribe the server to a podcast feed (the server then downloads its episodes).
pub fn podcast_subscribe(feed_url: &str) {
    if feed_url.is_empty() {
        return;
    }
    push("podcast-subscribe", Some(feed_url), json!({"feed": feed_url}));
}

/// A radio favourite kept as a station on the server.
pub fn station(name: &str, url: &str, homepage: &str) {
    if url.is_empty() || name.is_empty() {
        return;
    }
    push("station", Some(url), json!({"name": name, "url": url, "homepage": homepage}));
}

/// How many days a finished podcast episode stays on the server (file `retention-days` beside the outbox; 0 turns deleting off).
fn retention_days() -> i64 {
    let path = Outbox::default_path().with_file_name("retention-days");
    std::fs::read_to_string(path).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(nm::retention::DEFAULT_DAYS)
}

/// One sweep: delete finished, downloaded, unstarred podcast episodes older than the retention period (R-S4). Returns how many went.
pub fn sweep_podcasts(be: &SubsonicBackend) -> usize {
    let days = retention_days();
    let Ok(eps) = be.podcast_episode_states() else { return 0 };
    // If the star list cannot be read, delete nothing: a star must never be lost to a failed lookup.
    let Ok(starred) = be.starred_song_ids() else { return 0 };
    let starred: std::collections::BTreeSet<String> = starred.into_iter().collect();
    let played = nm::podcasts::library::played_set();
    let gone = nm::retention::deletable(&eps, &played, &starred, now(), days);
    let mut n = 0;
    for id in &gone {
        if be.delete_podcast_episode(id).is_ok() {
            n += 1;
        }
    }
    if !gone.is_empty() {
        note(&format!("removed {n} finished podcast episode(s) older than {days} days"));
    }
    n
}

/// Save a resume point for an episode or long track (only the latest one waiting is kept).
pub fn bookmark(id: &str, position_secs: u64) {
    if id.is_empty() {
        return;
    }
    push("bookmark", Some(id), json!({"id": id, "position_ms": position_secs * 1000}));
}

/// A play: `submission` true counts it, false is "now playing".
pub fn scrobble(id: &str, time_ms: i64, submission: bool) {
    if id.is_empty() {
        return;
    }
    let key = if submission { None } else { Some("now-playing") };
    push("scrobble", key, json!({"id": id, "time_ms": time_ms, "submission": submission}));
}

/// Save the play queue (the whole list, the song on now and where in it) so another device can pick it up. Only the latest is kept.
pub fn play_queue(ids: &[String], current: &str, position_secs: u64) {
    if ids.is_empty() || current.is_empty() || !ids.iter().any(|i| i == current) {
        return;
    }
    push("queue", Some("play-queue"), json!({"ids": ids, "current": current, "position_ms": position_secs * 1000}));
}

/// A star rating, 1-5.
pub fn rating(id: &str, stars: u8) {
    push("rating", Some(id), json!({"id": id, "rating": stars.min(5)}));
}

pub fn star(id: &str, on: bool) {
    push("star", Some(id), json!({"id": id, "on": on}));
}

/// How many writes are waiting (for Settings).
pub fn waiting() -> usize {
    outbox().lock().map(|o| o.len()).unwrap_or(0)
}

/// The server's resume point for an item, in seconds, fetched in the background. The callback runs on the worker thread.
pub fn pull_bookmark(id: &str, done: impl FnOnce(u64) + Send + 'static) {
    let id = id.to_string();
    std::thread::spawn(move || {
        if let Some(be) = connect() {
            if let Ok(list) = be.bookmarks() {
                if let Some(b) = list.into_iter().find(|b| b.entry_id == id) {
                    done(b.position_ms / 1000);
                }
            }
        }
    });
}

/// The song id in a Subsonic stream address (`.../rest/stream.view?...&id=344&...`).
pub fn stream_id(uri: &str) -> Option<String> {
    let q = uri.split_once('?')?.1;
    q.split('&').find_map(|kv| kv.strip_prefix("id=")).map(|v| urlencoding::decode(v).map(|c| c.into_owned()).unwrap_or_else(|_| v.to_string())).filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_song_id_is_read_out_of_a_stream_address() {
        assert_eq!(stream_id("http://h:4040/rest/stream.view?u=a&t=b&s=c&v=1.16.1&c=x&id=344&maxBitRate=0").as_deref(), Some("344"));
        assert_eq!(stream_id("http://h/rest/stream.view?id=a%20b").as_deref(), Some("a b"));
        assert_eq!(stream_id("http://h/stream.mp3"), None);
        assert_eq!(stream_id("http://h/rest/stream.view?id=&x=1"), None);
    }

    #[test]
    fn a_missing_item_is_dropped_but_everything_else_is_retried() {
        assert!(matches!(classify("[70] Song not found"), Sent::Refused(_)));
        assert!(matches!(classify("[40] Wrong username or password"), Sent::Retry(_)), "bad login: keep the writes, the owner can fix it");
        assert!(matches!(classify("GET scrobble: connection refused"), Sent::Retry(_)));
        assert!(matches!(classify("[0] a generic error"), Sent::Retry(_)));
        assert_eq!(error_code("[70] x"), Some(70));
        assert_eq!(error_code("nothing"), None);
    }
}
