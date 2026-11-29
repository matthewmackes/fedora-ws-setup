//! Linking a YouTube account: ONE sync of subscriptions and watch history through the user's Firefox
//! cookies (via yt-dlp), then only the imported lists are kept.
//!
//! What is stored: channel ids/names and watched video ids. NEVER cookies. Cookies are read by yt-dlp
//! only during `sync_once`, which the user triggers (link, or "Sync again"); nothing else in the app
//! uses them. `unlink` deletes everything imported.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    /// `UC…` channel id (what the RSS feed needs).
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Account {
    /// Unix seconds of the last sync (0 = never; manual channels only).
    pub synced_at: i64,
    /// Which browser the one-time sync used ("firefox"); informational.
    pub browser: String,
    pub channels: Vec<Channel>,
    /// Video ids seen in the account's watch history (for "watched" marks).
    pub watched: Vec<String>,
}

impl Account {
    pub fn channel_ids(&self) -> Vec<String> {
        self.channels.iter().map(|c| c.id.clone()).collect()
    }

    /// Mark a video watched or not in the LOCAL list (nothing is sent to YouTube). True if the list changed.
    pub fn set_watched(&mut self, video_id: &str, watched: bool) -> bool {
        let has = self.watched.iter().any(|w| w == video_id);
        match (watched, has) {
            (true, false) => {
                self.watched.push(video_id.to_string());
                true
            }
            (false, true) => {
                self.watched.retain(|w| w != video_id);
                true
            }
            _ => false,
        }
    }

    pub fn is_linked(&self) -> bool {
        self.synced_at > 0
    }

    /// Add a channel by hand (works without an account). Returns false if already present.
    pub fn add_channel(&mut self, c: Channel) -> bool {
        if self.channels.iter().any(|x| x.id == c.id) {
            return false;
        }
        self.channels.push(c);
        true
    }
}

pub fn path() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("youtube-account.json")
}

pub fn load(path: &Path) -> Account {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// 0600, atomic.
pub fn save(path: &Path, a: &Account) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(serde_json::to_string_pretty(a)?.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// Delete everything imported (and the cached feed built from it).
pub fn unlink(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).context("removing the imported YouTube data"),
    }
    let _ = std::fs::remove_file(crate::ytfeed::cache_path());
    Ok(())
}

// --------------------------------------------------------------- Firefox ---

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    pub path: PathBuf,
    pub is_default: bool,
}

/// Profiles from a `profiles.ini`. `base` is the directory containing it (relative profile paths).
pub fn parse_profiles_ini(ini: &str, base: &Path) -> Vec<Profile> {
    let mut out: Vec<Profile> = Vec::new();
    let mut cur: Option<(String, String, bool, bool)> = None; // name, path, relative, default
    let mut install_default: Option<String> = None;
    let mut in_profile = false;
    let flush = |cur: &mut Option<(String, String, bool, bool)>, out: &mut Vec<Profile>| {
        if let Some((name, path, relative, default)) = cur.take() {
            if !path.is_empty() {
                let p = if relative { base.join(&path) } else { PathBuf::from(&path) };
                out.push(Profile { name, path: p, is_default: default });
            }
        }
    };
    for line in ini.lines().map(str::trim) {
        if line.starts_with('[') {
            flush(&mut cur, &mut out);
            in_profile = line.starts_with("[Profile");
            if in_profile {
                cur = Some((String::new(), String::new(), true, false));
            }
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        match (in_profile, k) {
            (true, "Name") => cur.as_mut().unwrap().0 = v.to_string(),
            (true, "Path") => cur.as_mut().unwrap().1 = v.to_string(),
            (true, "IsRelative") => cur.as_mut().unwrap().2 = v != "0",
            (true, "Default") => cur.as_mut().unwrap().3 = v == "1",
            // `[InstallXXXX] Default=<path>` names the profile this install actually uses.
            (false, "Default") => install_default = Some(v.to_string()),
            _ => {}
        }
    }
    flush(&mut cur, &mut out);
    if let Some(d) = install_default {
        for p in &mut out {
            p.is_default = p.path.ends_with(&d) || p.path == Path::new(&d);
        }
    }
    out
}

/// Firefox profile directories to look in (native, Flatpak, Snap).
pub fn firefox_roots() -> Vec<PathBuf> {
    roots_for(&dirs::home_dir().unwrap_or_default(), dirs::config_dir().as_deref())
}

/// Newer Firefox (about 147 onwards) keeps profiles under the XDG config dir, older ones in `~/.mozilla`.
pub fn roots_for(home: &Path, config: Option<&Path>) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(c) = config {
        v.push(c.join("mozilla/firefox"));
    }
    v.push(home.join(".config/mozilla/firefox"));
    v.push(home.join(".mozilla/firefox"));
    v.push(home.join(".var/app/org.mozilla.firefox/.mozilla/firefox"));
    v.push(home.join(".var/app/org.mozilla.firefox/config/mozilla/firefox"));
    v.push(home.join("snap/firefox/common/.mozilla/firefox"));
    v.dedup();
    v
}

