//! Bluetooth facts for the Bluetooth screen: what `bluetoothctl` says about the adapter and each device, what kind of thing a
//! device is (speaker, headphones, remote, game controller, keyboard...), and what the pairing agent is telling us. Pure and
//! fixture-tested (the fixtures are real `bluetoothctl` output). Nothing here runs a command; [`crate::host::btsession`] does.
//!
//! Every command line is built by [`Cmd::line`], which only ever contains fixed words and a MAC address that passed
//! [`valid_mac`], so a hostile device name can never reach the command stream.

use std::collections::HashMap;

/// What a device is, in the words a viewer uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Speaker,
    Headphones,
    Remote,
    Controller,
    Keyboard,
    Mouse,
    Phone,
    Computer,
    Other,
}

/// What onboarding means for a kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Plays the TV's sound.
    Audio,
    /// Controls the TV: remote, game controller (as a remote), keyboard, mouse.
    Control,
    /// Something else (a phone, a watch, a light bulb): listed only when asked.
    Other,
}

impl Kind {
    pub fn role(self) -> Role {
        match self {
            Kind::Speaker | Kind::Headphones => Role::Audio,
            Kind::Remote | Kind::Controller | Kind::Keyboard | Kind::Mouse => Role::Control,
            _ => Role::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Speaker => "Speaker",
            Kind::Headphones => "Headphones",
            Kind::Remote => "Remote",
            Kind::Controller => "Game controller",
            Kind::Keyboard => "Keyboard",
            Kind::Mouse => "Mouse",
            Kind::Phone => "Phone",
            Kind::Computer => "Computer",
            Kind::Other => "Bluetooth device",
        }
    }

    /// What to do on the device so it can be found. Shown while we look for it.
    pub fn pairing_hint(self) -> &'static str {
        match self {
            Kind::Speaker | Kind::Headphones => "Turn it on and hold the Bluetooth button until its light flashes",
            Kind::Remote => "Hold the pairing buttons on the remote (often Back + Home) until its light flashes",
            Kind::Controller => "Hold the pairing button on the controller (the small button on top, or Share + PlayStation / Xbox) until its light flashes fast",
            Kind::Keyboard | Kind::Mouse => "Switch it on and hold its Bluetooth or Connect button until its light flashes",
            _ => "Make sure it is switched on and set to be found",
        }
    }
}

/// One device as `bluetoothctl info` describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub mac: String,
    /// The name to show (the alias: the viewer's own name for it when set, else the device's).
    pub name: String,
    pub kind: Kind,
    pub paired: bool,
    pub trusted: bool,
    pub connected: bool,
    /// Signal strength in dBm while it is in range.
    pub rssi: Option<i32>,
    /// Battery, 0-100, when the device reports it.
    pub battery: Option<u8>,
}

impl Device {
    /// A name that is only the address (an unnamed Bluetooth LE advertiser) tells the viewer nothing.
    pub fn has_real_name(&self) -> bool {
        let digits = self.name.chars().filter(|c| c.is_ascii_hexdigit()).count();
        !(self.name.is_empty() || (digits == 12 && self.name.chars().all(|c| c.is_ascii_hexdigit() || c == '-' || c == ':')))
    }

    /// Signal in words (bars render unevenly in the TV font).
    pub fn signal_word(&self) -> Option<&'static str> {
        self.rssi.map(|r| match r {
            i32::MIN..=-76 => "Far",
            -75..=-61 => "Near",
            _ => "Very close",
        })
    }

    /// One short line for under the name: `Headphones · Connected · Battery 80%`.
    pub fn status_line(&self) -> String {
        let mut parts: Vec<String> = vec![self.kind.label().to_string()];
        if self.connected {
            parts.push("Connected".into());
        } else if self.paired {
            parts.push("Not connected".into());
        }
        if let Some(b) = self.battery {
            parts.push(format!("Battery {b}%"));
        }
        parts.join("  \u{b7}  ")
    }
}

/// The adapter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Adapter {
    pub present: bool,
    pub name: String,
    pub powered: bool,
    pub discovering: bool,
}

