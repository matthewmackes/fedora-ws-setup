//! What each Settings page shows (W1148 + the page tasks W1150, W1154, W1165, W1169, W1170, W1171, W1173, W1188):
//! pure builders that turn a snapshot of the box's state into rows. The host fills [`State`] from the system,
//! builds the sections, and applies the `settings:changed:<id>` / `settings:run:<id>` effects the shell emits.
//! Row ids are stable (`sound.rate`, `privacy.ssh`) because the host dispatches on them.
//!
//! Rule (Q30): everything destructive, and turning on remote access, needs the admin PIN. [`build`] is tested
//! to guarantee that for every Action row marked destructive and for the remote-access toggles.

use super::page::Page;
use super::row::{Row, RowKind};
use super::shell::Section;

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    // Network
    pub wifi_on: bool,
    pub ssid: Option<String>,
    /// The address the TV is reachable on.
    pub ip: Option<String>,
    pub gateway: Option<String>,
    pub dns: Option<String>,
    /// The wired link, e.g. `1 Gbps, full duplex`.
    pub link: Option<String>,
    pub ethernet: bool,
    // Display
    pub hdr: bool,
    pub frame_rate_matching: bool,
    /// Show Bing's image of the day behind Home (and fetch it).
    pub wallpaper: bool,
    pub overscan_pct: i32,
    /// None = screensaver off.
    pub screensaver_mins: Option<u32>,
    /// 0 Normal, 1 Large text, 2 High contrast, 3 Both (the order of [`crate::access::Look::next`]).
    pub look_index: usize,
    // Sound
    pub output_label: String,
    pub sample_rates: Vec<u32>,
    pub sample_rate_index: usize,
    pub volume_cap_pct: i32,
    pub night_mode: bool,
    pub nature_breaks: bool,
    pub bit_perfect: bool,
    // Accounts & Servers
    pub servers: Vec<String>,
    // System
    pub version: String,
    pub channels: Vec<String>,
    pub channel_index: usize,
    /// The sentence for the Updates row when one is ready (`3 updates ready`); `None` when none is known to be.
    pub update_available: Option<String>,
    /// What to say instead when none is ready: `Up to date`, `Could not check`, or nothing (never checked).
    pub update_note: Option<String>,
    pub hostname: String,
    pub timezone: String,
    pub decode_summary: String,
    /// About this TV: (label, value) read-only lines at the end of System.
    pub about: Vec<(String, String)>,
    // HDMI-CEC (what the box says to the TV)
    pub cec_tv_power: bool,
    pub cec_active_source: bool,
    pub cec_system_volume: bool,
    /// What `cecrun::adapter_line` found.
    pub cec_adapter: String,
    // Remotes
    pub paired_phones: usize,
    // Apps
    pub video_version: String,
    pub music_version: String,
    // Storage
    pub storage_summary: String,
    /// The last thing the write-back to Airsonic did (empty when it has not run).
    pub sync_summary: String,
    pub cache_fill_pct: i32,
    // Caching
    /// One line: what is running, waiting and failed.
    pub cache_summary: String,
    /// Every job: (job id, one line of text, what OK does to it).
    pub cache_jobs: Vec<(u64, String, String)>,
    /// Everything waiting or running is paused.
    pub cache_paused: bool,
    // Privacy & Security
    pub pin_set: bool,
    pub ssh: bool,
    pub kdeconnect: bool,
    pub web_remote: bool,
    // Integrations (shown under Apps)
    /// Publish playback state and accept commands over MQTT for Home Assistant (W881). Off by default.
    /// First boot: setup has not been finished yet, so System offers 'Finish setup'.
    pub setup_pending: bool,
    /// YouTube feed depth (videos kept per channel) and max age in days (W1219).
    pub yt_per_channel: i32,
    /// Opt-in: likes and subscriptions are written to the viewer's YouTube account (off unless chosen).
    pub yt_writes: bool,
    pub yt_max_age_days: i32,
    /// Shared default media server label for Accounts / Apps (Video and Music).
    pub default_server: Option<String>,
    // Media management (Sonarr, Radarr, Prowlarr, NZBGet on the media server; EPIC-SERIES W1327)
    /// Set up on this box (`~/.config/mde/arr.json` has a service).
    pub media_configured: bool,
    /// One line per service: (name, "OK · v4.0 · 2 in queue" / "Not reachable ...").
    pub media_services: Vec<(String, String)>,
    /// The server itself (label, value): disks, load, OS and container updates, failed services. Empty when no report is known.
    pub media_host: Vec<(String, String)>,
    /// Downloads paused in NZBGet.
    pub media_paused: bool,
    /// Where the lines came from, e.g. `Checked 14:05`; empty before the first check.
    pub media_checked: String,
}

