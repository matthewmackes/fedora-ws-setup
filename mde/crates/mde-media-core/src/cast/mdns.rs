//! Find Chromecast and AirPlay devices with real mDNS. Addresses are resolved at call time:
//! devices change IP with their DHCP lease (the "Basement" TV did while this was being written).

use mdns_sd::{ServiceDaemon, ServiceEvent};
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// Friendly name ("Basement"), from the `fn` TXT record for Chromecast.
    pub name: String,
    /// Model string if advertised.
    pub model: Option<String>,
    pub addr: IpAddr,
    pub port: u16,
    pub service: &'static str,
}

pub const GOOGLECAST: &str = "_googlecast._tcp.local.";
pub const AIRPLAY: &str = "_airplay._tcp.local.";

/// Browse for `service` for up to `timeout`. IPv4 is preferred (the Cast port is reachable on it).
pub fn browse(service: &'static str, timeout: Duration) -> Vec<Found> {
    let Ok(daemon) = ServiceDaemon::new() else { return vec![] };
    let Ok(rx) = daemon.browse(service) else { return vec![] };
    let end = Instant::now() + timeout;
    let mut found: BTreeMap<String, Found> = BTreeMap::new();
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left.min(Duration::from_millis(300))) {
            Ok(ServiceEvent::ServiceResolved(info)) => {
                let addr = info.get_addresses().iter().find(|a| a.is_ipv4()).or_else(|| info.get_addresses().iter().next()).copied();
                let Some(addr) = addr else { continue };
                let name = info.get_property_val_str("fn").map(str::to_string).unwrap_or_else(|| info.get_fullname().split("._").next().unwrap_or("").to_string());
                found.insert(info.get_fullname().to_string(), Found { name, model: info.get_property_val_str("md").map(str::to_string), addr, port: info.get_port(), service });
            }
            Ok(_) => {}
            Err(_) => {}
        }
    }
    let _ = daemon.shutdown();
    found.into_values().collect()
}

pub fn chromecasts(timeout: Duration) -> Vec<Found> {
    browse(GOOGLECAST, timeout)
}

pub fn airplay(timeout: Duration) -> Vec<Found> {
    browse(AIRPLAY, timeout)
}

/// Resolve a device by friendly name right now (case-insensitive).
pub fn resolve_chromecast(name: &str, timeout: Duration) -> Option<Found> {
    chromecasts(timeout).into_iter().find(|f| f.name.eq_ignore_ascii_case(name))
}
