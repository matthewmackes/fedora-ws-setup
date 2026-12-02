//! The OS-update commands (W1152): what to run for "check for updates", "download and stage", "apply at the next
//! reboot", and how to read the answers. Written against the real `dnf5` on Fedora 44 (checked on the test box):
//!
//! * `dnf5 check-upgrade` exits **100** when upgrades exist (0 = none, anything else = failure), and prints an
//!   `Upgrades` section of `name.arch  version  repo` rows.
//! * `dnf5 upgrade --offline` downloads and stores the transaction; `dnf5 offline reboot` applies it at the next boot
//!   (the Plymouth update splash shows progress); `dnf5 offline status` / `clean` inspect and cancel it.
//!
//! Pure: this builds commands and parses text; the host runs them (through the privileged helper, W1149).

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub arch: String,
    pub version: String,
    pub repo: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    UpToDate,
    Available(Vec<Package>),
    /// dnf failed (no network, repository down): one line for the viewer.
    Failed(String),
}

const ARCHES: [&str; 5] = ["x86_64", "noarch", "i686", "aarch64", "src"];

pub fn check_command() -> (&'static str, Vec<&'static str>) {
    ("dnf5", vec!["check-upgrade"])
}

pub fn stage_command() -> (&'static str, Vec<&'static str>) {
    ("dnf5", vec!["upgrade", "-y", "--offline"])
}

pub fn reboot_command() -> (&'static str, Vec<&'static str>) {
    ("dnf5", vec!["offline", "reboot", "-y"])
}

pub fn clean_command() -> (&'static str, Vec<&'static str>) {
    ("dnf5", vec!["offline", "clean"])
}

pub fn status_command() -> (&'static str, Vec<&'static str>) {
    ("dnf5", vec!["offline", "status"])
}

/// One `name.arch  version  repo` row, or None for anything else.
fn parse_row(line: &str) -> Option<Package> {
    let mut it = line.split_whitespace();
    let (na, version, repo) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() {
        return None;
    }
    let (name, arch) = na.rsplit_once('.')?;
    ARCHES.contains(&arch).then(|| Package { name: name.to_string(), arch: arch.to_string(), version: version.to_string(), repo: repo.to_string() })
}

/// Read what `dnf5 check-upgrade` said. `exit_code` decides the outcome; the text supplies the packages.
pub fn parse_check(output: &str, exit_code: i32) -> Check {
    match exit_code {
        0 => Check::UpToDate,
        100 => {
            let mut in_upgrades = false;
            let mut pkgs = Vec::new();
            for line in output.lines() {
                let t = line.trim();
                if t == "Upgrades" {
                    in_upgrades = true;
                    continue;
                }
                if !in_upgrades || t.is_empty() {
                    continue;
                }
                match parse_row(t) {
                    Some(p) => pkgs.push(p),
                    // Another section ("Obsoleting packages", ...) begins: the upgrades are done.
                    None => break,
                }
            }
            // Exit 100 with no readable rows is still "something is available": never report up to date.
            if pkgs.is_empty() {
                Check::Failed("Updates are available but the list could not be read.".into())
            } else {
                Check::Available(pkgs)
            }
        }
        _ => {
            let reason = output.lines().map(str::trim).rev().find(|l| !l.is_empty() && !l.starts_with("Updating and loading") && !l.starts_with("Repositories loaded")).unwrap_or("dnf failed");
            Check::Failed(format!("Could not check for updates: {reason}"))
        }
    }
}

/// `No offline transaction is stored.` means nothing is staged.
pub fn offline_staged(status_output: &str) -> bool {
    !status_output.contains("No offline transaction is stored")
}

