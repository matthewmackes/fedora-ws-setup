//! The Settings screen of the box (W1148 and the page tasks): real system facts in, the tested page rows and shell in
//! the middle, a plain view model and effect mapping out. Pure except [`read_facts`], which reads two files.
//!
//! Only rows that are connected to something real do anything yet: Sleep, Restart and Power off. Every other row shows
//! its value and answers "not connected yet" instead of pretending, so nothing on the screen lies.

use crate::settings::pages::State;
use crate::settings::{Page, Shell};
use crate::Screen;

/// What the box knows about itself right now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Facts {
    pub hostname: String,
    pub version: String,
    /// `Area/City`, or empty when unknown.
    pub timezone: String,
    pub update_available: Option<String>,
    pub update_note: Option<String>,
    /// Wired / Wi-Fi state from NetworkManager.
    pub net: crate::host::netfacts::Net,
    /// One line about the media volume.
    pub storage: String,
    /// The default audio output's name.
    pub output: String,
}

/// Read what can be read cheaply and safely: the host name and the time zone link. Anything missing stays empty.
pub fn read_facts() -> Facts {
    let hostname = std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()).unwrap_or_default();
    let timezone = std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| p.to_string_lossy().split("zoneinfo/").nth(1).map(str::to_string))
        .unwrap_or_default();
    let upd = crate::host::dnfupdate::latest_texts();
    Facts { hostname, version: env!("CARGO_PKG_VERSION").to_string(), timezone, update_available: upd.0, update_note: upd.1, net: crate::host::netfacts::read(), storage: crate::host::storagefacts::read_media_or_root(), output: crate::host::soundfacts::read() }
}

/// The file that holds how much of the disk the cache may fill, in percent.
pub fn cache_fill_path() -> std::path::PathBuf {
    cache_queue_path().with_file_name("cache-fill-pct")
}

/// The share of the disk the cache may fill: the owner's setting, else 20 %.
pub fn cache_fill_pct() -> i32 {
    std::fs::read_to_string(cache_fill_path()).ok().and_then(|t| t.trim().parse().ok()).filter(|p| (1..=95).contains(p)).unwrap_or(20)
}

pub fn cache_queue_path() -> std::path::PathBuf {
    dirs::data_dir().unwrap_or_else(|| std::path::PathBuf::from(".")).join("mde").join("cache-queue.json")
}

fn human_bytes(b: u64) -> String {
    if b >= 1 << 30 {
        format!("{:.1} GB", b as f64 / (1u64 << 30) as f64)
    } else {
        format!("{} MB", b >> 20)
    }
}

/// The caching queue as Settings shows it: a status line, one line per job with what OK does to it, and whether all is paused.
/// Read straight from the queue file (the worker keeps it current); a missing file is an empty queue.
pub fn cache_state(path: &std::path::Path) -> (String, Vec<(u64, String, String)>, bool) {
    let v: serde_json::Value = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let jobs = v["jobs"].as_array().cloned().unwrap_or_default();
    let (mut running, mut waiting, mut paused, mut failed, mut done) = (0, 0, 0, 0, 0);
    // (order: running, waiting, paused, failed, saved; newest first within each)
    let mut lines: Vec<(u8, u64, String, String)> = Vec::new();
    for j in &jobs {
        let id = j["id"].as_u64().unwrap_or(0);
        // One line has to fit beside the row: long titles and error texts are shortened.
        let title: String = {
            let t = j["title"].as_str().unwrap_or("?");
            if t.chars().count() > 42 { format!("{}\u{2026}", t.chars().take(41).collect::<String>()) } else { t.to_string() }
        };
        let title = title.as_str();
        let (done_b, total) = (j["bytes_done"].as_u64().unwrap_or(0), j["bytes_total"].as_u64());
        let (rank, (state, what)) = match &j["state"] {
            serde_json::Value::String(s) if s == "Running" => {
                running += 1;
                let pct = total.filter(|t| *t > 0).map(|t| format!("{} %", done_b.min(t) * 100 / t)).unwrap_or_else(|| human_bytes(done_b));
                (0u8, (format!("recording {pct}"), "OK pauses it"))
            }
            serde_json::Value::String(s) if s == "Queued" => {
                waiting += 1;
                (1, ("waiting".to_string(), "OK pauses it"))
            }
            serde_json::Value::String(s) if s == "Paused" => {
                paused += 1;
                (2, ("paused".to_string(), "OK resumes it"))
            }
            serde_json::Value::String(s) if s == "Done" => {
                done += 1;
                (4, (format!("saved {}", human_bytes(done_b)), "OK keeps it from being deleted (or lets it go)"))
            }
            serde_json::Value::Object(o) if o.contains_key("Failed") => {
                failed += 1;
                (3, (format!("failed: {}", o["Failed"].as_str().unwrap_or("").trim_start_matches("ERROR: ").chars().take(26).collect::<String>()), "OK tries again"))
            }
            _ => continue,
        };
        lines.push((rank, id, format!("{title} \u{2014} {state}"), what.to_string()));
    }
    lines.sort_by_key(|(rank, id, ..)| (*rank, std::cmp::Reverse(*id)));
    // A long history is not worth a long page: everything active, then the latest failures and saved items.
    let (mut failed_shown, mut saved_shown, mut hidden) = (0, 0, 0);
    let lines: Vec<(u64, String, String)> = lines
        .into_iter()
        .filter(|(rank, ..)| match rank {
            3 if failed_shown >= 8 => {
                hidden += 1;
                false
            }
            3 => {
                failed_shown += 1;
                true
            }
            4 if saved_shown >= 15 => {
                hidden += 1;
                false
            }
            4 => {
                saved_shown += 1;
                true
            }
            _ => true,
        })
        .map(|(_, id, line, what)| (id, line, what))
        .collect();
    let mut lines = lines;
    if hidden > 0 {
        lines.push((0, format!("{hidden} older items are not shown"), String::new()));
    }
    let mut parts = Vec::new();
    for (n, w) in [(running, "running"), (waiting, "waiting"), (paused, "paused"), (failed, "failed"), (done, "saved")] {
        if n > 0 {
            parts.push(format!("{n} {w}"));
        }
    }
    let all_paused = paused > 0 && running == 0 && waiting == 0;
    (parts.join(", "), lines, all_paused)
}

