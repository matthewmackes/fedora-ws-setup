//! The MDE TV appliance actions of `mde-privileged` (W1149). The Settings app never runs as root (R-T2): it asks this
//! helper, through `pkexec`, to do one narrowly defined thing. Everything that reaches a command line first passes a
//! validator here, and every action is a pure builder returning the exact commands to run, so the allow-list is tested
//! without root and without touching the machine.
//!
//! Actions: set the host name, set the time zone, open/close a firewall service, turn sshd on/off (with its firewall
//! rule), take a restore point, stage or apply an offline OS update. Not here on purpose: anything that formats a disk
//! (that needs its own per-device confirmation, W1188) and anything that takes a free-form command.

use std::path::Path;

pub type Command = (String, Vec<String>);

fn cmd(program: &str, args: &[&str]) -> Command {
    (program.to_string(), args.iter().map(|a| a.to_string()).collect())
}

/// One host name label: letters, digits and hyphens, 1-63 characters, no leading or trailing hyphen. No dots: this is
/// the machine's short name, not a domain.
pub fn hostname(name: &str) -> Result<String, String> {
    let n = name.trim();
    let ok = (1..=63).contains(&n.len()) && !n.starts_with('-') && !n.ends_with('-') && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if ok {
        Ok(n.to_string())
    } else {
        Err(format!("not a valid host name: {name:?}"))
    }
}

/// An `Area/City` style zone that exists under `zoneinfo`. No `..`, no absolute paths, no odd characters.
pub fn timezone(zone: &str, zoneinfo: &Path) -> Result<String, String> {
    let shape = !zone.is_empty()
        && zone.len() <= 64
        && !zone.starts_with('/')
        && !zone.contains("..")
        && zone.split('/').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-')))
        && zone.contains('/');
    if shape && zoneinfo.join(zone).is_file() {
        Ok(zone.to_string())
    } else {
        Err(format!("unknown time zone: {zone:?}"))
    }
}

/// The services a phone feature may open (mirrors `mde-tv-firewall`'s own allow-list).
pub const FIREWALL_SERVICES: [&str; 2] = ["kdeconnect", "ssh"];

pub fn firewall_service(s: &str) -> Result<&'static str, String> {
    FIREWALL_SERVICES.iter().copied().find(|a| *a == s).ok_or_else(|| format!("service not allowed: {s:?}"))
}

pub fn firewall(open: bool, service: &str) -> Result<Vec<Command>, String> {
    let svc = firewall_service(service)?;
    Ok(vec![cmd("/usr/bin/mde-tv-firewall", &[if open { "open" } else { "close" }, svc])])
}

/// Turn the ssh server on or off together with its firewall rule: open the rule after sshd is up, close it before
/// sshd goes away, so there is never a moment where it is reachable but unmanaged.
pub fn ssh(on: bool) -> Vec<Command> {
    if on {
        vec![cmd("systemctl", &["enable", "--now", "sshd.service"]), cmd("/usr/bin/mde-tv-firewall", &["open", "ssh"])]
    } else {
        vec![cmd("/usr/bin/mde-tv-firewall", &["close", "ssh"]), cmd("systemctl", &["disable", "--now", "sshd.service"])]
    }
}

pub fn set_hostname(name: &str) -> Result<Vec<Command>, String> {
    let n = hostname(name)?;
    Ok(vec![(("hostnamectl").to_string(), vec!["set-hostname".to_string(), n])])
}

pub fn set_timezone(zone: &str, zoneinfo: &Path) -> Result<Vec<Command>, String> {
    let z = timezone(zone, zoneinfo)?;
    Ok(vec![("timedatectl".to_string(), vec!["set-timezone".to_string(), z])])
}

/// A restore point before an update. The description is printable text without control characters, at most 64 chars.
pub fn snapshot(description: &str) -> Result<Vec<Command>, String> {
    let d = description.trim();
    if d.is_empty() || d.chars().count() > 64 || d.chars().any(|c| c.is_control()) {
        return Err("snapshot description must be 1-64 printable characters".into());
    }
    Ok(vec![("snapper".to_string(), vec!["-c".into(), "root".into(), "create".into(), "--type".into(), "pre".into(), "--cleanup-algorithm".into(), "number".into(), "--description".into(), d.to_string()])])
}

