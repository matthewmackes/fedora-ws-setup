//! The options panel (OK-long / Menu, R3). Every colour-key action also lives here (R2).

use ::leanback::focus::Dir;
use ::leanback::screen::{Legend, Route, Screen};
use ::leanback::{Action, Effect};

#[derive(Debug, Clone, PartialEq)]
pub struct OptionItem {
    pub label: String,
    pub effect: Effect,
}

impl OptionItem {
    pub fn new(label: impl Into<String>, effect: Effect) -> Self {
        Self { label: label.into(), effect }
    }
}

/// Four colour-key slots; `legend()` and `options()` are both derived from this so they cannot drift.
#[derive(Debug, Clone, Default)]
pub struct ColourKeys {
    pub red: Option<OptionItem>,
    pub green: Option<OptionItem>,
    pub yellow: Option<OptionItem>,
    pub blue: Option<OptionItem>,
}

impl ColourKeys {
    pub fn legend(&self) -> Legend {
        let l = |o: &Option<OptionItem>| o.as_ref().map(|i| i.label.clone());
        Legend { red: l(&self.red), green: l(&self.green), yellow: l(&self.yellow), blue: l(&self.blue) }
    }

    pub fn item(&self, a: Action) -> Option<&OptionItem> {
        match a {
            Action::Red => self.red.as_ref(),
            Action::Green => self.green.as_ref(),
            Action::Yellow => self.yellow.as_ref(),
            Action::Blue => self.blue.as_ref(),
            _ => None,
        }
    }

    pub fn all(&self) -> Vec<OptionItem> {
        [&self.red, &self.green, &self.yellow, &self.blue].into_iter().flatten().cloned().collect()
    }
}

/// Sent by the options screen when an entry is chosen; the controller closes the panel.
pub const CLOSE: &str = "options:close";

pub struct OptionsScreen {
    items: Vec<OptionItem>,
    cursor: usize,
}

impl OptionsScreen {
    pub fn new(items: Vec<OptionItem>) -> Self {
        Self { items, cursor: 0 }
    }

    pub fn items(&self) -> &[OptionItem] {
        &self.items
    }
}

impl Screen for OptionsScreen {
    fn route(&self) -> Route {
        Route::Options
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        match action {
            Action::Up if self.cursor > 0 => self.cursor -= 1,
            Action::Down if self.cursor + 1 < self.items.len() => self.cursor += 1,
            Action::Ok => {
                if let Some(item) = self.items.get(self.cursor) {
                    return vec![Effect::Custom(CLOSE.into()), item.effect.clone()];
                }
            }
            a => {
                if let Some(e) = super::keys::global(a).filter(|e| matches!(e, Effect::VolumeStep(_) | Effect::VolumeMute)) {
                    return vec![e];
                }
                let _ = Dir::from_action(a);
            }
        }
        vec![]
    }

    fn focused(&self) -> Option<u32> {
        (!self.items.is_empty()).then_some(self.cursor as u32)
    }
}

/// How many option rows fit on a 720p screen with the title; longer menus scroll with the focus.
pub const MAX_ROWS: usize = 10;

/// The rows to show out of `len`, keeping `focus` inside the window (centred when it can be).
pub fn window(len: usize, focus: usize, max: usize) -> std::ops::Range<usize> {
    if len <= max {
        return 0..len;
    }
    let start = focus.saturating_sub(max / 2).min(len - max);
    start..start + max
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::leanback::testkit::Harness;

    #[test]
    fn choosing_an_option_closes_the_panel_and_runs_it_and_colour_keys_derive_legend_and_options() {
        // Merged from `choosing_an_option_closes_the_panel_and_runs_it` and `colour_keys_derive_legend_and_options`; each runs in its own closure.
        (|| {
        let mut h = Harness::new(Box::new(OptionsScreen::new(vec![
            OptionItem::new("Shuffle", Effect::Custom("shuffle".into())),
            OptionItem::new("Like", Effect::Custom("like".into())),
        ])));
        h.run("Down Ok");
        assert!(h.took(&Effect::Custom(CLOSE.into())));
        assert!(h.took(&Effect::Custom("like".into())));
        assert_eq!(h.focused(), Some(1));
    })();
        (|| {
        let k = ColourKeys { red: Some(OptionItem::new("A", Effect::OpenSearch)), blue: Some(OptionItem::new("B", Effect::Pop)), ..Default::default() };
        assert_eq!(k.legend().red.as_deref(), Some("A"));
        assert_eq!(k.legend().green, None);
        assert_eq!(k.all().len(), 2);
    })();
    }

    #[test]
    fn a_long_menu_shows_a_window_that_follows_the_focus_and_a_short_one_shows_everything() {
        assert_eq!(window(5, 3, 10), 0..5);
        assert_eq!(window(16, 0, 10), 0..10);
        assert_eq!(window(16, 8, 10), 3..13);
        assert_eq!(window(16, 15, 10), 6..16, "the last item is shown at the bottom");
        for focus in 0..16 {
            let w = window(16, focus, 10);
            assert!(w.contains(&focus) && w.len() == 10, "{focus}: {w:?}");
        }
    }
}
