//! What the Settings rows that are not switches say, in place of "Not available yet": the real state when this box can read it
//! (USB drives, network shares, phones, sample rate) and a plain sentence about where to do it when it cannot. Pure and tested:
//! the readers take the text of the system files / commands, the window layer supplies it.

use crate::host::{storagefacts, usbexport};

/// USB drives, from `/proc/mounts` text: `None connected`, `STICK`, `2 drives: A, B`.
pub fn usb_line(proc_mounts: &str) -> String {
    let names: Vec<String> = usbexport::removable_mounts(proc_mounts).iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).collect();
    match names.len() {
        0 => "None connected".into(),
        1 => names[0].clone(),
        n => format!("{n} drives: {}", names.join(", ")),
    }
}

/// Network shares mounted now (SMB/CIFS, NFS, SSHFS), from `/proc/mounts` text.
pub fn shares_line(proc_mounts: &str) -> String {
    let shares: Vec<String> = proc_mounts
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (src, _mp, ty) = (f.next()?, f.next()?, f.next()?);
            matches!(ty, "cifs" | "smb3" | "nfs" | "nfs4" | "fuse.sshfs").then(|| src.replace("\\040", " "))
        })
        .collect();
    match shares.len() {
        0 => "None mounted".into(),
        1 => shares[0].clone(),
        n => format!("{n} mounted"),
    }
}

/// Paired phones, from `kdeconnect-cli -l` text: `None paired`, `1 paired`, `2 paired (1 nearby)`.
pub fn phones_line(list: &str) -> String {
    let devs = crate::kdeconnect::parse_list(list);
    let paired: Vec<_> = devs.iter().filter(|d| d.paired).collect();
    let near = paired.iter().filter(|d| d.reachable).count();
    match paired.len() {
        0 => "None paired".into(),
        n if near > 0 => format!("{n} paired ({near} nearby)"),
        n => format!("{n} paired"),
    }
}

/// The sound server's sample rate, from `pw-metadata -n settings 0` text: `Automatic` when nothing forces a rate, else `48 kHz`.
pub fn rate_line(metadata: &str) -> String {
    let value = |key: &str| metadata.lines().find(|l| l.contains(&format!("key:'{key}'"))).and_then(|l| l.split("value:'").nth(1)).and_then(|v| v.split('\'').next()).and_then(|v| v.parse::<u32>().ok());
    match value("clock.force-rate") {
        Some(r) if r > 0 => format!("{} kHz", storagefacts_khz(r)),
        _ => "Automatic".into(),
    }
}

fn storagefacts_khz(hz: u32) -> String {
    if hz % 1000 == 0 {
        format!("{}", hz / 1000)
    } else {
        format!("{:.1}", hz as f64 / 1000.0)
    }
}

/// Where to do what the row names, for the rows this box cannot (or should not) do itself.
pub fn reason(id: &str) -> &'static str {
    match id {
        "display.mode" => "Set by your TV: this box uses its preferred mode",
        "display.hdr" => "Follows your TV: turn HDR on in the TV's picture settings",
        "display.afr" => "Not supported by the video player",
        "display.overscan" => "Set on your TV: choose Just Scan or Screen Fit",
        "sound.bitperfect" => "In Music: Options, Bit-perfect",
        "sound.rate" => "Automatic",
        "sound.eq" => "In Music: Options, EQ",
        "accounts.add" => "Use Find servers on your network",
        "storage.smart" => "Choose Keep offline on an album, film or episode",
        "storage.format" => "Format drives on a computer: this box never erases a disk",
        "apps.mqtt" => "Needs your Home Assistant (MQTT) broker address",
        "remotes.phone_pair" => "Open KDE Connect on the phone and pair from there",
        "system.channel" => "Stable",
        _ => "Not available on this box",
    }
}

/// The line for a row: live where the box can read it, else the reason. `proc_mounts`, `kde_list` and `pw_settings` are the texts
/// of `/proc/mounts`, `kdeconnect-cli -l` and `pw-metadata -n settings 0` (empty when unreadable).
pub fn line_for(id: &str, proc_mounts: &str, kde_list: &str, pw_settings: &str) -> String {
    match id {
        "storage.usb" => usb_line(proc_mounts),
        "storage.shares" => shares_line(proc_mounts),
        "remotes.phones" => phones_line(kde_list),
        "sound.rate" if !pw_settings.is_empty() => rate_line(pw_settings),
        other => reason(other).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOUNTS: &str = "/dev/sda2 / ext4 rw 0 0\n/dev/sdb1 /run/media/leanback/STICK vfat rw 0 0\n//nas/media /mnt/media cifs rw 0 0\nnas:/export /mnt/e nfs4 rw 0 0\n";

    #[test]
    fn usb_and_shares_are_read_from_the_mount_table() {
        assert_eq!(usb_line(MOUNTS), "STICK");
        assert_eq!(usb_line("/dev/sda2 / ext4 rw 0 0\n"), "None connected");
        assert_eq!(shares_line(MOUNTS), "2 mounted");
        assert_eq!(shares_line("//nas/media /mnt cifs rw 0 0\n"), "//nas/media");
        assert_eq!(shares_line(""), "None mounted");
    }

    #[test]
    fn phones_count_paired_and_nearby() {
        let l = "- Pixel 7: abcd1234abcd1234 (paired and reachable)\n- Old phone: 99998888aaaabbbb (paired)\n- Stranger: 1111222233334444 (reachable)\n";
        assert_eq!(phones_line(l), "2 paired (1 nearby)");
        assert_eq!(phones_line(""), "None paired");
    }

    #[test]
    fn the_sample_rate_is_automatic_unless_one_is_forced() {
        assert_eq!(rate_line("update: id:0 key:'clock.force-rate' value:'96000' type:''\n"), "96 kHz");
        assert_eq!(rate_line("update: id:0 key:'clock.force-rate' value:'44100' type:''\n"), "44.1 kHz");
        assert_eq!(rate_line("update: id:0 key:'clock.force-rate' value:'0' type:''\n"), "Automatic");
        assert_eq!(rate_line(""), "Automatic");
    }

    #[test]
    fn every_row_that_is_not_live_has_its_own_sentence_never_not_available_yet() {
        for id in crate::host::settings_view::NOT_CONNECTED_YET {
            let t = line_for(id, "", "", "");
            assert!(!t.is_empty() && !t.contains("yet"), "{id}: {t}");
        }
    }
}

#[cfg(test)]
mod dump {
    /// `cargo test -p mde-leanback --lib dump_settings -- --ignored --nocapture`: every page, every row, with its value as shown.
    #[test]
    #[ignore]
    fn dump_settings() {
        use crate::settings::pages;
        let mut secs = pages::build(&pages::State::default());
        crate::host::settings_view::mark_unconnected(&mut secs);
        for s in &secs {
            println!("== {:?} ({} rows)", s.page, s.rows.len());
            for r in &s.rows {
                println!("   {:<28} {:<48} {}", r.id, r.label, r.value_text());
            }
        }
    }
}
