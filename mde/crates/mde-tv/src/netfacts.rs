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
    Net { ethernet, wifi_on: parse_radio(radio), ssid }
}

fn nmcli(args: &[&str]) -> String {
    Command::new("nmcli").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

pub fn read() -> Net {
    from_outputs(&nmcli(&["-t", "-f", "TYPE,STATE,DEVICE,CONNECTION", "dev"]), &nmcli(&["-t", "radio"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boxs_real_wired_output_reads_as_ethernet_and_no_wifi() {
        let dev = "ethernet:connected:enp1s0:Wired connection 1\nloopback:connected (externally):lo:lo\n";
        let n = from_outputs(dev, "missing:enabled:missing:enabled\n");
        assert_eq!(n, Net { ethernet: Some("Wired connection 1".into()), wifi_on: false, ssid: None });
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
    fn junk_and_empty_output_mean_not_connected() {
        for junk in ["", "\n", "garbage", ":::", "ethernet:connected"] {
            assert_eq!(from_outputs(junk, junk), Net::default(), "{junk:?}");
        }
        assert_eq!(fields("a\\\\b:c"), ["a\\b", "c"]);
    }
}