/// A sentence for the Updates page: how many, and whether the kernel or firmware is among them.
pub fn summary(pkgs: &[Package]) -> String {
    let n = pkgs.len();
    let kernel = pkgs.iter().any(|p| p.name == "kernel" || p.name == "kernel-core");
    let firmware = pkgs.iter().any(|p| p.name.ends_with("-firmware") || p.name.ends_with("-ucode-firmware"));
    let mut s = format!("{n} update{} ready", if n == 1 { "" } else { "s" });
    match (kernel, firmware) {
        (true, true) => s.push_str(", including a new kernel and firmware"),
        (true, false) => s.push_str(", including a new kernel"),
        (false, true) => s.push_str(", including firmware"),
        _ => {}
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    // A real excerpt of `dnf5 check-upgrade` on Fedora 44.
    const REAL: &str = "Updating and loading repositories:\n\
Last metadata expiration check: 0:12:38 ago on 2026-12-02 01:56:50.\n\
Repositories loaded.\n\
Upgrades\n\
PackageKit.x86_64                         1.4.1-2.fc44                           updates\n\
amd-gpu-firmware.noarch                   20261124-1.fc44                        updates\n\
kernel.x86_64                             7.2.9-200.fc44                         updates\n\
vim-enhanced.x86_64                       2:9.2.1302-3.fc44                      updates\n";

    #[test]
    fn the_exit_code_decides_and_rows_become_packages() {
        assert_eq!(parse_check("anything", 0), Check::UpToDate);
        match parse_check(REAL, 100) {
            Check::Available(p) => {
                assert_eq!(p.len(), 4);
                assert_eq!(p[0], Package { name: "PackageKit".into(), arch: "x86_64".into(), version: "1.4.1-2.fc44".into(), repo: "updates".into() });
                assert_eq!(p[3].version, "2:9.2.1302-3.fc44", "an epoch stays part of the version");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn exit_100_with_nothing_readable_is_never_reported_as_up_to_date() {
        assert!(matches!(parse_check("garbage\n", 100), Check::Failed(m) if m.contains("could not be read")));
        assert!(matches!(parse_check("Upgrades\n", 100), Check::Failed(_)));
    }

    #[test]
    fn another_section_after_the_upgrades_ends_the_list() {
        let out = format!("{REAL}\nObsoleting packages\nold.x86_64   1.0   updates\n");
        match parse_check(&out, 100) {
            Check::Available(p) => assert_eq!(p.len(), 4, "nothing from the next section"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_failure_gives_one_readable_line_not_the_whole_dump() {
        let out = "Updating and loading repositories:\nFailed to download metadata for repo \"updates\": Cannot download repomd.xml\n";
        assert_eq!(parse_check(out, 1), Check::Failed("Could not check for updates: Failed to download metadata for repo \"updates\": Cannot download repomd.xml".into()));
        assert!(matches!(parse_check("", 1), Check::Failed(m) if m.contains("dnf failed")));
    }

    #[test]
    fn the_summary_names_the_count_and_a_new_kernel_or_firmware() {
        let all = match parse_check(REAL, 100) {
            Check::Available(p) => p,
            _ => unreachable!(),
        };
        assert_eq!(summary(&all), "4 updates ready, including a new kernel and firmware");
        assert_eq!(summary(&all[..1]), "1 update ready");
        assert_eq!(summary(&all[1..2]), "1 update ready, including firmware");
        assert_eq!(summary(&all[2..3]), "1 update ready, including a new kernel");
    }

    #[test]
    fn offline_status_and_the_commands_are_what_dnf5_documents() {
        assert!(!offline_staged("No offline transaction is stored.\n"));
        assert!(offline_staged("An offline transaction is stored.\n"));
        assert_eq!(stage_command().1, ["upgrade", "-y", "--offline"]);
        assert_eq!(reboot_command().1, ["offline", "reboot", "-y"]);
        assert_eq!(check_command(), ("dnf5", vec!["check-upgrade"]));
        assert_eq!((clean_command().1, status_command().1), (vec!["offline", "clean"], vec!["offline", "status"]));
    }

    /// Run with `MDE_TV_DNF_CAPTURE=<file>` holding a full real `dnf5 check-upgrade` output (the exit code 100 case);
    /// skipped otherwise.
    #[test]
    fn a_full_real_capture_parses_to_the_same_count_as_grep() {
        let Ok(path) = std::env::var("MDE_TV_DNF_CAPTURE") else { return };
        let text = std::fs::read_to_string(&path).unwrap();
        // Independent of the parser: a dnf5 capture is 3 header lines + the `Upgrades` line + one row per package.
        let expected = text.lines().filter(|l| !l.trim().is_empty()).count() - 4;
        match parse_check(&text, 100) {
            Check::Available(p) => assert_eq!(p.len(), expected, "{expected} rows in the capture"),
            other => panic!("{other:?}"),
        }
    }
}
