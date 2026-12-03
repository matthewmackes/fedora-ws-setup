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
    unlink_with_cache(path, &crate::ytfeed::cache_path())
}

/// [`unlink`] with the feed cache's path given, so a test can point both at a temporary directory and never touch the
/// real files (the old test deleted the user's real feed cache every time it ran).
pub fn unlink_with_cache(path: &Path, feed_cache: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).context("removing the imported YouTube data"),
    }
    let _ = std::fs::remove_file(feed_cache);
    Ok(())
}

// ---------------------------------------------------------- Google Takeout ---

/// What a Takeout `subscriptions.csv` held.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TakeoutImport {
    pub channels: Vec<Channel>,
    /// Rows that were not a channel (no usable `UC...` id) and were left out.
    pub skipped: usize,
}

/// A YouTube channel id: `UC` and 22 more URL-safe characters.
fn is_channel_id(id: &str) -> bool {
    id.len() == 24 && id.starts_with("UC") && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Split one CSV record into fields: commas separate, `"..."` quotes a field and `""` is a literal quote.
fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out.into_iter().map(|f| f.trim().to_string()).collect()
}

/// Read a Takeout `subscriptions.csv`: `Channel ID, Channel URL, Channel title`. Columns are taken by position (Takeout
/// translates the header words into the account's language), a header row is recognised by its first cell not being a
/// channel id, a byte-order mark and CRLF line ends are tolerated, and a row without a valid id is counted and skipped.
/// A channel with no title is named by its id.
pub fn parse_takeout_csv(text: &str) -> TakeoutImport {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = TakeoutImport::default();
    for line in text.lines().map(|l| l.trim_end_matches('\r')).filter(|l| !l.trim().is_empty()) {
        let f = csv_fields(line);
        let id = f.first().map(String::as_str).unwrap_or("");
        if !is_channel_id(id) {
            // The header (or junk). Only count it as skipped when it is not the first line.
            if out.channels.is_empty() && out.skipped == 0 && !id.is_empty() && !id.starts_with("UC") {
                out.skipped = 0;
                continue;
            }
            out.skipped += 1;
            continue;
        }
        let name = f.get(2).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| id.to_string());
        if !out.channels.iter().any(|c| c.id == id) {
            out.channels.push(Channel { id: id.to_string(), name });
        }
    }
    out
}

/// Add imported channels to an account (nothing is removed). Returns (added, already_there). `synced_at` is left alone,
/// so a Takeout import never claims the account is linked.
pub fn merge_takeout(account: &mut Account, import: &TakeoutImport) -> (usize, usize) {
    let (mut added, mut present) = (0, 0);
    for c in &import.channels {
        if account.add_channel(c.clone()) {
            added += 1;
        } else {
            present += 1;
        }
    }
    if added > 0 && account.browser.is_empty() {
        account.browser = "takeout".into();
    }
    (added, present)
}

/// Which entry of an archive listing is the subscriptions file: `.../subscriptions/subscriptions.csv` exactly, else any
/// `.csv` directly inside a folder named `subscriptions` (Takeout localises file names in some languages).
pub fn pick_subscriptions_entry(listing: &[String]) -> Option<String> {
    let norm = |e: &str| e.trim_end_matches('/').to_string();
    let csvs: Vec<String> = listing.iter().map(|e| norm(e)).filter(|e| e.to_ascii_lowercase().ends_with(".csv")).collect();
    let parent = |e: &str| e.rsplit_once('/').map(|(d, _)| d.rsplit('/').next().unwrap_or("").to_ascii_lowercase()).unwrap_or_default();
    csvs.iter().find(|e| e.to_ascii_lowercase().ends_with("/subscriptions/subscriptions.csv") || e.eq_ignore_ascii_case("subscriptions.csv")).or_else(|| csvs.iter().find(|e| parent(e) == "subscriptions")).cloned()
}

/// More than any real subscriptions file; a bigger entry is not one.
const MAX_CSV_BYTES: usize = 8 * 1024 * 1024;

