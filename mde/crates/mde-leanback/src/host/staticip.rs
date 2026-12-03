//! A fixed IP address for the wired connection (W1150). Everything here is pure: parsing what the viewer typed, checking it
//! makes sense together, and building the exact `nmcli` argument lists. The risk with a fixed address is cutting the TV off
//! the network, so applying one is always followed by a "Keep these settings?" countdown that goes back to automatic (DHCP)
//! by itself if nobody confirms ([`KEEP_SECS`]); the window layer runs the commands.

use std::net::Ipv4Addr;

/// How long the viewer has to confirm before the TV goes back to automatic settings.
pub const KEEP_SECS: u64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixed {
    /// `192.168.1.50/24`.
    pub address: String,
    pub gateway: String,
    /// One to three servers, comma separated.
    pub dns: String,
}

/// `a.b.c.d/nn` with a prefix of 8 to 30, the address neither network, broadcast, loopback, multicast nor 0.0.0.0.
pub fn parse_address(text: &str) -> Result<(Ipv4Addr, u8), &'static str> {
    let (a, p) = text.trim().split_once('/').ok_or("Type the address with its size, like 192.168.1.50/24")?;
    let ip: Ipv4Addr = a.parse().map_err(|_| "That is not an IP address")?;
    let prefix: u8 = p.parse().map_err(|_| "The size after the / is a number, like 24")?;
    if !(8..=30).contains(&prefix) {
        return Err("The size after the / must be between 8 and 30");
    }
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() || ip.is_broadcast() || ip.is_link_local() {
        return Err("That address cannot be used for this TV");
    }
    let mask = u32::MAX << (32 - prefix);
    let host = u32::from(ip) & !mask;
    if host == 0 || host == !mask {
        return Err("That is the network's own or broadcast address");
    }
    Ok((ip, prefix))
}

pub fn parse_gateway(text: &str, addr: (Ipv4Addr, u8)) -> Result<Ipv4Addr, &'static str> {
    let gw: Ipv4Addr = text.trim().parse().map_err(|_| "That is not an IP address")?;
    let mask = u32::MAX << (32 - addr.1);
    if gw == addr.0 {
        return Err("The router cannot be the TV's own address");
    }
    if u32::from(gw) & mask != u32::from(addr.0) & mask {
        return Err("The router must be on the same network as the TV");
    }
    Ok(gw)
}

/// One to three IPv4 servers separated by commas or spaces.
pub fn parse_dns(text: &str) -> Result<Vec<Ipv4Addr>, &'static str> {
    let list: Result<Vec<Ipv4Addr>, _> = text.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).map(|s| s.parse::<Ipv4Addr>()).collect();
    let list = list.map_err(|_| "DNS servers are IP addresses, like 8.8.8.8")?;
    if list.is_empty() || list.len() > 3 {
        return Err("Give one to three DNS servers");
    }
    if list.iter().any(|d| d.is_unspecified() || d.is_multicast() || d.is_broadcast()) {
        return Err("That DNS server address cannot be used");
    }
    Ok(list)
}

/// Check all three together and give the cleaned-up values.
pub fn validate(address: &str, gateway: &str, dns: &str) -> Result<Fixed, &'static str> {
    let a = parse_address(address)?;
    let g = parse_gateway(gateway, a)?;
    let d = parse_dns(dns)?;
    Ok(Fixed { address: format!("{}/{}", a.0, a.1), gateway: g.to_string(), dns: d.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",") })
}

fn safe_connection(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && !name.starts_with('-') && !name.chars().any(char::is_control)
}

fn words(w: &[&str]) -> Vec<String> {
    w.iter().map(|s| s.to_string()).collect()
}

/// The `nmcli` calls that make `conn` use the fixed address, in order.
pub fn apply_commands(conn: &str, f: &Fixed) -> Result<Vec<Vec<String>>, &'static str> {
    if !safe_connection(conn) {
        return Err("That connection name cannot be used");
    }
    let mut modify = words(&["connection", "modify", conn, "ipv4.method", "manual", "ipv4.addresses"]);
    modify.extend([f.address.clone(), "ipv4.gateway".into(), f.gateway.clone(), "ipv4.dns".into(), f.dns.clone()]);
    Ok(vec![modify, words(&["connection", "up", conn])])
}

/// The `nmcli` calls that put `conn` back on automatic settings (the safety net, and "Use automatic settings").
pub fn automatic_commands(conn: &str) -> Result<Vec<Vec<String>>, &'static str> {
    if !safe_connection(conn) {
        return Err("That connection name cannot be used");
    }
    Ok(vec![words(&["connection", "modify", conn, "ipv4.method", "auto", "ipv4.addresses", "", "ipv4.gateway", "", "ipv4.dns", ""]), words(&["connection", "up", conn])])
}

/// What the connection used before a change, so the safety net can put exactly that back (the TV may already have been
/// on a fixed address, and "automatic" would be a change, not a restore).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Previous {
    pub method: String,
    pub addresses: String,
    pub gateway: String,
    pub dns: String,
}

