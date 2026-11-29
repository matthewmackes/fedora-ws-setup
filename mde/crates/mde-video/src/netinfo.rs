//! What the network between this machine and the stream looks like: which interface carries the traffic, Wi-Fi
//! signal and link rate, retry rate, round-trip time and loss to the server. The parsers are pure and tested; the
//! [`Monitor`] samples in a background thread (a couple of small file reads, `iw` for Wi-Fi, and three TCP connects
//! to the stream's host) and the UI reads the latest [`Snapshot`].

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LinkKind {
    #[default]
    Unknown,
    Wifi,
    Ethernet,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Good,
    Weak,
    Bad,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub iface: String,
    pub kind: LinkKind,
    pub ssid: Option<String>,
    pub freq_mhz: Option<u32>,
    pub signal_dbm: Option<i32>,
    /// Wi-Fi link rates in Mbit/s as the driver reports them.
    pub rx_link_mbps: Option<f64>,
    pub tx_link_mbps: Option<f64>,
    /// Wired link speed in Mbit/s.
    pub speed_mbps: Option<u32>,
    /// Share of Wi-Fi transmissions that had to be retried since the last sample.
    pub retry_pct: Option<f64>,
    /// Whole-interface download rate right now (everything on the machine, not just this stream).
    pub rx_mbps_now: f64,
    pub rtt_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
    pub loss_pct: u8,
    pub host: String,
    /// True once a sample has been taken.
    pub valid: bool,
}

// ----------------------------------------------------------------- parsing ---

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IwLink {
    pub ssid: Option<String>,
    pub freq_mhz: Option<u32>,
    pub signal_dbm: Option<i32>,
    pub rx_mbps: Option<f64>,
    pub tx_mbps: Option<f64>,
}

fn first_number(s: &str) -> Option<f64> {
    s.split_whitespace().next().and_then(|t| t.trim_end_matches(',').parse().ok())
}

/// `iw dev <if> link`.
pub fn parse_iw_link(text: &str) -> Option<IwLink> {
    if text.contains("Not connected") || !text.contains("Connected to") {
        return None;
    }
    let mut l = IwLink::default();
    for line in text.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("SSID:") {
            let v = v.trim();
            if !v.is_empty() {
                l.ssid = Some(v.to_string());
            }
        } else if let Some(v) = line.strip_prefix("freq:") {
            l.freq_mhz = first_number(v).map(|f| f as u32);
        } else if let Some(v) = line.strip_prefix("signal:") {
            l.signal_dbm = first_number(v).map(|f| f as i32);
        } else if let Some(v) = line.strip_prefix("rx bitrate:") {
            l.rx_mbps = first_number(v);
        } else if let Some(v) = line.strip_prefix("tx bitrate:") {
            l.tx_mbps = first_number(v);
        }
    }
    Some(l)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Station {
    pub tx_retries: u64,
    pub tx_packets: u64,
    pub tx_failed: u64,
    pub beacon_loss: u64,
}

/// `iw dev <if> station dump` (first station).
pub fn parse_station(text: &str) -> Option<Station> {
    let mut s = Station::default();
    let mut any = false;
    for line in text.lines().map(str::trim) {
        let num = |k: &str| line.strip_prefix(k).and_then(|v| v.trim().parse::<u64>().ok());
        if let Some(v) = num("tx retries:") {
            s.tx_retries = v;
            any = true;
        } else if let Some(v) = num("tx packets:") {
            s.tx_packets = v;
        } else if let Some(v) = num("tx failed:") {
            s.tx_failed = v;
        } else if let Some(v) = num("beacon loss:") {
            s.beacon_loss = v;
        }
    }
    any.then_some(s)
}

/// Which interface routes to `ip`: the longest matching prefix in `/proc/net/route`, falling back to the default.
pub fn iface_for_ip(route: &str, ip: Ipv4Addr) -> Option<String> {
    let target = u32::from_le_bytes(ip.octets());
    let mut best: Option<(u32, String)> = None;
    for line in route.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 8 {
            continue;
        }
        let (Ok(dest), Ok(mask), Ok(flags)) = (u32::from_str_radix(f[1], 16), u32::from_str_radix(f[7], 16), u32::from_str_radix(f[3], 16)) else { continue };
        if flags & 1 == 0 || target & mask != dest {
            continue; // route is down or does not match
        }
        let len = mask.count_ones();
        if best.as_ref().map(|(l, _)| len > *l).unwrap_or(true) {
            best = Some((len, f[0].to_string()));
        }
    }
    best.map(|(_, i)| i)
}