/// Read the subscriptions file out of a Takeout `.tgz`, `.tar.gz` or `.zip` straight to memory: nothing is extracted to
/// disk, the entry name comes from the archive's own listing (never from outside), and the size is capped.
pub fn read_takeout_archive(archive: &Path) -> Result<String> {
    use std::process::{Command, Stdio};
    let name = archive.to_string_lossy().to_ascii_lowercase();
    let is_zip = name.ends_with(".zip");
    let list = if is_zip { Command::new("unzip").arg("-Z1").arg(archive).output() } else { Command::new("tar").arg("-tzf").arg(archive).output() }.context("could not run tar/unzip to list the archive")?;
    if !list.status.success() {
        bail!("could not read the archive {}", archive.display());
    }
    let listing: Vec<String> = String::from_utf8_lossy(&list.stdout).lines().map(str::to_string).collect();
    let Some(entry) = pick_subscriptions_entry(&listing) else {
        bail!("this archive has no subscriptions file (it lists {} item(s); re-export YouTube and YouTube Music with Subscriptions ticked)", listing.len());
    };
    let out = if is_zip {
        Command::new("unzip").arg("-p").arg(archive).arg(&entry).stdin(Stdio::null()).output()
    } else {
        Command::new("tar").arg("-xzOf").arg(archive).arg(&entry).stdin(Stdio::null()).output()
    }
    .context("could not read the subscriptions file from the archive")?;
    if !out.status.success() || out.stdout.len() > MAX_CSV_BYTES {
        bail!("could not read {entry} from the archive");
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `--import-takeout <file>`: a `subscriptions.csv`, or a Takeout `.tgz` / `.zip` that contains one. Merges into the
/// account at `account_path`; returns a sentence for the user.
pub fn import_takeout_file(input: &Path, account_path: &Path) -> Result<String> {
    let text = if input.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
        std::fs::read_to_string(input).with_context(|| format!("reading {}", input.display()))?
    } else {
        read_takeout_archive(input)?
    };
    let import = parse_takeout_csv(&text);
    if import.channels.is_empty() {
        bail!("no channels were found in the file ({} row(s) skipped)", import.skipped);
    }
    let mut account = load(account_path);
    let (added, present) = merge_takeout(&mut account, &import);
    save(account_path, &account)?;
    Ok(format!("Imported {added} channel(s) ({present} already there, {} skipped). The YouTube feed fills in the next time it refreshes.", import.skipped))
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

/// Resolve a channel URL / @handle / UC… id, add it to the account, and save. Message for the TV toast.
pub fn add_channel_from_input(input: &str, account_path: &Path) -> Result<String> {
    let t = input.trim();
    let ch = if t.starts_with("UC") && t.len() == 24 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        Channel { id: t.to_string(), name: t.to_string() }
    } else {
        resolve_channel(t)?
    };
    let mut account = load(account_path);
    if !account.add_channel(ch.clone()) {
        return Ok(format!("{} is already in your subscriptions", ch.name));
    }
    save(account_path, &account)?;
    Ok(format!("Added {}. The feed picks it up on the next refresh.", ch.name))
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
    const UC1: &str = "UCaaaaaaaaaaaaaaaaaaaaaa";
    const UC2: &str = "UCbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn a_takeout_csv_is_read_with_quotes_bom_crlf_and_any_header_wording() {
        let csv = format!("\u{feff}Channel ID,Channel URL,Channel title\r\n{UC1},http://www.youtube.com/channel/{UC1},Plain Name\r\n{UC2},http://www.youtube.com/channel/{UC2},\"Comma, and \"\"quotes\"\"\"\r\n");
        let t = parse_takeout_csv(&csv);
        assert_eq!(t.channels.len(), 2);
        assert_eq!(t.channels[0], Channel { id: UC1.into(), name: "Plain Name".into() });
        assert_eq!(t.channels[1].name, "Comma, and \"quotes\"");
        assert_eq!(t.skipped, 0, "the header is not a skipped row");
        // A translated header (the columns are read by position).
        let fr = format!("ID de la cha\u{ee}ne,URL de la cha\u{ee}ne,Titre de la cha\u{ee}ne\n{UC1},u,Nom\n");
        assert_eq!(parse_takeout_csv(&fr).channels[0].name, "Nom");
    }

    #[test]
    fn bad_rows_are_skipped_counted_and_duplicates_collapse() {
        let csv = format!("Channel ID,Channel URL,Channel title\nnot-an-id,u,Bad\n{UC1},u,One\n{UC1},u,One again\nUCshort,u,Short\n,,\n{UC2},u,\n");
        let t = parse_takeout_csv(&csv);
        assert_eq!(t.channels.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), [UC1, UC2]);
        assert_eq!(t.channels[1].name, UC2, "a channel with no title is named by its id");
        assert_eq!(t.skipped, 2, "the bad id and the short id");
        assert_eq!(parse_takeout_csv("").channels.len() + parse_takeout_csv("   \n\n").channels.len(), 0);
    }

    #[test]
    fn merging_adds_only_new_channels_and_never_claims_the_account_is_linked() {
        let mut a = Account::default();
        a.add_channel(Channel { id: UC1.into(), name: "Mine".into() });
        let t = TakeoutImport { channels: vec![Channel { id: UC1.into(), name: "Theirs".into() }, Channel { id: UC2.into(), name: "New".into() }], skipped: 0 };
        assert_eq!(merge_takeout(&mut a, &t), (1, 1));
        assert_eq!(a.channels.len(), 2);
        assert_eq!(a.channels[0].name, "Mine", "an existing channel is not renamed");
        assert!(!a.is_linked(), "synced_at stays 0: a file import is not an account link");
        assert_eq!(a.browser, "takeout");
        assert_eq!(merge_takeout(&mut a, &t), (0, 2), "importing twice changes nothing");
    }

    #[test]
    fn the_subscriptions_file_is_found_in_a_listing_even_when_localised() {
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(pick_subscriptions_entry(&l(&["Takeout/archive_browser.html", "Takeout/YouTube and YouTube Music/subscriptions/subscriptions.csv", "Takeout/YouTube and YouTube Music/playlists/a.csv"])).as_deref(), Some("Takeout/YouTube and YouTube Music/subscriptions/subscriptions.csv"));
        assert_eq!(pick_subscriptions_entry(&l(&["Takeout/YouTube et YouTube Music/abonnements/abonnements.csv"])).as_deref(), None, "a folder with another name is not guessed");
        assert_eq!(pick_subscriptions_entry(&l(&["Takeout/YouTube/subscriptions/abonnements.csv", "Takeout/YouTube/playlists/p.csv"])).as_deref(), Some("Takeout/YouTube/subscriptions/abonnements.csv"));
        assert_eq!(pick_subscriptions_entry(&l(&["Takeout/archive_browser.html"])), None, "an index-only archive has none");
        assert_eq!(pick_subscriptions_entry(&[]), None);
    }

    #[test]
    fn a_real_tgz_is_read_without_extracting_and_an_index_only_archive_is_refused_clearly() {
        let dir = std::env::temp_dir().join(format!("nv-takeout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src = dir.join("src/Takeout/YouTube and YouTube Music/subscriptions");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("subscriptions.csv"), format!("Channel ID,Channel URL,Channel title\n{UC1},u,One\n{UC2},u,Two\n")).unwrap();
        std::fs::write(dir.join("src/Takeout/archive_browser.html"), "<html></html>").unwrap();
        let tgz = dir.join("takeout-001.tgz");
        let ok = std::process::Command::new("tar").arg("-czf").arg(&tgz).arg("-C").arg(dir.join("src")).arg("Takeout").status().map(|s| s.success()).unwrap_or(false);
        if !ok {
            eprintln!("tar not available; skipping");
            return;
        }
        let account = dir.join("account.json");
        let msg = import_takeout_file(&tgz, &account).unwrap();
        assert!(msg.starts_with("Imported 2 channel(s)"), "{msg}");
        assert_eq!(load(&account).channels.len(), 2);
        assert!(!dir.join("Takeout").exists() && !std::path::Path::new("Takeout").exists(), "nothing was extracted to disk");
        // The same archive again: nothing new.
        assert!(import_takeout_file(&tgz, &account).unwrap().starts_with("Imported 0 channel(s) (2 already there"));
        // An archive with only the index page (the one the owner actually had).
        let idx = dir.join("index-only.tgz");
        let _ = std::process::Command::new("tar").arg("-czf").arg(&idx).arg("-C").arg(dir.join("src")).arg("Takeout/archive_browser.html").status();
        let err = import_takeout_file(&idx, &dir.join("other.json")).unwrap_err().to_string();
        assert!(err.contains("no subscriptions file") && err.contains("re-export"), "{err}");
        assert!(!dir.join("other.json").exists(), "a failed import writes nothing");
        // A bare CSV works too.
        let csv = dir.join("subs.csv");
        std::fs::write(&csv, format!("Channel ID,Channel URL,Channel title\n{UC1},u,One\n")).unwrap();
        assert!(import_takeout_file(&csv, &dir.join("third.json")).unwrap().starts_with("Imported 1 channel(s)"));
        let _ = std::fs::remove_dir_all(dir);
    }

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
        let feed = d.path().join("feed.json");
        std::fs::write(&feed, "{}").unwrap();
        unlink_with_cache(&p, &feed).unwrap();
        assert!(!p.exists() && !load(&p).is_linked());
        assert!(!feed.exists(), "the cached feed built from it goes too");
        unlink_with_cache(&p, &feed).unwrap();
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
