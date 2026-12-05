//! Station artwork: finding a logo for an internet-radio station that was saved without one.
//!
//! A station list from a server (Airsonic `getInternetRadioStations`) carries a name, a stream URL and sometimes a home page,
//! and no picture. This module finds one, trying in order:
//!
//! 1. the station's own home page (its `apple-touch-icon`, a large `<link rel="icon">`, then `og:image`);
//! 2. a radio directory (injected by the caller with [`set_directory`], e.g. radio-browser): the entry with the same name, its
//!    listed logo, then its home page;
//! 3. the site of the stream's own host (`icecast.example.com` -> `example.com`), unless that is a generic streaming or CDN host.
//!
//! Every candidate is downloaded and checked: it must decode as a raster image, be at least 48 px each way, and not be a thin banner.
//! The winner's URL is remembered on disk (a miss too, for a week), so each station is looked up once. Nothing here blocks the
//! caller: [`lookup`] answers from memory and, if it does not know yet, a background worker finds out. Ask again later.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// How long a found logo, and a "nothing found", are trusted before looking again (seconds).
const FOUND_TTL: i64 = 90 * 24 * 3600;
const MISS_TTL: i64 = 7 * 24 * 3600;
const MIN_SIDE: u32 = 48;
const MAX_PAGE: u64 = 600 * 1024;
const MAX_IMAGE: u64 = 3 * 1024 * 1024;
const MAX_TRIES: usize = 6;
const WORKERS: usize = 6;

/// What is known about a station when asking for its picture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hints {
    pub name: String,
    pub homepage: Option<String>,
    pub stream_url: String,
}

/// One station in a radio directory.
#[derive(Debug, Clone, Default)]
pub struct DirEntry {
    pub name: String,
    pub favicon: Option<String>,
    pub homepage: Option<String>,
}

/// Looks a station name up in a directory (blocking; called from a worker thread).
pub type DirectoryLookup = fn(&str) -> Vec<DirEntry>;

// ---- pure helpers (tested) -------------------------------------------------------------------------------------------------

/// Letters and digits only, lowercase: the key for a station name.
pub fn key_of(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// A link to an image found on a page, with how good a logo it probably is (higher is better).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub url: String,
    pub score: i64,
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let at = from + i;
        let before_ok = at == 0 || !lower.as_bytes()[at - 1].is_ascii_alphanumeric() && lower.as_bytes()[at - 1] != b'-';
        let rest = &tag[at + name.len()..];
        let trimmed = rest.trim_start();
        if before_ok && trimmed.starts_with('=') {
            let v = trimmed[1..].trim_start();
            let (quote, body) = match v.chars().next() {
                Some(q @ ('"' | '\'')) => (Some(q), &v[1..]),
                _ => (None, v),
            };
            let end = match quote {
                Some(q) => body.find(q)?,
                None => body.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(body.len()),
            };
            return Some(body[..end].trim().to_string());
        }
        from = at + name.len();
    }
    None
}

/// The largest side in a `sizes="180x180 32x32"` value (0 when absent or `any`).
fn biggest_size(sizes: &str) -> i64 {
    sizes.split_whitespace().filter_map(|s| s.to_ascii_lowercase().split_once('x').and_then(|(w, _)| w.parse::<i64>().ok())).max().unwrap_or(0)
}

/// Make `href` absolute against the page it came from.
pub fn absolute(base: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty() || href.starts_with("data:") {
        return None;
    }
    url::Url::parse(base).ok()?.join(href).ok().map(|u| u.to_string()).filter(|u| u.starts_with("http"))
}