/// A MAC address in `AA:BB:CC:DD:EE:FF` form: the only way a device is named to bluetoothctl.
pub fn valid_mac(s: &str) -> bool {
    let p: Vec<&str> = s.split(':').collect();
    p.len() == 6 && p.iter().all(|b| b.len() == 2 && b.chars().all(|c| c.is_ascii_hexdigit()))
}

/// `Device AA:BB:.. Name` lines of `bluetoothctl devices`: (mac, name).
pub fn parse_devices(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("Device ")?;
            let (mac, name) = rest.split_once(' ').unwrap_or((rest, ""));
            valid_mac(mac).then(|| (mac.to_string(), name.trim().to_string()))
        })
        .collect()
}

/// `bluetoothctl show`.
pub fn parse_show(text: &str) -> Adapter {
    let kv = pairs(text);
    let yes = |k: &str| kv.get(k).map(|v| v.starts_with("yes")).unwrap_or(false);
    Adapter {
        present: text.contains("Controller "),
        name: kv.get("Alias").or_else(|| kv.get("Name")).cloned().unwrap_or_default(),
        powered: yes("Powered"),
        discovering: yes("Discovering"),
    }
}

/// First value of each `Key: value` line (UUID lines repeat, so they are read separately).
fn pairs(text: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for l in text.lines() {
        if let Some((k, v)) = l.trim().split_once(": ") {
            if !k.contains(' ') || k == "Battery Percentage" {
                m.entry(k.to_string()).or_insert_with(|| v.trim().to_string());
            }
        }
    }
    m
}

/// The number in `0x64 (100)`, `-55`, `0xffffffc9 (-55)`.
fn number(v: &str) -> Option<i32> {
    if let Some(i) = v.find('(') {
        return v[i + 1..].trim_end_matches(')').trim().parse().ok();
    }
    v.trim().parse().ok()
}

fn hex(v: &str) -> Option<u32> {
    u32::from_str_radix(v.split_whitespace().next()?.trim_start_matches("0x"), 16).ok()
}

/// `bluetoothctl info <mac>` for one device. `listed_name` is the name from `devices`, used when `info` has none.
pub fn parse_info(mac: &str, listed_name: &str, text: &str) -> Option<Device> {
    if !text.contains("Device ") && !text.contains("Name:") {
        return None;
    }
    let kv = pairs(text);
    let yes = |k: &str| kv.get(k).map(|v| v.starts_with("yes")).unwrap_or(false);
    let uuids: Vec<String> = text.lines().filter_map(|l| l.trim().strip_prefix("UUID:")).map(|l| l.to_lowercase()).collect();
    let name = kv.get("Alias").or_else(|| kv.get("Name")).cloned().filter(|n| !n.is_empty()).unwrap_or_else(|| listed_name.to_string());
    Some(Device {
        mac: mac.to_string(),
        kind: classify(kv.get("Icon").map(String::as_str).unwrap_or(""), kv.get("Class").and_then(|v| hex(v)), kv.get("Appearance").and_then(|v| hex(v)), &uuids, &name),
        name,
        paired: yes("Paired"),
        trusted: yes("Trusted"),
        connected: yes("Connected"),
        rssi: kv.get("RSSI").and_then(|v| number(v)),
        battery: kv.get("Battery Percentage").and_then(|v| number(v)).map(|b| b.clamp(0, 100) as u8),
    })
}

