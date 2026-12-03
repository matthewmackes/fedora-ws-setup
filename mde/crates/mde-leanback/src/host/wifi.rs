//! Wi-Fi for the Network page (W1150): the scan list, from `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY dev wifi list`, and
//! the join command. Pure and fixture-tested (the fixtures are real nmcli output). Nothing here runs a command that
//! changes anything; the window layer runs [`join_args`] only when the viewer chooses to join.

use crate::host::netfacts::fields;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub ssid: String,
    /// 0-100.
    pub signal: u8,
    /// Needs a password.
    pub secure: bool,
    /// The one this adapter is joined to.
    pub in_use: bool,
}

/// The scan list: hidden networks (no name) are dropped, each name appears once with its strongest signal, the joined
/// network comes first, then strongest to weakest, ties by name.
pub fn parse_list(text: &str) -> Vec<Network> {
    let mut out: Vec<Network> = Vec::new();
    for line in text.lines() {
        let f = fields(line);
        if f.len() < 4 || f[1].is_empty() {
            continue;
        }
        let n = Network { ssid: f[1].clone(), signal: f[2].parse::<u8>().unwrap_or(0).min(100), secure: !(f[3].is_empty() || f[3] == "--"), in_use: f[0].trim() == "*" };
        match out.iter_mut().find(|o| o.ssid == n.ssid) {
            Some(o) => {
                o.signal = o.signal.max(n.signal);
                o.in_use |= n.in_use;
                o.secure |= n.secure;
            }
            None => out.push(n),
        }
    }
    out.sort_by(|a, b| b.in_use.cmp(&a.in_use).then(b.signal.cmp(&a.signal)).then(a.ssid.cmp(&b.ssid)));
    out
}