/// The last line of the write-back's status file (time, then what it did), as one short sentence.
fn sync_summary() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    std::fs::read_to_string(format!("{home}/.local/share/mde/sync-status.txt")).map(|t| t.trim().to_string()).unwrap_or_default()
}

pub fn state_from(f: &Facts) -> State {
    let cache = cache_state(&cache_queue_path());
    State {
        hostname: if f.hostname.is_empty() { "mde-leanback".into() } else { f.hostname.clone() },
        version: format!("{} {}", crate::identity::NAME, f.version),
        timezone: if f.timezone.is_empty() { "auto".into() } else { f.timezone.clone() },
        update_available: f.update_available.clone(),
        update_note: f.update_note.clone(),
        storage_summary: f.storage.clone(),
        sync_summary: sync_summary(),
        about: crate::host::sysfacts::read(),
        cec_adapter: crate::host::cecrun::adapter_line(),
        cache_fill_pct: cache_fill_pct(),
        cache_summary: cache.0,
        cache_jobs: cache.1,
        cache_paused: cache.2,
        output_label: if f.output.is_empty() { "Default output".into() } else { f.output.clone() },
        video_version: crate::host::appfacts::version_if_installed("neighbourhood-video", &std::env::var("PATH").unwrap_or_default(), &f.version),
        music_version: crate::host::appfacts::version_if_installed("neighbourhood-music", &std::env::var("PATH").unwrap_or_default(), &f.version),
        ethernet: f.net.ethernet.is_some(),
        wifi_on: f.net.wifi_on,
        ssid: f.net.ssid.clone(),
        ip: f.net.ip.clone(),
        gateway: f.net.gateway.clone(),
        dns: f.net.dns.clone(),
        link: f.net.link.clone(),
        ..State::default()
    }
}

/// Rows whose switch or slider is not connected to anything on the box yet. They are shown as plain information
/// ("Not available yet") rather than as an On/Off or a number that would look real and do nothing. When a row gets
/// connected, remove its id from this list.
pub const NOT_CONNECTED_YET: &[&str] = &[
    // switches and sliders
    "display.hdr", "display.afr", "display.overscan", "sound.bitperfect", "sound.rate",
    // actions and counts that open nothing yet
    "display.mode", "sound.eq", "accounts.add",
    "remotes.phones", "remotes.phone_pair", "storage.smart", "storage.usb", "storage.shares", "storage.format",
    "system.channel",
    // wired: sound.bluetooth and remotes.bluetooth (the Bluetooth screen), storage.fill (the share of the disk the cache may use), system.reset, privacy.ports, accounts.find/pick_default/remove, apps.default_server,
    // apps.yt_add_channel/import_takeout, sound.night, privacy.webremote, storage.clear_auto
];

/// Replace the rows in [`NOT_CONNECTED_YET`] by information rows with the same label.
pub fn mark_unconnected(sections: &mut [crate::settings::Section]) {
    // The readers run only on the box (tests get empty texts, so they are deterministic).
    let read = |p: &str| if cfg!(test) { String::new() } else { std::fs::read_to_string(p).unwrap_or_default() };
    let run = |cmd: &str, args: &[&str]| {
        if cfg!(test) {
            return String::new();
        }
        std::process::Command::new(cmd).args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
    };
    let mounts = read("/proc/mounts");
    let (mut kde, mut pw) = (None, None);
    for sec in sections {
        for row in &mut sec.rows {
            if NOT_CONNECTED_YET.contains(&row.id.as_str()) {
                let kde = kde.get_or_insert_with(|| run("kdeconnect-cli", &["-l"]));
                let pw = pw.get_or_insert_with(|| run("pw-metadata", &["-n", "settings", "0"]));
                let line = crate::host::settings_info::line_for(&row.id, &mounts, kde, pw);
                *row = crate::settings::Row::new(&row.id, &row.label, crate::settings::RowKind::Info(line));
            }
        }
    }
}

/// What the window layer does with a `settings:<what>:<row id>` effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Do {
    /// A `power:` effect the window already knows how to run.
    Power(&'static str),
    /// Open Search.
    Search,
    /// Nothing is connected to this row yet; the string is what to tell the viewer.
    NotConnected(String),
    /// The viewer must enter the PIN first.
    AskPin,
}

pub fn action_for(effect: &str) -> Option<Do> {
    let rest = effect.strip_prefix("settings:")?;
    let (what, id) = rest.split_once(':')?;
    Some(match (what, id) {
        ("ask-pin", _) => Do::AskPin,
        ("run", "system.search") => Do::Search,
        ("run", "system.power") => Do::Power("menu"),
        ("run", "system.sleep") => Do::Power("sleep"),
        ("run", "system.restart") => Do::Power("restart"),
        ("run", "system.poweroff") => Do::Power("poweroff"),
        (_, id) => Do::NotConnected(format!("{} is not connected yet", label_for(id))),
    })
}