/// Logo candidates on a page, best first. SVG and ICO are skipped (they cannot be drawn here).
pub fn candidates(html: &str, base: &str) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut pos = 0;
    while let Some(i) = lower[pos..].find('<') {
        let start = pos + i;
        let end = lower[start..].find('>').map(|e| start + e).unwrap_or(lower.len());
        let tag = &html[start..end.min(html.len())];
        let tl = &lower[start..end.min(lower.len())];
        pos = end.max(start + 1);
        let (href, score) = if tl.starts_with("<link") {
            let rel = attr(tag, "rel").unwrap_or_default().to_ascii_lowercase();
            let Some(href) = attr(tag, "href") else { continue };
            let size = biggest_size(&attr(tag, "sizes").unwrap_or_default());
            if rel.contains("apple-touch-icon") {
                (href, 1000 + size)
            } else if rel.split_whitespace().any(|r| r == "icon") {
                (href, if size >= 96 { 800 + size } else { 400 + size })
            } else {
                continue;
            }
        } else if tl.starts_with("<meta") {
            let prop = attr(tag, "property").or_else(|| attr(tag, "name")).unwrap_or_default().to_ascii_lowercase();
            if !matches!(prop.as_str(), "og:image" | "og:image:url" | "twitter:image" | "twitter:image:src") {
                continue;
            }
            let Some(content) = attr(tag, "content") else { continue };
            (content, 600)
        } else {
            continue;
        };
        let lowered = href.to_ascii_lowercase();
        let path = lowered.split(['?', '#']).next().unwrap_or("");
        if path.ends_with(".svg") || path.ends_with(".ico") {
            continue;
        }
        if let Some(url) = absolute(base, &href) {
            if !out.iter().any(|c| c.url == url) {
                out.push(Candidate { url, score });
            }
        }
    }
    out.sort_by(|a, b| b.score.cmp(&a.score));
    out
}

/// Hosts that serve many stations (streaming platforms, CDNs, hosting): their own site says nothing about one station.
const GENERIC_HOSTS: [&str; 24] = [
    "streamtheworld.com", "radiojar.com", "shoutcast.com", "icecast.org", "zeno.fm", "radio.co", "securenetsystems.net", "ibiblio.org", "akamaized.net",
    "akamaihd.net", "cloudfront.net", "amazonaws.com", "fastly.net", "googleusercontent.com", "radionomy.com", "streamguys1.com", "streamon.fm", "live365.com",
    "tunein.com", "radiostream321.com", "mediastre.am", "ice.infomaniak.ch", "stream.zeno.fm", "stream-ssl.com",
];

fn is_generic(host: &str) -> bool {
    GENERIC_HOSTS.iter().any(|g| host == *g || host.ends_with(&format!(".{g}")))
}

/// The site for a stream URL's host: the last two labels (three for `co.uk`-style endings), or `None` for an address or a generic host.
pub fn host_site(stream_url: &str) -> Option<String> {
    let host = url::Url::parse(stream_url).ok()?.host_str()?.to_ascii_lowercase();
    if host.parse::<std::net::IpAddr>().is_ok() || !host.contains('.') {
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let take = if labels.len() >= 3 && labels[labels.len() - 2].len() <= 3 && labels[labels.len() - 1].len() == 2 { 3 } else { 2 };
    let root = labels[labels.len().saturating_sub(take)..].join(".");
    (!is_generic(&host) && !is_generic(&root)).then(|| format!("https://{root}/"))
}

// ---- network ---------------------------------------------------------------------------------------------------------------

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(6)).user_agent("MDEStationArt/1.0 (set-top radio)").build()
}