pub fn band(freq_mhz: u32) -> &'static str {
    match freq_mhz {
        2400..=2500 => "2.4 GHz",
        4900..=5900 => "5 GHz",
        5925..=7125 => "6 GHz",
        _ => "",
    }
}

/// Streaming video wants about -67 dBm or better (the usual rule of thumb).
pub fn signal_quality(dbm: i32) -> Quality {
    match dbm {
        d if d >= -67 => Quality::Good,
        d if d >= -75 => Quality::Weak,
        _ => Quality::Bad,
    }
}

pub fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Some(v[v.len() / 2])
}

impl Snapshot {
    pub fn quality(&self) -> Quality {
        let mut q = Quality::Good;
        let mut worse = |n: Quality| {
            if (n as u8) > (q as u8) {
                q = n;
            }
        };
        if let Some(d) = self.signal_dbm {
            worse(signal_quality(d));
        }
        if let Some(r) = self.rtt_ms {
            worse(if r > 250.0 { Quality::Bad } else if r > 80.0 { Quality::Weak } else { Quality::Good });
        }
        if self.loss_pct >= 34 {
            worse(Quality::Bad);
        } else if self.loss_pct > 0 {
            worse(Quality::Weak);
        }
        if self.retry_pct.is_some_and(|p| p > 25.0) {
            worse(Quality::Weak);
        }
        q
    }

    /// The link, e.g. "Wi-Fi FRANKS-REDHOTS 5 GHz -70 dBm (weak) · 175/585 Mbps · retries 3%" or "Ethernet 1000 Mbps".
    pub fn link_text(&self) -> String {
        match self.kind {
            LinkKind::Wifi => {
                let mut p = vec![format!("Wi-Fi {}", self.ssid.as_deref().unwrap_or(&self.iface))];
                if let Some(f) = self.freq_mhz.map(band).filter(|b| !b.is_empty()) {
                    p.push(f.to_string());
                }
                if let Some(d) = self.signal_dbm {
                    let tag = match signal_quality(d) {
                        Quality::Good => "",
                        Quality::Weak => " weak",
                        Quality::Bad => " very weak",
                    };
                    p.push(format!("{d} dBm{tag}"));
                }
                if let (Some(rx), Some(tx)) = (self.rx_link_mbps, self.tx_link_mbps) {
                    p.push(format!("link {rx:.0}↓/{tx:.0}↑ Mbps"));
                }
                if let Some(r) = self.retry_pct.filter(|r| *r >= 1.0) {
                    p.push(format!("retries {r:.0}%"));
                }
                p.join(" · ")
            }
            LinkKind::Ethernet => match self.speed_mbps {
                Some(s) if s > 0 => format!("Ethernet {s} Mbps"),
                _ => "Ethernet".into(),
            },
            LinkKind::Other => format!("Network {}", self.iface),
            LinkKind::Unknown => "Network unknown".into(),
        }
    }

    /// A plain-language hint for the buffering screen when the network itself is the likely cause.
    pub fn hint(&self) -> Option<String> {
        if !self.valid {
            return None;
        }
        if self.rtt_ms.is_none() && !self.host.is_empty() {
            return Some("The source is not answering. Check that the server or your internet connection is up".into());
        }
        if self.kind == LinkKind::Wifi {
            if let Some(d) = self.signal_dbm.filter(|d| signal_quality(*d) != Quality::Good) {
                return Some(format!("Weak Wi-Fi signal ({d} dBm). Moving closer to the router or using a cable will help"));
            }
            if self.retry_pct.is_some_and(|r| r > 25.0) {
                return Some("The Wi-Fi is dropping a lot of packets. Another network on the same channel may be interfering".into());
            }
        }
        if self.loss_pct >= 34 {
            return Some("The connection to the source is losing packets".into());
        }
        None
    }