/// The `mde-privileged tv ...` arguments a `settings:changed:<row>` / `settings:run:<row>` effect stands for, or `None` when
/// the row is not connected to one. `toggle` is the row's value after the change (read from the Settings shell). Only
/// connected rows appear here; every argument is a fixed word (the helper validates again, `mde-privileged/src/tv.rs`).
pub fn privileged_args(effect: &str, toggle: Option<bool>) -> Option<Vec<String>> {
    let rest = effect.strip_prefix("settings:")?;
    let (what, id) = rest.split_once(':')?;
    let on_off = |on: bool| if on { "on" } else { "off" }.to_string();
    let words = |w: &[&str]| Some(w.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    match (what, id) {
        ("changed", "privacy.ssh") => words(&["tv", "ssh"]).map(|mut v| {
            v.push(on_off(toggle.unwrap_or(false)));
            v
        }),
        // Turning the KDE Connect row off must close the port: with no value read, fail closed.
        ("changed", "privacy.kdeconnect") => words(&["tv", "firewall"]).map(|mut v| {
            v.push(if toggle.unwrap_or(false) { "open" } else { "close" }.to_string());
            v.push("kdeconnect".into());
            v
        }),
        ("run", "system.install") => words(&["tv", "update-apply"]),
        // `settings:text:<row>:<value>`: the keyboard finished a text row. The value may contain colons; the row id does not.
        ("text", rest) => match rest.split_once(':') {
            Some(("system.hostname", name)) if valid_hostname(name) => words(&["tv", "set-hostname"]).map(|mut v| {
                v.push(name.to_string());
                v
            }),
            Some(("system.timezone", zone)) if valid_timezone(zone) => words(&["tv", "set-timezone"]).map(|mut v| {
                v.push(zone.to_string());
                v
            }),
            _ => None,
        },
        _ => None,
    }
}

/// A host name the helper will accept: one label of letters, digits and dashes, not starting or ending with a dash.
pub fn valid_hostname(n: &str) -> bool {
    !n.is_empty() && n.len() <= 63 && !n.starts_with('-') && !n.ends_with('-') && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// A time zone name the helper can look up: `Area/City` style, letters, digits, `_`, `+`, `-` and `/`, no `..`.
pub fn valid_timezone(z: &str) -> bool {
    !z.is_empty() && z.len() <= 64 && !z.contains("..") && !z.starts_with('/') && !z.ends_with('/') && z.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-' | b'/'))
}

/// Why a typed value for a Settings text row is refused, or `None` when it is fine.
pub fn refuse_text(row_id: &str, text: &str) -> Option<&'static str> {
    match row_id {
        "system.hostname" if !valid_hostname(text) => Some("A name uses letters, numbers and dashes, up to 63"),
        "system.timezone" if !valid_timezone(text) => Some("A time zone looks like America/New_York"),
        _ => None,
    }
}

/// How to tell the viewer a privileged action went (or did not).
pub fn privileged_message(args: &[String], ok: bool) -> String {
    let what = match args.get(1).map(String::as_str) {
        Some("ssh") => "SSH access",
        Some("firewall") => "KDE Connect access",
        Some("update-apply") => "The update",
        Some("set-hostname") => "The name of this TV",
        Some("set-timezone") => "The time zone",
        _ => "That change",
    };
    if ok { format!("{what}: done") } else { format!("{what}: could not be changed (see the journal)") }
}

/// A readable name for a row id, for the "not connected yet" message (`sound.rate` -> `Sound`).
fn label_for(id: &str) -> String {
    let area = id.split('.').next().unwrap_or(id);
    match area {
        "network" => "Network",
        "display" => "Display",
        "sound" => "Sound",
        "accounts" => "Accounts",
        "system" => "That system action",
        "remotes" => "Remotes",
        "apps" => "Apps",
        "storage" => "Storage",
        "privacy" => "Privacy and security",
        _ => "That setting",
    }
    .to_string()
}

/// Rows that fit on screen at once. The metrics scale with the output height, so on a 1080p TV or a 4K one the same
/// 13 rows fit (about 58 px each below a 300 px header, at 1080 px).
pub const VISIBLE_ROWS: usize = 13;

/// The slice `[start, end)` of `len` rows to show so that `focus` stays visible: the list scrolls by the least it can,
/// like a TV settings list, rather than re-centring on every key. `start_hint` is where the last frame started.
pub fn window(len: usize, focus: usize, start_hint: usize, max: usize) -> (usize, usize) {
    let max = max.max(1);
    if len <= max {
        return (0, len);
    }
    let focus = focus.min(len - 1);
    let mut start = start_hint.min(len - max);
    if focus < start {
        start = focus;
    } else if focus >= start + max {
        start = focus + 1 - max;
    }
    (start, start + max)
}

/// Everything the window needs to draw Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// What each row is, parallel to `rows`, so the window can draw a switch, a chooser, a chevron or a plain fact.
    pub shapes: Vec<Shape>,
    /// The help pane's text for each row: (what it is, what the keys do), parallel to `rows`.
    pub helps: Vec<(String, String)>,
    pub categories: Vec<String>,
    pub category: usize,
    /// (label, value) of the focused category's rows.
    pub rows: Vec<(String, String)>,
    pub row: usize,
    pub in_rows: bool,
    /// The slice of `rows` that fits on screen with the focused row in it, and whether more lies beyond each end.
    pub shown: (usize, usize),
    pub more_above: bool,
    pub more_below: bool,
}