fn get_bytes(http: &ureq::Agent, url: &str, limit: u64) -> Option<Vec<u8>> {
    let resp = http.get(url).call().ok()?;
    let mut buf = Vec::new();
    resp.into_reader().take(limit).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Picture URLs that are not a station's logo: a guessed `favicon.ico` (it cannot be drawn), and the generated letter avatars
/// some directories list as a "logo".
pub fn is_placeholder(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    let path = u.split(['?', '#']).next().unwrap_or("");
    u.is_empty() || path.ends_with(".ico") || path.ends_with(".svg") || ["ui-avatars.com", "placehold", "dummyimage.com", "gravatar.com/avatar"].iter().any(|d| u.contains(d))
}

/// True when the bytes are a raster picture that is big enough and not a thin banner.
pub fn usable_logo(bytes: &[u8]) -> bool {
    use image::GenericImageView;
    let Ok(img) = image::load_from_memory(bytes) else { return false };
    let (w, h) = img.dimensions();
    let ratio = w as f64 / h.max(1) as f64;
    w >= MIN_SIDE && h >= MIN_SIDE && (0.4..=2.5).contains(&ratio)
}

fn first_usable(http: &ureq::Agent, list: &[Candidate], tried: &mut usize) -> Option<String> {
    for c in list {
        if *tried >= MAX_TRIES {
            return None;
        }
        *tried += 1;
        if get_bytes(http, &c.url, MAX_IMAGE).is_some_and(|b| usable_logo(&b)) {
            return Some(c.url.clone());
        }
    }
    None
}

fn from_page(http: &ureq::Agent, page: &str, tried: &mut usize) -> Option<String> {
    let html = get_bytes(http, page, MAX_PAGE)?;
    let html = String::from_utf8_lossy(&html);
    let mut list = candidates(&html, page);
    if let Some(root) = absolute(page, "/apple-touch-icon.png") {
        if !list.iter().any(|c| c.url == root) {
            list.push(Candidate { url: root, score: 300 });
        }
    }
    first_usable(http, &list, tried)
}

/// Find a logo for a station now (blocking). The directory lookup, when given, is tried second.
pub fn resolve_blocking(h: &Hints, dir: Option<DirectoryLookup>) -> Option<String> {
    let http = agent();
    let mut tried = 0;
    // 1. The station's own page.
    if let Some(page) = h.homepage.as_deref().filter(|p| p.starts_with("http")) {
        if let Some(found) = from_page(&http, page, &mut tried) {
            return Some(found);
        }
    }
    // 2. The directory's entry with this name: its logo, then its page.
    if let Some(dir) = dir {
        let want = key_of(&h.name);
        for e in dir(&h.name).into_iter().filter(|e| key_of(&e.name) == want) {
            if let Some(logo) = e.favicon.as_deref().filter(|f| f.starts_with("http") && !is_placeholder(f)) {
                tried += 1;
                if get_bytes(&http, logo, MAX_IMAGE).is_some_and(|b| usable_logo(&b)) {
                    return Some(logo.to_string());
                }
            }
            if let Some(page) = e.homepage.as_deref().filter(|p| p.starts_with("http") && Some(*p) != h.homepage.as_deref()) {
                if let Some(found) = from_page(&http, page, &mut tried) {
                    return Some(found);
                }
            }
        }
    }
    // 3. The stream host's own site.
    if let Some(site) = host_site(&h.stream_url).filter(|s| Some(s.as_str()) != h.homepage.as_deref()) {
        if let Some(found) = from_page(&http, &site, &mut tried) {
            return Some(found);
        }
    }
    None
}

// ---- remembered results and background work ----------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    url: Option<String>,
    at: i64,
}

#[derive(Default)]
struct State {
    loaded: bool,
    found: HashMap<String, Entry>,
    hints: HashMap<String, Hints>,
    queue: VecDeque<String>,
    inflight: HashSet<String>,
    workers: usize,
    dir: Option<DirectoryLookup>,
    path: Option<PathBuf>,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State::default()))
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn default_path() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("mde").join("station-art.json")
}

fn ensure_loaded(s: &mut State) {
    if s.loaded {
        return;
    }
    s.loaded = true;
    let path = s.path.clone().unwrap_or_else(default_path);
    s.found = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    s.path = Some(path);
}

