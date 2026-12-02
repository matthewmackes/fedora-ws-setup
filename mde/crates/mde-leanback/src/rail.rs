//! The left rail of Home (W1141): Home, Search, Movies, TV, Live TV, Music, Radio, Podcasts, YouTube, WNY Now,
//! Photos, Settings. The entries come from the hosted apps ([`crate::app::Host::rail`], already filtered for a
//! restricted profile, R7); this is the focus model and key handling on top of them. D-pad only reaches
//! everything (R2): Up/Down move, OK opens, Right moves into the shelves.

use crate::action::Action;
use crate::app::RailEntry;
use crate::screen::{Effect, Route, Screen};

/// What Right on the rail asks the window to do: move focus to the shelves beside it.
pub const FOCUS_CONTENT: &str = "focus:content";

pub struct Rail {
    entries: Vec<RailEntry>,
    focus: usize,
}

impl Rail {
    pub fn new(entries: Vec<RailEntry>) -> Self {
        Self { entries, focus: 0 }
    }

    pub fn entries(&self) -> &[RailEntry] {
        &self.entries
    }

    pub fn focus_index(&self) -> usize {
        self.focus
    }

    pub fn focused(&self) -> Option<&RailEntry> {
        self.entries.get(self.focus)
    }

    /// Replace the entries (an app was added, a profile became restricted). Focus stays on the same entry
    /// when it is still there, else on the nearest valid index.
    pub fn set_entries(&mut self, entries: Vec<RailEntry>) {
        let keep = self.focused().map(|e| e.id.clone());
        self.entries = entries;
        self.focus = keep.and_then(|id| self.entries.iter().position(|e| e.id == id)).unwrap_or(self.focus.min(self.entries.len().saturating_sub(1)));
    }

    /// Focus an entry by id (e.g. when an app is opened from elsewhere). False when there is no such entry.
    pub fn focus_id(&mut self, id: &str) -> bool {
        match self.entries.iter().position(|e| e.id == id) {
            Some(i) => {
                self.focus = i;
                true
            }
            None => false,
        }
    }

    fn open_focused(&self) -> Vec<Effect> {
        self.focused().map(|e| vec![Effect::Open(e.app, e.route.clone())]).unwrap_or_default()
    }
}

impl Screen for Rail {
    fn route(&self) -> Route {
        Route::Home
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        let last = self.entries.len().saturating_sub(1);
        match action {
            Action::Up => self.focus = self.focus.saturating_sub(1),
            Action::Down => self.focus = (self.focus + 1).min(last),
            Action::PageUp => self.focus = self.focus.saturating_sub(5),
            Action::PageDown => self.focus = (self.focus + 5).min(last),
            Action::Ok => return self.open_focused(),
            Action::Right => return vec![Effect::Custom(FOCUS_CONTENT.into())],
            _ => {}
        }
        Vec::new()
    }

    fn focused(&self) -> Option<u32> {
        (!self.entries.is_empty()).then_some(self.focus as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppId;

    fn e(id: &str, app: AppId, route: Route) -> RailEntry {
        RailEntry { id: id.into(), label: id.into(), app, route, allowed_when_restricted: true }
    }
    fn rail() -> Rail {
        Rail::new((0..8).map(|i| e(&format!("e{i}"), if i % 2 == 0 { AppId::Video } else { AppId::Music }, Route::Home)).collect())
    }

    #[test]
    fn up_and_down_move_and_stop_at_the_ends() {
        let mut r = rail();
        r.handle(Action::Up, 0);
        assert_eq!(r.focus_index(), 0, "no wrap above the first");
        for _ in 0..20 {
            r.handle(Action::Down, 0);
        }
        assert_eq!(r.focus_index(), 7, "no wrap below the last");
    }

    #[test]
    fn page_keys_jump_five() {
        let mut r = rail();
        r.handle(Action::PageDown, 0);
        assert_eq!(r.focus_index(), 5);
        r.handle(Action::PageDown, 0);
        assert_eq!(r.focus_index(), 7);
        r.handle(Action::PageUp, 0);
        assert_eq!(r.focus_index(), 2);
    }

    #[test]
    fn ok_opens_the_focused_entrys_app_and_route() {
        let mut r = Rail::new(vec![e("home", AppId::Home, Route::Home), e("movies", AppId::Video, Route::Movies)]);
        r.handle(Action::Down, 0);
        assert_eq!(r.handle(Action::Ok, 0), [Effect::Open(AppId::Video, Route::Movies)]);
    }

    #[test]
    fn right_asks_to_move_into_the_shelves_and_other_keys_do_nothing() {
        let mut r = rail();
        assert_eq!(r.handle(Action::Right, 0), [Effect::Custom(FOCUS_CONTENT.into())]);
        assert!(r.handle(Action::Red, 0).is_empty());
        assert!(r.handle(Action::Left, 0).is_empty());
    }

    #[test]
    fn an_empty_rail_is_safe() {
        let mut r = Rail::new(vec![]);
        for a in [Action::Up, Action::Down, Action::Ok, Action::PageDown] {
            assert!(r.handle(a, 0).is_empty());
        }
        assert_eq!((r.focused().is_none(), Screen::focused(&r)), (true, None));
    }

    #[test]
    fn replacing_entries_keeps_focus_on_the_same_entry_or_clamps() {
        let mut r = rail();
        r.handle(Action::PageDown, 0); // e5
        // An entry before it disappears: focus follows e5, not the index.
        r.set_entries((1..8).map(|i| e(&format!("e{i}"), AppId::Video, Route::Home)).collect());
        assert_eq!(r.focused().map(|x| x.id.as_str()), Some("e5"));
        // The focused entry itself disappears: clamp to a valid index.
        r.set_entries(vec![e("a", AppId::Video, Route::Home), e("b", AppId::Video, Route::Home)]);
        assert_eq!(r.focus_index(), 1);
        assert!(r.focus_id("a") && r.focus_index() == 0 && !r.focus_id("zzz"));
    }
}