/// What kind of device this is. The order is deliberate: the most specific evidence first (what the device says it is),
/// the name last (a name can lie).
pub fn classify(icon: &str, class: Option<u32>, appearance: Option<u32>, uuids: &[String], name: &str) -> Kind {
    // 1. The icon BlueZ derived from the class or appearance.
    match icon {
        "audio-headset" | "audio-headphones" => return Kind::Headphones,
        "audio-card" | "audio-speakers" => return Kind::Speaker,
        "input-gaming" => return Kind::Controller,
        "input-keyboard" => return Kind::Keyboard,
        "input-mouse" | "input-tablet" => return Kind::Mouse,
        "phone" => return Kind::Phone,
        "computer" => return Kind::Computer,
        _ => {}
    }
    // 2. Class of device: major class in bits 8-12, minor in bits 2-7.
    if let Some(c) = class {
        let major = (c >> 8) & 0x1f;
        let minor = (c >> 2) & 0x3f;
        match major {
            0x04 => {
                return match minor {
                    0x01 | 0x02 | 0x06 => Kind::Headphones,
                    _ => Kind::Speaker,
                }
            }
            0x05 => {
                // Peripheral: the low four bits say joystick / gamepad / remote; bits 4-5 say keyboard / pointing.
                return match (minor >> 4, minor & 0x0f) {
                    (_, 1) | (_, 2) => Kind::Controller,
                    (_, 3) => Kind::Remote,
                    (1, _) | (3, _) => Kind::Keyboard,
                    (2, _) => Kind::Mouse,
                    _ => name_kind(name).unwrap_or(Kind::Remote),
                };
            }
            0x02 => return Kind::Phone,
            0x01 => return Kind::Computer,
            _ => {}
        }
    }
    // 3. Bluetooth LE appearance.
    if let Some(a) = appearance {
        match a {
            0x03c1 => return Kind::Keyboard,
            0x03c2 => return Kind::Mouse,
            0x03c3 | 0x03c4 => return Kind::Controller,
            0x0180..=0x01bf => return Kind::Remote,
            0x0040..=0x007f => return Kind::Phone,
            0x0080..=0x00bf => return Kind::Computer,
            _ => {}
        }
    }
    // 4. Services it offers: an audio sink plays sound.
    let has = |u: &str| uuids.iter().any(|x| x.contains(u));
    if has("0000110b") {
        return name_kind(name).filter(|k| k.role() == Role::Audio).unwrap_or(Kind::Speaker);
    }
    // 5. The name.
    if let Some(k) = name_kind(name) {
        return k;
    }
    if has("00001124") || has("00001812") {
        // A HID device that did not say what it is.
        return Kind::Remote;
    }
    Kind::Other
}

/// A guess from the name alone.
fn name_kind(name: &str) -> Option<Kind> {
    let n = name.to_lowercase();
    let any = |w: &[&str]| w.iter().any(|x| n.contains(x));
    if any(&["controller", "gamepad", "dualsense", "dualshock", "joy-con", "joycon", "8bitdo", "xbox", "stadia", "game pad", "gamesir"]) {
        Some(Kind::Controller)
    } else if any(&["keyboard", "k380", "k780"]) {
        Some(Kind::Keyboard)
    } else if any(&["mouse", "trackpad", "mx master", "mx anywhere", "trackball"]) {
        Some(Kind::Mouse)
    } else if any(&["remote", "rcu", "fire tv", "firetv", "mibox", "mi box", "air mouse"]) {
        Some(Kind::Remote)
    } else if any(&["headphone", "headset", "earbud", "buds", "airpods", "wh-1000", "wf-1000", "earphone", "jabra"]) {
        Some(Kind::Headphones)
    } else if any(&["speaker", "soundbar", "sound bar", "boombox", "jbl", "soundlink", "homepod", "wonderboom", "megaboom", "sonos", "marshall"]) {
        Some(Kind::Speaker)
    } else {
        None
    }
}

/// The devices worth offering in "Add a device": everything audio or control, nearest first; with `show_all`, every device that
/// has a real name too. Already-paired devices and devices out of range are left out.
pub fn nearby(all: &[Device], show_all: bool) -> Vec<Device> {
    let mut v: Vec<Device> = all
        .iter()
        .filter(|d| !d.paired && d.rssi.is_some())
        .filter(|d| d.kind.role() != Role::Other || (show_all && d.has_real_name()))
        .cloned()
        .collect();
    let rank = |d: &Device| (d.kind.role() == Role::Other) as u8;
    v.sort_by(|a, b| rank(a).cmp(&rank(b)).then(b.rssi.cmp(&a.rssi)).then(a.name.cmp(&b.name)));
    v
}

