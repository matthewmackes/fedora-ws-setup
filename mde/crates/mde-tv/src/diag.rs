//! Diagnostics (W1155): a read-only list of facts for support: how long the TV has been up, load, memory, the addresses it
//! is reachable on, the decoder summary and the latest warnings from the journal. Parsers are pure and fixture-tested
//! (fixtures are real `/proc` output); [`lines`] gathers everything and never fails.

use std::process::{Command, Stdio};

/// `315985.19 1005028.94` -> `3 d 15 h` / `2 h 5 min` / `45 min` / `30 s`.
pub fn parse_uptime(text: &str) -> Option<String> {
    let secs = text.split_whitespace().next()?.parse::<f64>().ok()?.max(0.0) as u64;
    Some(match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min", secs / 60),
        3600..=86_399 => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
        _ => format!("{} d {} h", secs / 86_400, secs % 86_400 / 3600),
    })
}

/// `1.46 1.30 0.72 1/1268 1400001` -> `1.46 1.30 0.72` (1, 5 and 15 minutes).
pub fn parse_load(text: &str) -> Option<String> {
    let f: Vec<&str> = text.split_whitespace().take(3).collect();
    (f.len() == 3 && f.iter().all(|x| x.parse::<f64>().is_ok())).then(|| f.join(" "))
}

/// From `/proc/meminfo`: `23 GB free of 31 GB` (MemAvailable of MemTotal), in binary gigabytes as the kernel counts.
pub fn parse_meminfo(text: &str) -> Option<String> {
    let kb = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.trim_start_matches(':').split_whitespace().next()?.parse::<u64>().ok());
    let (total, avail) = (kb("MemTotal")?, kb("MemAvailable")?);
    if total == 0 {
        return None;
    }
    let gb = |k: u64| (k as f64 / 1_048_576.0).round() as u64;
    Some(format!("{} GB free of {} GB", gb(avail.min(total)), gb(total)))
}

/// The newest warnings, one line each, clipped, at most `n` distinct lines; blank lines dropped and a line that repeats is
/// shown once with its count (`... (x5)`), in the position of its latest occurrence. Input is `journalctl -p warning -o cat`.
pub fn parse_journal(text: &str, n: usize) -> Vec<String> {
    let clip = |l: &str| if l.chars().count() > 80 { format!("{}\u{2026}", l.chars().take(79).collect::<String>()) } else { l.to_string() };
    let mut order: Vec<(String, usize)> = Vec::new();
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let l = clip(l);
        // Move a repeated line to the end (its latest position) with the count raised.
        let count = order.iter().position(|(x, _)| *x == l).map(|i| order.remove(i).1).unwrap_or(0) + 1;
        order.push((l, count));
    }
    let skip = order.len().saturating_sub(n);
    order.drain(..skip);
    order.into_iter().map(|(l, c)| if c > 1 { format!("{l} (x{c})") } else { l }).collect()
}

/// `received 1.2 GB, sent 340 MB (since the connection came up)`, or `unknown`.
pub fn traffic_text(t: Option<(u64, u64)>) -> String {
    match t {
        Some((rx, tx)) => format!("received {}, sent {}", crate::storagefacts::human(rx), crate::storagefacts::human(tx)),
        None => "unknown".into(),
    }
}