fn save(s: &State) {
    let Some(path) = &s.path else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string(&s.found) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

fn fresh(e: &Entry) -> bool {
    now() - e.at < if e.url.is_some() { FOUND_TTL } else { MISS_TTL }
}

/// Use this directory (radio-browser, say) for step 2 of every later lookup.
pub fn set_directory(dir: DirectoryLookup) {
    if let Ok(mut s) = state().lock() {
        s.dir = Some(dir);
    }
}

/// Where the results are kept (the default is `<cache dir>/mde/station-art.json`). Call before the first lookup; for tests.
pub fn set_cache_file(path: PathBuf) {
    if let Ok(mut s) = state().lock() {
        s.path = Some(path);
        s.loaded = false;
        s.found.clear();
    }
}

fn spawn_workers() {
    loop {
        {
            let Ok(mut s) = state().lock() else { return };
            if s.workers >= WORKERS || s.queue.is_empty() {
                return;
            }
            s.workers += 1;
        }
        std::thread::spawn(|| loop {
            let job = {
                let Ok(mut s) = state().lock() else { return };
                match s.queue.pop_front() {
                    Some(key) => {
                        s.inflight.insert(key.clone());
                        let hints = s.hints.get(&key).cloned();
                        let dir = s.dir;
                        hints.map(|h| (key, h, dir))
                    }
                    None => {
                        s.workers = s.workers.saturating_sub(1);
                        return;
                    }
                }
            };
            let Some((key, hints, dir)) = job else { continue };
            let url = resolve_blocking(&hints, dir);
            if let Ok(mut s) = state().lock() {
                s.inflight.remove(&key);
                s.found.insert(key, Entry { url, at: now() });
                save(&s);
            }
        });
    }
}

/// Tell the platform about stations (from a freshly loaded list). Those with no fresh answer are looked up in the background.
pub fn register(list: &[Hints]) {
    if let Ok(mut s) = state().lock() {
        ensure_loaded(&mut s);
        for h in list {
            let key = key_of(&h.name);
            if key.is_empty() {
                continue;
            }
            s.hints.insert(key.clone(), h.clone());
            let known = s.found.get(&key).is_some_and(fresh);
            if !known && !s.inflight.contains(&key) && !s.queue.contains(&key) {
                s.queue.push_back(key);
            }
        }
    }
    spawn_workers();
}

/// Look this station up first (the one the viewer just tuned to), ahead of the rest of the queue.
pub fn prioritise(name: &str) {
    if let Ok(mut s) = state().lock() {
        let key = key_of(name);
        if let Some(i) = s.queue.iter().position(|k| *k == key) {
            if let Some(k) = s.queue.remove(i) {
                s.queue.push_front(k);
            }
        }
    }
    spawn_workers();
}

/// The picture URL for a station, if one has been found. Never waits; `None` means "none yet" or "none exists".
pub fn lookup(name: &str) -> Option<String> {
    let Ok(mut s) = state().lock() else { return None };
    ensure_loaded(&mut s);
    s.found.get(&key_of(name)).and_then(|e| e.url.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_matched_on_letters_and_digits_only() {
        assert_eq!(key_of("WBFO  89.9 FM!"), key_of("wbfo 89.9 fm"));
        assert_ne!(key_of("WBFO"), key_of("WNED"));
    }

    #[test]
    fn a_page_gives_its_icons_best_first_skipping_svg_and_ico() {
        let html = r#"<html><head>
            <link rel="icon" href="/favicon.ico">
            <link rel="shortcut icon" type="image/svg+xml" href="/logo.svg">
            <link rel="icon" sizes="32x32" href="/i32.png">
            <link rel="apple-touch-icon" sizes="57x57" href="/t57.png">
            <link rel="apple-touch-icon" sizes="180x180" href='/t180.png'>
            <link rel="icon" sizes="192x192" href="https://cdn.example.net/i192.png">
            <meta property="og:image" content="share.jpg">
            <meta name="viewport" content="width=device-width">
        </head></html>"#;
        let urls: Vec<String> = candidates(html, "https://radio.example.org/home/").into_iter().map(|c| c.url).collect();
        assert_eq!(
            urls,
            [
                "https://radio.example.org/t180.png",
                "https://radio.example.org/t57.png",
                "https://cdn.example.net/i192.png",
                "https://radio.example.org/home/share.jpg",
                "https://radio.example.org/i32.png",
            ]
        );
    }

    #[test]
    fn attributes_are_read_in_any_order_and_quote_style() {
        let tag = r#"<link href=icon.png rel="apple-touch-icon" data-rel="no">"#;
        assert_eq!(attr(tag, "rel").as_deref(), Some("apple-touch-icon"));
        assert_eq!(attr(tag, "href").as_deref(), Some("icon.png"));
        assert_eq!(attr(tag, "sizes"), None);
        assert_eq!(biggest_size("32x32 180x180"), 180);
        assert_eq!(biggest_size("any"), 0);
    }

    #[test]
    fn a_stream_host_maps_to_its_site_unless_it_is_an_address_or_a_shared_platform() {
        assert_eq!(host_site("http://icecast.walmradio.com:8200/classic").as_deref(), Some("https://walmradio.com/"));
        assert_eq!(host_site("https://stream.live.vc.bbcmedia.co.uk/x").as_deref(), Some("https://bbcmedia.co.uk/"));
        assert_eq!(host_site("http://18503.live.streamtheworld.com/WBFO.mp3"), None, "a shared platform");
        assert_eq!(host_site("http://172.20.0.5:8000/live"), None, "a bare address");
        assert_eq!(host_site("not a url"), None);
        assert_eq!(host_site("https://audio-mp3.ibiblio.org/wcpe.mp3"), None);
    }

    #[test]
    fn guessed_icons_and_generated_avatars_are_not_logos() {
        assert!(is_placeholder("https://wbfo.org/favicon.ico"));
        assert!(is_placeholder("https://ui-avatars.com/api/?name=WBFO&background=1d4f91"));
        assert!(is_placeholder("https://x/logo.svg?v=2"));
        assert!(is_placeholder(""));
        assert!(!is_placeholder("https://wbfo.org/img/logo.png"));
    }

    #[test]
    fn only_a_real_square_enough_picture_counts_as_a_logo() {
        let png = |w: u32, h: u32| {
            let mut bytes = Vec::new();
            image::DynamicImage::new_rgb8(w, h).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
            bytes
        };
        assert!(usable_logo(&png(180, 180)));
        assert!(usable_logo(&png(300, 150)));
        assert!(!usable_logo(&png(16, 16)), "too small");
        assert!(!usable_logo(&png(1200, 90)), "a banner");
        assert!(!usable_logo(b"<html>not an image</html>"));
    }

    #[test]
    fn remembered_answers_are_served_without_waiting_and_a_miss_is_remembered_too() {
        let dir = std::env::temp_dir().join(format!("mde-stationart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("art.json");
        set_cache_file(path.clone());
        assert_eq!(lookup("Nowhere FM"), None);
        {
            let mut s = state().lock().unwrap();
            s.found.insert(key_of("Known FM"), Entry { url: Some("https://x/logo.png".into()), at: now() });
            s.found.insert(key_of("Missing FM"), Entry { url: None, at: now() });
            save(&s);
        }
        assert_eq!(lookup("known fm").as_deref(), Some("https://x/logo.png"));
        assert_eq!(lookup("Missing FM"), None);
        // A fresh process reads the same file.
        set_cache_file(path);
        assert_eq!(lookup("KNOWN FM").as_deref(), Some("https://x/logo.png"));
        assert!(fresh(&Entry { url: None, at: now() - 3600 }));
        assert!(!fresh(&Entry { url: None, at: now() - MISS_TTL - 10 }), "a miss is retried after a week");
        assert!(fresh(&Entry { url: Some("u".into()), at: now() - MISS_TTL - 10 }), "a found logo lasts longer");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