impl Default for State {
    fn default() -> Self {
        State {
            wifi_on: true,
            ssid: None,
            ethernet: false,
            hdr: false,
            frame_rate_matching: true,
            overscan_pct: 0,
            screensaver_mins: Some(10),
            output_label: "HDMI".into(),
            sample_rates: vec![0, 44100, 48000, 96000, 192000],
            sample_rate_index: 0,
            volume_cap_pct: 90,
            night_mode: false,
            nature_breaks: true,
            bit_perfect: false,
            servers: Vec::new(),
            version: "2026.0".into(),
            channels: vec!["Stable".into(), "Beta".into()],
            channel_index: 0,
            update_available: None,
            update_note: None,
            hostname: "mde-leanback".into(),
            timezone: "auto".into(),
            decode_summary: String::new(),
            about: Vec::new(),
            cec_tv_power: true,
            cec_active_source: true,
            cec_system_volume: true,
            cec_adapter: "No adapter found".into(),
            paired_phones: 0,
            video_version: String::new(),
            music_version: String::new(),
            storage_summary: String::new(),
            sync_summary: String::new(),
            cache_fill_pct: 90,
            cache_summary: String::new(),
            cache_jobs: Vec::new(),
            cache_paused: false,
            pin_set: false,
            ssh: false,
            kdeconnect: false,
            web_remote: false,
            wallpaper: true,
            setup_pending: false,
            yt_per_channel: 15,
            yt_writes: false,
            yt_max_age_days: 90,
            default_server: None,
            media_configured: false,
            media_services: Vec::new(),
            media_host: Vec::new(),
            media_paused: false,
            media_checked: String::new(),
            ip: None,
            gateway: None,
            dns: None,
            link: None,
            look_index: 0,
        }
    }
}

fn toggle(id: &str, label: &str, on: bool) -> Row {
    Row::new(id, label, RowKind::Toggle(on))
}

fn action(id: &str, label: &str) -> Row {
    Row::new(id, label, RowKind::Action { destructive: false })
}

/// A destructive action always needs the PIN.
fn destructive(id: &str, label: &str) -> Row {
    Row::new(id, label, RowKind::Action { destructive: true }).needs_pin()
}

fn info(id: &str, label: &str, v: &str) -> Row {
    Row::new(id, label, RowKind::Info(v.to_string()))
}

pub fn network(s: &State) -> Vec<Row> {
    let mut rows = vec![
        toggle("network.wifi", "Wi-Fi", s.wifi_on),
        info("network.connected", "Connected to", s.ssid.as_deref().unwrap_or(if s.ethernet { "Ethernet" } else { "Not connected" })),
        info("network.ip", "IP address", s.ip.as_deref().unwrap_or("None")),
    ];
    // Only what is known: a TV with no router or DNS yet shows no empty lines.
    for (id, label, v) in [("network.gateway", "Router", &s.gateway), ("network.dns", "DNS", &s.dns), ("network.link", "Cable speed", &s.link)] {
        if let Some(v) = v.as_deref() {
            rows.push(info(id, label, v));
        }
    }
    rows.push(action("network.join", "Join a network\u{2026}"));
    rows.push(action("network.static", "IP address and DNS\u{2026}"));
    rows.push(action("network.vpn", "VPN\u{2026}"));
    rows
}

