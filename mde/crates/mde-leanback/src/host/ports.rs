//! Privacy → Open network ports: read and toggle the two firewall services the TV may open (SSH, KDE Connect).

use std::process::Command;

pub fn nice_name(svc: &str) -> &'static str {
    match svc {
        "ssh" => "SSH",
        "kdeconnect" => "KDE Connect",
        _ => "Port",
    }
}

pub fn label(svc: &str, open: bool) -> String {
    format!("{}   {}", nice_name(svc), if open { "Open" } else { "Closed" })
}

/// Is the named service open in the mde-tv firewall zone? Missing helper → closed.
pub fn is_open(svc: &str) -> bool {
    if cfg!(test) {
        return false;
    }
    Command::new("/usr/bin/mde-tv-firewall")
        .args(["status", svc])
        .output()
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "open")
        .unwrap_or(false)
}

/// Arguments for `mde-privileged tv firewall open|close <svc>`.
pub fn set_args(open: bool, svc: &str) -> Vec<String> {
    vec!["tv".into(), "firewall".into(), if open { "open" } else { "close" }.into(), svc.into()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_args_name_the_service_and_the_action() {
        assert_eq!(label("ssh", true), "SSH   Open");
        assert_eq!(label("kdeconnect", false), "KDE Connect   Closed");
        assert_eq!(set_args(true, "ssh"), ["tv", "firewall", "open", "ssh"]);
        assert_eq!(set_args(false, "kdeconnect"), ["tv", "firewall", "close", "kdeconnect"]);
        assert!(!is_open("ssh"), "tests never call the real firewall");
    }
}
