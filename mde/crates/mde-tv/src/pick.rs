//! A plain pick-list screen: Up/Down move, OK emits `pick:<index>`, Back (handled by the navigator) closes it. Used for
//! the Wi-Fi networks; any list the host wants the viewer to choose from can reuse it.

use leanback::{Action, Effect, Route, Screen};

pub struct PickScreen {
    route: &'static str,
    items: Vec<String>,
    index: usize,
}

impl PickScreen {
    pub fn new(route: &'static str, items: Vec<String>) -> Self {
        Self { route, items, index: 0 }
    }

    pub fn items(&self) -> &[String] {
        &self.items
    }

    pub fn index(&self) -> usize {
        self.index
    }
}

impl Screen for PickScreen {
    fn route(&self) -> Route {
        Route::Other(self.route.into())
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        let last = self.items.len().saturating_sub(1);
        match action {
            Action::Up => self.index = self.index.saturating_sub(1),
            Action::Down => self.index = (self.index + 1).min(last),
            Action::PageUp => self.index = self.index.saturating_sub(5),
            Action::PageDown => self.index = (self.index + 5).min(last),
            Action::Ok if !self.items.is_empty() => return vec![Effect::Custom(format!("pick:{}", self.index))],
            _ => {}
        }
        Vec::new()
    }

    fn focused(&self) -> Option<u32> {
        Some(self.index as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_move_and_clamp_and_ok_names_the_chosen_index() {
        let mut p = PickScreen::new("tv.wifi", (0..8).map(|i| format!("n{i}")).collect());
        p.handle(Action::Up, 0);
        assert_eq!(p.index(), 0);
        p.handle(Action::Down, 0);
        assert_eq!(p.handle(Action::Ok, 0), vec![Effect::Custom("pick:1".into())]);
        p.handle(Action::PageDown, 0);
        assert_eq!(p.index(), 6);
        for _ in 0..9 {
            p.handle(Action::Down, 0);
        }
        assert_eq!(p.index(), 7);
        p.handle(Action::PageUp, 0);
        assert_eq!(p.index(), 2);
        assert_eq!(p.route(), Route::Other("tv.wifi".into()));
    }

    #[test]
    fn an_empty_list_does_nothing_on_ok() {
        let mut p = PickScreen::new("tv.wifi", vec![]);
        assert!(p.handle(Action::Ok, 0).is_empty() && p.handle(Action::Down, 0).is_empty());
    }
}