    /// "RTT 12 ms" with jitter and loss when they matter.
    pub fn rtt_text(&self) -> String {
        match self.rtt_ms {
            Some(r) => {
                let mut s = format!("RTT {r:.0} ms");
                if let Some(j) = self.jitter_ms.filter(|j| *j >= 5.0) {
                    s.push_str(&format!(" ±{j:.0}"));
                }
                if self.loss_pct > 0 {
                    s.push_str(&format!(" · loss {}%", self.loss_pct));
                }
                s
            }
            None if self.valid && !self.host.is_empty() => "RTT unreachable".into(),
            None => "RTT …".into(),
        }
    }
}

// ----------------------------------------------------------------- sampler ---

#[derive(Default)]
struct Shared {
    target: Option<(String, u16)>,
    snap: Snapshot,
    started: bool,
}

/// Background sampler. Cheap to clone; the thread ends when the last clone is dropped.
#[derive(Clone, Default)]
pub struct Monitor(Arc<Mutex<Shared>>);

impl Monitor {
    /// Point the monitor at the stream's host. Starts the thread on first use.
    pub fn set_target(&self, host: &str, port: u16) {
        let start = {
            let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if g.target.as_ref().map(|(h, p)| (h.as_str(), *p)) == Some((host, port)) {
                return;
            }
            g.target = Some((host.to_string(), port));
            std::mem::replace(&mut g.started, true) == false
        };
        if start {
            let weak = Arc::downgrade(&self.0);
            std::thread::spawn(move || sample_loop(weak));
        }
    }

    /// Stop probing (nothing is playing): the thread idles without touching the network.
    pub fn clear_target(&self) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.target = None;
        g.snap = Snapshot::default();
    }

    pub fn snapshot(&self) -> Snapshot {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).snap.clone()
    }
}

/// `host:port` of a URL, if it has one.
pub fn host_port(url: &str) -> Option<(String, u16)> {
    let rest = url.split_once("://")?;
    let https = rest.0.eq_ignore_ascii_case("https");
    let authority = rest.1.split(['/', '?']).next()?;
    let authority = authority.rsplit('@').next()?;
    let (h, p) = match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => (h, p.parse().ok()?),
        _ => (authority, if https { 443 } else { 80 }),
    };
    // An IPv6 literal arrives as "[::1]": the resolver wants it without the brackets.
    let h = h.trim_start_matches('[').trim_end_matches(']');
    (!h.is_empty()).then(|| (h.to_string(), p))
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn read_u64(path: &str) -> Option<u64> {
    read(path)?.trim().parse().ok()
}