/// Scan now (read-only): the visible networks. Empty when there is no adapter or NetworkManager.
pub fn scan() -> Vec<Network> {
    use std::process::{Command, Stdio};
    let out = Command::new("nmcli").args(["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "dev", "wifi", "list", "--rescan", "auto"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success());
    out.map(|o| parse_list(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

/// The signal in words (bar glyphs render unevenly in the TV font).
pub fn strength(signal: u8) -> &'static str {
    match signal {
        0..=29 => "Weak",
        30..=54 => "Fair",
        55..=74 => "Good",
        _ => "Excellent",
    }
}

/// One line for the list: `Home  Good  Secured`, with a tick for the joined network.
pub fn label(n: &Network) -> String {
    format!("{}{}   {}   {}", if n.in_use { "\u{2713} " } else { "" }, n.ssid, strength(n.signal), if n.secure { "Secured" } else { "Open" })
}

/// `nmcli radio wifi on|off`: the Wi-Fi switch on the Network page.
pub fn radio_args(on: bool) -> Vec<String> {
    ["radio", "wifi", if on { "on" } else { "off" }].iter().map(|s| s.to_string()).collect()
}

/// The `nmcli` arguments to join `ssid`. `password` is required for a secured network (8-63 characters, as WPA says) and
/// ignored for an open one. Refused, with a sentence for the viewer, when the name or password could not be passed safely.
pub fn join_args(ssid: &str, secure: bool, password: &str) -> Result<Vec<String>, &'static str> {
    if ssid.is_empty() || ssid.len() > 32 {
        return Err("That network name is not valid");
    }
    // A name starting with a dash could be read as an option by nmcli; control characters have no business in either.
    if ssid.starts_with('-') || ssid.chars().any(char::is_control) {
        return Err("That network name is not supported here");
    }
    let mut a: Vec<String> = ["dev", "wifi", "connect"].iter().map(|s| s.to_string()).collect();
    a.push(ssid.to_string());
    if secure {
        if !(8..=63).contains(&password.chars().count()) || password.chars().any(char::is_control) {
            return Err("A Wi-Fi password has 8 to 63 characters");
        }
        a.push("password".into());
        a.push(password.to_string());
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real nmcli output shape (names changed): duplicates of one network from several access points, a hidden network,
    /// the joined one in the middle of the list, an open network.
    const SCAN: &str = " :Home:72:WPA2\n :Neighbour_EXT:67:WPA2\n*:Home:65:WPA2\n ::62:WPA2\n :Home:62:WPA2\n :CoffeeShop:40:--\n :Cafe\\: Free:55:WPA1 WPA2\n";

    #[test]
    fn the_scan_is_deduplicated_sorted_with_the_joined_network_first_and_hidden_ones_dropped() {
        let l = parse_list(SCAN);
        assert_eq!(l.iter().map(|n| n.ssid.as_str()).collect::<Vec<_>>(), ["Home", "Neighbour_EXT", "Cafe: Free", "CoffeeShop"]);
        assert_eq!((l[0].signal, l[0].in_use, l[0].secure), (72, true, true), "strongest of three access points, joined");
        assert!(!l[3].secure, "no security means open");
        assert!(l.iter().all(|n| !n.ssid.is_empty()));
    }

    #[test]
    fn junk_gives_an_empty_list_and_a_bad_signal_is_zero() {
        for junk in ["", "\n", "garbage", ":::", " :x"] {
            assert!(parse_list(junk).is_empty(), "{junk:?}");
        }
        assert_eq!(parse_list(" :a:zz:WPA2")[0].signal, 0);
        assert_eq!(parse_list(" :a:250:WPA2")[0].signal, 100);
    }

    #[test]
    fn labels_show_the_tick_the_strength_in_words_and_whether_a_password_is_needed() {
        let l = parse_list(SCAN);
        assert_eq!(label(&l[0]), "\u{2713} Home   Good   Secured");
        assert_eq!(label(&l[3]), "CoffeeShop   Fair   Open");
        assert_eq!([0, 29, 30, 54, 55, 74, 75, 100].map(strength), ["Weak", "Weak", "Fair", "Fair", "Good", "Good", "Excellent", "Excellent"]);
    }

    /// Real scan on a machine with Wi-Fi: `cargo test -p mde-tv -- --ignored real_scan --nocapture`.
    #[test]
    #[ignore]
    fn real_scan_parses_whatever_the_adapter_sees() {
        let l = scan();
        eprintln!("{} networks", l.len());
        for n in l.iter().take(5) {
            eprintln!("  {}", label(n));
        }
        let mut names: Vec<_> = l.iter().map(|n| n.ssid.clone()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), l.len(), "each name once");
        assert!(l.windows(2).all(|w| w[0].in_use || !w[1].in_use), "the joined network is first");
    }

    #[test]
    fn the_wifi_switch_is_radio_wifi_on_or_off() {
        assert_eq!(radio_args(true), ["radio", "wifi", "on"]);
        assert_eq!(radio_args(false), ["radio", "wifi", "off"]);
    }

    #[test]
    fn join_arguments_are_fixed_words_plus_the_name_and_password_and_unsafe_input_is_refused() {
        let v = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(join_args("Home", true, "hunter2hunter2").unwrap(), v(&["dev", "wifi", "connect", "Home", "password", "hunter2hunter2"]));
        assert_eq!(join_args("CoffeeShop", false, "ignored").unwrap(), v(&["dev", "wifi", "connect", "CoffeeShop"]), "an open network takes no password");
        assert!(join_args("Home", true, "short").is_err());
        assert!(join_args("Home", true, &"x".repeat(64)).is_err());
        assert!(join_args("Home", true, "has\nnewline1").is_err());
        assert!(join_args("", false, "").is_err() && join_args(&"x".repeat(33), false, "").is_err());
        assert!(join_args("-h", false, "").is_err(), "could be read as an option");
        assert!(join_args("a\u{0}b", false, "").is_err());
        assert_eq!(join_args("Caf\u{e9}", false, "").unwrap()[3], "Caf\u{e9}");
    }
}
