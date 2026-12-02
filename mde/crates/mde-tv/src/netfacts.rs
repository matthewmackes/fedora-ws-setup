//! What the Network page shows (W1150): the wired and Wi-Fi state, read from NetworkManager's terse `nmcli` output.
//! Parsing is pure and fixture-tested; [`read`] runs the two read-only commands and never fails (no NetworkManager or
//! no answer simply means "not connected").

use std::process::{Command, Stdio};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Net {
    /// The wired connection's name when a cable is connected.
    pub ethernet: Option<String>,
    /// There is a Wi-Fi adapter and its radio is on.
    pub wifi_on: bool,
    /// The network the Wi-Fi adapter is joined to.
    pub ssid: Option<String>,
    /// The address the TV is reachable on (first real interface).
    pub ip: Option<String>,
}

/// Split one terse line on `:`, honouring `\:` and `\\` escapes (nmcli escapes both inside values).
pub fn fields(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    out.last_mut().unwrap().push(n);
                }
            }
            ':' => out.push(String::new()),
            _ => out.last_mut().unwrap().push(c),
        }
    }
    out
}

/// From `nmcli -t -f TYPE,STATE,DEVICE,CONNECTION dev`: a connected ethernet device's connection, and a connected wifi
/// device's connection (its name is the SSID for ordinary connections).
pub fn parse_devices(text: &str) -> (Option<String>, Option<String>) {
    let (mut eth, mut wifi) = (None, None);
    for line in text.lines() {
        let f = fields(line);
        if f.len() < 4 || !f[1].starts_with("connected") || f[3].is_empty() || f[3] == "--" {
            continue;
        }
        match f[0].as_str() {
            "ethernet" if eth.is_none() => eth = Some(f[3].clone()),
            "wifi" if wifi.is_none() => wifi = Some(f[3].clone()),
            _ => {}
        }
    }
    (eth, wifi)
}

/// From `nmcli -t radio` (`WIFI-HW:WIFI:WWAN-HW:WWAN`): true when the Wi-Fi hardware exists and the radio is enabled.
pub fn parse_radio(text: &str) -> bool {
    let f = fields(text.lines().next().unwrap_or(""));
    f.len() >= 2 && f[0] != "missing" && f[1] == "enabled"
}

pub fn from_outputs(devices: &str, radio: &str) -> Net {
    let (ethernet, ssid) = parse_devices(devices);
    Net { ethernet, wifi_on: parse_radio(radio), ssid, ip: None }
}

/// From `ip -4 -o addr show scope global`: the first address on a real interface (not a phone-tether, bridge, container
/// or VPN device), without the prefix length.
pub fn parse_ip(text: &str) -> Option<String> {
    const SKIP: [&str; 7] = ["docker", "virbr", "veth", "br-", "tun", "tap", "pan"];
    text.lines().find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        let dev = f.get(1)?.trim_end_matches(':');
        if SKIP.iter().any(|p| dev.starts_with(p)) || *f.get(2)? != "inet" {
            return None;
        }
        f.get(3)?.split('/').next().map(str::to_string).filter(|a| a.parse::<std::net::Ipv4Addr>().is_ok())
    })
}

fn nmcli(args: &[&str]) -> String {
    Command::new("nmcli").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

pub fn read() -> Net {
    let mut n = from_outputs(&nmcli(&["-t", "-f", "TYPE,STATE,DEVICE,CONNECTION", "dev"]), &nmcli(&["-t", "radio"]));
    let ip = Command::new("ip").args(["-4", "-o", "addr", "show", "scope", "global"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success());
    n.ip = ip.and_then(|o| parse_ip(&String::from_utf8_lossy(&o.stdout)));
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boxs_real_wired_output_reads_as_ethernet_and_no_wifi() {
        let dev = "ethernet:connected:enp1s0:Wired connection 1\nloopback:connected (externally):lo:lo\n";
        let n = from_outputs(dev, "missing:enabled:missing:enabled\n");
        assert_eq!(n, Net { ethernet: Some("Wired connection 1".into()), wifi_on: false, ssid: None, ip: None });
    }

    #[test]
    fn wifi_joined_wifi_off_and_a_disconnected_adapter() {
        let joined = "wifi:connected:wlp2s0:Cafe\\: Free WiFi\nethernet:unavailable:enp1s0:--\n";
        let n = from_outputs(joined, "enabled:enabled:missing:enabled");
        assert_eq!(n.ssid.as_deref(), Some("Cafe: Free WiFi"), "an escaped colon in the name");
        assert!(n.wifi_on && n.ethernet.is_none());
        let off = from_outputs("wifi:unavailable:wlp2s0:--\n", "enabled:disabled:missing:enabled");
        assert_eq!((off.wifi_on, off.ssid), (false, None));
        let idle = from_outputs("wifi:disconnected:wlp2s0:--\n", "enabled:enabled:missing:enabled");
        assert_eq!((idle.wifi_on, idle.ssid), (true, None), "radio on but not joined");
    }

    #[test]
    fn the_ip_is_the_first_real_interfaces_address_without_its_prefix() {
        let real = "3: wlp3s0    inet 172.20.146.73/16 brd 172.20.255.255 scope global dynamic noprefixroute wlp3s0\\       valid_lft 309sec\n4: pan1    inet 10.75.143.1/24 scope global pan1\\       valid_lft forever\n";
        assert_eq!(parse_ip(real).as_deref(), Some("172.20.146.73"));
        let tether_first = "4: pan1    inet 10.75.143.1/24 scope global pan1\n5: docker0    inet 172.17.0.1/16 scope global docker0\n2: enp1s0    inet 172.20.0.21/24 brd 172.20.0.255 scope global enp1s0\n";
        assert_eq!(parse_ip(tether_first).as_deref(), Some("172.20.0.21"));
        for junk in ["", "garbage", "2: lo    inet6 ::1/128", "2: enp1s0    inet notanip/24", "2: docker0    inet 172.17.0.1/16"] {
            assert_eq!(parse_ip(junk), None, "{junk:?}");
        }
    }

    #[test]
    fn junk_and_empty_output_mean_not_connected() {
        for junk in ["", "\n", "garbage", ":::", "ethernet:connected"] {
            assert_eq!(from_outputs(junk, junk), Net::default(), "{junk:?}");
        }
        assert_eq!(fields("a\\\\b:c"), ["a\\b", "c"]);
    }
}