pub fn display(s: &State) -> Vec<Row> {
    let screensaver = match s.screensaver_mins {
        None => 0,
        Some(m) => m as i32,
    };
    vec![
        action("display.mode", "Resolution and refresh rate\u{2026}"),
        Row::new("display.look", "Text size and contrast", RowKind::Choice { options: ["Normal", "Large text", "High contrast", "Large text and high contrast"].iter().map(|o| o.to_string()).collect(), selected: s.look_index.min(3) }),
        toggle("display.nature", "Nature clips between videos", s.nature_breaks),
        toggle("display.wallpaper", "Wallpaper (Bing image of the day)", s.wallpaper),
        toggle("display.hdr", "HDR", s.hdr),
        toggle("display.afr", "Match frame rate to video", s.frame_rate_matching),
        Row::new("display.overscan", "Screen size", RowKind::Slider { min: -10, max: 10, step: 1, value: s.overscan_pct, unit: " %" }),
        Row::new("display.screensaver", "Screensaver after", RowKind::Slider { min: 0, max: 60, step: 5, value: screensaver, unit: " min" }),
        info("cec.adapter", "HDMI-CEC adapter", &s.cec_adapter),
        toggle("cec.tv_power", "HDMI-CEC: turn the TV on and off with this box", s.cec_tv_power),
        toggle("cec.active_source", "HDMI-CEC: switch the TV to this input", s.cec_active_source),
        action("cec.test_on", "HDMI-CEC test: turn the TV on"),
        action("cec.test_input", "HDMI-CEC test: switch the TV to this input"),
        action("cec.test_standby", "HDMI-CEC test: put the TV in standby"),
    ]
}

pub fn sound(s: &State) -> Vec<Row> {
    let options: Vec<String> = s.sample_rates.iter().map(|r| if *r == 0 { "Automatic".to_string() } else { format!("{} kHz", *r as f32 / 1000.0) }).collect();
    vec![
        info("sound.output", "Output", &s.output_label),
        Row::new("sound.rate", "Sample rate", RowKind::Choice { selected: s.sample_rate_index.min(options.len().saturating_sub(1)), options }),
        Row::new("sound.cap", "Volume limit", RowKind::Slider { min: 50, max: 100, step: 10, value: s.volume_cap_pct, unit: " %" }),
        toggle("sound.night", "Night mode", s.night_mode),
        toggle("cec.system_volume", "HDMI-CEC: volume keys control the TV or receiver", s.cec_system_volume),
        toggle("sound.bitperfect", "Bit-perfect (no EQ or volume processing)", s.bit_perfect),
        action("sound.eq", "Equaliser\u{2026}"),
        action("sound.bluetooth", "Bluetooth speakers and headphones\u{2026}"),
    ]
}

pub fn accounts(s: &State) -> Vec<Row> {
    let mut rows: Vec<Row> = s.servers.iter().enumerate().map(|(i, n)| info(&format!("accounts.server.{i}"), "Server", n)).collect();
    if rows.is_empty() {
        rows.push(info("accounts.none", "Servers", "None added yet"));
    }
    rows.push(info("accounts.default", "Default for Video and Music", s.default_server.as_deref().unwrap_or("Not chosen")));
    rows.push(action("accounts.find", "Find servers on this network\u{2026}"));
    rows.push(action("accounts.pick_default", "Choose default server\u{2026}"));
    rows.push(action("accounts.add", "Add a server by address\u{2026}"));
    if !s.servers.is_empty() {
        rows.push(destructive("accounts.remove", "Remove a server\u{2026}"));
    }
    rows
}

pub fn system(s: &State) -> Vec<Row> {
    let update = match (&s.update_available, &s.update_note) {
        (Some(v), _) => v.clone(),
        (None, Some(n)) => n.clone(),
        (None, None) => "Not checked yet".to_string(),
    };
    let mut rows = vec![
        action("system.search", "Search\u{2026}"),
        action("system.power", "Power\u{2026}"),
        info("system.version", "MDE Leanback", &s.version),
        info("system.update", "Updates", &update),
        action("system.check", "Check for updates now"),
    ];
    // Only on a TV that has not been set up yet: the first row, so it is the first thing in System.
    if s.setup_pending {
        rows.insert(0, action("system.finish_setup", "Finish setup (takes 'Set up this TV' off Home)"));
    }
    if s.update_available.is_some() {
        // Installing and rebooting is never one stray press: it asks for the admin PIN (when one is set) like every destructive row.
        rows.push(destructive("system.install", "Install the update and restart\u{2026}"));
    }
    rows.push(Row::new("system.channel", "Update channel", RowKind::Choice { selected: s.channel_index.min(s.channels.len().saturating_sub(1)), options: s.channels.clone() }));
    rows.push(Row::new("system.hostname", "Name of this TV", RowKind::Text { value: s.hostname.clone(), secret: false }));
    // Typed with the on-screen keyboard, e.g. America/New_York; the helper checks it against the installed zone list.
    rows.push(Row::new("system.timezone", "Time zone", RowKind::Text { value: if s.timezone == "auto" { String::new() } else { s.timezone.clone() }, secret: false }));
    rows.push(action("system.sleep", "Sleep"));
    rows.push(action("system.restart", "Restart"));
    rows.push(action("system.poweroff", "Power off"));
    if !s.decode_summary.is_empty() {
        rows.push(info("system.decode", "Video decoding", &s.decode_summary));
    }
    rows.push(action("system.diagnostics", "Diagnostics\u{2026}"));
    rows.push(destructive("system.reset", "Reset this TV to factory settings\u{2026}"));
    for (label, value) in &s.about {
        rows.push(info(&format!("about.{}", label.to_lowercase().split_whitespace().next().unwrap_or("x")), label, value));
    }
    rows
}

