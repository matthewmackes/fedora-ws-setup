//! The Settings screen of the box (W1148 and the page tasks): real system facts in, the tested page rows and shell in
//! the middle, a plain view model and effect mapping out. Pure except [`read_facts`], which reads two files.
//!
//! Only rows that are connected to something real do anything yet: Sleep, Restart and Power off. Every other row shows
//! its value and answers "not connected yet" instead of pretending, so nothing on the screen lies.

use leanback::settings::pages::State;
use leanback::settings::{Page, Shell};
use leanback::Screen;

/// What the box knows about itself right now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Facts {
    pub hostname: String,
    pub version: String,
    /// `Area/City`, or empty when unknown.
    pub timezone: String,
    pub update_available: Option<String>,
}

/// Read what can be read cheaply and safely: the host name and the time zone link. Anything missing stays empty.
pub fn read_facts() -> Facts {
    let hostname = std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()).unwrap_or_default();
    let timezone = std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| p.to_string_lossy().split("zoneinfo/").nth(1).map(str::to_string))
        .unwrap_or_default();
    Facts { hostname, version: env!("CARGO_PKG_VERSION").to_string(), timezone, update_available: None }
}

pub fn state_from(f: &Facts) -> State {
    State {
        hostname: if f.hostname.is_empty() { "mde-tv".into() } else { f.hostname.clone() },
        version: format!("{} {}", leanback::identity::NAME, f.version),
        timezone: if f.timezone.is_empty() { "auto".into() } else { f.timezone.clone() },
        update_available: f.update_available.clone(),
        ..State::default()
    }
}

/// What the window layer does with a `settings:<what>:<row id>` effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Do {
    /// A `power:` effect the window already knows how to run.
    Power(&'static str),
    /// Nothing is connected to this row yet; the string is what to tell the viewer.
    NotConnected(String),
    /// The viewer must enter the PIN first.
    AskPin,
}

pub fn action_for(effect: &str) -> Option<Do> {
    let rest = effect.strip_prefix("settings:")?;
    let (what, id) = rest.split_once(':')?;
    Some(match (what, id) {
        ("ask-pin", _) => Do::AskPin,
        ("run", "system.sleep") => Do::Power("sleep"),
        ("run", "system.restart") => Do::Power("restart"),
        ("run", "system.poweroff") => Do::Power("poweroff"),
        (_, id) => Do::NotConnected(format!("{} is not connected yet", label_for(id))),
    })
}

/// A readable name for a row id, for the "not connected yet" message (`sound.rate` -> `Sound`).
fn label_for(id: &str) -> String {
    let area = id.split('.').next().unwrap_or(id);
    match area {
        "network" => "Network",
        "display" => "Display",
        "sound" => "Sound",
        "accounts" => "Accounts",
        "system" => "That system action",
        "remotes" => "Remotes",
        "apps" => "Apps",
        "storage" => "Storage",
        "privacy" => "Privacy and security",
        _ => "That setting",
    }
    .to_string()
}

/// Everything the window needs to draw Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub categories: Vec<String>,
    pub category: usize,
    /// (label, value) of the focused category's rows.
    pub rows: Vec<(String, String)>,
    pub row: usize,
    pub in_rows: bool,
}

pub fn view(shell: &Shell) -> View {
    let sections = shell.sections();
    View {
        categories: sections.iter().map(|s| s.page.category().to_string()).collect(),
        category: shell.category(),
        rows: sections.get(shell.category()).map(|s| s.rows.iter().map(|r| (r.label.clone(), r.value_text())).collect()).unwrap_or_default(),
        row: shell.row_index(),
        in_rows: shell.in_rows(),
    }
}

/// True when `s` is the Settings screen (so the window draws the Settings view).
pub fn is_settings(s: &dyn Screen) -> bool {
    s.route() == leanback::screen::Route::Settings
}

pub fn page_label(p: Page) -> &'static str {
    p.label()
}

#[cfg(test)]
mod tests {
    use super::*;
    use leanback::action::Action;
    use leanback::settings::{pages, PinGate};