pub fn firefox_profiles() -> Vec<Profile> {
    let mut all = Vec::new();
    for root in firefox_roots() {
        if let Ok(ini) = std::fs::read_to_string(root.join("profiles.ini")) {
            all.extend(parse_profiles_ini(&ini, &root).into_iter().filter(|p| p.path.join("cookies.sqlite").exists()));
        }
    }
    all
}

/// The profile to use: the install's default, else the first with cookies.
pub fn pick_profile(profiles: &[Profile]) -> Option<&Profile> {
    profiles.iter().find(|p| p.is_default).or_else(|| profiles.first())
}

/// yt-dlp's `--cookies-from-browser` argument for a Firefox profile (the path, never cookie contents).
pub fn cookie_arg(profile: &Profile) -> String {
    format!("firefox:{}", profile.path.display())
}

// ---------------------------------------------------------------- parsing ---

fn channel_id_from(e: &Value) -> Option<String> {
    for k in ["channel_id", "id"] {
        if let Some(id) = e[k].as_str().filter(|i| i.starts_with("UC") && i.len() >= 20) {
            return Some(id.to_string());
        }
    }
    let url = e["url"].as_str().or_else(|| e["channel_url"].as_str())?;
    url.split("/channel/").nth(1).map(|r| r.split(['/', '?']).next().unwrap_or("").to_string()).filter(|i| i.starts_with("UC"))
}

/// Subscribed channels from `yt-dlp --flat-playlist -J https://www.youtube.com/feed/channels`.
pub fn parse_channels(json: &str) -> Vec<Channel> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let mut seen = std::collections::HashSet::new();
    v["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let id = channel_id_from(e)?;
            let name = e["title"].as_str().or_else(|| e["channel"].as_str()).unwrap_or("").to_string();
            seen.insert(id.clone()).then_some(Channel { id, name })
        })
        .collect()
}

/// Watched video ids from the history feed.
pub fn parse_history(json: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let mut seen = std::collections::HashSet::new();
    v["entries"].as_array().into_iter().flatten().filter_map(|e| e["id"].as_str().filter(|i| i.len() == 11)).filter(|i| seen.insert(i.to_string())).map(str::to_string).collect()
}

#[derive(Debug, PartialEq)]
pub enum SyncError {
    NoFirefox,
    NotSignedIn,
    Other(String),
}

impl SyncError {
    pub fn message(&self) -> String {
        match self {
            SyncError::NoFirefox => "Firefox's cookies were not found. Is Firefox installed, and have you signed in to YouTube in it?".into(),
            SyncError::NotSignedIn => "You are not signed in to YouTube in Firefox. Sign in there, then try again.".into(),
            SyncError::Other(m) => format!("Could not read your subscriptions: {m}"),
        }
    }
}

pub fn classify_sync_failure(stderr: &str) -> SyncError {
    let s = stderr.to_lowercase();
    if s.contains("could not find firefox cookies") || s.contains("could not find firefox") || s.contains("cookies database") && s.contains("not found") {
        SyncError::NoFirefox
    } else if s.contains("sign in") || s.contains("login") || s.contains("log in") || s.contains("requires authentication") || s.contains("cookies are no longer valid") {
        SyncError::NotSignedIn
    } else {
        SyncError::Other(stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("unknown error").trim().to_string())
    }
}

/// THE ONE PLACE cookies are used: a single read-only sync. Everything it returns is plain ids and names.
pub fn sync_once(profile: &Profile, now: i64) -> std::result::Result<Account, SyncError> {
    let arg = cookie_arg(profile);
    let run = |url: &str, extra: &[&str]| -> std::result::Result<String, SyncError> {
        let out = mde_media_core::ytdlp::command()
            .args(["--cookies-from-browser", &arg, "--flat-playlist", "-J", "--no-warnings"])
            .args(extra)
            .args(["--", url])
            .output()
            .map_err(|e| SyncError::Other(e.to_string()))?;
        if !out.status.success() {
            return Err(classify_sync_failure(&String::from_utf8_lossy(&out.stderr)));
        }
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    };
    let channels = parse_channels(&run("https://www.youtube.com/feed/channels", &[])?);
    // History is a convenience: its failure must not undo a good subscription import.
    let watched = run("https://www.youtube.com/feed/history", &["--playlist-end", "300"]).map(|j| parse_history(&j)).unwrap_or_default();
    if channels.is_empty() {
        return Err(SyncError::Other("no subscriptions were found on the account".into()));
    }
    Ok(Account { synced_at: now.max(1), browser: "firefox".into(), channels, watched })
}

