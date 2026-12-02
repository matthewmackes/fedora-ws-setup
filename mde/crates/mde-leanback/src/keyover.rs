//! Key overrides (W1127): how an app or a screen changes what a keyboard key does, without a copy of the
//! whole key map. Music used to carry its own `key_to_action` that re-decided a dozen keys (pages, `[` `]`,
//! space, remote colour keysyms); now it hands the shared map a small table.
//!
//! Keys are named by their GTK key name (`gdk::Key::name()`, e.g. `Page_Up`, `bracketright`), so this stays
//! headless and testable. An entry maps a key to an action, or to `None` to disable it.
//! Precedence at the window: the top screen's [`Screen::override_key`], then the app table, then the shared map.

use crate::Action;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeyOverrides {
    entries: Vec<(&'static str, Option<Action>)>,
}

impl KeyOverrides {
    pub fn new() -> Self {
        Self::default()
    }

    /// Map `name` to `action`; `None` makes the key do nothing. A later entry for the same key replaces it.
    pub fn with(mut self, name: &'static str, action: Option<Action>) -> Self {
        self.entries.retain(|(n, _)| *n != name);
        self.entries.push((name, action));
        self
    }

    /// `Some(Some(a))` = this action, `Some(None)` = disabled, `None` = not overridden (use the shared map).
    pub fn lookup(&self, name: &str) -> Option<Option<Action>> {
        self.entries.iter().find(|(n, _)| *n == name).map(|(_, a)| *a)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The screen's answer wins over the app table; either may be absent.
pub fn resolve(screen: Option<Option<Action>>, app: &KeyOverrides, name: &str) -> Option<Option<Action>> {
    screen.or_else(|| app.lookup(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_distinguishes_mapped_disabled_and_untouched() {
        let o = KeyOverrides::new().with("Page_Up", Some(Action::PageUp)).with("Home", None);
        assert_eq!(o.lookup("Page_Up"), Some(Some(Action::PageUp)));
        assert_eq!(o.lookup("Home"), Some(None));
        assert_eq!(o.lookup("Up"), None);
        assert!(!o.is_empty() && KeyOverrides::new().is_empty());
    }

    #[test]
    fn a_later_entry_replaces_an_earlier_one() {
        let o = KeyOverrides::new().with("space", Some(Action::Ok)).with("space", Some(Action::PlayPause));
        assert_eq!(o.lookup("space"), Some(Some(Action::PlayPause)));
        assert_eq!(o, KeyOverrides::new().with("space", Some(Action::PlayPause)));
    }

    #[test]
    fn the_screen_beats_the_app_table() {
        let app = KeyOverrides::new().with("space", Some(Action::PlayPause));
        assert_eq!(resolve(None, &app, "space"), Some(Some(Action::PlayPause)));
        assert_eq!(resolve(Some(Some(Action::Ok)), &app, "space"), Some(Some(Action::Ok)));
        assert_eq!(resolve(Some(None), &app, "space"), Some(None), "a screen can disable a key the app maps");
        assert_eq!(resolve(None, &app, "Up"), None);
    }
}