fn rtt_probe(addr: SocketAddr) -> (Option<f64>, Option<f64>, u8) {
    let mut times = Vec::new();
    let mut failed = 0u8;
    for _ in 0..3 {
        let t = Instant::now();
        match TcpStream::connect_timeout(&addr, Duration::from_millis(900)) {
            Ok(_) => times.push(t.elapsed().as_secs_f64() * 1000.0),
            Err(_) => failed += 1,
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let med = median(times.clone());
    let jitter = med.map(|m| times.iter().map(|t| (t - m).abs()).fold(0.0, f64::max));
    (med, jitter, failed * 34)
}

fn sample_loop(weak: std::sync::Weak<Mutex<Shared>>) {
    let mut prev_rx: Option<(String, u64, Instant)> = None;
    let mut prev_st: Option<(Station, Instant)> = None;
    let mut cycle = 0u64;
    let mut last_wifi: Option<Snapshot> = None;
    loop {
        cycle += 1;
        let Some(arc) = weak.upgrade() else { return };
        let Some((host, port)) = arc.lock().unwrap_or_else(|e| e.into_inner()).target.clone() else {
            drop(arc);
            std::thread::sleep(Duration::from_millis(500));
            continue;
        };
        drop(arc);

        let addrs: Vec<SocketAddr> = (host.as_str(), port).to_socket_addrs().map(|a| a.collect()).unwrap_or_default();
        // Prefer IPv4 (the route lookup needs it); an IPv6-only host is still probed for round-trip time.
        let addr = addrs.iter().find(|a| a.is_ipv4()).or(addrs.first()).copied();
        let mut s = Snapshot { host: host.clone(), valid: true, ..Default::default() };
        let ip4 = match addr.map(|a| a.ip()) {
            Some(IpAddr::V4(v)) => Some(v),
            _ => None,
        };
        let iface = ip4.and_then(|ip| read("/proc/net/route").and_then(|r| iface_for_ip(&r, ip)));
        if let Some(iface) = &iface {
            s.iface = iface.clone();
            let base = format!("/sys/class/net/{iface}");
            let wifi = std::path::Path::new(&format!("{base}/wireless")).exists() || std::path::Path::new(&format!("{base}/phy80211")).exists();
            s.kind = if wifi { LinkKind::Wifi } else if iface.starts_with('e') || iface.starts_with("en") { LinkKind::Ethernet } else { LinkKind::Other };
            if s.kind == LinkKind::Ethernet {
                s.speed_mbps = read_u64(&format!("{base}/speed")).filter(|s| *s < 1_000_000).map(|s| s as u32);
            }
            if let Some(rx) = read_u64(&format!("{base}/statistics/rx_bytes")) {
                let now = Instant::now();
                if let Some((pi, pb, pt)) = &prev_rx {
                    if pi == iface && rx >= *pb {
                        s.rx_mbps_now = (rx - pb) as f64 * 8.0 / 1e6 / now.duration_since(*pt).as_secs_f64().max(0.05);
                    }
                }
                prev_rx = Some((iface.clone(), rx, now));
            }
            if wifi && cycle % 2 == 0 && last_wifi.is_some() {
                // `iw` is two process launches: every other round reuses the last Wi-Fi reading.
                let w = last_wifi.as_ref().unwrap();
                s.ssid = w.ssid.clone();
                s.freq_mhz = w.freq_mhz;
                s.signal_dbm = w.signal_dbm;
                s.rx_link_mbps = w.rx_link_mbps;
                s.tx_link_mbps = w.tx_link_mbps;
                s.retry_pct = w.retry_pct;
            } else if wifi {
                let out = |args: &[&str]| std::process::Command::new("iw").args(args).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).to_string());
                if let Some(l) = out(&["dev", iface, "link"]).and_then(|t| parse_iw_link(&t)) {
                    s.ssid = l.ssid;
                    s.freq_mhz = l.freq_mhz;
                    s.signal_dbm = l.signal_dbm;
                    s.rx_link_mbps = l.rx_mbps;
                    s.tx_link_mbps = l.tx_mbps;
                }
                if let Some(st) = out(&["dev", iface, "station", "dump"]).and_then(|t| parse_station(&t)) {
                    let now = Instant::now();
                    if let Some((p, _)) = &prev_st {
                        let dp = st.tx_packets.saturating_sub(p.tx_packets);
                        let dr = st.tx_retries.saturating_sub(p.tx_retries);
                        if dp >= 20 {
                            s.retry_pct = Some(dr as f64 * 100.0 / dp as f64);
                        }
                    }
                    prev_st = Some((st, now));
                }
            }
        }
        if s.kind == LinkKind::Wifi && cycle % 2 == 1 {
            last_wifi = Some(s.clone());
        }
        if let Some(a) = addr {
            let (r, j, loss) = rtt_probe(SocketAddr::new(a.ip(), a.port()));
            s.rtt_ms = r;
            s.jitter_ms = j;
            s.loss_pct = loss.min(100);
        }
        if let Some(arc) = weak.upgrade() {
            let mut g = arc.lock().unwrap_or_else(|e| e.into_inner());
            // Cleared while we were measuring: the sample belongs to a stream that is gone.
            if g.target.as_ref().map(|(h, p)| (h.as_str(), *p)) == Some((host.as_str(), port)) {
                g.snap = s;
            }
        } else {
            return;
        }
        std::thread::sleep(Duration::from_millis(1500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IW_LINK: &str = "Connected to fe:92:bf:5b:77:12 (on wlp3s0)\n\tSSID: FRANKS-REDHOTS\n\tfreq: 5745.0\n\tRX: 414587367 bytes (6033758 packets)\n\tTX: 1340276635 bytes (5296399 packets)\n\tsignal: -70 dBm\n\trx bitrate: 175.5 MBit/s VHT-MCS 4 80MHz VHT-NSS 1\n\ttx bitrate: 585.1 MBit/s VHT-MCS 6 80MHz short GI VHT-NSS 2\n";

    #[test]
    fn iw_link_gives_ssid_band_signal_and_rates_and_a_hidden_ssid_is_not_invented() {
        // Merged from `iw_link_gives_ssid_band_signal_and_rates` and `a_hidden_ssid_is_not_invented`; each runs in its own closure.
        (|| {
        let l = parse_iw_link(IW_LINK).unwrap();
        assert_eq!((l.ssid.as_deref(), l.freq_mhz, l.signal_dbm), (Some("FRANKS-REDHOTS"), Some(5745), Some(-70)));
        assert_eq!((l.rx_mbps, l.tx_mbps), (Some(175.5), Some(585.1)));
        assert!(parse_iw_link("Not connected.\n").is_none());
        assert!(parse_iw_link("").is_none());
        assert_eq!(band(5745), "5 GHz");
        assert_eq!(band(2437), "2.4 GHz");
        assert_eq!(band(6115), "6 GHz");
    })();
        (|| {
        let l = parse_iw_link("Connected to aa:bb (on w0)\n\tfreq: 2412\n\tsignal: -50 dBm\n").unwrap();
        assert_eq!(l.ssid, None);
    })();
    }

    #[test]
    fn station_dump_gives_retries() {
        let s = parse_station("Station fe:92 (on wlp3s0)\n\ttx packets:\t5296399\n\ttx retries:\t54477\n\ttx failed:\t0\n\t\tbeacon loss:\t3\n").unwrap();
        assert_eq!((s.tx_packets, s.tx_retries, s.tx_failed, s.beacon_loss), (5296399, 54477, 0, 3));
        assert!(parse_station("").is_none());
    }

    const ROUTE: &str = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\nwlp3s0\t00000000\t010014AC\t0003\t0\t0\t600\t00000000\t0\t0\t0\npan1\t008F4B0A\t00000000\t0001\t0\t0\t0\t00FFFFFF\t0\t0\t0\nwlp3s0\t000014AC\t00000000\t0001\t0\t0\t600\t0000FFFF\t0\t0\t0\n";

    #[test]
    fn the_route_table_picks_the_interface_by_longest_prefix_and_signal_and_latency_set_the_quality() {
        // Merged from `the_route_table_picks_the_interface_by_longest_prefix` and `signal_and_latency_set_the_quality`; each runs in its own closure.
        (|| {
        assert_eq!(iface_for_ip(ROUTE, Ipv4Addr::new(172, 20, 0, 2)).as_deref(), Some("wlp3s0"));
        assert_eq!(iface_for_ip(ROUTE, Ipv4Addr::new(10, 75, 143, 9)).as_deref(), Some("pan1"), "the more specific route wins over the default");
        assert_eq!(iface_for_ip(ROUTE, Ipv4Addr::new(8, 8, 8, 8)).as_deref(), Some("wlp3s0"), "default route");
        assert_eq!(iface_for_ip("Iface\tDestination\n", Ipv4Addr::new(1, 1, 1, 1)), None);
    })();
        (|| {
        assert_eq!(signal_quality(-55), Quality::Good);
        assert_eq!(signal_quality(-70), Quality::Weak);
        assert_eq!(signal_quality(-80), Quality::Bad);
        let mut s = Snapshot { kind: LinkKind::Wifi, signal_dbm: Some(-60), rtt_ms: Some(10.0), ..Default::default() };
        assert_eq!(s.quality(), Quality::Good);
        s.signal_dbm = Some(-70);
        assert_eq!(s.quality(), Quality::Weak);
        s.rtt_ms = Some(400.0);
        assert_eq!(s.quality(), Quality::Bad);
        s.rtt_ms = Some(20.0);
        s.signal_dbm = Some(-50);
        s.loss_pct = 34;
        assert_eq!(s.quality(), Quality::Bad, "a lost probe in three is bad");
    })();
    }

    #[test]
    fn the_text_says_what_a_viewer_needs_and_host_and_port_come_out_of_urls_without_credentials() {
        // Merged from `the_text_says_what_a_viewer_needs` and `host_and_port_come_out_of_urls_without_credentials`; each runs in its own closure.
        (|| {
        let s = Snapshot {
            iface: "wlp3s0".into(), kind: LinkKind::Wifi, ssid: Some("FRANKS-REDHOTS".into()), freq_mhz: Some(5745), signal_dbm: Some(-70),
            rx_link_mbps: Some(175.5), tx_link_mbps: Some(585.1), retry_pct: Some(3.4), rtt_ms: Some(12.4), jitter_ms: Some(7.0), loss_pct: 0, valid: true, host: "h".into(), ..Default::default()
        };
        assert_eq!(s.link_text(), "Wi-Fi FRANKS-REDHOTS · 5 GHz · -70 dBm weak · link 176↓/585↑ Mbps · retries 3%");
        assert_eq!(s.rtt_text(), "RTT 12 ms ±7");
        let w = Snapshot { kind: LinkKind::Ethernet, speed_mbps: Some(1000), ..Default::default() };
        assert_eq!(w.link_text(), "Ethernet 1000 Mbps");
        assert_eq!(Snapshot { valid: true, host: "x".into(), ..Default::default() }.rtt_text(), "RTT unreachable");
        assert_eq!(Snapshot::default().rtt_text(), "RTT …");
    })();
        (|| {
        assert_eq!(host_port("http://172.20.0.2:8096/Videos/abc/stream?api_key=SECRET"), Some(("172.20.0.2".into(), 8096)));
        assert_eq!(host_port("https://rr3---sn.googlevideo.com/videoplayback?x=1"), Some(("rr3---sn.googlevideo.com".into(), 443)));
        assert_eq!(host_port("http://user:pw@host.example/p"), Some(("host.example".into(), 80)));
        assert_eq!(host_port("not a url"), None);
    })();
    }

    #[test]
    fn clearing_the_target_empties_the_snapshot_and_stops_probing_and_hints_name_the_likely_cause() {
        // Merged from `clearing_the_target_empties_the_snapshot_and_stops_probing` and `hints_name_the_likely_cause`; each runs in its own closure.
        (|| {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || for _ in l.incoming().take(40) {});
        let m = Monitor::default();
        m.set_target("127.0.0.1", port);
        let t0 = Instant::now();
        while !m.snapshot().valid && t0.elapsed() < Duration::from_secs(6) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(m.snapshot().valid);
        m.clear_target();
        assert!(!m.snapshot().valid);
        std::thread::sleep(Duration::from_millis(2500));
        assert!(!m.snapshot().valid, "no new sample appears while there is no target");
        m.set_target("127.0.0.1", port); // and it can be pointed again
        let t1 = Instant::now();
        while !m.snapshot().valid && t1.elapsed() < Duration::from_secs(6) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(m.snapshot().valid);
    })();
        (|| {
        let base = Snapshot { kind: LinkKind::Wifi, signal_dbm: Some(-50), rtt_ms: Some(10.0), valid: true, host: "h".into(), ..Default::default() };
        assert_eq!(base.hint(), None, "a healthy link says nothing");
        assert!(Snapshot { signal_dbm: Some(-72), ..base.clone() }.hint().unwrap().contains("Weak Wi-Fi signal (-72 dBm)"));
        assert!(Snapshot { retry_pct: Some(40.0), ..base.clone() }.hint().unwrap().contains("dropping a lot"));
        assert!(Snapshot { rtt_ms: None, ..base.clone() }.hint().unwrap().contains("not answering"));
        assert!(Snapshot { loss_pct: 34, ..base.clone() }.hint().unwrap().contains("losing packets"));
        assert_eq!(Snapshot::default().hint(), None, "no sample yet: no guess");
        assert_eq!(Snapshot { kind: LinkKind::Ethernet, signal_dbm: Some(-90), rtt_ms: Some(5.0), valid: true, host: "h".into(), ..Default::default() }.hint(), None);
    })();
    }

    #[test]
    fn the_median_ignores_one_slow_connect_and_the_monitor_measures_a_local_listener() {
        // Merged from `the_median_ignores_one_slow_connect` and `the_monitor_measures_a_local_listener`; each runs in its own closure.
        (|| {
        assert_eq!(median(vec![10.0, 12.0, 900.0]), Some(12.0));
        assert_eq!(median(vec![]), None);
    })();
        (|| {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || for _ in l.incoming().take(40) {});
        let m = Monitor::default();
        m.set_target("127.0.0.1", port);
        let t0 = Instant::now();
        while !m.snapshot().valid && t0.elapsed() < Duration::from_secs(6) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let s = m.snapshot();
        assert!(s.valid && s.rtt_ms.is_some() && s.loss_pct == 0, "{s:?}");
        assert_eq!(s.host, "127.0.0.1");
    })();
    }
}