/// What kind of control a row is (drawn differently, so a control cannot be mistaken for a fact).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Toggle(bool),
    Choice,
    Slider,
    Action,
    Danger,
    Text,
    Info,
    /// A group title (W1408).
    Heading,
}

pub fn shape_of(kind: &crate::settings::RowKind) -> Shape {
    use crate::settings::RowKind as K;
    match kind {
        K::Toggle(on) => Shape::Toggle(*on),
        K::Choice { .. } => Shape::Choice,
        K::Slider { .. } => Shape::Slider,
        K::Action { destructive: true } => Shape::Danger,
        K::Action { .. } => Shape::Action,
        K::Text { .. } => Shape::Text,
        K::Info(_) => Shape::Info,
        K::Heading => Shape::Heading,
    }
}

/// The help pane's lines for a row: the row's own hint (or a plain description by kind), then what the keys do.
/// One plain line saying what a Settings row is for (W1406). A row's own hint wins; this is what every other row says.
pub fn hint_for_id(id: &str) -> &'static str {
    match id {
        "accounts.add" => "Sign in to another Jellyfin or Airsonic server.",
        "accounts.default" | "accounts.pick_default" | "apps.default_server" => "The server this TV opens first.",
        "accounts.find" => "Look for servers on your network.",
        "accounts.none" => "No server is set up yet; add one to see your library.",
        "accounts.remove" => "Take a server off this TV. Your library on the server is not touched.",
        "apps.clear_cache" => "Throw away pictures and lists this TV saved to start faster.",
        "apps.mpris" => "Let phones and keyboards with media keys control what plays.",
        "apps.music" => "Which music app opens from Home.",
        "apps.video" => "Which video app opens from Home.",
        "apps.yt_add_channel" => "Follow a YouTube channel in your feed.",
        "apps.yt_age" => "How old a YouTube video can be and still show in your feed.",
        "apps.yt_depth" => "How many videos to load for each channel.",
        "apps.yt_import_takeout" => "Bring in your subscriptions from a Google Takeout file.",
        "apps.yt_writes" => "Whether this TV may like, subscribe or comment for you.",
        "caching.clear_finished" => "Delete the saved copies and empty the list.",
        "caching.disk" => "How full the disk is.",
        "caching.none" => "Nothing is being saved for offline right now.",
        "caching.pause_all" => "Stop or restart every download at once.",
        "caching.retry_failed" => "Try the downloads that failed again.",
        "caching.status" => "What the downloader is doing now.",
        "cec.active_source" => "Pause when the TV switches to another input and resume when it comes back.",
        "cec.adapter" => "The HDMI-CEC adapter this TV uses to talk to your TV.",
        "cec.system_volume" => "Send the volume keys to your TV or sound bar.",
        "cec.test_input" => "Ask the TV to switch to this box.",
        "cec.test_on" => "Try turning the TV on.",
        "cec.test_standby" => "Try putting the TV to standby.",
        "cec.tv_power" => "Turn the TV on and off with this box.",
        "display.afr" => "Match the TV's refresh rate to the film (24, 25, 30 or 60 frames).",
        "display.hdr" => "Use high dynamic range when the picture has it.",
        "display.look" => "The colours and size of this menu.",
        "display.mode" => "The screen size and refresh rate.",
        "display.overscan" => "Shrink the picture if your TV cuts off the edges.",
        "display.screensaver" => "How long before the screen saver starts.",
        "display.wallpaper" => "The picture behind Home.",
        "display.nature" => "Hi-def nature clips play while the next video loads. OK or Back skips one.",
        "media.how" => "How the back-end services are watched.",
        "media.pause" => "Pause or resume downloading on the server.",
        "media.refresh" => "Ask the server for fresh facts now.",
        "media.maint.containers" => "Pull newer versions of Jellyfin, Airsonic, Sonarr, Radarr, Prowlarr and NZBGet. Every service stops for a few minutes; the TV watches and reconnects.",
        "media.maint.full" => "Install the server's OS updates, update the services and restart the server if it needs it. Everything is unavailable for several minutes.",
        "media.maint.restart" => "Stop and start every service in order, without installing anything.",
        "media.maint.reboot" => "Restart the whole server. The TV waits for it to come back.",
        "media.maint.cancel" => "Ask the server to stop. Before the update begins it restarts the services; after that it finishes the current phase.",
        "media.search_missing" => "Ask Sonarr and Radarr to look for what is missing.",
        "media.status" => "How the back-end server is doing.",
        "network.connected" => "The network this TV is using.",
        "network.ip" => "This TV's address on the network.",
        "network.join" => "Join a Wi-Fi network.",
        "network.static" => "Set a fixed address instead of getting one automatically.",
        "network.vpn" => "Connect through a VPN.",
        "network.wifi" => "Turn Wi-Fi on or off.",
        "privacy.change_pin" => "Change the admin PIN that guards Settings.",
        "privacy.kdeconnect" => "Let your phone connect with KDE Connect. This opens a port.",
        "privacy.pin_state" => "Whether an admin PIN is set.",
        "privacy.ports" => "See which ports this TV has open.",
        "privacy.remove_pin" => "Remove the admin PIN. Settings will open without one.",
        "privacy.ssh" => "Let someone sign in to this TV from a computer.",
        "privacy.webremote" => "Control this TV from a web page on your network.",
        "remotes.bluetooth" => "Pair a Bluetooth remote or keyboard.",
        "remotes.keytest" => "Press keys to see what this TV receives.",
        "remotes.phone_pair" => "Pair a phone to use as a remote.",
        "remotes.phones" => "Phones paired as remotes.",
        "remotes.remap" => "Change what a remote key does.",
        "sound.bitperfect" => "Send audio untouched. Volume and EQ switch off.",
        "sound.bluetooth" => "Play through Bluetooth speakers or headphones.",
        "sound.cap" => "The loudest the volume can go.",
        "sound.eq" => "Shape the sound with the equalizer.",
        "sound.night" => "Even out loud and quiet parts.",
        "sound.output" => "Where the sound comes out.",
        "sound.rate" => "The sample rate sent to the speakers.",
        "storage.clear_auto" => "Clear saved copies the TV made on its own.",
        "storage.fill" => "How much of the disk saved copies may use.",
        "storage.format" => "Erase a drive and use it for media.",
        "storage.shares" => "Network folders this TV can reach.",
        "storage.smart" => "Let the TV save what you will want to watch next.",
        "storage.sync" => "What was last sent to Airsonic.",
        "storage.usage" => "How much space is in use.",
        "storage.usb" => "Drives plugged into this TV.",
        "system.channel" => "Which kind of updates to follow: steady or early.",
        "system.check" => "Look for a new version now.",
        "system.decode" => "How video is decoded: the graphics chip or the processor.",
        "system.diagnostics" => "Check that this TV and its services are working.",
        "system.finish_setup" => "Finish first-time setup and take it off Home.",
        "system.hostname" => "The name this TV has on the network.",
        "system.install" => "Install the waiting update and restart.",
        "system.power" => "Sleep, restart or power off.",
        "system.poweroff" => "Switch this TV off.",
        "system.reset" => "Put every setting back to the factory choice. Your media stays.",
        "system.restart" => "Restart this TV.",
        "system.search" => "Search every source from here.",
        "system.sleep" => "Put this TV to sleep.",
        "system.timezone" => "Where this TV is, so the clock is right.",
        "system.update" => "Whether a new version is waiting.",
        "system.version" => "The version of this TV's software.",
        _ if id.starts_with("accounts.server.") => "A server this TV can use.",
        _ if id.starts_with("about.") => "A fact about this TV.",
        _ if id.starts_with("media.host.") => "A fact about the back-end server.",
        _ if id.starts_with("media.svc.") => "How this back-end service is doing.",
        _ if id.starts_with("media.restart.") => "Restart this service on the server. It may be unavailable for a minute.",
        _ if id.starts_with("caching.job.") => "A download being saved for offline.",
        _ => "",
    }
}

