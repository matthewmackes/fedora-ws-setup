//! VPN for the Network page (W1150): the VPN connections NetworkManager knows (WireGuard and plugin VPNs), config files on a
//! USB drive that could be imported, and the arguments for the privileged helper. Parsing and file discovery are pure and
//! tested; nothing here changes the system (the helper does, and re-checks everything).

use crate::host::netfacts::fields;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vpn {
    pub name: String,
    pub active: bool,
}

/// From `nmcli -t -f NAME,TYPE,ACTIVE connection show`: the VPN connections (type `wireguard` or `vpn`), in the order given.
pub fn parse_connections(text: &str) -> Vec<Vpn> {
    text.lines()
        .filter_map(|l| {
            let f = fields(l);
            (f.len() >= 3 && !f[0].is_empty() && matches!(f[1].as_str(), "wireguard" | "vpn")).then(|| Vpn { name: f[0].clone(), active: f[2] == "yes" })
        })
        .collect()
}

pub fn list() -> Vec<Vpn> {
    Command::new("nmcli").args(["-t", "-f", "NAME,TYPE,ACTIVE", "connection", "show"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| parse_connections(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

/// One line for the list: `Work VPN   Connected` / `Off`.
pub fn label(v: &Vpn) -> String {
    format!("{}   {}", v.name, if v.active { "Connected" } else { "Off" })
}

/// Config files worth offering on the drives in `mounts`: `.conf` and `.ovpn` regular files of up to 64 KB, in the drive's top
/// folder or one folder down, hidden entries skipped, at most 30, sorted by path.
pub fn find_configs(mounts: &[PathBuf]) -> Vec<PathBuf> {
    fn visit(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
            if md.is_dir() && depth < 1 {
                visit(&p, depth + 1, out);
            } else if md.is_file() && md.len() > 0 && md.len() <= 64 * 1024 && matches!(p.extension().and_then(|x| x.to_str()), Some("conf") | Some("ovpn")) {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for m in mounts {
        visit(m, 0, &mut out);
    }
    out.sort();
    out.truncate(30);
    out
}

/// The text for a file in the import list: the path below the drive.
pub fn file_label(path: &Path, mounts: &[PathBuf]) -> String {
    mounts.iter().find_map(|m| path.strip_prefix(m).ok()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// `mde-privileged tv vpn-import <path>`.
pub fn import_args(path: &Path) -> Vec<String> {
    vec!["tv".into(), "vpn-import".into(), path.to_string_lossy().into_owned()]
}

/// `mde-privileged tv vpn-set up|down <name>`.
pub fn set_args(up: bool, name: &str) -> Vec<String> {
    vec!["tv".into(), "vpn-set".into(), if up { "up" } else { "down" }.into(), name.into()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_vpn_connections_are_listed_with_their_state() {
        let t = "Wired connection 1:802-3-ethernet:yes\nWork VPN:vpn:yes\nhome\\:wg:wireguard:no\nlo:loopback:yes\nBridge:bridge:no\n:wireguard:no\n";
        assert_eq!(parse_connections(t), vec![Vpn { name: "Work VPN".into(), active: true }, Vpn { name: "home:wg".into(), active: false }]);
        assert!(parse_connections("").is_empty() && parse_connections("junk").is_empty());
        assert_eq!(label(&Vpn { name: "wg0".into(), active: true }), "wg0   Connected");
        assert_eq!(label(&Vpn { name: "wg0".into(), active: false }), "wg0   Off");
    }

    #[test]
    fn config_files_are_found_on_the_drive_one_folder_deep_and_junk_is_left_out() {
        let d = std::env::temp_dir().join(format!("mde-tv-vpnfind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("vpn/deeper/more")).unwrap();
        std::fs::write(d.join("home.conf"), "[Interface]\n").unwrap();
        std::fs::write(d.join("vpn/work.ovpn"), "client\n").unwrap();
        std::fs::write(d.join("vpn/notes.txt"), "x").unwrap();
        std::fs::write(d.join("vpn/empty.conf"), "").unwrap();
        std::fs::write(d.join(".hidden.conf"), "x").unwrap();
        std::fs::write(d.join("vpn/deeper/too-deep.conf"), "x").unwrap();
        std::fs::write(d.join("huge.conf"), vec![b'x'; 70_000]).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", d.join("link.conf")).unwrap();
        let found = find_configs(&[d.clone()]);
        let names: Vec<String> = found.iter().map(|p| file_label(p, &[d.clone()])).collect();
        assert_eq!(names, ["home.conf", "vpn/work.ovpn"]);
        assert!(find_configs(&[d.join("nope")]).is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_helper_arguments_are_fixed_words_plus_the_path_or_name() {
        assert_eq!(import_args(Path::new("/media/b/wg0.conf")), ["tv", "vpn-import", "/media/b/wg0.conf"]);
        assert_eq!(set_args(true, "Work VPN"), ["tv", "vpn-set", "up", "Work VPN"]);
        assert_eq!(set_args(false, "wg0"), ["tv", "vpn-set", "down", "wg0"]);
    }
}
