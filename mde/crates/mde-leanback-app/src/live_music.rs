//! Music channels from Live TV, offered on the Radio dial as stations. Pluto's "Music Videos" channels and Samsung TV Plus's
//! "Music" channels (Vevo, XITE, Stingray, ...) are video streams; here they play as sound only. They are picked from the same
//! cached lineups the Live guide uses, so nothing extra is downloaded to list them.

use nv::pluto::Program;
use std::collections::HashMap;
use std::sync::Mutex;

/// A Radio card whose `play` starts with this is a Live TV channel; what follows is the guide channel id.
pub const SCHEME: &str = "live-audio://";

#[derive(Debug, Clone)]
pub struct Station {
    pub id: String,
    pub name: String,
    pub logo: Option<String>,
    /// "Pluto" or "Samsung".
    pub source: &'static str,
}

/// What each station is showing right now comes from the guide's programme list.
static GUIDE: Mutex<Option<HashMap<String, Vec<(i64, i64, String)>>>> = Mutex::new(None);
/// A tune that had to start a Pluto session on a worker thread and is ready to play: (title, subtitle, address).
static READY: Mutex<Option<(String, String, String)>> = Mutex::new(None);
/// Which tune is the latest. A slow tune that finishes after the viewer has moved on is dropped, not played.
static LATEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Forget any tune still being resolved (the viewer tuned something else).
pub fn cancel_pending() {
    LATEST.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// A category that holds music channels ("Music", "Music Videos"); not "Ambiance" (background visuals) or anything else.
pub fn is_music_category(name: &str) -> bool {
    name.to_lowercase().contains("music")
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// Pick the music channels from a merged lineup: one per name (Samsung's copy wins over Pluto's, as it needs no session),
/// alphabetical.
pub fn pick(snap: &nv::pluto::LiveSnapshot) -> Vec<Station> {
    let music_ids: std::collections::HashSet<&str> = snap.categories.iter().filter(|c| is_music_category(&c.name)).map(|c| c.id.as_str()).collect();
    let mut by_name: HashMap<String, Station> = HashMap::new();
    for c in snap.channels.iter().filter(|c| c.stitched && c.category_ids.iter().any(|id| music_ids.contains(id.as_str()))) {
        let source = nv::fastchannels::source_tag(&c.id);
        let st = Station { id: c.id.clone(), name: c.name.clone(), logo: c.logo_url.clone(), source };
        let key = norm(&c.name);
        match by_name.get(&key) {
            Some(old) if old.source == "Samsung" || source != "Samsung" => {}
            _ => {
                by_name.insert(key, st);
            }
        }
    }
    let mut out: Vec<Station> = by_name.into_values().collect();
    out.sort_by_key(|s| s.name.to_lowercase());
    out
}

/// The music stations from the cached lineups, and remember their programme lists for "now playing".
pub fn stations() -> Vec<Station> {
    let now = chrono::Utc::now().timestamp();
    let Some(snap) = nv::pluto::load_from_disk(&nv::plutocache::DiskCache::default_location(), &nv::plutocache::Stats::default(), now) else {
        return Vec::new();
    };
    let snap = crate::live::merged(snap);
    let list = pick(&snap);
    let guide: HashMap<String, Vec<(i64, i64, String)>> = list
        .iter()
        .filter_map(|s| snap.guide.get(&s.id).map(|ps: &Vec<Program>| (s.id.clone(), ps.iter().map(|p| (p.start, p.stop, p.title.clone())).collect())))
        .collect();
    if let Ok(mut g) = GUIDE.lock() {
        *g = Some(guide);
    }
    list
}

/// What the channel is showing at `now` (unix seconds), from the guide.
pub fn now_title(channel_id: &str, now: i64) -> Option<String> {
    let g = GUIDE.lock().ok()?;
    g.as_ref()?.get(channel_id)?.iter().find(|(s, e, _)| *s <= now && now < *e).map(|(_, _, t)| t.clone())
}

/// The address a station plays from, when it can be known at once (Samsung's redirect, Tubi's own address). `None` for a Pluto
/// channel, which needs a session started first.
pub fn quick_url(channel_id: &str) -> Option<String> {
    if nv::samsungtv::is_samsung(channel_id) {
        Some(nv::samsungtv::stream_url(channel_id))
    } else {
        None
    }
}

/// Start a Pluto session on a worker thread and queue the result for [`take_ready`].
pub fn resolve_in_background(channel_id: String, title: String, subtitle: String) {
    let mine = LATEST.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        let now = chrono::Utc::now().timestamp();
        match nv::pluto::start_session_retry(now) {
            Ok(sess) => {
                if LATEST.load(std::sync::atomic::Ordering::SeqCst) == mine {
                    if let Ok(mut r) = READY.lock() {
                        *r = Some((title, subtitle, sess.stream_url(&channel_id)));
                    }
                }
            }
            Err(e) => tracing::warn!("music channel {channel_id}: no Pluto session: {e:#}"),
        }
    });
}

/// A station that finished resolving in the background, ready to play.
pub fn take_ready() -> Option<(String, String, String)> {
    READY.lock().ok().and_then(|mut r| r.take())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv::pluto::{Category, Channel};

    fn ch(id: &str, name: &str, cat: &str) -> Channel {
        Channel { id: id.into(), name: name.into(), number: 1, category_ids: vec![cat.into()], stitched: true, ..Default::default() }
    }

    #[test]
    fn only_music_categories_count_and_a_name_on_both_services_appears_once_with_samsungs_copy() {
        assert!(is_music_category("Music Videos") && is_music_category("Music") && !is_music_category("Ambiance") && !is_music_category("Movies"));
        let snap = nv::pluto::LiveSnapshot {
            channels: vec![
                ch("pluto1", "Vevo Pop", "pm"),
                ch("samsung:S1", "Vevo Pop", "sm"),
                ch("pluto2", "Live Music", "pm"),
                ch("samsung:S2", "Calm Scenes", "amb"),
                ch("pluto3", "Some Movie", "mov"),
            ],
            categories: vec![Category { id: "pm".into(), name: "Music Videos".into() }, Category { id: "sm".into(), name: "Music".into() }, Category { id: "amb".into(), name: "Ambiance".into() }, Category { id: "mov".into(), name: "Movies".into() }],
            guide: Default::default(),
        };
        let list = pick(&snap);
        assert_eq!(list.iter().map(|s| (s.name.as_str(), s.source)).collect::<Vec<_>>(), [("Live Music", "Pluto"), ("Vevo Pop", "Samsung")]);
    }

    #[test]
    fn a_samsung_station_resolves_at_once_and_a_pluto_one_needs_a_session() {
        assert!(quick_url("samsung:USBA370000104").is_some_and(|u| u.contains("jmp2.uk")));
        assert_eq!(quick_url("5f4c0a"), None);
    }

    #[test]
    fn a_slow_tune_that_the_viewer_has_moved_past_is_never_played() {
        let _ = take_ready();
        let first = LATEST.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        cancel_pending();
        assert_ne!(LATEST.load(std::sync::atomic::Ordering::SeqCst), first, "a newer request or a cancel makes the old one stale");
    }

    #[test]
    fn now_playing_comes_from_the_guide() {
        *GUIDE.lock().unwrap() = Some(HashMap::from([("c".to_string(), vec![(100, 200, "Hits".to_string()), (200, 300, "Rewind".to_string())])]));
        assert_eq!(now_title("c", 150).as_deref(), Some("Hits"));
        assert_eq!(now_title("c", 200).as_deref(), Some("Rewind"));
        assert_eq!(now_title("c", 400), None);
        assert_eq!(now_title("nope", 150), None);
    }
}
