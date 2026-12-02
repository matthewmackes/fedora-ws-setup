//! KDE Connect on the box (W1176, W1177): the phone as a remote, keyboard and share target. Pure models of the
//! device list and the pairing request; the host talks to `kdeconnectd` (D-Bus, `kdeconnect-cli`) and feeds this.
//!
//! Safety: a device id from outside is only ever used after [`valid_id`]; admin actions are never reachable from
//! a phone (SSH is the only remote-admin path, Q31/Q33); an unanswered pairing request is rejected after 30 s.

use crate::action::Action;
use crate::screen::{Effect, Route, Screen};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub paired: bool,
    pub reachable: bool,
}

/// KDE Connect ids are 32 hex characters (older ones contain underscores); allow letters, digits, `_`, `-`.
pub fn valid_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Parse `kdeconnect-cli --list-devices` / `-l`: lines like `- Pixel 7: abcd1234abcd1234 (paired and reachable)`.
/// Lines that are not devices (the "N devices found" summary) are ignored.
pub fn parse_list(text: &str) -> Vec<Device> {
    text.lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("- ")?;
            let (name, tail) = rest.rsplit_once(": ")?;
            let (id, status) = tail.split_once(" (")?;
            let status = status.strip_suffix(')')?;
            valid_id(id.trim()).then(|| Device {
                id: id.trim().to_string(),
                name: name.trim().to_string(),
                paired: status.contains("paired") && !status.contains("not paired"),
                reachable: status.contains("reachable") && !status.contains("unreachable"),
            })
        })
        .collect()
}

/// Paired devices first, then reachable ones, then by name; what Settings > Phones lists.
pub fn sorted(mut v: Vec<Device>) -> Vec<Device> {
    v.sort_by(|a, b| (!a.paired, !a.reachable, a.name.to_lowercase()).cmp(&(!b.paired, !b.reachable, b.name.to_lowercase())));
    v
}

/// Arguments for `kdeconnect-cli`, or None for an id that is not safe to pass.
pub fn pair_args(id: &str) -> Option<Vec<String>> {
    valid_id(id).then(|| vec!["--pair".into(), "-d".into(), id.into()])
}

pub fn unpair_args(id: &str) -> Option<Vec<String>> {
    valid_id(id).then(|| vec!["--unpair".into(), "-d".into(), id.into()])
}

pub fn ring_args(id: &str) -> Option<Vec<String>> {
    valid_id(id).then(|| vec!["--ring".into(), "-d".into(), id.into()])
}

/// Plugins switched OFF on every phone right after pairing (W1174): anything that reads the phone's files or
/// contacts, sends texts, runs commands, or mirrors notifications (notifications are opt-in, Q-privacy). What stays
/// on is what a remote needs: MPRIS control, remote input (mouse + keyboard), share/receive, clipboard, ping,
/// find-my-phone, battery. They are named by KDE Connect's own plugin ids.
pub const RISKY_PLUGINS: [&str; 6] = ["kdeconnect_runcommand", "kdeconnect_sftp", "kdeconnect_sms", "kdeconnect_contacts", "kdeconnect_telephony", "kdeconnect_notifications"];

/// The `busctl` argument lists that disable [`RISKY_PLUGINS`] for one device, or None for an unsafe id. Per-device
/// plugin settings only exist once a phone has paired, so this runs after each pairing, not at install time.
pub fn lockdown_calls(id: &str) -> Option<Vec<Vec<String>>> {
    if !valid_id(id) {
        return None;
    }
    Some(
        RISKY_PLUGINS
            .iter()
            .map(|plugin| {
                ["--user", "call", "org.kde.kdeconnect", &format!("/modules/kdeconnect/devices/{id}"), "org.kde.kdeconnect.device", "setPluginEnabled", "sb", plugin, "false"]
                    .iter()
                    .map(|a| a.to_string())
                    .collect()
            })
            .collect(),
    )
}

/// `busctl` arguments to set the name the box announces to phones (the first-boot wizard's "name this TV").
pub fn set_name_args(name: &str) -> Option<Vec<String>> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 32 || name.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(["--user", "call", "org.kde.kdeconnect", "/modules/kdeconnect", "org.kde.kdeconnect.daemon", "setAnnouncedName", "s", name].iter().map(|a| a.to_string()).collect())
}

/// How long a pairing request waits for an answer.
pub const PAIR_TIMEOUT_MS: u64 = 30_000;

/// The full-screen "pair with this phone?" dialog. Reject is the default focus, so a stray OK never pairs.
pub struct PairDialog {
    pub device: Device,
    /// The short verification key both screens show, so the viewer can compare them.
    pub key: String,
    accept_focused: bool,
    opened_ms: Option<u64>,
}

impl PairDialog {
    pub fn new(device: Device, key: &str) -> Self {
        Self { device, key: key.to_string(), accept_focused: false, opened_ms: None }
    }

    pub fn accept_focused(&self) -> bool {
        self.accept_focused
    }

    fn done(&self, accept: bool) -> Vec<Effect> {
        vec![Effect::Custom(format!("kdeconnect:{}:{}", if accept { "accept" } else { "reject" }, self.device.id)), Effect::Pop]
    }
}

impl Screen for PairDialog {
    fn route(&self) -> Route {
        Route::Other("kdeconnect.pair".into())
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        self.opened_ms.get_or_insert(now_ms);
        match action {
            Action::Left | Action::Right | Action::Up | Action::Down => {
                self.accept_focused = !self.accept_focused;
                Vec::new()
            }
            Action::Ok => self.done(self.accept_focused),
            Action::Back => self.done(false),
            _ => Vec::new(),
        }
    }

    fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
        let opened = *self.opened_ms.get_or_insert(now_ms);
        if now_ms.saturating_sub(opened) >= PAIR_TIMEOUT_MS {
            return self.done(false);
        }
        Vec::new()
    }

    fn captures_back(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "- Pixel 7: 1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d (paired and reachable)\n\
                        - Old tablet: ffeeddccbbaa99887766554433221100 (paired)\n\
                        - Guest phone: 0011223344556677 (reachable)\n\
                        - Bad: ../etc (paired)\n\
                        3 devices found\n";

    #[test]
    fn the_list_parses_and_ignores_the_summary_and_unsafe_ids() {
        let d = parse_list(LIST);
        assert_eq!(d.len(), 3);
        assert_eq!((d[0].name.as_str(), d[0].paired, d[0].reachable), ("Pixel 7", true, true));
        assert_eq!((d[1].paired, d[1].reachable), (true, false));
        assert_eq!((d[2].paired, d[2].reachable), (false, true));
        assert!(!d.iter().any(|x| x.name == "Bad"), "an id with a path in it is dropped");
        assert!(parse_list("").is_empty());
    }

    #[test]
    fn paired_devices_sort_first_then_reachable() {
        let names: Vec<_> = sorted(parse_list(LIST)).into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["Pixel 7", "Old tablet", "Guest phone"]);
    }

    #[test]
    fn only_safe_ids_reach_the_command_line() {
        let id = "1a2b3c4d5e6f7a8b";
        assert_eq!(pair_args(id), Some(vec!["--pair".into(), "-d".into(), id.into()]));
        assert_eq!(unpair_args(id).unwrap()[0], "--unpair");
        assert_eq!(ring_args(id).unwrap()[0], "--ring");
        for bad in ["", "short", "a b c d e f g h", "abcdefgh; rm -rf /", "../../etc/passwd", "ab\ncdefghij"] {
            assert_eq!((pair_args(bad), unpair_args(bad), ring_args(bad)), (None, None, None), "{bad:?}");
        }
    }

    #[test]
    fn lockdown_disables_every_risky_plugin_for_a_safe_id_and_nothing_for_an_unsafe_one() {
        let calls = lockdown_calls("1a2b3c4d5e6f7a8b").unwrap();
        assert_eq!(calls.len(), RISKY_PLUGINS.len());
        for (c, plugin) in calls.iter().zip(RISKY_PLUGINS) {
            assert_eq!(c[3], "/modules/kdeconnect/devices/1a2b3c4d5e6f7a8b");
            assert_eq!(&c[5..], ["setPluginEnabled", "sb", plugin, "false"]);
        }
        for must in ["kdeconnect_runcommand", "kdeconnect_sftp", "kdeconnect_sms", "kdeconnect_contacts"] {
            assert!(RISKY_PLUGINS.contains(&must), "{must}");
        }
        for must_stay in ["kdeconnect_mpriscontrol", "kdeconnect_mousepad", "kdeconnect_share", "kdeconnect_clipboard", "kdeconnect_ping"] {
            assert!(!RISKY_PLUGINS.contains(&must_stay), "{must_stay} is what a remote needs");
        }
        assert_eq!(lockdown_calls("../../x"), None);
        assert_eq!(lockdown_calls("short"), None);
    }

    #[test]
    fn the_announced_name_is_set_only_for_a_sane_name() {
        let a = set_name_args("  Living Room TV ").unwrap();
        assert_eq!(a.last().map(String::as_str), Some("Living Room TV"));
        assert_eq!(a[5], "setAnnouncedName");
        for bad in ["", "   ", "line\nbreak", &"x".repeat(33)] {
            assert_eq!(set_name_args(bad), None, "{bad:?}");
        }
    }

    fn dialog() -> PairDialog {
        PairDialog::new(Device { id: "1a2b3c4d5e6f7a8b".into(), name: "Pixel 7".into(), paired: false, reachable: true }, "7F3A")
    }

    #[test]
    fn the_dialog_defaults_to_reject_and_ok_accepts_only_after_moving_focus() {
        let mut d = dialog();
        assert!(!d.accept_focused());
        assert_eq!(d.handle(Action::Ok, 0)[0], Effect::Custom("kdeconnect:reject:1a2b3c4d5e6f7a8b".into()), "a stray OK never pairs");
        let mut d = dialog();
        d.handle(Action::Right, 0);
        assert!(d.accept_focused());
        let fx = d.handle(Action::Ok, 1);
        assert_eq!(fx, [Effect::Custom("kdeconnect:accept:1a2b3c4d5e6f7a8b".into()), Effect::Pop]);
    }

    #[test]
    fn back_rejects_and_an_unanswered_request_times_out_after_thirty_seconds() {
        let mut d = dialog();
        assert_eq!(d.handle(Action::Back, 0)[0], Effect::Custom("kdeconnect:reject:1a2b3c4d5e6f7a8b".into()));
        let mut t = dialog();
        assert!(t.tick(1000).is_empty());
        assert!(t.tick(1000 + PAIR_TIMEOUT_MS - 1).is_empty());
        assert_eq!(t.tick(1000 + PAIR_TIMEOUT_MS)[0], Effect::Custom("kdeconnect:reject:1a2b3c4d5e6f7a8b".into()));
    }
}