/// The recent journal warnings (this boot) for a support report: up to `n` lines, each clipped.
pub fn journal_text(n: usize) -> String {
    let n = n.to_string();
    let j = Command::new("journalctl").args(["-b", "-p", "warning", "-n", &n, "--no-pager", "-o", "short"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    if j.trim().is_empty() { "(the journal could not be read or is empty)\n".to_string() } else { j }
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// Everything, as `label  value` lines for the list. Unknowns say "unknown" rather than disappearing.
pub fn lines(host: &str, version: &str, ip: Option<&str>, output: &str, caps: &leanback::decode::Caps, traffic: Option<(u64, u64)>) -> Vec<String> {
    let unknown = || "unknown".to_string();
    let mut out = vec![
        format!("Version  {version}"),
        format!("Name  {}", if host.trim().is_empty() { "unknown" } else { host }),
        format!("Up for  {}", parse_uptime(&read("/proc/uptime")).unwrap_or_else(unknown)),
        format!("Load  {}", parse_load(&read("/proc/loadavg")).unwrap_or_else(unknown)),
        format!("Memory  {}", parse_meminfo(&read("/proc/meminfo")).unwrap_or_else(unknown)),
        format!("Address  {}", ip.unwrap_or("none")),
        format!("Network traffic  {}", traffic_text(traffic)),
        format!("Audio output  {output}"),
        format!("Video decoding  {}", leanback::decode::summary(caps).trim_start_matches("Hardware decoding: ")),
        format!("Largest picture  {}p", leanback::decode::max_height(caps)),
    ];
    // What to do about it, only when there is something to do.
    if let Some(advice) = leanback::decode::advice(caps) {
        out.push(format!("Advice  {advice}"));
    }
    let j = Command::new("journalctl").args(["-b", "-p", "warning", "-n", "30", "--no-pager", "-o", "cat"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let w = parse_journal(&j, 6);
    out.push(if w.is_empty() { "Warnings  none since start".to_string() } else { "Latest warnings".to_string() });
    out.extend(w.into_iter().map(|l| format!("  {l}")));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_proc_files_read_naturally() {
        assert_eq!(parse_uptime("315985.19 1005028.94\n").as_deref(), Some("3 d 15 h"));
        assert_eq!(parse_uptime("45.5 0.0").as_deref(), Some("45 s"));
        assert_eq!(parse_uptime("2700.0 1.0").as_deref(), Some("45 min"));
        assert_eq!(parse_uptime("7500 1").as_deref(), Some("2 h 5 min"));
        assert_eq!(parse_load("1.46 1.30 0.72 1/1268 1400001\n").as_deref(), Some("1.46 1.30 0.72"));
        let mem = "MemTotal:       32727248 kB\nMemFree:         2264704 kB\nMemAvailable:   24057608 kB\n";
        assert_eq!(parse_meminfo(mem).as_deref(), Some("23 GB free of 31 GB"));
    }

    #[test]
    fn junk_gives_none_and_never_panics() {
        for junk in ["", "abc", "-5 x"] {
            let _ = parse_uptime(junk);
        }
        assert_eq!(parse_uptime(""), None);
        assert_eq!(parse_load("1 2"), None);
        assert_eq!(parse_load("a b c"), None);
        assert_eq!(parse_meminfo("MemTotal: 0 kB\nMemAvailable: 0 kB"), None);
        assert_eq!(parse_meminfo("MemTotal: 100 kB"), None, "needs both keys");
        assert_eq!(parse_meminfo("MemTotal: 1024 kB\nMemAvailable: 99999 kB").as_deref(), Some("0 GB free of 0 GB"), "free never exceeds total");
    }

    #[test]
    fn the_journal_tail_is_the_newest_few_clipped_with_blanks_dropped() {
        let j = format!("old1\n\nold2\n   \nnew1\nnew2\nnew3\n{}\n", "x".repeat(200));
        let t = parse_journal(&j, 3);
        assert_eq!(t.len(), 3);
        assert_eq!(&t[..2], ["new2", "new3"]);
        assert!(t[2].ends_with('\u{2026}') && t[2].chars().count() <= 80);
        assert!(parse_journal("", 5).is_empty());
        // Repeats collapse into one line with a count, at the position of the latest occurrence.
        assert_eq!(parse_journal("a\nb\na\na\nc\n", 5), ["b", "a (x3)", "c"]);
        assert_eq!(parse_journal("same\nsame\nsame\nsame\nsame\n", 6), ["same (x5)"]);
        assert_eq!(parse_journal("a\nb\nc\nd\n", 2), ["c", "d"], "the limit counts distinct lines");
    }

    #[test]
    fn lines_always_has_the_basic_facts_even_with_nothing_available() {
        let none = leanback::decode::Caps { h264_hw: false, hevc_hw: false, av1_hw: false, intel_gpu: false, media_driver: false };
        let l = lines("tv", "2026.0.0", None, "Default output", &none, None);
        assert_eq!(l[0], "Version  2026.0.0");
        assert!(l.iter().any(|x| x.starts_with("Address  none")));
        assert!(lines("", "1", None, "x", &none, None).iter().any(|x| x == "Name  unknown"), "a blank name says unknown");
        assert!(l.iter().any(|x| x.starts_with("Up for  ")) && l.iter().any(|x| x.starts_with("Memory  ")));
        assert!(l.iter().any(|x| x.starts_with("Warnings") || x.starts_with("Latest warnings")));
        // Software only: says so, caps the picture, and gives the advice.
        assert!(l.contains(&"Video decoding  Video decodes in software (no hardware decoder)".to_string()), "{l:?}");
        assert!(l.contains(&"Largest picture  720p".to_string()) && l.iter().any(|x| x.starts_with("Advice  ")));
        // With hardware decode there is nothing to advise.
        let hw = leanback::decode::Caps { h264_hw: true, hevc_hw: true, av1_hw: false, intel_gpu: true, media_driver: true };
        let l = lines("tv", "1", None, "x", &hw, Some((1_200_000_000, 340_000_000)));
        assert!(l.contains(&"Video decoding  H.264, HEVC".to_string()) && l.contains(&"Largest picture  2160p".to_string()), "{l:?}");
        assert!(!l.iter().any(|x| x.starts_with("Advice")));
        assert!(l.contains(&"Network traffic  received 1.2 GB, sent 340 MB".to_string()), "{l:?}");
        assert_eq!(traffic_text(None), "unknown");
    }
}
