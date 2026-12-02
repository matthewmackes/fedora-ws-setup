//! Save a support report to a USB drive (W1155). The report is the Diagnostics lines plus the recent journal. It is only ever
//! written to a removable-media mount point (`/run/media/<user>/<label>` or `/media/...`), into a new file whose name carries
//! the time (nothing is overwritten), and never anywhere else, whatever path is asked for.

use std::path::{Path, PathBuf};

/// Mount points under the removable-media directories, from `/proc/mounts` text. Octal escapes (`\040` for a space) are decoded.
pub fn removable_mounts(proc_mounts: &str) -> Vec<PathBuf> {
    let unescape = |s: &str| {
        let b = s.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'\\' && i + 3 < b.len() + 0 && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
                out.push(u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 4]).unwrap_or("0"), 8).unwrap_or(b'?'));
                i += 4;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    proc_mounts
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1).map(unescape))
        // `/run/media/<user>/<label>` (what the desktop's auto-mounter makes) or `/media/<name>`; not the directories above them.
        .filter(|m| !m.contains("..") && ((m.starts_with("/run/media/") && m.matches('/').count() >= 4) || (m.starts_with("/media/") && m.matches('/').count() >= 2)))
        .map(PathBuf::from)
        .collect()
}

/// Is `dir` one of the allowed removable mounts (so nothing can be written anywhere else)?
pub fn is_allowed_target(dir: &Path, mounts: &[PathBuf]) -> bool {
    mounts.iter().any(|m| m == dir)
}

/// `mde-tv-report-20261202-093015.txt` from Unix seconds (UTC, so the name needs no timezone database).
pub fn file_name(unix_secs: i64) -> String {
    let (days, rem) = (unix_secs.div_euclid(86_400), unix_secs.rem_euclid(86_400));
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("mde-tv-report-{y:04}{m:02}{d:02}-{:02}{:02}{:02}.txt", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Write `text` into a new file in `dir` (which must be an allowed mount). Never overwrites.
pub fn write_report(dir: &Path, mounts: &[PathBuf], text: &str, unix_secs: i64) -> Result<PathBuf, String> {
    use std::io::Write;
    if !is_allowed_target(dir, mounts) {
        return Err("That is not a USB drive".into());
    }
    let path = dir.join(file_name(unix_secs));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| format!("Could not write to the drive: {e}"))?;
    f.write_all(text.as_bytes()).map_err(|e| format!("Could not write to the drive: {e}"))?;
    f.sync_all().map_err(|e| e.to_string())?;
    Ok(path)
}

/// The mounts right now.
pub fn current_mounts() -> Vec<PathBuf> {
    removable_mounts(&std::fs::read_to_string("/proc/mounts").unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOUNTS: &str = "/dev/mapper/fedora-root / xfs rw 0 0\n/dev/sda2 /boot xfs rw 0 0\n/dev/sdb1 /run/media/leanback/USB\\040STICK vfat rw 0 0\n/dev/sdc1 /media/backup ext4 rw 0 0\ntmpfs /run/user/1001 tmpfs rw 0 0\n/dev/sdd1 /run/media/x/../../etc vfat rw 0 0\n/dev/sde1 /media vfat rw 0 0\n";

    #[test]
    fn only_removable_media_mounts_count_and_octal_escapes_are_decoded() {
        let m = removable_mounts(MOUNTS);
        assert_eq!(m, vec![PathBuf::from("/run/media/leanback/USB STICK"), PathBuf::from("/media/backup")]);
        assert!(removable_mounts("").is_empty());
        assert!(removable_mounts("/dev/x /run/media/leanback ext4 rw 0 0\n/dev/y /media ext4 rw 0 0\n").is_empty(), "the directories above the mounts are not mounts");
    }

    #[test]
    fn the_file_name_is_the_utc_time_and_known_dates_are_right() {
        assert_eq!(file_name(0), "mde-tv-report-19700101-000000.txt");
        assert_eq!(file_name(1_796_202_000), "mde-tv-report-20261202-090000.txt");
        assert_eq!(file_name(951_868_799), "mde-tv-report-20000229-235959.txt", "a leap day");
        assert_eq!(file_name(951_868_800), "mde-tv-report-20000301-000000.txt", "and the day after it");
        assert_eq!(file_name(1_709_251_199), "mde-tv-report-20240229-235959.txt");
    }

    #[test]
    fn a_report_goes_only_into_an_allowed_mount_and_never_over_an_existing_file() {
        let d = std::env::temp_dir().join(format!("mde-tv-usb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mounts = vec![d.clone()];
        let p = write_report(&d, &mounts, "hello", 1_796_202_000).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "hello");
        assert!(write_report(&d, &mounts, "again", 1_796_202_000).is_err(), "the same second: refuses to overwrite");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "hello");
        assert_eq!(write_report(Path::new("/tmp"), &mounts, "x", 1).unwrap_err(), "That is not a USB drive");
        assert!(write_report(&d.join("sub/.."), &mounts, "x", 2).is_err(), "a path that is not exactly a mount is refused");
        let _ = std::fs::remove_dir_all(d);
    }
}