/// Resolve any channel URL or @handle to a channel (no account needed).
pub fn resolve_channel(input: &str) -> Result<Channel> {
    let t = input.trim();
    if t.is_empty() {
        bail!("enter a channel link or @name");
    }
    let url = if t.starts_with("http") { t.to_string() } else if let Some(h) = t.strip_prefix('@') { format!("https://www.youtube.com/@{h}") } else { format!("https://www.youtube.com/@{t}") };
    // In flat mode the channel id is on the playlist, not the entry. Some channels have no /videos tab,
    // so fall back to the channel page itself.
    let base = url.trim_end_matches('/').to_string();
    let mut line = None;
    for target in [format!("{base}/videos"), base.clone()] {
        let out = mde_media_core::ytdlp::command()
            .args(["--flat-playlist", "--playlist-end", "1", "--no-warnings", "--print", "%(playlist_channel_id,channel_id)s|%(playlist_channel,channel,uploader)s", "--", &target])
            .output()
            .context("running yt-dlp")?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        if let Some(l) = text.lines().find(|l| l.starts_with("UC")) {
            line = Some(l.to_string());
            break;
        }
    }
    let line = line.context("that channel was not found")?;
    let line = line.as_str();
    let (id, name) = line.split_once('|').unwrap_or((line, ""));
    Ok(Channel { id: id.to_string(), name: name.to_string() })
}

#[cfg(test)]
mod tests {
    #[test]
    fn watched_marks_are_local_idempotent_and_reversible() {
        let mut a = super::Account::default();
        assert!(a.set_watched("v1", true));
        assert!(!a.set_watched("v1", true), "marking twice changes nothing");
        assert!(a.watched == vec!["v1".to_string()]);
        assert!(a.set_watched("v1", false));
        assert!(!a.set_watched("v1", false));
        assert!(a.watched.is_empty());
    }

    use super::*;

    const INI: &str = "[Install4F96D1932A9F858E]\nDefault=Profiles/abc.default-release\nLocked=1\n\n[Profile1]\nName=old\nIsRelative=1\nPath=Profiles/zzz.default\n\n[Profile0]\nName=default-release\nIsRelative=1\nPath=Profiles/abc.default-release\nDefault=1\n\n[General]\nStartWithLastProfile=1\n";

    #[test]
    fn firefox_profiles_resolve_and_the_installs_default_wins_and_modern_firefox_xdg_location_is_searched_first() {
        // Merged from `firefox_profiles_resolve_and_the_installs_default_wins` and `modern_firefox_xdg_location_is_searched_first`; each runs in its own closure.
        (|| {
        let base = Path::new("/home/u/.mozilla/firefox");
        let p = parse_profiles_ini(INI, base);
        assert_eq!(p.len(), 2);
        assert_eq!(p[1].path, base.join("Profiles/abc.default-release"));
        assert!(p[1].is_default && !p[0].is_default, "the [Install] Default names the real one, not just the first");
        assert_eq!(pick_profile(&p).unwrap().name, "default-release");
        assert!(parse_profiles_ini("junk", base).is_empty());
        let abs = parse_profiles_ini("[Profile0]\nName=x\nIsRelative=0\nPath=/data/ff\n", base);
        assert_eq!(abs[0].path, PathBuf::from("/data/ff"), "absolute paths are kept");
    })();
        (|| {
        let roots = roots_for(Path::new("/home/u"), Some(Path::new("/home/u/.config")));
        assert_eq!(roots[0], PathBuf::from("/home/u/.config/mozilla/firefox"), "found on a Fedora 44 box with Firefox 161");
        assert!(roots.contains(&PathBuf::from("/home/u/.mozilla/firefox")), "the classic location is still searched");
        assert!(roots.iter().any(|r| r.to_string_lossy().contains("org.mozilla.firefox")) && roots.iter().any(|r| r.to_string_lossy().contains("snap/firefox")));
        let mut seen = std::collections::HashSet::new();
        assert!(roots.iter().all(|r| seen.insert(r.clone())), "no duplicates");
    })();
    }