pub fn remotes(s: &State) -> Vec<Row> {
    vec![
        action("remotes.keytest", "Test your remote\u{2026}"),
        action("remotes.remap", "Remap buttons\u{2026}"),
        action("remotes.bluetooth", "Pair a remote, controller or keyboard\u{2026}"),
        info("remotes.phones", "Paired phones", &s.paired_phones.to_string()),
        action("remotes.phone_pair", "Pair a phone\u{2026}"),
    ]
}

pub fn apps(s: &State) -> Vec<Row> {
    vec![
        info("apps.video", "Video", if s.video_version.is_empty() { "Not installed" } else { &s.video_version }),
        info("apps.music", "Music", if s.music_version.is_empty() { "Not installed" } else { &s.music_version }),
        // Integrations (W1172): other apps and phones control the box through standard interfaces, not a custom app (Q37).
        // Hosted Leanback exposes one MPRIS identity ("MDE Leanback"); sibling desktop apps may still advertise their own.
        info("apps.mpris", "Media control (MPRIS)", "On when Video or Music is open (each app is its own player)"),
        action("apps.clear_cache", "Clear cached pictures and data"),
        Row::new("apps.yt_depth", "YouTube videos per channel", RowKind::Slider { min: 3, max: 15, step: 1, value: s.yt_per_channel.clamp(3, 15), unit: "" }),
        Row::new("apps.yt_age", "YouTube feed age", RowKind::Slider { min: 7, max: 365, step: 7, value: s.yt_max_age_days.clamp(7, 365), unit: " days" }),
        toggle("apps.yt_writes", "YouTube likes and subscriptions (writes to your account)", s.yt_writes),
        action("apps.yt_add_channel", "Add a YouTube channel\u{2026}"),
        action("apps.yt_import_takeout", "Re-import YouTube Takeout from USB\u{2026}"),
        action("apps.default_server", "Choose default media server\u{2026}"),
    ]
}

pub fn storage(s: &State) -> Vec<Row> {
    vec![
        info("storage.usage", "Storage", &s.storage_summary),
        info("storage.sync", "Sync with Airsonic", if s.sync_summary.is_empty() { "Nothing sent yet" } else { &s.sync_summary }),
        Row::new("storage.fill", "Keep up to", RowKind::Slider { min: 10, max: 95, step: 5, value: s.cache_fill_pct, unit: " % of the disk" }),
        action("storage.smart", "Smart downloads\u{2026}"),
        action("storage.clear_auto", "Clear automatic downloads"),
        action("storage.usb", "USB drives\u{2026}"),
        action("storage.shares", "Network shares\u{2026}"),
        destructive("storage.format", "Use a drive for media (erases it)\u{2026}"),
    ]
}

pub fn caching(s: &State) -> Vec<Row> {
    let mut rows = vec![
        info("caching.status", "Status", if s.cache_summary.is_empty() { "Nothing is being cached" } else { &s.cache_summary }),
        info("caching.disk", "Disk", &s.storage_summary),
        action("caching.pause_all", if s.cache_paused { "Resume all" } else { "Pause all" }),
        action("caching.retry_failed", "Try failed jobs again"),
        destructive("caching.clear_finished", "Delete saved copies and clear the list\u{2026}"),
    ];
    for (id, line, what) in &s.cache_jobs {
        let mut r = action(&format!("caching.job.{id}"), line);
        r.hint = Some(what.clone());
        rows.push(r);
    }
    if s.cache_jobs.is_empty() {
        rows.push(info("caching.none", "Jobs", "None yet. Press Red on a film or show that is not on your servers to record it."));
    }
    rows
}