pub fn help_for(row: &crate::settings::Row) -> (String, String) {
    let keys = match shape_of(&row.kind) {
        Shape::Toggle(_) => "OK or Left / Right switches it on or off.",
        Shape::Choice => "Left / Right chooses; OK steps to the next.",
        Shape::Slider => "Left / Right changes it; Page Up / Down in bigger steps.",
        Shape::Action => "OK runs it.",
        Shape::Danger => "OK asks first: this cannot be undone.",
        Shape::Text => "OK types a new value with the on-screen keyboard.",
        Shape::Info => "Just information; nothing to change here.",
        Shape::Heading => "",
    };
    let mut what = row.hint.clone().unwrap_or_else(|| hint_for_id(&row.id).to_string());
    if row.pin {
        if !what.is_empty() {
            what.push(' ');
        }
        what.push_str("Needs the admin PIN.");
    }
    if !row.enabled {
        if !what.is_empty() {
            what.push(' ');
        }
        what.push_str("Not available right now.");
    }
    (what, keys.to_string())
}

pub fn view(shell: &Shell) -> View {
    view_from(shell, 0, VISIBLE_ROWS)
}

/// Like [`view`], scrolling from where the last frame started (so the list moves by the least it can).
pub fn view_from(shell: &Shell, start_hint: usize, visible: usize) -> View {
    let sections = shell.sections();
    let len = sections.get(shell.category()).map_or(0, |s| s.rows.len());
    let shown = window(len, shell.row_index(), start_hint, visible);
    View {
        shapes: sections.get(shell.category()).map(|s| s.rows.iter().map(|r| shape_of(&r.kind)).collect()).unwrap_or_default(),
        helps: sections.get(shell.category()).map(|s| s.rows.iter().map(help_for).collect()).unwrap_or_default(),
        shown,
        more_above: shown.0 > 0,
        more_below: shown.1 < len,
        categories: sections.iter().map(|s| s.page.category().to_string()).collect(),
        category: shell.category(),
        rows: sections.get(shell.category()).map(|s| s.rows.iter().enumerate().map(|(i, r)| (if shell.row_changed(i) { format!("{} \u{25cf}", r.label) } else { r.label.clone() }, r.value_text())).collect()).unwrap_or_default(),
        row: shell.row_index(),
        in_rows: shell.in_rows(),
    }
}

/// True when `s` is the Settings screen (so the window draws the Settings view).
pub fn is_settings(s: &dyn Screen) -> bool {
    s.route() == crate::screen::Route::Settings
}

