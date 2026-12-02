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

/// A NetworkManager connection name: 1-64 plain characters (letters, digits, space, `-_.()`), not starting with a dash.
fn net_connection(name: &str) -> Result<&str, String> {
    let ok = (1..=64).contains(&name.len()) && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || " -_.()".contains(c));
    if ok { Ok(name) } else { Err(format!("not a valid connection name: {name:?}")) }
}

fn ipv4(s: &str) -> bool {
    s.parse::<std::net::Ipv4Addr>().is_ok()
}

/// The biggest VPN config file the TV will import (a real WireGuard or OpenVPN file is a few KB).
pub const MAX_VPN_FILE_BYTES: u64 = 64 * 1024;

/// A VPN config on removable media: `/run/media/<user>/<label>/...` or `/media/<name>/...`, a plain path (letters, digits,
/// space and `-_./()`; no `..`, no leading dash on any part), ending `.conf` (WireGuard) or `.ovpn` (OpenVPN). Returns the
/// NetworkManager type to import it as.
pub fn vpn_file_type(path: &str) -> Result<&'static str, String> {
    let plain = path.len() <= 300 && path.chars().all(|c| c.is_ascii_alphanumeric() || " -_./()".contains(c)) && !path.contains("..") && !path.contains("//") && !path.split('/').any(|p| p.starts_with('-'));
    let on_media = (path.starts_with("/run/media/") && path.matches('/').count() >= 5) || (path.starts_with("/media/") && path.matches('/').count() >= 3);
    if !plain || !on_media {
        return Err(format!("not a VPN file on a USB drive: {path:?}"));
    }
    match path.rsplit_once('.').map(|(_, e)| e) {
        Some("conf") => Ok("wireguard"),
        Some("ovpn") => Ok("openvpn"),
        _ => Err(format!("a VPN file ends in .conf or .ovpn: {path:?}")),
    }
}

/// Import a VPN config from a USB drive as a new NetworkManager connection (it is not connected by the import).
pub fn vpn_import(path: &str) -> Result<Vec<Command>, String> {
    let kind = vpn_file_type(path)?;
    Ok(vec![cmd("nmcli", &["connection", "import", "type", kind, "file", path])])
}

/// The connection name NetworkManager gives an imported file: its file name without the extension. `None` when that is not a
/// plain connection name (then nothing is brought down afterwards).
pub fn imported_name(path: &str) -> Option<String> {
    let stem = Path::new(path).file_stem()?.to_str()?;
    net_connection(stem).ok().map(str::to_string)
}

/// `nmcli connection import` brings a WireGuard connection UP at once. A full-tunnel config with an unreachable server would
/// then cut the TV's network, so the import is followed by taking it down again: the viewer connects it on purpose.
pub fn vpn_after_import_down(path: &str) -> Option<Command> {
    imported_name(path).map(|n| cmd("nmcli", &["connection", "down", &n]))
}

/// Connect (`up`) or disconnect (`down`) a VPN connection that already exists.
pub fn vpn_set(action: &str, name: &str) -> Result<Vec<Command>, String> {
    let name = net_connection(name)?;
    if action != "up" && action != "down" {
        return Err(format!("action must be up or down, not {action:?}"));
    }
    Ok(vec![cmd("nmcli", &["connection", action, name])])
}

/// Is this `nmcli -g connection.type` answer a VPN (WireGuard or a plugin VPN)?
pub fn is_vpn_type(nmcli_output: &str) -> bool {
    matches!(nmcli_output.trim(), "wireguard" | "vpn")
}

fn connection_type(conn: &str) -> Result<String, String> {
    let out = std::process::Command::new("nmcli").args(["-g", "connection.type", "connection", "show", conn]).output().map_err(|e| format!("could not ask NetworkManager: {e}"))?;
    Ok(if out.status.success() { String::from_utf8_lossy(&out.stdout).into_owned() } else { String::new() })
}

/// Refuse unless `conn` is a VPN: connecting or disconnecting must not reach the wired or Wi-Fi connection.
pub fn require_vpn(conn: &str) -> Result<(), String> {
    let conn = net_connection(conn)?;
    if is_vpn_type(&connection_type(conn)?) { Ok(()) } else { Err(format!("{conn:?} is not a VPN connection")) }
}

/// Refuse a file that is not a regular file of a sane size.
pub fn require_small_regular_file(path: &str) -> Result<(), String> {
    let md = std::fs::symlink_metadata(path).map_err(|e| format!("cannot read {path:?}: {e}"))?;
    if !md.is_file() || md.len() == 0 || md.len() > MAX_VPN_FILE_BYTES {
        return Err(format!("{path:?} is not a regular file of up to {} KB", MAX_VPN_FILE_BYTES / 1024));
    }
    Ok(())
}