    fn shell() -> Shell {
        Shell::new(pages::build(&state_from(&Facts { hostname: "MDE-TV-LIVINGROOM".into(), version: "2026.0.0".into(), timezone: "America/New_York".into(), update_available: None })), PinGate::new(None))
    }

    #[test]
    fn the_state_carries_the_real_facts_and_falls_back_when_unknown() {
        let s = state_from(&Facts { hostname: "MDE-TV-LIVINGROOM".into(), version: "2026.0.0".into(), timezone: "America/New_York".into(), update_available: Some("2026.1".into()) });
        assert_eq!((s.hostname.as_str(), s.timezone.as_str(), s.version.as_str()), ("MDE-TV-LIVINGROOM", "America/New_York", "MDE TV 2026.0.0"));
        assert_eq!(s.update_available.as_deref(), Some("2026.1"));
        let empty = state_from(&Facts::default());
        assert_eq!((empty.hostname.as_str(), empty.timezone.as_str()), ("mde-tv", "auto"));
    }

    #[test]
    fn the_view_lists_the_nine_categories_and_the_focused_pages_rows_with_values() {
        let v = view(&shell());
        assert_eq!(v.categories, leanback::settings::page::CATEGORIES);
        assert_eq!((v.category, v.in_rows), (0, false));
        assert!(v.rows.iter().any(|(l, _)| l == "Wi-Fi"), "Network page first");
        // Move to System and look at a real fact.
        let mut sh = shell();
        for _ in 0..4 {
            sh.handle(Action::Down, 0);
        }
        let v = view(&sh);
        assert_eq!(v.categories[v.category], "System");
        assert!(v.rows.iter().any(|(l, val)| l == "Name of this TV" && val == "MDE-TV-LIVINGROOM"));
        assert!(v.rows.iter().any(|(l, val)| l == "Time zone" && val == "America/New_York"));
    }

    #[test]
    fn only_the_three_power_rows_are_connected_everything_else_says_so() {
        assert_eq!(action_for("settings:run:system.sleep"), Some(Do::Power("sleep")));
        assert_eq!(action_for("settings:run:system.restart"), Some(Do::Power("restart")));
        assert_eq!(action_for("settings:run:system.poweroff"), Some(Do::Power("poweroff")));
        assert_eq!(action_for("settings:changed:sound.rate"), Some(Do::NotConnected("Sound is not connected yet".into())));
        assert_eq!(action_for("settings:run:network.join"), Some(Do::NotConnected("Network is not connected yet".into())));
        assert_eq!(action_for("settings:edit:system.hostname"), Some(Do::NotConnected("That system action is not connected yet".into())));
        assert_eq!(action_for("settings:ask-pin:privacy.ssh"), Some(Do::AskPin));
        for not_settings in ["power:sleep", "launch:video", "", "settings", "settings:run"] {
            assert_eq!(action_for(not_settings), None, "{not_settings:?}");
        }
    }

    #[test]
    fn driving_the_shell_with_keys_reaches_the_power_effect() {
        let mut sh = shell();
        for _ in 0..4 {
            sh.handle(Action::Down, 0); // System
        }
        sh.handle(Action::Right, 0); // into its rows
        // Walk down to "Sleep".
        let mut found = false;
        for _ in 0..20 {
            if sh.focused_row().map(|r| r.id.as_str()) == Some("system.sleep") {
                found = true;
                break;
            }
            sh.handle(Action::Down, 0);
        }
        assert!(found, "Sleep is reachable with the D-pad");
        let fx = sh.handle(Action::Ok, 1);
        assert_eq!(fx, vec![leanback::screen::Effect::Custom("settings:run:system.sleep".into())]);
        assert_eq!(action_for("settings:run:system.sleep"), Some(Do::Power("sleep")));
    }

    #[test]
    fn read_facts_never_panics_and_is_filled_in_where_the_machine_has_the_files() {
        let f = read_facts();
        assert!(!f.version.is_empty());
        // Whatever this machine has, the state builder produces something displayable.
        let s = state_from(&f);
        assert!(!s.hostname.is_empty() && !s.timezone.is_empty());
    }
}