pub fn page_label(p: Page) -> &'static str {
    p.label()
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_row_the_pages_build_has_a_hint() {
        let sections = crate::settings::pages::build(&Default::default());
        let missing: Vec<_> = sections.iter().flat_map(|s| s.rows.iter()).filter(|r| r.hint.is_none() && hint_for_id(&r.id).is_empty()).map(|r| r.id.clone()).collect();
        assert!(missing.is_empty(), "rows without a hint: {missing:?}");
    }

    #[test]
    fn every_kind_of_row_has_its_own_shape_and_the_help_says_what_the_keys_do() {
        use crate::settings::{Row, RowKind};
        let t = Row::new("a", "A", RowKind::Toggle(true));
        assert_eq!(shape_of(&t.kind), Shape::Toggle(true));
        assert_eq!(shape_of(&RowKind::Info("x".into())), Shape::Info);
        assert_eq!(shape_of(&RowKind::Action { destructive: true }), Shape::Danger);
        assert!(help_for(&t).1.contains("switches"));
        let pin = Row::new("b", "B", RowKind::Action { destructive: false }).needs_pin();
        assert!(help_for(&pin).0.contains("PIN"));
    }

    #[test]
    fn connected_rows_become_exact_privileged_commands_and_everything_else_stays_unconnected() {
        let v = |w: &[&str]| Some(w.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(privileged_args("settings:changed:privacy.ssh", Some(true)), v(&["tv", "ssh", "on"]));
        assert_eq!(privileged_args("settings:changed:privacy.ssh", Some(false)), v(&["tv", "ssh", "off"]));
        assert_eq!(privileged_args("settings:changed:privacy.kdeconnect", Some(true)), v(&["tv", "firewall", "open", "kdeconnect"]));
        assert_eq!(privileged_args("settings:changed:privacy.kdeconnect", Some(false)), v(&["tv", "firewall", "close", "kdeconnect"]));
        assert_eq!(privileged_args("settings:changed:privacy.kdeconnect", None), v(&["tv", "firewall", "close", "kdeconnect"]), "no value read: fail closed");
        assert_eq!(privileged_args("settings:changed:privacy.ssh", None), v(&["tv", "ssh", "off"]), "no value read: fail closed");
        assert_eq!(privileged_args("settings:run:system.install", None), v(&["tv", "update-apply"]));
        for unconnected in ["settings:changed:sound.rate", "settings:run:storage.format", "settings:edit:system.hostname", "settings:run:system.sleep", "other:x:y", "settings:bad"] {
            assert_eq!(privileged_args(unconnected, Some(true)), None, "{unconnected}");
        }
    }

    #[test]
    fn a_finished_hostname_edit_becomes_set_hostname_only_when_the_name_is_safe() {
        let v = |w: &[&str]| Some(w.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(privileged_args("settings:text:system.hostname:MDE-TV-BEDROOM", None), v(&["tv", "set-hostname", "MDE-TV-BEDROOM"]));
        for bad in ["", "-x", "x-", "a b", "a;reboot", "a$(id)", "caf\u{e9}", "a.b", &"x".repeat(64)] {
            assert_eq!(privileged_args(&format!("settings:text:system.hostname:{bad}"), None), None, "{bad:?}");
        }
        assert_eq!(privileged_args("settings:text:other.row:abc", None), None);
        assert!(valid_hostname("tv1") && valid_hostname(&"x".repeat(63)));
    }

    #[test]
    fn a_typed_time_zone_is_checked_before_it_reaches_the_helper() {
        let v = |w: &[&str]| Some(w.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(privileged_args("settings:text:system.timezone:America/New_York", None), v(&["tv", "set-timezone", "America/New_York"]));
        assert_eq!(privileged_args("settings:text:system.timezone:Etc/GMT+5", None), v(&["tv", "set-timezone", "Etc/GMT+5"]));
        for bad in ["", "../etc/passwd", "/abs", "a b", "a;b", "x/", &"a".repeat(65)] {
            assert_eq!(privileged_args(&format!("settings:text:system.timezone:{bad}"), None), None, "{bad:?}");
            assert!(refuse_text("system.timezone", bad).is_some(), "{bad:?}");
        }
        assert_eq!(refuse_text("system.hostname", "bad name"), Some("A name uses letters, numbers and dashes, up to 63"));
        assert_eq!(refuse_text("system.hostname", "ok-name"), None);
        assert_eq!(refuse_text("other.row", "anything"), None);
    }

    #[test]
    fn the_network_facts_reach_the_network_page() {
        use crate::host::netfacts::Net;
        let f = Facts { hostname: "h".into(), version: "1".into(), timezone: String::new(), update_available: None, update_note: None, storage: String::new(), output: String::new(), net: Net { ethernet: Some("Wired connection 1".into()), wifi_on: false, ssid: None, ip: Some("172.20.0.21".into()), gateway: Some("172.20.0.1".into()), dns: Some("8.8.8.8".into()), link: Some("1 Gbps, full duplex".into()), traffic: None } };
        let st = state_from(&f);
        assert!(st.ethernet && !st.wifi_on && st.ssid.is_none());
        let rows = crate::settings::pages::network(&st);
        let connected = rows.iter().find(|r| r.id == "network.connected").unwrap();
        assert_eq!(connected.value_text(), "Ethernet");
        let wifi = state_from(&Facts { net: Net { ethernet: None, wifi_on: true, ssid: Some("Home".into()), ip: None, gateway: None, dns: None, link: None, traffic: None }, ..f });
        let rows = crate::settings::pages::network(&wifi);
        assert_eq!(rows.iter().find(|r| r.id == "network.connected").unwrap().value_text(), "Home");
    }

    #[test]
    fn unconnected_switches_and_sliders_become_plain_information_and_connected_ones_stay() {
        use crate::settings::{pages, RowKind};
        let mut secs = pages::build(&State::default());
        mark_unconnected(&mut secs);
        let find = |id: &str| secs.iter().flat_map(|s| s.rows.iter()).find(|r| r.id == id).unwrap_or_else(|| panic!("{id}")).clone();
        for id in NOT_CONNECTED_YET.iter().copied() {
            assert!(matches!(find(id).kind, RowKind::Info(ref v) if !v.is_empty() && !v.contains("yet")), "{id}: shows a real line, never a placeholder");
        }
        assert_eq!(find("display.hdr").label, "HDR", "the label stays");
        // The ones that really act are untouched.
        assert!(matches!(find("display.look").kind, RowKind::Choice { .. }));
        assert!(matches!(find("display.screensaver").kind, RowKind::Slider { .. }));
        assert!(matches!(find("sound.cap").kind, RowKind::Slider { .. }));
        assert!(matches!(find("privacy.ssh").kind, RowKind::Toggle(_)));
        // The actions that really do something stay actions.
        for id in ["network.join", "remotes.keytest", "apps.clear_cache", "system.diagnostics", "system.install", "privacy.change_pin", "system.reset", "privacy.ports", "accounts.find", "accounts.pick_default", "accounts.remove", "apps.default_server", "apps.yt_add_channel", "apps.yt_import_takeout"] {
            assert!(!NOT_CONNECTED_YET.contains(&id), "{id} acts, so it must not be listed");
        }
        assert!(matches!(find("network.join").kind, RowKind::Action { .. }) && matches!(find("remotes.keytest").kind, RowKind::Action { .. }));
        // Every id listed exists on some page (a typo would silently do nothing).
        let all: Vec<String> = secs.iter().flat_map(|s| s.rows.iter().map(|r| r.id.clone())).collect();
        for id in NOT_CONNECTED_YET.iter().copied() {
            assert!(all.iter().any(|x| x == id), "{id} is not a row");
        }
    }

    #[test]
    fn what_the_viewer_is_told_names_the_thing_and_the_outcome() {
        let a = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(privileged_message(&a(&["tv", "ssh", "on"]), true), "SSH access: done");
        assert!(privileged_message(&a(&["tv", "firewall", "open", "kdeconnect"]), false).starts_with("KDE Connect access: could not"));
        assert_eq!(privileged_message(&a(&["tv", "update-apply"]), true), "The update: done");
    }

    use super::*;
    use crate::action::Action;
    use crate::settings::{pages, PinGate};

    fn shell() -> Shell {
        Shell::new(pages::build(&state_from(&Facts { hostname: "MDE-TV-LIVINGROOM".into(), version: "2026.0.0".into(), timezone: "America/New_York".into(), update_available: None, update_note: None, net: Default::default(), storage: String::new(), output: String::new() })), PinGate::new(None))
    }

    #[test]
    fn the_state_carries_the_real_facts_and_falls_back_when_unknown() {
        let s = state_from(&Facts { hostname: "MDE-TV-LIVINGROOM".into(), version: "2026.0.0".into(), timezone: "America/New_York".into(), update_available: Some("2026.1".into()), update_note: None, net: Default::default(), storage: String::new(), output: String::new() });
        assert_eq!((s.hostname.as_str(), s.timezone.as_str(), s.version.as_str()), ("MDE-TV-LIVINGROOM", "America/New_York", "MDE Leanback 2026.0.0"));
        assert_eq!(s.update_available.as_deref(), Some("2026.1"));
        let empty = state_from(&Facts::default());
        assert_eq!((empty.hostname.as_str(), empty.timezone.as_str()), ("mde-leanback", "auto"));
    }

    #[test]
    fn the_view_lists_the_nine_categories_and_the_focused_pages_rows_with_values() {
        let v = view(&shell());
        assert_eq!(v.categories, crate::settings::page::CATEGORIES);
        assert_eq!((v.category, v.in_rows), (0, false));
        assert!(v.rows.iter().any(|(l, _)| l == "Wi-Fi"), "Network page first");
        // Move to System and look at a real fact.
        let mut sh = shell();
        for _ in 0..4 {
            sh.handle(Action::Down, 0);
        }
        let v = view(&sh);
        assert_eq!(v.categories[v.category], "System");
        assert!(v.rows.iter().any(|(l, val)| l == "Name of this TV" && val == "MDE-TV-LIVINGROOM"));
        assert!(v.rows.iter().any(|(l, val)| l == "Time zone" && val == "America/New_York"));
    }

    #[test]
    fn a_short_list_shows_everything_and_a_long_one_scrolls_by_the_least() {
        assert_eq!(window(5, 3, 0, 13), (0, 5));
        assert_eq!(window(0, 0, 0, 13), (0, 0));
        // 20 rows, 13 visible: no scrolling until the focus passes the 13th.
        assert_eq!(window(20, 0, 0, 13), (0, 13));
        assert_eq!(window(20, 12, 0, 13), (0, 13));
        assert_eq!(window(20, 13, 0, 13), (1, 14), "one step past the end scrolls one row");
        assert_eq!(window(20, 19, 1, 13), (7, 20), "the last row sits at the bottom");
        // Going back up stays put until the focus leaves the top.
        assert_eq!(window(20, 10, 7, 13), (7, 20));
        assert_eq!(window(20, 6, 7, 13), (6, 19));
        // A stale hint past the end or a focus past the end never panics.
        assert_eq!(window(20, 99, 99, 13), (7, 20));
        assert_eq!(window(20, 0, 99, 13), (0, 13));
        assert_eq!(window(20, 5, 0, 0), (5, 6), "a zero height is treated as one row");
    }

    #[test]
    fn the_view_says_whether_there_is_more_above_and_below() {
        use crate::settings::{Row, RowKind, Section};
        // No real page is longer than the screen yet, so build one with 20 rows.
        let rows = (0..20).map(|i| Row::new(&format!("r{i}"), &format!("Row {i}"), RowKind::Action { destructive: false })).collect();
        let mut sh = Shell::new(vec![Section { page: Page::System, rows }], PinGate::new(None));
        sh.handle(Action::Right, 0);
        let top = view(&sh);
        assert_eq!((top.shown, top.more_above, top.more_below), ((0, VISIBLE_ROWS), false, true));
        let mut start = top.shown.0;
        for _ in 0..19 {
            sh.handle(Action::Down, 1);
            let v = view_from(&sh, start, VISIBLE_ROWS);
            assert!(v.row >= v.shown.0 && v.row < v.shown.1, "the focused row {} is on screen {:?}", v.row, v.shown);
            assert!(v.shown.0 >= start, "scrolling down never jumps back up");
            start = v.shown.0;
        }
        let end = view_from(&sh, start, VISIBLE_ROWS);
        assert_eq!((end.shown, end.more_above, end.more_below), ((20 - VISIBLE_ROWS, 20), true, false));
        // And the real System page fits at once today (11 rows), so it shows no arrows.
        let mut real = shell();
        for _ in 0..4 {
            real.handle(Action::Down, 0);
        }
        let v = view(&real);
        assert!(v.rows.len() <= VISIBLE_ROWS && !v.more_above && !v.more_below, "{} rows", v.rows.len());
    }

    #[test]
    fn only_the_three_power_rows_are_connected_everything_else_says_so() {
        assert_eq!(action_for("settings:run:system.sleep"), Some(Do::Power("sleep")));
        assert_eq!(action_for("settings:run:system.restart"), Some(Do::Power("restart")));
        assert_eq!(action_for("settings:run:system.poweroff"), Some(Do::Power("poweroff")));
        assert_eq!(action_for("settings:run:system.power"), Some(Do::Power("menu")));
        assert_eq!(action_for("settings:run:system.search"), Some(Do::Search));
        assert_eq!(action_for("settings:changed:sound.rate"), Some(Do::NotConnected("Sound is not connected yet".into())));
        assert_eq!(action_for("settings:run:network.join"), Some(Do::NotConnected("Network is not connected yet".into())));
        assert_eq!(action_for("settings:edit:system.hostname"), Some(Do::NotConnected("That system action is not connected yet".into())));
        assert_eq!(action_for("settings:ask-pin:privacy.ssh"), Some(Do::AskPin));
        for not_settings in ["power:sleep", "launch:video", "", "settings", "settings:run"] {
            assert_eq!(action_for(not_settings), None, "{not_settings:?}");
        }
    }

    #[test]
    fn driving_the_shell_with_keys_reaches_the_power_effect() {
        let mut sh = shell();
        for _ in 0..4 {
            sh.handle(Action::Down, 0); // System
        }
        sh.handle(Action::Right, 0); // into its rows
        // Walk down to "Sleep".
        let mut found = false;
        for _ in 0..20 {
            if sh.focused_row().map(|r| r.id.as_str()) == Some("system.sleep") {
                found = true;
                break;
            }
            sh.handle(Action::Down, 0);
        }
        assert!(found, "Sleep is reachable with the D-pad");
        let fx = sh.handle(Action::Ok, 1);
        assert_eq!(fx, vec![crate::screen::Effect::Custom("settings:run:system.sleep".into())]);
        assert_eq!(action_for("settings:run:system.sleep"), Some(Do::Power("sleep")));
    }

    #[test]
    fn read_facts_never_panics_and_is_filled_in_where_the_machine_has_the_files() {
        let f = read_facts();
        assert!(!f.version.is_empty());
        // Whatever this machine has, the state builder produces something displayable.
        let s = state_from(&f);
        assert!(!s.hostname.is_empty() && !s.timezone.is_empty());
    }
}

#[cfg(test)]
mod cache_page_tests {
    use super::*;

    #[test]
    fn the_caching_page_reads_the_queue_file_and_says_what_ok_does() {
        let dir = std::env::temp_dir().join(format!("mde-cp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("q.json");
        std::fs::write(&path, r#"{"jobs":[
          {"id":1,"title":"News","state":"Running","bytes_done":250,"bytes_total":1000},
          {"id":2,"title":"Film","state":"Queued","bytes_done":0},
          {"id":3,"title":"Bad","state":{"Failed":"curl: (22) 404"},"bytes_done":0},
          {"id":4,"title":"Old","state":"Done","bytes_done":3221225472}],"next_id":4}"#).unwrap();
        let (summary, lines, paused) = cache_state(&path);
        assert_eq!(summary, "1 running, 1 waiting, 1 failed, 1 saved");
        assert_eq!(lines[0].1, "News \u{2014} recording 25 %");
        assert_eq!(lines[2].2, "OK tries again");
        assert_eq!(lines[3].1, "Old \u{2014} saved 3.0 GB");
        assert!(!paused);
        let _ = std::fs::remove_dir_all(&dir);
        let (s, l, _) = cache_state(&dir.join("missing.json"));
        assert!(s.is_empty() && l.is_empty());
    }
}
