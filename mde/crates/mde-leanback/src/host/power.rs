//! The power actions behind the leave prompt (W1146): Sleep, Restart, Power off. The commands are plain `systemctl`
//! calls: logind lets the active local user of a seat run them, so the TV session needs no privileges (R-T2).
//! A guard keeps a development run on a desktop from powering that desktop off: the commands only run in the set-top
//! session (`MDE_SESSION_PROFILE=settop`) or when `MDE_TV_ALLOW_POWER=1`; otherwise the host only says what it would do.

/// `power:<what>` -> the command, or None for anything else.
pub fn command_for(what: &str) -> Option<(&'static str, Vec<&'static str>)> {
    match what {
        "sleep" => Some(("systemctl", vec!["suspend"])),
        "restart" => Some(("systemctl", vec!["reboot"])),
        "poweroff" => Some(("systemctl", vec!["poweroff"])),
        _ => None,
    }
}

/// Whether the power commands may really run in this process.
pub fn allowed(profile: Option<&str>, allow_flag: Option<&str>) -> bool {
    profile == Some("settop") || allow_flag == Some("1")
}

/// What the viewer is told while it happens (or in a development run, what would have happened).
pub fn announcement(what: &str, really: bool) -> String {
    let verb = match what {
        "sleep" => "Going to sleep",
        "restart" => "Restarting",
        "poweroff" => "Powering off",
        _ => "Working",
    };
    if really {
        format!("{verb}\u{2026}")
    } else {
        format!("{verb} (not done: this is a development run, set MDE_TV_ALLOW_POWER=1 to allow it)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_choice_is_one_systemctl_call_and_nothing_else_is_accepted() {
        assert_eq!(command_for("sleep"), Some(("systemctl", vec!["suspend"])));
        assert_eq!(command_for("restart"), Some(("systemctl", vec!["reboot"])));
        assert_eq!(command_for("poweroff"), Some(("systemctl", vec!["poweroff"])));
        for bad in ["", "cancel", "poweroff; rm -rf /", "halt", "Sleep", "reboot"] {
            assert_eq!(command_for(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn power_only_runs_in_the_box_session_or_when_explicitly_allowed() {
        assert!(allowed(Some("settop"), None));
        assert!(allowed(None, Some("1")));
        assert!(!allowed(None, None), "a plain desktop run never powers the desktop off");
        assert!(!allowed(Some("workstation"), None));
        assert!(!allowed(None, Some("yes")), "only the exact flag counts");
    }

    #[test]
    fn a_development_run_says_it_did_not_do_it() {
        assert_eq!(announcement("poweroff", true), "Powering off\u{2026}");
        assert!(announcement("poweroff", false).contains("not done"));
        assert!(announcement("sleep", true).starts_with("Going to sleep"));
    }
}