/// The viewer's devices: connected first, then by kind (sound, then controls), then by name.
pub fn mine(all: &[Device]) -> Vec<Device> {
    let mut v: Vec<Device> = all.iter().filter(|d| d.paired).cloned().collect();
    let r = |d: &Device| match d.kind.role() {
        Role::Audio => 0,
        Role::Control => 1,
        Role::Other => 2,
    };
    v.sort_by(|a, b| b.connected.cmp(&a.connected).then(r(a).cmp(&r(b))).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    v
}

// ---- the pairing agent and command results ---------------------------------------------------------------------------

/// Something the running `bluetoothctl` said that the screen cares about.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The agent is registered and commands are accepted.
    Ready,
    /// There is no Bluetooth adapter.
    NoAdapter,
    /// "Is this number the same on the device?"
    Confirm(String),
    /// "Type this number on the keyboard."
    ShowPasskey(String),
    /// The device wants a PIN typed here (old devices: 0000 almost always works).
    PinRequest,
    /// The device asks to use a service; always allowed for a device being set up.
    Authorize,
    PairOk,
    PairFail(String),
    TrustOk,
    ConnectOk,
    ConnectFail(String),
    /// A device vanished before we could finish.
    Gone,
    /// A fresh look at the adapter and the devices (from the refresher, not the agent).
    Snapshot(Adapter, Vec<Device>),
    /// The default output was switched to the device (or could not be).
    SinkSet(bool),
}

/// Remove terminal colour and cursor codes and control characters.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            if it.peek() == Some(&'[') {
                it.next();
                for n in it.by_ref() {
                    if n.is_ascii_alphabetic() || n == '@' {
                        break;
                    }
                }
            }
        } else if c == '\t' || !c.is_control() {
            out.push(c);
        }
    }
    out
}

/// Turn one line of bluetoothctl output (colour codes allowed) into an event, or nothing.
pub fn parse_event(line: &str) -> Option<Event> {
    let l = strip_ansi(line);
    let l = l.trim();
    // The prompt is glued to the front of whatever comes next: "[bluetoothctl]> Pairing successful".
    let l = match l.rfind("]> ") {
        Some(i) if l.starts_with('[') => l[i + 3..].trim(),
        _ => l,
    };
    if l.is_empty() {
        return None;
    }
    if l == "Agent registered" {
        return Some(Event::Ready);
    }
    if l.contains("No default controller") {
        return Some(Event::NoAdapter);
    }
    if let Some(rest) = l.strip_prefix("[agent] ") {
        if let Some(r) = rest.strip_prefix("Confirm passkey ") {
            return Some(Event::Confirm(r.split_whitespace().next()?.to_string()));
        }
        if let Some(r) = rest.strip_prefix("Passkey: ").or_else(|| rest.strip_prefix("PIN code: ")) {
            let d: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
            return (!d.is_empty()).then(|| Event::ShowPasskey(d));
        }
        if rest.starts_with("Enter PIN code") || rest.starts_with("Enter passkey") {
            return Some(Event::PinRequest);
        }
        if rest.starts_with("Authorize service") || rest.starts_with("Accept pairing") || rest.starts_with("Request authorization") {
            return Some(Event::Authorize);
        }
        return None;
    }
    if l.starts_with("Pairing successful") {
        return Some(Event::PairOk);
    }
    if let Some(r) = l.strip_prefix("Failed to pair:") {
        return Some(if r.contains("AlreadyExists") { Event::PairOk } else { Event::PairFail(r.trim().to_string()) });
    }
    if l.contains("trust succeeded") {
        return Some(Event::TrustOk);
    }
    if l.starts_with("Connection successful") {
        return Some(Event::ConnectOk);
    }
    if let Some(r) = l.strip_prefix("Failed to connect:") {
        return Some(Event::ConnectFail(r.trim().to_string()));
    }
    if l.starts_with("Device ") && l.contains("not available") {
        return Some(Event::Gone);
    }
    None
}

/// A (headline, what to try) pair in plain words for a BlueZ error.
pub fn friendly_failure(reason: &str, kind: Kind) -> (&'static str, &'static str) {
    let r = reason.to_lowercase();
    if r.contains("authenticationfailed") || r.contains("authenticationrejected") || r.contains("authenticationcanceled") {
        ("The device did not accept the pairing", "Switch the device off and on, put it in pairing mode again, and try once more. If it asks for a PIN, it is usually 0000")
    } else if r.contains("timeout") || r.contains("hostisdown") || r.contains("host is down") || r.contains("connectionattemptfailed") {
        ("The device could not be reached", kind.pairing_hint())
    } else if r.contains("inprogress") || r.contains("busy") {
        ("Bluetooth is busy", "Wait a few seconds and try again")
    } else if r.contains("input-hog") || r.contains("profile") || r.contains("br-connection") {
        ("Paired, but it would not connect", "Switch the device off and on, then choose it under My devices and connect it again")
    } else if r.contains("notready") || r.contains("not ready") || r.contains("rfkill") || r.contains("blocked") {
        ("Bluetooth is switched off", "Turn Bluetooth on and try again")
    } else {
        ("Bluetooth could not finish", "Put the device in pairing mode again and try once more")
    }
}