    #[test]
    fn the_cookie_argument_is_a_path_not_cookie_contents_and_channels_parse_from_several_shapes_and_dedupe() {
        // Merged from `the_cookie_argument_is_a_path_not_cookie_contents` and `channels_parse_from_several_shapes_and_dedupe`; each runs in its own closure.
        (|| {
        let p = Profile { name: "n".into(), path: "/p/abc".into(), is_default: true };
        assert_eq!(cookie_arg(&p), "firefox:/p/abc");
    })();
        (|| {
        let j = r#"{"entries":[
          {"id":"UCSMOQeBJ2RAnuFungnQOxLg","title":"Blender","url":"https://www.youtube.com/channel/UCSMOQeBJ2RAnuFungnQOxLg"},
          {"id":"x","channel_id":"UC1234567890123456789012","title":"Via channel_id"},
          {"id":"y","url":"https://www.youtube.com/channel/UCabcdefghijklmnopqrstuv/videos","channel":"From URL"},
          {"id":"UCSMOQeBJ2RAnuFungnQOxLg","title":"Duplicate"},
          {"id":"z","url":"https://www.youtube.com/@handleonly","title":"No channel id"},
          {"title":"nothing"}]}"#;
        let c = parse_channels(j);
        assert_eq!(c.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), vec!["UCSMOQeBJ2RAnuFungnQOxLg", "UC1234567890123456789012", "UCabcdefghijklmnopqrstuv"]);
        assert_eq!(c[2].name, "From URL");
        assert!(parse_channels("junk").is_empty() && parse_channels("{}").is_empty());
    })();
    }

    #[test]
    fn history_keeps_real_video_ids_once_and_failures_are_explained_in_plain_words() {
        // Merged from `history_keeps_real_video_ids_once` and `failures_are_explained_in_plain_words`; each runs in its own closure.
        (|| {
        let j = r#"{"entries":[{"id":"dQw4w9WgXcQ"},{"id":"dQw4w9WgXcQ"},{"id":"short"},{"id":"HOfdboHvshg"},{"title":"x"}]}"#;
        assert_eq!(parse_history(j), vec!["dQw4w9WgXcQ", "HOfdboHvshg"]);
    })();
        (|| {
        assert_eq!(classify_sync_failure("ERROR: could not find firefox cookies database in /x"), SyncError::NoFirefox);
        assert_eq!(classify_sync_failure("ERROR: [youtube:tab] This feed requires you to sign in"), SyncError::NotSignedIn);
        assert_eq!(classify_sync_failure("ERROR: The provided YouTube account cookies are no longer valid"), SyncError::NotSignedIn);
        assert!(matches!(classify_sync_failure("boom\n\nlast line\n"), SyncError::Other(m) if m == "last line"));
        assert!(SyncError::NotSignedIn.message().contains("signed in"));
    })();
    }

    #[test]
    fn nothing_that_looks_like_a_cookie_is_ever_stored_an_and_unlink_deletes_everything_and_is_idempotent() {
        // Merged from `nothing_that_looks_like_a_cookie_is_ever_stored_and_the_file_is_private` and `unlink_deletes_everything_and_is_idempotent`; each runs in its own closure.
        (|| {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("youtube-account.json");
        let a = Account { synced_at: 5, browser: "firefox".into(), channels: vec![Channel { id: "UC1".into(), name: "A".into() }], watched: vec!["vid".into()] };
        save(&p, &a).unwrap();
        let text = std::fs::read_to_string(&p).unwrap().to_lowercase();
        for forbidden in ["cookie", "sapisid", "sid", "token", "password", "secret"] {
            assert!(!text.contains(forbidden) || forbidden == "sid" && !text.contains("sapisid") && !text.contains("\"sid\""), "stored data must not mention {forbidden}");
        }
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(load(&p), a);
    })();
        (|| {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.json");
        save(&p, &Account { synced_at: 1, ..Default::default() }).unwrap();
        assert!(load(&p).is_linked());
        unlink(&p).unwrap();
        assert!(!p.exists() && !load(&p).is_linked());
        unlink(&p).unwrap();
    })();
    }

    #[test]
    fn manual_channels_work_without_an_account_and_never_duplicate_and_corrupt_files_load_as_empty() {
        // Merged from `manual_channels_work_without_an_account_and_never_duplicate` and `corrupt_files_load_as_empty`; each runs in its own closure.
        (|| {
        let mut a = Account::default();
        assert!(!a.is_linked());
        assert!(a.add_channel(Channel { id: "UC1".into(), name: "A".into() }));
        assert!(!a.add_channel(Channel { id: "UC1".into(), name: "A again".into() }));
        assert_eq!(a.channel_ids(), vec!["UC1"]);
        assert!(!a.is_linked(), "a hand-made list is not 'linked'");
    })();
        (|| {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.json");
        std::fs::write(&p, "not json").unwrap();
        assert_eq!(load(&p), Account::default());
    })();
    }
}