/// From `nmcli -t -f ipv4.method,ipv4.addresses,ipv4.gateway,ipv4.dns connection show <conn>`.
pub fn parse_previous(text: &str) -> Option<Previous> {
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(':')).map(|v| v.trim().trim_start_matches("--").to_string());
    let method = get("ipv4.method")?;
    // Only the two methods this screen deals in; anything else (link-local, shared, disabled) is left alone.
    if method != "auto" && method != "manual" {
        return None;
    }
    // nmcli prints several addresses / servers separated by ` | ` or `,`; keep the commas form it accepts back.
    let clean = |v: String| v.split(['|', ',']).map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(",");
    Some(Previous { method, addresses: clean(get("ipv4.addresses").unwrap_or_default()), gateway: get("ipv4.gateway").unwrap_or_default().trim().to_string(), dns: clean(get("ipv4.dns").unwrap_or_default()) })
}

/// The arguments for `mde-privileged tv net-set` that do what `cmds` (from [`apply_commands`], [`automatic_commands`] or
/// [`restore_commands`]) describe. Changing a system connection needs the privileged helper: the TV's own user may not.
/// `None` when `cmds` is not one of those shapes.
pub fn helper_args(cmds: &[Vec<String>]) -> Option<Vec<String>> {
    let m = cmds.first()?;
    let at = |i: usize| m.get(i).map(String::as_str);
    let shape = at(0)? == "connection" && at(1)? == "modify" && at(3)? == "ipv4.method" && at(5)? == "ipv4.addresses" && at(7)? == "ipv4.gateway" && at(9)? == "ipv4.dns" && m.len() == 11;
    shape.then(|| ["tv", "net-set", at(2).unwrap(), at(4).unwrap(), at(6).unwrap(), at(8).unwrap(), at(10).unwrap()].iter().map(|s| s.to_string()).collect())
}

/// Ask NetworkManager what `conn` uses now (read-only). `None` when it cannot be read.
pub fn read_previous(conn: &str) -> Option<Previous> {
    use std::process::{Command, Stdio};
    if !safe_connection(conn) {
        return None;
    }
    let out = Command::new("nmcli").args(["-t", "-f", "ipv4.method,ipv4.addresses,ipv4.gateway,ipv4.dns", "connection", "show", conn]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success())?;
    parse_previous(&String::from_utf8_lossy(&out.stdout))
}