// ---- commands ---------------------------------------------------------------------------------------------------------

/// What the screen asks the session to do. Every one is a fixed word plus, where it names a device, a validated MAC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    Power(bool),
    Scan(bool),
    Pair(String),
    CancelPair(String),
    Trust(String),
    Connect(String),
    Disconnect(String),
    Remove(String),
    /// Answer to "is this number the same?".
    Confirm(bool),
    /// The PIN typed for an old device: digits only.
    Pin(String),
    /// Make this device's sound the TV's sound (a worker finds the sink).
    UseForSound(String),
    /// Give the device a name of the viewer's own (set over D-Bus by the session, not through bluetoothctl).
    Rename(String, String),
}

/// A name the viewer may give a device: 1-48 characters, nothing that is a control character.
pub fn valid_alias(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && t.chars().count() <= 48 && !t.chars().any(char::is_control)
}

impl Cmd {
    /// The line for bluetoothctl's input, or `None` for a command it does not take (the sound switch) or an unsafe one.
    pub fn line(&self) -> Option<String> {
        let mac = |m: &str, verb: &str| valid_mac(m).then(|| format!("{verb} {m}"));
        match self {
            Cmd::Power(b) => Some(format!("power {}", if *b { "on" } else { "off" })),
            Cmd::Scan(b) => Some(format!("scan {}", if *b { "on" } else { "off" })),
            Cmd::Pair(m) => mac(m, "pair"),
            Cmd::CancelPair(m) => mac(m, "cancel-pairing"),
            Cmd::Trust(m) => mac(m, "trust"),
            Cmd::Connect(m) => mac(m, "connect"),
            Cmd::Disconnect(m) => mac(m, "disconnect"),
            Cmd::Remove(m) => mac(m, "remove"),
            Cmd::Confirm(y) => Some(if *y { "yes" } else { "no" }.into()),
            Cmd::Pin(p) => (!p.is_empty() && p.len() <= 16 && p.chars().all(|c| c.is_ascii_digit())).then(|| p.clone()),
            Cmd::UseForSound(_) | Cmd::Rename(..) => None,
        }
    }
}

/// Battery warnings: the connected devices that just fell to 15% or less and have not been warned about yet. A device is warned
/// once, and warned again only after it has recovered above 30% (charged). `warned` is the set of addresses already warned.
pub fn low_battery(devices: &[Device], warned: &mut std::collections::HashSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    for d in devices.iter().filter(|d| d.paired) {
        match d.battery {
            Some(b) if d.connected && b <= 15 => {
                if warned.insert(d.mac.clone()) {
                    out.push(format!("{} battery is low ({b}%)", d.name));
                }
            }
            Some(b) if b > 30 => {
                warned.remove(&d.mac);
            }
            _ => {}
        }
    }
    out
}