/// Is this `nmcli -g connection.type` answer a wired (ethernet) connection? `net-set` only ever changes those: not Wi-Fi, a VPN,
/// a bridge or anything else, whatever name it is given.
pub fn is_wired_type(nmcli_output: &str) -> bool {
    nmcli_output.trim() == "802-3-ethernet"
}

/// Ask NetworkManager what kind of connection `conn` is (read-only) and refuse unless it is wired.
pub fn require_wired(conn: &str) -> Result<(), String> {
    let conn = net_connection(conn)?;
    let out = std::process::Command::new("nmcli").args(["-g", "connection.type", "connection", "show", conn]).output().map_err(|e| format!("could not ask NetworkManager: {e}"))?;
    if out.status.success() && is_wired_type(&String::from_utf8_lossy(&out.stdout)) {
        Ok(())
    } else {
        Err(format!("{conn:?} is not a wired connection"))
    }
}

/// Make a wired connection use automatic (`auto`) or fixed (`manual`) IPv4 settings, then bring it up again. The
/// addresses are `a.b.c.d/nn` (size 8-30, at most four, comma separated; empty for `auto`), the gateway one IPv4 address
/// (or empty) and the DNS one to three IPv4 addresses (or empty). Nothing else can reach `nmcli` through here.
pub fn net_set(conn: &str, method: &str, addresses: &str, gateway: &str, dns: &str) -> Result<Vec<Command>, String> {
    let conn = net_connection(conn)?;
    if method != "auto" && method != "manual" {
        return Err(format!("method must be auto or manual, not {method:?}"));
    }
    let addrs: Vec<&str> = addresses.split(',').filter(|a| !a.is_empty()).collect();
    let addr_ok = |a: &&str| a.split_once('/').is_some_and(|(ip, p)| ipv4(ip) && p.parse::<u8>().is_ok_and(|p| (8..=30).contains(&p)));
    if addrs.len() > 4 || !addrs.iter().all(addr_ok) {
        return Err(format!("not valid addresses: {addresses:?}"));
    }
    if !gateway.is_empty() && !ipv4(gateway) {
        return Err(format!("not a valid gateway: {gateway:?}"));
    }
    let servers: Vec<&str> = dns.split(',').filter(|a| !a.is_empty()).collect();
    if servers.len() > 3 || !servers.iter().all(|d| ipv4(d)) {
        return Err(format!("not valid DNS servers: {dns:?}"));
    }
    if method == "manual" && addrs.is_empty() {
        return Err("a fixed address needs an address".into());
    }
    Ok(vec![cmd("nmcli", &["connection", "modify", conn, "ipv4.method", method, "ipv4.addresses", &addrs.join(","), "ipv4.gateway", gateway, "ipv4.dns", &servers.join(",")]), cmd("nmcli", &["connection", "up", conn])])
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
    fn vpn_files_are_only_accepted_from_removable_media_with_the_right_extension_and_a_plain_path() {
        assert_eq!(vpn_file_type("/run/media/leanback/USB STICK/work.conf"), Ok("wireguard"));
        assert_eq!(vpn_file_type("/run/media/leanback/KEY/vpn/home.ovpn"), Ok("openvpn"));
        assert_eq!(vpn_file_type("/media/backup/wg0.conf"), Ok("wireguard"));
        for bad in ["/etc/passwd", "/root/x.conf", "/tmp/x.conf", "/run/media/x.conf", "/run/media/leanback/x.conf", "/media/x.conf", "/media/b/../../etc/x.conf", "/media/b//x.conf",
            "/media/b/x.txt", "/media/b/x", "/media/b/-x.conf", "/media/b/a;b.conf", "/media/b/a b$.conf", "/media/b/\u{e9}.conf", "relative/x.conf", ""] {
            assert!(vpn_file_type(bad).is_err(), "{bad:?}");
        }
        assert!(vpn_file_type(&format!("/media/b/{}.conf", "a".repeat(300))).is_err());
        let ok = vpn_import("/media/b/wg0.conf").unwrap();
        assert_eq!(ok[0].1, ["connection", "import", "type", "wireguard", "file", "/media/b/wg0.conf"]);
        assert!(vpn_import("/etc/shadow").is_err());
    }

    #[test]
    fn an_imported_vpn_is_taken_down_again_by_the_name_nmcli_gives_it() {
        assert_eq!(imported_name("/media/b/wg0.conf").as_deref(), Some("wg0"));
        assert_eq!(imported_name("/run/media/leanback/KEY/Work VPN.ovpn").as_deref(), Some("Work VPN"));
        assert_eq!(vpn_after_import_down("/media/b/wg0.conf").unwrap().1, ["connection", "down", "wg0"]);
        assert_eq!(vpn_after_import_down("/media/b/-x.conf"), None, "a name that is not plain is never passed on");
    }

    #[test]
    fn connecting_a_vpn_needs_a_plain_name_and_an_up_or_down_and_only_vpn_types_pass() {
        assert_eq!(vpn_set("up", "Work VPN").unwrap()[0].1, ["connection", "up", "Work VPN"]);
        assert_eq!(vpn_set("down", "wg0").unwrap()[0].1, ["connection", "down", "wg0"]);
        for (a, n) in [("restart", "wg0"), ("up", "-x"), ("up", ""), ("up", "a;b"), ("", "wg0")] {
            assert!(vpn_set(a, n).is_err(), "{a:?} {n:?}");
        }
        assert!(is_vpn_type("wireguard\n") && is_vpn_type("vpn"));
        for no in ["802-3-ethernet", "802-11-wireless", "", "bridge", "wireguard-x"] {
            assert!(!is_vpn_type(no), "{no:?}");
        }
    }

    #[test]
    fn only_a_small_regular_file_is_imported() {
        let d = std::env::temp_dir().join(format!("mde-priv-vpn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let ok = d.join("a.conf");
        std::fs::write(&ok, "[Interface]\n").unwrap();
        assert!(require_small_regular_file(ok.to_str().unwrap()).is_ok());
        let big = d.join("big.conf");
        std::fs::write(&big, vec![b'x'; (MAX_VPN_FILE_BYTES + 1) as usize]).unwrap();
        assert!(require_small_regular_file(big.to_str().unwrap()).is_err());
        let empty = d.join("empty.conf");
        std::fs::write(&empty, "").unwrap();
        assert!(require_small_regular_file(empty.to_str().unwrap()).is_err());
        std::os::unix::fs::symlink("/etc/passwd", d.join("link.conf")).unwrap();
        assert!(require_small_regular_file(d.join("link.conf").to_str().unwrap()).is_err(), "a symlink is not a regular file");
        assert!(require_small_regular_file(d.to_str().unwrap()).is_err(), "a directory is not either");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn only_a_wired_connection_type_is_accepted() {
        assert!(is_wired_type("802-3-ethernet\n"));
        for no in ["802-11-wireless", "wireguard", "vpn", "bridge", "", "802-3-ethernet-x", "loopback"] {
            assert!(!is_wired_type(no), "{no:?}");
        }
        assert!(require_wired("-x").is_err(), "a bad name is refused before anything is asked");
    }

    #[test]
    fn net_set_builds_exact_nmcli_calls_and_refuses_anything_that_is_not_plainly_an_address() {
        let ok = net_set("Wired connection 1", "manual", "172.20.0.21/16", "172.20.0.1", "8.8.8.8,172.20.0.1").unwrap();
        assert_eq!(ok[0].0, "nmcli");
        assert_eq!(ok[0].1, ["connection", "modify", "Wired connection 1", "ipv4.method", "manual", "ipv4.addresses", "172.20.0.21/16", "ipv4.gateway", "172.20.0.1", "ipv4.dns", "8.8.8.8,172.20.0.1"]);
        assert_eq!(ok[1].1, ["connection", "up", "Wired connection 1"]);
        let auto = net_set("Wired connection 1", "auto", "", "", "").unwrap();
        assert_eq!(auto[0].1[3..], ["ipv4.method", "auto", "ipv4.addresses", "", "ipv4.gateway", "", "ipv4.dns", ""]);
        for (c, m, a, g, d) in [
            ("-x", "auto", "", "", ""), ("", "auto", "", "", ""), ("a;b", "auto", "", "", ""), ("a\nb", "auto", "", "", ""), (&"x".repeat(65)[..], "auto", "", "", ""),
            ("c", "dhcp", "", "", ""), ("c", "manual", "", "", ""), ("c", "manual", "1.2.3.4", "", ""), ("c", "manual", "1.2.3.4/31", "", ""), ("c", "manual", "1.2.3.4/7", "", ""),
            ("c", "manual", "1.2.3.4/24;reboot", "", ""), ("c", "manual", "1.2.3.4/24,2.3.4.5/24,3.4.5.6/24,4.5.6.7/24,5.6.7.8/24", "", ""),
            ("c", "manual", "1.2.3.4/24", "gw", ""), ("c", "manual", "1.2.3.4/24", "1.2.3.1", "dns.example"), ("c", "manual", "1.2.3.4/24", "1.2.3.1", "1.1.1.1,2.2.2.2,3.3.3.3,4.4.4.4"),
        ] {
            assert!(net_set(c, m, a, g, d).is_err(), "{c:?} {m:?} {a:?} {g:?} {d:?}");
        }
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
