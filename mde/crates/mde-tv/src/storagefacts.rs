//! What the Storage page shows (W1188): how full the media volume is, from `df`. Parsing is pure and fixture-tested.

use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub size: u64,
    pub used: u64,
    pub avail: u64,
}

/// From `df -B1 --output=size,used,avail <path>`: a header line and one data line of three byte counts.
pub fn parse_df(text: &str) -> Option<Usage> {
    let line = text.lines().skip(1).find(|l| !l.trim().is_empty())?;
    let n: Vec<u64> = line.split_whitespace().map(|f| f.parse().ok()).collect::<Option<_>>()?;
    match n.as_slice() {
        [size, used, avail] if *size > 0 => Some(Usage { size: *size, used: *used, avail: *avail }),
        _ => None,
    }
}

/// `1.5 TB`, `230 GB`, `4.0 GB`, `812 MB`: decimal units, as a TV spec sheet would say.
pub fn human(bytes: u64) -> String {
    const U: [(&str, f64); 4] = [("TB", 1e12), ("GB", 1e9), ("MB", 1e6), ("KB", 1e3)];
    for (name, size) in U {
        if bytes as f64 >= size {
            let v = bytes as f64 / size;
            return if v >= 100.0 { format!("{v:.0} {name}") } else { format!("{v:.1} {name}") };
        }
    }
    format!("{bytes} B")
}

/// The one line Settings shows: `230 GB used of 1.5 TB, 1.2 TB free (15 %)`.
pub fn summary(u: &Usage) -> String {
    format!("{} used of {}, {} free ({} %)", human(u.used), human(u.size), human(u.avail), (u.used as f64 * 100.0 / u.size as f64).round() as u64)
}

/// The summary for the volume holding `path`, or a plain "not available" when `df` cannot say.
pub fn read(path: &str) -> String {
    let out = Command::new("df").args(["-B1", "--output=size,used,avail", path]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success());
    out.and_then(|o| parse_df(&String::from_utf8_lossy(&o.stdout))).map(|u| summary(&u)).unwrap_or_else(|| "Not available".into())
}

/// The media volume (`/var/lib/mde-media`), or the root volume when there is no media folder (a development machine).
pub fn read_media_or_root() -> String {
    let m = read("/var/lib/mde-media");
    if m == "Not available" { read("/") } else { m }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn df_output_parses_and_reads_like_a_spec_sheet() {
        let u = parse_df("        1B-blocks          Used         Avail\n 1500000000000  230000000000 1270000000000\n").unwrap();
        assert_eq!(summary(&u), "230 GB used of 1.5 TB, 1.3 TB free (15 %)");
        assert_eq!(human(0), "0 B");
        assert_eq!(human(999), "999 B");
        assert_eq!(human(4_000_000_000), "4.0 GB");
        assert_eq!(human(812_000_000), "812 MB");
    }

    #[test]
    fn nonsense_gives_none_and_never_divides_by_zero() {
        for junk in ["", "header only\n", "h\n a b c\n", "h\n 0 0 0\n", "h\n 1 2\n", "h\n 1 2 3 4\n"] {
            assert_eq!(parse_df(junk), None, "{junk:?}");
        }
        assert_eq!(read("/definitely/not/a/path"), "Not available");
    }
}