/// The sink to make the default, from `pactl list short sinks` output: the Bluetooth sink whose name carries the device's address.
pub fn find_sink(pactl_short_sinks: &str, mac: &str) -> Option<String> {
    if !valid_mac(mac) {
        return None;
    }
    let frag = mac.replace(':', "_").to_uppercase();
    pactl_short_sinks
        .lines()
        .filter_map(|l| l.split('\t').nth(1))
        .find(|name| name.starts_with("bluez_") && name.to_uppercase().contains(&frag))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOW: &str = "Controller 38:BA:F8:59:AF:91 (public)\n\tName: fedora\n\tAlias: USB-HIGH_POWER\n\tPowered: yes\n\tDiscoverable: yes\n\tPairable: yes\n\tDiscovering: no\n";

    const HEADSET: &str = "Device C2:2C:10:04:30:99 (public)\n\tName: H-163\n\tAlias: H-163\n\tClass: 0x00260404 (2491396)\n\tIcon: audio-headset\n\tPaired: yes\n\tBonded: yes\n\tTrusted: yes\n\tBlocked: no\n\tConnected: no\n\tUUID: Headset                   (00001108-0000-1000-8000-00805f9b34fb)\n\tUUID: Audio Sink                (0000110b-0000-1000-8000-00805f9b34fb)\nDBG: cs_proxies is empty\n\tBREDR.Paired: yes\n";

    const PAD: &str = "Device 11:22:33:44:55:66 (public)\n\tName: Wireless Controller\n\tAlias: Wireless Controller\n\tClass: 0x00002508 (9480)\n\tIcon: input-gaming\n\tPaired: no\n\tTrusted: no\n\tConnected: no\n\tRSSI: 0xffffffc9 (-55)\n\tBattery Percentage: 0x64 (100)\n\tUUID: Human Interface Device    (00001124-0000-1000-8000-00805f9b34fb)\n";

    const LE_NOISE: &str = "Device 67:A0:05:F5:94:A6 (random)\n\tAlias: 67-A0-05-F5-94-A6\n\tRSSI: -80\n\tManufacturerData.Key: 0x004c (76)\n";

    #[test]
    fn the_adapter_is_read_from_show() {
        let a = parse_show(SHOW);
        assert_eq!((a.present, a.powered, a.discovering, a.name.as_str()), (true, true, false, "USB-HIGH_POWER"));
        assert!(!parse_show("No default controller available").present);
    }

    #[test]
    fn the_device_list_keeps_only_valid_addresses() {
        let l = parse_devices("Device C2:2C:10:04:30:99 H-163\nDevice nonsense x\nDevice 67:A0:05:F5:94:A6 67-A0-05-F5-94-A6\n[CHG] noise\n");
        assert_eq!(l.len(), 2);
        assert_eq!(l[0], ("C2:2C:10:04:30:99".into(), "H-163".into()));
    }

    #[test]
    fn a_paired_headset_is_headphones_with_its_state_read() {
        let d = parse_info("C2:2C:10:04:30:99", "", HEADSET).unwrap();
        assert_eq!((d.kind, d.paired, d.trusted, d.connected, d.rssi), (Kind::Headphones, true, true, false, None));
        assert_eq!(d.status_line(), "Headphones  \u{b7}  Not connected");
    }

    #[test]
    fn a_game_controller_in_range_has_signal_and_battery() {
        let d = parse_info("11:22:33:44:55:66", "", PAD).unwrap();
        assert_eq!((d.kind, d.rssi, d.battery), (Kind::Controller, Some(-55), Some(100)));
        assert_eq!(d.signal_word(), Some("Very close"));
        assert_eq!(d.kind.role(), Role::Control);
    }

    #[test]
    fn an_unnamed_le_advertiser_is_not_worth_showing() {
        let d = parse_info("67:A0:05:F5:94:A6", "", LE_NOISE).unwrap();
        assert!(!d.has_real_name());
        assert_eq!(d.kind, Kind::Other);
        assert!(nearby(&[d], true).is_empty());
    }

    #[test]
    fn classes_appearances_services_and_names_each_find_a_kind() {
        let k = |icon, class, app, uu: &[&str], name| classify(icon, class, app, &uu.iter().map(|s| s.to_string()).collect::<Vec<_>>(), name);
        assert_eq!(k("", Some(0x2508), None, &[], "x"), Kind::Controller);
        assert_eq!(k("", Some(0x250c), None, &[], "x"), Kind::Remote);
        assert_eq!(k("", Some(0x2540), None, &[], "x"), Kind::Keyboard);
        assert_eq!(k("", Some(0x2580), None, &[], "x"), Kind::Mouse);
        assert_eq!(k("", Some(0x240414), None, &[], "x"), Kind::Speaker);
        assert_eq!(k("", Some(0x240418), None, &[], "x"), Kind::Headphones);
        assert_eq!(k("", None, Some(0x03c4), &[], "x"), Kind::Controller);
        assert_eq!(k("", None, Some(0x0180), &[], "x"), Kind::Remote);
        assert_eq!(k("", None, None, &["0000110b-0000"], "Bose Home"), Kind::Speaker);
        assert_eq!(k("", None, None, &[], "DualSense Wireless Controller"), Kind::Controller);
        assert_eq!(k("", None, None, &[], "Xbox Wireless Controller"), Kind::Controller);
        assert_eq!(k("", None, None, &[], "Magic Keyboard"), Kind::Keyboard);
        assert_eq!(k("", None, None, &["00001812-0000"], "BLE-thing"), Kind::Remote);
        assert_eq!(k("", None, None, &[], "wyze_hub"), Kind::Other);
        assert_eq!(k("phone", None, None, &[], "OnePlus 8"), Kind::Phone);
    }

    fn dev(mac: &str, name: &str, kind: Kind, paired: bool, rssi: Option<i32>) -> Device {
        Device { mac: mac.into(), name: name.into(), kind, paired, trusted: paired, connected: false, rssi, battery: None }
    }

    #[test]
    fn nearby_shows_things_to_set_up_nearest_first_and_hides_the_rest_until_asked() {
        let all = vec![
            dev("00:00:00:00:00:01", "Far speaker", Kind::Speaker, false, Some(-80)),
            dev("00:00:00:00:00:02", "Pad", Kind::Controller, false, Some(-40)),
            dev("00:00:00:00:00:03", "My phone", Kind::Phone, false, Some(-30)),
            dev("00:00:00:00:00:04", "Paired headset", Kind::Headphones, true, Some(-30)),
            dev("00:00:00:00:00:05", "Gone speaker", Kind::Speaker, false, None),
        ];
        let n: Vec<_> = nearby(&all, false).into_iter().map(|d| d.name).collect();
        assert_eq!(n, ["Pad", "Far speaker"]);
        let n: Vec<_> = nearby(&all, true).into_iter().map(|d| d.name).collect();
        assert_eq!(n, ["Pad", "Far speaker", "My phone"], "other named devices come after");
    }

    #[test]
    fn my_devices_put_connected_first_then_sound_then_controls() {
        let a = dev("00:00:00:00:00:01", "Pad", Kind::Controller, true, None);
        let b = dev("00:00:00:00:00:02", "Headset", Kind::Headphones, true, None);
        let mut c = dev("00:00:00:00:00:03", "Remote", Kind::Remote, true, None);
        c.connected = true;
        let n: Vec<_> = mine(&[a, b, c]).into_iter().map(|d| d.name).collect();
        assert_eq!(n, ["Remote", "Headset", "Pad"]);
    }

    #[test]
    fn agent_lines_become_events_through_colour_codes_and_the_glued_prompt() {
        let e = parse_event;
        assert_eq!(e("\u{1b}[0;94m[bluetoothctl]> \u{1b}[0m\r\u{1b}[K\r[agent] Confirm passkey 123456 (yes/no): "), Some(Event::Confirm("123456".into())));
        assert_eq!(e("[bluetoothctl]> Pairing successful"), Some(Event::PairOk));
        assert_eq!(e("Failed to pair: org.bluez.Error.AuthenticationFailed"), Some(Event::PairFail("org.bluez.Error.AuthenticationFailed".into())));
        assert_eq!(e("Failed to pair: org.bluez.Error.AlreadyExists"), Some(Event::PairOk));
        assert_eq!(e("[CHG] Device C2:2C:10:04:30:99 Trusted: yes"), None);
        assert_eq!(e("[CHG] Device C2:2C:10:04:30:99 Trusted: yes\nChanging C2:2C:10:04:30:99 trust succeeded"), Some(Event::TrustOk));
        assert_eq!(e("Connection successful"), Some(Event::ConnectOk));
        assert_eq!(e("Failed to connect: org.bluez.Error.Failed"), Some(Event::ConnectFail("org.bluez.Error.Failed".into())));
        assert_eq!(e("[agent] PIN code: 482913"), Some(Event::ShowPasskey("482913".into())));
        assert_eq!(e("[agent] Enter PIN code: "), Some(Event::PinRequest));
        assert_eq!(e("[agent] Authorize service 0000110d (yes/no): "), Some(Event::Authorize));
        assert_eq!(e("Agent registered"), Some(Event::Ready));
        assert_eq!(e("Device 00:11:22:33:44:55 not available"), Some(Event::Gone));
        assert_eq!(e("[NEW] Device EC:FA:5C:96:A1:32 MIBOX4"), None);
        assert_eq!(e(""), None);
    }

    #[test]
    fn failures_are_explained_in_plain_words() {
        assert!(friendly_failure("org.bluez.Error.AuthenticationFailed", Kind::Speaker).1.contains("0000"));
        assert!(friendly_failure("org.bluez.Error.ConnectionAttemptFailed", Kind::Controller).1.contains("pairing button"));
        assert!(friendly_failure("org.bluez.Error.InProgress", Kind::Other).0.contains("busy"));
        assert!(friendly_failure("input/output error", Kind::Other).0.contains("could not finish"));
    }

    #[test]
    fn commands_are_fixed_words_with_a_checked_address_and_nothing_else() {
        let m = "C2:2C:10:04:30:99".to_string();
        assert_eq!(Cmd::Pair(m.clone()).line().unwrap(), "pair C2:2C:10:04:30:99");
        assert_eq!(Cmd::Scan(true).line().unwrap(), "scan on");
        assert_eq!(Cmd::Confirm(false).line().unwrap(), "no");
        assert_eq!(Cmd::Pin("0000".into()).line().unwrap(), "0000");
        assert_eq!(Cmd::UseForSound(m).line(), None);
        for bad in ["", "C2:2C", "zz:zz:zz:zz:zz:zz", "C2:2C:10:04:30:99\nquit", "C2:2C:10:04:30:99; rm", "C2:2C:10:04:30:9"] {
            assert!(Cmd::Connect(bad.into()).line().is_none() && Cmd::Remove(bad.into()).line().is_none(), "{bad:?}");
        }
        assert!(Cmd::Pin("12\nquit".into()).line().is_none() && Cmd::Pin(String::new()).line().is_none());
    }

    #[test]
    fn the_sound_sink_is_found_by_the_devices_address() {
        let sinks = "55\talsa_output.pci-0000_00_1f.3.analog-stereo\tPipeWire\ts32le 2ch 48000Hz\tSUSPENDED\n91\tbluez_output.C2_2C_10_04_30_99.1\tPipeWire\ts16le 2ch 48000Hz\tIDLE\n";
        assert_eq!(find_sink(sinks, "C2:2C:10:04:30:99").as_deref(), Some("bluez_output.C2_2C_10_04_30_99.1"));
        assert_eq!(find_sink(sinks, "AA:2C:10:04:30:99"), None);
        assert_eq!(find_sink(sinks, "bad"), None);
    }

    #[test]
    fn a_device_name_is_one_to_forty_eight_printable_characters() {
        assert!(valid_alias("Kitchen speaker") && valid_alias("Caf\u{e9}"));
        assert!(!valid_alias("") && !valid_alias("   ") && !valid_alias("a\nb") && !valid_alias(&"x".repeat(49)));
        assert_eq!(Cmd::Rename("C2:2C:10:04:30:99".into(), "x".into()).line(), None);
    }

    #[test]
    fn a_low_battery_is_announced_once_and_again_only_after_a_charge() {
        let mut pad = dev("00:00:00:00:00:01", "Pad", Kind::Controller, true, None);
        pad.connected = true;
        pad.battery = Some(12);
        let mut warned = std::collections::HashSet::new();
        assert_eq!(low_battery(&[pad.clone()], &mut warned), vec!["Pad battery is low (12%)".to_string()]);
        assert!(low_battery(&[pad.clone()], &mut warned).is_empty(), "once");
        pad.battery = Some(20);
        assert!(low_battery(&[pad.clone()], &mut warned).is_empty(), "not yet recovered");
        pad.battery = Some(80);
        low_battery(&[pad.clone()], &mut warned);
        pad.battery = Some(10);
        assert_eq!(low_battery(&[pad.clone()], &mut warned).len(), 1, "warned again after a charge");
        pad.connected = false;
        pad.battery = Some(5);
        let mut fresh = std::collections::HashSet::new();
        assert!(low_battery(&[pad], &mut fresh).is_empty(), "a device that is not connected is not announced");
    }

    #[test]
    fn ansi_codes_are_removed() {
        assert_eq!(strip_ansi("\u{1b}[0;92mNEW\u{1b}[0m\r"), "NEW");
    }
}