/// Back End Stack: health of Jellyfin, Airsonic, Sonarr, Radarr, Prowlarr and NZBGet and the few things any box may do to them (Q24: every box manages the stack
/// through the services' own APIs). Row ids are `media.*`; the app runs them (`settings:run:media.<what>`).
pub fn media(s: &State) -> Vec<Row> {
    if !s.media_configured {
        return vec![
            info("media.status", "Status", "Not set up on this TV"),
            info("media.how", "Setup", "Run the Back End Stack installer on the server, then copy its client config to this TV (arr.json)."),
        ];
    }
    let mut rows = vec![info("media.status", "Status", if s.media_checked.is_empty() { "Checking\u{2026}" } else { &s.media_checked })];
    for (label, value) in &s.media_host {
        rows.push(info(&format!("media.host.{}", label.to_lowercase().replace(' ', "_").replace('/', "root")), label, value));
    }
    for (name, line) in &s.media_services {
        rows.push(info(&format!("media.svc.{}", name.to_lowercase()), name, line));
    }
    // Maintenance (W1481): one group, greyed (not removed) while a run is active; Cancel only appears then.
    rows.push(Row::new("media.h.maintenance", "MAINTENANCE", RowKind::Heading));
    let running = s.media_host.iter().any(|(k, v)| k == "Maintenance" && (v.starts_with("Running") || v.contains("restarting")));
    for (id, label) in [
        ("media.maint.containers", "Update the services\u{2026}"),
        ("media.maint.full", "Update the server and restart it\u{2026}"),
        ("media.maint.restart", "Restart every service\u{2026}"),
        ("media.maint.reboot", "Restart the server\u{2026}"),
    ] {
        let r = destructive(id, label);
        rows.push(if running { r.disabled() } else { r });
    }
    if running {
        rows.push(destructive("media.maint.cancel", "Stop the maintenance run"));
    }
    rows.push(Row::new("media.h.downloads", "DOWNLOADS AND SERVICES", RowKind::Heading));
    rows.push(action("media.search_missing", "Search for all missing shows and films"));
    rows.push(action("media.pause", if s.media_paused { "Resume downloads" } else { "Pause downloads" }));
    rows.push(action("media.refresh", "Check now"));
    for name in ["Sonarr", "Radarr", "Prowlarr"] {
        rows.push(destructive(&format!("media.restart.{}", name.to_lowercase()), &format!("Restart {name}\u{2026}")));
    }
    rows
}

pub fn privacy(s: &State) -> Vec<Row> {
    vec![
        // Turning remote access ON needs the PIN (Q30). A toggle row cannot require it for on only, so both ways do.
        toggle("privacy.ssh", "SSH access (key only)", s.ssh).needs_pin(),
        toggle("privacy.kdeconnect", "KDE Connect (phone as remote)", s.kdeconnect).needs_pin(),
        toggle("privacy.webremote", "Phone typing page", s.web_remote).needs_pin(),
        action("privacy.change_pin", if s.pin_set { "Change the admin PIN\u{2026}" } else { "Set an admin PIN\u{2026}" }),
        if s.pin_set { destructive("privacy.remove_pin", "Remove the admin PIN") } else { info("privacy.pin_state", "Admin PIN", "Not set") },
        action("privacy.ports", "Open network ports\u{2026}"),
    ]
}