/// The calls that put `conn` back exactly as it was.
pub fn restore_commands(conn: &str, p: &Previous) -> Result<Vec<Vec<String>>, &'static str> {
    if !safe_connection(conn) {
        return Err("That connection name cannot be used");
    }
    let (v4, gw, dns) = (&p.addresses, &p.gateway, &p.dns);
    let ok = |s: &str| s.bytes().all(|b| b.is_ascii_digit() || b == b'.' || b == b'/' || b == b',');
    if !(ok(v4) && ok(gw) && ok(dns)) {
        return Err("The previous settings could not be read safely");
    }
    Ok(vec![words(&["connection", "modify", conn, "ipv4.method", &p.method, "ipv4.addresses", v4, "ipv4.gateway", gw, "ipv4.dns", dns]), words(&["connection", "up", conn])])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_needs_its_size_and_must_be_a_usable_host_address() {
        assert_eq!(parse_address("192.168.1.50/24"), Ok(("192.168.1.50".parse().unwrap(), 24)));
        assert_eq!(parse_address(" 172.20.0.21/16 "), Ok(("172.20.0.21".parse().unwrap(), 16)));
        for (bad, why) in [("192.168.1.50", "size"), ("192.168.1.50/", "number"), ("192.168.1.50/x", "number"), ("192.168.1.50/7", "between"), ("192.168.1.50/31", "between"), ("300.1.1.1/24", "IP address"), ("0.0.0.0/24", "cannot"), ("127.0.0.1/8", "cannot"), ("224.0.0.1/8", "cannot"), ("169.254.1.1/16", "cannot"), ("192.168.1.0/24", "own or broadcast"), ("192.168.1.255/24", "own or broadcast")] {
            let e = parse_address(bad).unwrap_err();
            assert!(e.contains(why), "{bad:?}: {e}");
        }
    }

    #[test]
    fn the_router_must_be_another_host_on_the_same_network() {
        let a = parse_address("192.168.1.50/24").unwrap();
        assert_eq!(parse_gateway("192.168.1.1", a), Ok("192.168.1.1".parse().unwrap()));
        assert!(parse_gateway("192.168.2.1", a).unwrap_err().contains("same network"));
        assert!(parse_gateway("192.168.1.50", a).unwrap_err().contains("own address"));
        assert!(parse_gateway("router", a).is_err());
        let big = parse_address("10.1.2.3/8").unwrap();
        assert!(parse_gateway("10.200.0.1", big).is_ok(), "same /8");
    }

    #[test]
    fn dns_is_one_to_three_servers_separated_by_commas_or_spaces() {
        assert_eq!(parse_dns("8.8.8.8").unwrap().len(), 1);
        assert_eq!(parse_dns("8.8.8.8, 1.1.1.1 9.9.9.9").unwrap().len(), 3);
        for bad in ["", " ", "8.8.8.8,1.1.1.1,9.9.9.9,4.4.4.4", "dns.google", "8.8.8", "0.0.0.0", "255.255.255.255"] {
            assert!(parse_dns(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_previous_settings_are_read_and_put_back_exactly_including_a_fixed_address_the_tv_already_had() {
        let fixed = "ipv4.method:manual\nipv4.addresses:172.20.0.21/16\nipv4.gateway:172.20.0.1\nipv4.dns:8.8.8.8\n";
        let p = parse_previous(fixed).unwrap();
        assert_eq!(p, Previous { method: "manual".into(), addresses: "172.20.0.21/16".into(), gateway: "172.20.0.1".into(), dns: "8.8.8.8".into() });
        assert_eq!(restore_commands("Wired connection 1", &p).unwrap()[0], ["connection", "modify", "Wired connection 1", "ipv4.method", "manual", "ipv4.addresses", "172.20.0.21/16", "ipv4.gateway", "172.20.0.1", "ipv4.dns", "8.8.8.8"]);
        let dhcp = parse_previous("ipv4.method:auto\nipv4.addresses:\nipv4.gateway:--\nipv4.dns:\n").unwrap();
        assert_eq!((dhcp.method.as_str(), dhcp.addresses.as_str(), dhcp.gateway.as_str()), ("auto", "", ""), "'--' means none");
        let multi = parse_previous("ipv4.method:manual\nipv4.addresses:10.0.0.2/24 | 10.0.0.3/24\nipv4.gateway:10.0.0.1\nipv4.dns:1.1.1.1,9.9.9.9\n").unwrap();
        assert_eq!((multi.addresses.as_str(), multi.dns.as_str()), ("10.0.0.2/24,10.0.0.3/24", "1.1.1.1,9.9.9.9"));
        for none in ["", "junk", "ipv4.method:shared\n", "ipv4.method:link-local\n"] {
            assert_eq!(parse_previous(none), None, "{none:?}");
        }
        // Something that is not an address is never passed on.
        let evil = Previous { method: "manual".into(), addresses: "1.2.3.4/24;reboot".into(), gateway: String::new(), dns: String::new() };
        assert!(restore_commands("c", &evil).is_err());
        assert!(restore_commands("-x", &p).is_err());
    }

    #[test]
    fn every_builder_output_maps_to_the_helpers_arguments_and_other_shapes_do_not() {
        let f = validate("172.20.0.21/16", "172.20.0.1", "8.8.8.8").unwrap();
        let v = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(helper_args(&apply_commands("Wired connection 1", &f).unwrap()), Some(v(&["tv", "net-set", "Wired connection 1", "manual", "172.20.0.21/16", "172.20.0.1", "8.8.8.8"])));
        assert_eq!(helper_args(&automatic_commands("Wired connection 1").unwrap()), Some(v(&["tv", "net-set", "Wired connection 1", "auto", "", "", ""])));
        let p = Previous { method: "manual".into(), addresses: "10.0.0.2/24".into(), gateway: "10.0.0.1".into(), dns: "1.1.1.1".into() };
        assert_eq!(helper_args(&restore_commands("c", &p).unwrap()), Some(v(&["tv", "net-set", "c", "manual", "10.0.0.2/24", "10.0.0.1", "1.1.1.1"])));
        assert_eq!(helper_args(&[]), None);
        assert_eq!(helper_args(&[v(&["device", "wifi", "connect", "x"])]), None, "anything else is refused");
        assert_eq!(helper_args(&[v(&["connection", "modify", "c", "ipv4.method", "auto"])]), None);
    }

    #[test]
    fn validate_cleans_up_and_apply_and_automatic_build_exact_nmcli_arguments() {
        let f = validate(" 172.20.0.21/16", "172.20.0.1", "8.8.8.8, 172.20.0.1").unwrap();
        assert_eq!(f, Fixed { address: "172.20.0.21/16".into(), gateway: "172.20.0.1".into(), dns: "8.8.8.8,172.20.0.1".into() });
        assert!(validate("172.20.0.21/16", "10.0.0.1", "8.8.8.8").is_err(), "checked together");
        let cmds = apply_commands("Wired connection 1", &f).unwrap();
        assert_eq!(cmds[0], ["connection", "modify", "Wired connection 1", "ipv4.method", "manual", "ipv4.addresses", "172.20.0.21/16", "ipv4.gateway", "172.20.0.1", "ipv4.dns", "8.8.8.8,172.20.0.1"]);
        assert_eq!(cmds[1], ["connection", "up", "Wired connection 1"]);
        let auto = automatic_commands("Wired connection 1").unwrap();
        assert_eq!(auto[0], ["connection", "modify", "Wired connection 1", "ipv4.method", "auto", "ipv4.addresses", "", "ipv4.gateway", "", "ipv4.dns", ""]);
        assert_eq!(auto[1], ["connection", "up", "Wired connection 1"]);
        for bad in ["", "-x", "a\nb", &"x".repeat(65)] {
            assert!(apply_commands(bad, &f).is_err() && automatic_commands(bad).is_err(), "{bad:?}");
        }
        assert_eq!(KEEP_SECS, 30);
    }
}
