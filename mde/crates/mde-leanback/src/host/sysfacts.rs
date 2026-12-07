//! About this TV: read-only facts shown at the end of Settings > System (OS, kernel, CPU, memory, load, temperature, uptime,
//! wired MAC). The parsers are pure and take the file text; [`read`] reads `/proc` and `/sys` and never fails (a missing
//! file just drops its line).

fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|l| l.strip_prefix(key)).map(|v| v.trim_start_matches([':', '=', ' ', '\t']).trim().trim_matches('"'))
}

/// `PRETTY_NAME` from os-release.
pub fn os_name(os_release: &str) -> Option<String> {
    field(os_release, "PRETTY_NAME").filter(|s| !s.is_empty()).map(str::to_string)
}

/// The CPU model and thread count from `/proc/cpuinfo`.
pub fn cpu(cpuinfo: &str) -> Option<String> {
    let model = field(cpuinfo, "model name")?;
    let threads = cpuinfo.lines().filter(|l| l.starts_with("processor")).count();
    let model = model.replace("(R)", "").replace("(TM)", "").split_whitespace().collect::<Vec<_>>().join(" ");
    Some(if threads > 0 { format!("{model} ({threads} threads)") } else { model })
}

/// `3.2 GB used of 15.5 GB` from `/proc/meminfo` (used = total minus available).
pub fn memory(meminfo: &str) -> Option<String> {
    let kb = |k: &str| field(meminfo, k).and_then(|v| v.split_whitespace().next()).and_then(|n| n.parse::<f64>().ok());
    let (total, avail) = (kb("MemTotal")?, kb("MemAvailable")?);
    let gb = |k: f64| k / 1024.0 / 1024.0;
    Some(format!("{:.1} GB used of {:.1} GB", gb(total - avail), gb(total)))
}

/// `0.42  0.30  0.25` from `/proc/loadavg`.
pub fn load(loadavg: &str) -> Option<String> {
    let v: Vec<&str> = loadavg.split_whitespace().take(3).collect();
    (v.len() == 3).then(|| v.join("  "))
}

/// `3 days 4 h`, `5 h 12 min`, `9 min` from `/proc/uptime`.
pub fn uptime(proc_uptime: &str) -> Option<String> {
    let secs = proc_uptime.split_whitespace().next()?.parse::<f64>().ok()? as u64;
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    Some(match (d, h) {
        (0, 0) => format!("{m} min"),
        (0, _) => format!("{h} h {m} min"),
        _ => format!("{d} day{} {h} h", if d == 1 { "" } else { "s" }),
    })
}

/// The hottest zone, from the millidegree texts of `thermal_zone*/temp`.
pub fn temperature(zones: &[String]) -> Option<String> {
    zones.iter().filter_map(|z| z.trim().parse::<i64>().ok()).filter(|m| (1_000..150_000).contains(m)).max().map(|m| format!("{} \u{b0}C", m / 1000))
}

fn read_to(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

/// The lines for the About block as (label, value). Empty under `cargo test` so tests do not depend on the machine.
pub fn read() -> Vec<(String, String)> {
    if cfg!(test) {
        return Vec::new();
    }
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |k: &str, v: Option<String>| {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            out.push((k.to_string(), v));
        }
    };
    add("Operating system", os_name(&read_to("/etc/os-release")));
    add("Kernel", Some(read_to("/proc/sys/kernel/osrelease").trim().to_string()));
    add("Processor", cpu(&read_to("/proc/cpuinfo")));
    add("Memory", memory(&read_to("/proc/meminfo")));
    add("Load (1, 5, 15 min)", load(&read_to("/proc/loadavg")));
    let zones: Vec<String> = std::fs::read_dir("/sys/class/thermal").into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("thermal_zone")).map(|e| read_to(&format!("{}/temp", e.path().display()))).collect();
    add("Temperature", temperature(&zones));
    add("Running for", uptime(&read_to("/proc/uptime")));
    let mac = std::fs::read_dir("/sys/class/net").into_iter().flatten().flatten().filter(|e| e.file_name() != "lo").filter_map(|e| std::fs::read_to_string(e.path().join("address")).ok()).map(|m| m.trim().to_string()).find(|m| !m.is_empty() && m != "00:00:00:00:00:00");
    add("MAC address", mac);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parsers_read_proc_text_and_drop_what_is_missing() {
        assert_eq!(os_name("NAME=Fedora\nPRETTY_NAME=\"Fedora Linux 44 (Workstation)\"\n").as_deref(), Some("Fedora Linux 44 (Workstation)"));
        assert_eq!(os_name("NAME=x"), None);
        assert_eq!(cpu("processor\t: 0\nmodel name\t: Intel(R) Core(TM) i5-8250U CPU @ 1.60GHz\nprocessor\t: 1\n").as_deref(), Some("Intel Core i5-8250U CPU @ 1.60GHz (2 threads)"));
        assert_eq!(memory("MemTotal:       16384000 kB\nMemAvailable:   12288000 kB\n").as_deref(), Some("3.9 GB used of 15.6 GB"));
        assert_eq!(memory("MemTotal: 1 kB\n"), None);
        assert_eq!(load("0.42 0.30 0.25 1/300 999\n").as_deref(), Some("0.42  0.30  0.25"));
        assert_eq!(uptime("65.2 10.0").as_deref(), Some("1 min"));
        assert_eq!(uptime("19920.5 1.0").as_deref(), Some("5 h 32 min"));
        assert_eq!(uptime("90000 1").as_deref(), Some("1 day 1 h"));
        assert_eq!(temperature(&["45000\n".into(), "61000\n".into(), "junk".into(), "0".into()]).as_deref(), Some("61 \u{b0}C"));
        assert_eq!(temperature(&[]), None);
    }
}