/// All sections in the order of the Settings rail ([`super::page::CATEGORIES`]).
pub fn build(s: &State) -> Vec<Section> {
    vec![
        Section { page: Page::Network, rows: network(s) },
        Section { page: Page::Display, rows: display(s) },
        Section { page: Page::Sound, rows: sound(s) },
        Section { page: Page::Accounts, rows: accounts(s) },
        Section { page: Page::System, rows: system(s) },
        Section { page: Page::Remotes, rows: remotes(s) },
        Section { page: Page::Apps, rows: apps(s) },
        Section { page: Page::Storage, rows: storage(s) },
        Section { page: Page::Caching, rows: caching(s) },
        Section { page: Page::Media, rows: media(s) },
        Section { page: Page::Privacy, rows: privacy(s) },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::page::CATEGORIES;
    use std::collections::HashSet;

    fn all_rows(s: &State) -> Vec<Row> {
        build(s).into_iter().flat_map(|sec| sec.rows).collect()
    }

    #[test]
    fn integrations_show_mpris_as_always_on_and_there_is_no_home_assistant_row() {
        let off = apps(&State::default());
        let mpris = off.iter().find(|r| r.id == "apps.mpris").expect("mpris row");
        assert!(matches!(&mpris.kind, RowKind::Info(value) if value.contains("On when Video or Music is open")), "{mpris:?}");
        assert!(!off.iter().any(|r| r.id == "apps.mqtt"), "Home Assistant was removed at the owner's request");
        assert!(matches!(off.iter().find(|r| r.id == "apps.yt_depth").map(|r| &r.kind), Some(RowKind::Slider { value: 15, .. })));
        assert!(matches!(off.iter().find(|r| r.id == "apps.yt_age").map(|r| &r.kind), Some(RowKind::Slider { value: 90, .. })));
    }

    #[test]
    fn the_display_page_offers_every_accessibility_look_in_the_order_the_look_enum_cycles() {
        use crate::access::Look;
        let rows = display(&State { look_index: 2, ..State::default() });
        let look = rows.iter().find(|r| r.id == "display.look").expect("look row");
        let RowKind::Choice { options, selected } = &look.kind else { panic!("{look:?}") };
        assert_eq!((options.len(), *selected), (4, 2));
        // The row's options follow Look's own cycle: Normal, Large, HighContrast, Both.
        let mut l = Look::Normal;
        let cycle: Vec<&str> = (0..4).map(|_| { let n = l.label(); l = l.next(); n }).collect();
        assert_eq!(cycle, ["normal", "large text", "high contrast", "large text and high contrast"]);
        for (opt, label) in options.iter().zip(cycle) {
            assert!(opt.to_ascii_lowercase().replace("text size and ", "").starts_with(label.split(' ').next().unwrap()), "{opt} vs {label}");
        }
        let clamped = display(&State { look_index: 99, ..State::default() });
        assert!(matches!(&clamped.iter().find(|r| r.id == "display.look").unwrap().kind, RowKind::Choice { selected: 3, .. }), "a bad index is clamped");
    }

    #[test]
    fn finish_setup_is_offered_first_only_while_setup_is_pending() {
        let ids = |st: &State| system(st).iter().map(|r| r.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&State { setup_pending: true, ..State::default() })[0], "system.finish_setup");
        assert!(!ids(&State::default()).contains(&"system.finish_setup".to_string()));
    }

    #[test]
    fn the_network_page_lists_router_dns_and_cable_speed_only_when_they_are_known() {
        let ids = |s: &State| network(s).iter().map(|r| r.id.clone()).collect::<Vec<_>>();
        let bare = ids(&State::default());
        assert!(!bare.contains(&"network.gateway".to_string()) && !bare.contains(&"network.dns".to_string()) && !bare.contains(&"network.link".to_string()));
        let full = State { gateway: Some("172.20.0.1".into()), dns: Some("8.8.8.8".into()), link: Some("1 Gbps, full duplex".into()), ..State::default() };
        let rows = network(&full);
        let v = |id: &str| rows.iter().find(|r| r.id == id).map(|r| r.value_text());
        assert_eq!((v("network.gateway").as_deref(), v("network.dns").as_deref(), v("network.link").as_deref()), (Some("172.20.0.1"), Some("8.8.8.8"), Some("1 Gbps, full duplex")));
        // They sit between the address and the join action.
        let order = ids(&full);
        let pos = |id: &str| order.iter().position(|x| x == id).unwrap();
        assert!(pos("network.ip") < pos("network.gateway") && pos("network.link") < pos("network.join"));
    }

    #[test]
    fn the_sections_follow_the_rail_order() {
        let cats: Vec<_> = build(&State::default()).iter().map(|s| s.page.category()).collect();
        assert_eq!(cats, CATEGORIES);
    }

    #[test]
    fn row_ids_are_unique_across_the_whole_of_settings() {
        for s in [State::default(), State { servers: vec!["Jellyfin".into(), "Navidrome".into()], update_available: Some("2026.1".into()), pin_set: true, decode_summary: "x".into(), ..State::default() }] {
            let rows = all_rows(&s);
            let ids: HashSet<_> = rows.iter().map(|r| r.id.as_str()).collect();
            assert_eq!(ids.len(), rows.len(), "duplicate row id");
        }
    }

    #[test]
    fn every_destructive_action_and_every_remote_access_toggle_needs_the_pin() {
        let s = State { servers: vec!["Jellyfin".into()], pin_set: true, update_available: Some("2026.1".into()), ..State::default() };
        let rows = all_rows(&s);
        let destructive_rows: Vec<_> = rows.iter().filter(|r| matches!(r.kind, RowKind::Action { destructive: true })).collect();
        assert!(destructive_rows.len() >= 4, "reset, format, remove server, remove PIN");
        for r in destructive_rows {
            assert!(r.pin, "{} is destructive and must need the PIN", r.id);
        }
        for id in ["privacy.ssh", "privacy.kdeconnect", "privacy.webremote"] {
            assert!(rows.iter().find(|r| r.id == id).unwrap().pin, "{id} must need the PIN");
        }
        // Harmless actions stay quick.
        for id in ["network.join", "system.check", "system.restart", "apps.clear_cache"] {
            assert!(!rows.iter().find(|r| r.id == id).unwrap().pin, "{id} should not ask for a PIN");
        }
    }

    #[test]
    fn values_follow_the_state() {
        let s = State { ssid: Some("Home".into()), hdr: true, overscan_pct: -3, screensaver_mins: None, output_label: "USB DAC".into(), sample_rate_index: 3, ..State::default() };
        let rows = all_rows(&s);
        let v = |id: &str| rows.iter().find(|r| r.id == id).unwrap().value_text();
        assert_eq!((v("network.connected").as_str(), v("display.hdr").as_str()), ("Home", "On"));
        assert_eq!((v("display.overscan").as_str(), v("display.screensaver").as_str()), ("-3 %", "0 min"));
        assert_eq!((v("sound.output").as_str(), v("sound.rate").as_str()), ("USB DAC", "96 kHz"));
        assert_eq!(v("sound.cap"), "90 %");
        assert_eq!(v("system.channel"), "Stable");
        assert_eq!(v("system.timezone"), "", "a text row: empty until a zone is known or typed");
    }

    #[test]
    fn the_update_rows_depend_on_whether_one_is_waiting() {
        let none = system(&State::default());
        assert!(none.iter().all(|r| r.id != "system.install"));
        assert_eq!(none.iter().find(|r| r.id == "system.update").unwrap().value_text(), "Not checked yet");
        let some = system(&State { update_available: Some("2026.2".into()), ..State::default() });
        assert!(some.iter().any(|r| r.id == "system.install"));
        assert_eq!(some.iter().find(|r| r.id == "system.update").unwrap().value_text(), "2026.2");
    }

    #[test]
    fn the_pin_rows_change_with_whether_a_pin_exists() {
        let off = privacy(&State::default());
        assert!(off.iter().any(|r| r.id == "privacy.pin_state") && off.iter().all(|r| r.id != "privacy.remove_pin"));
        assert_eq!(off.iter().find(|r| r.id == "privacy.change_pin").unwrap().label, "Set an admin PIN\u{2026}");
        let on = privacy(&State { pin_set: true, ..State::default() });
        assert!(on.iter().any(|r| r.id == "privacy.remove_pin"));
        assert_eq!(on.iter().find(|r| r.id == "privacy.change_pin").unwrap().label, "Change the admin PIN\u{2026}");
    }

    #[test]
    fn servers_list_and_remove_only_appears_when_there_is_one() {
        assert!(accounts(&State::default()).iter().all(|r| r.id != "accounts.remove"));
        let rows = accounts(&State { servers: vec!["A".into(), "B".into()], ..State::default() });
        assert_eq!(rows.iter().filter(|r| r.id.starts_with("accounts.server.")).count(), 2);
        assert!(rows.iter().any(|r| r.id == "accounts.remove"));
    }

    #[test]
    fn a_bad_choice_index_is_clamped_not_a_panic() {
        let s = State { sample_rate_index: 99, channel_index: 99, ..State::default() };
        let rows = all_rows(&s);
        assert_eq!(rows.iter().find(|r| r.id == "sound.rate").unwrap().value_text(), "192 kHz");
        assert_eq!(rows.iter().find(|r| r.id == "system.channel").unwrap().value_text(), "Beta");
    }

    #[test]
    fn storage_shows_what_the_airsonic_write_back_last_did() {
        let none = storage(&State::default());
        assert_eq!(none.iter().find(|r| r.id == "storage.sync").map(|r| r.kind.clone()), Some(RowKind::Info("Nothing sent yet".into())));
        let some = storage(&State { sync_summary: "2026-12-05 20:25:25 sent 1, refused 0, waiting 0".into(), ..State::default() });
        assert!(matches!(&some.iter().find(|r| r.id == "storage.sync").unwrap().kind, RowKind::Info(t) if t.contains("sent 1")));
    }
}