/// Download and store the OS update to apply at the next boot.
pub fn update_stage() -> Vec<Command> {
    vec![cmd("dnf5", &["upgrade", "-y", "--offline"])]
}

/// Reboot into the stored update.
pub fn update_apply() -> Vec<Command> {
    vec![cmd("dnf5", &["offline", "reboot", "-y"])]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zoneinfo() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("mde-priv-zoneinfo-{}", std::process::id()));
        std::fs::create_dir_all(d.join("America")).unwrap();
        std::fs::write(d.join("America/New_York"), b"tz").unwrap();
        std::fs::write(d.join("UTC"), b"tz").unwrap();
        d
    }

    #[test]
    fn host_names_are_one_safe_label() {
        for ok in ["MDE-TV-LIVINGROOM", "mde-tv", "a", "tv2", &"a".repeat(63)] {
            assert_eq!(hostname(ok).as_deref(), Ok(ok.trim()), "{ok}");
        }
        assert_eq!(hostname("  den  ").unwrap(), "den", "trimmed");
        for bad in ["", "-tv", "tv-", "tv.local", "a b", "tv;reboot", "$(id)", "tv\nx", &"a".repeat(64), "t\u{e9}l\u{e9}"] {
            assert!(hostname(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn time_zones_must_look_right_and_exist() {
        let z = zoneinfo();
        assert_eq!(timezone("America/New_York", &z).as_deref(), Ok("America/New_York"));
        for bad in ["", "UTC", "../etc/passwd", "/etc/passwd", "America/../../etc", "America//New_York", "America/Nope", "America/New York", "America/New_York;x", "America/"] {
            assert!(timezone(bad, &z).is_err(), "{bad:?}");
        }
        let _ = std::fs::remove_dir_all(z);
    }

    #[test]
    fn only_the_two_phone_and_ssh_services_can_be_opened() {
        assert_eq!(firewall(true, "kdeconnect").unwrap(), vec![("/usr/bin/mde-tv-firewall".to_string(), vec!["open".to_string(), "kdeconnect".to_string()])]);
        assert_eq!(firewall(false, "ssh").unwrap()[0].1, ["close", "ssh"]);
        for bad in ["", "telnet", "http", "kdeconnect ", "ssh;x", "all", "--zone=trusted"] {
            assert!(firewall(true, bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ssh_is_up_before_its_rule_opens_and_the_rule_closes_before_it_goes() {
        let on = ssh(true);
        assert_eq!((on[0].0.as_str(), on[0].1.as_slice()), ("systemctl", &["enable".to_string(), "--now".to_string(), "sshd.service".to_string()][..]));
        assert_eq!(on[1].1, ["open", "ssh"]);
        let off = ssh(false);
        assert_eq!(off[0].1, ["close", "ssh"]);
        assert_eq!(off[1].1[0], "disable");
    }

    #[test]
    fn hostname_and_timezone_commands_carry_only_validated_values() {
        assert_eq!(set_hostname("MDE-TV-LIVINGROOM").unwrap(), vec![("hostnamectl".to_string(), vec!["set-hostname".to_string(), "MDE-TV-LIVINGROOM".to_string()])]);
        assert!(set_hostname("a;b").is_err());
        let z = zoneinfo();
        assert_eq!(set_timezone("America/New_York", &z).unwrap()[0].1, ["set-timezone", "America/New_York"]);
        assert!(set_timezone("../x", &z).is_err());
        let _ = std::fs::remove_dir_all(z);
    }

    #[test]
    fn a_snapshot_description_is_printable_and_short_and_is_one_argument() {
        let c = snapshot("Before update 2026.2").unwrap();
        assert_eq!(c[0].0, "snapper");
        assert_eq!(c[0].1.last().map(String::as_str), Some("Before update 2026.2"), "a single argument, never split or shell-expanded");
        assert!(c[0].1.contains(&"pre".to_string()) && c[0].1.contains(&"number".to_string()));
        for bad in ["", "   ", "line\nbreak", "tab\there", &"x".repeat(65)] {
            assert!(snapshot(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_update_commands_are_exactly_what_dnf5_documents() {
        assert_eq!(update_stage(), vec![("dnf5".to_string(), vec!["upgrade".to_string(), "-y".to_string(), "--offline".to_string()])]);
        assert_eq!(update_apply()[0].1, ["offline", "reboot", "-y"]);
    }
}
