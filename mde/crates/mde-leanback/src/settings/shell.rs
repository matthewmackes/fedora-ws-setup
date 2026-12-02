//! The Settings shell (W1148): the left rail of categories, the rows of the focused page on the right, and the
//! rules for moving between them, the way Android TV settings works with a remote.
//!
//! * Up/Down move inside the rail or inside the rows. Right (or OK) on a category enters its rows.
//! * In the rows, Left/Right adjust a choice, toggle or slider; on any other row Left returns to the rail. Back always
//!   returns to the rail, and from the rail it leaves Settings (the navigator pops).
//! * A row marked `pin` asks for the PIN first; entering Settings at all asks when a PIN is set.
//! * Every outcome is an `Effect::Custom("settings:<what>:<row id>")` for the host; the shell never touches the
//!   system itself (R-T2). Pure: no clock beyond the `now_ms` the keys carry.

use super::page::Page;
use super::pin::{PinGate, Verify};
use super::row::{Row, RowEvent, RowKind};
use crate::action::Action;
use crate::screen::{Effect, Route, Screen};

pub struct Section {
    pub page: Page,
    pub rows: Vec<Row>,
}

pub struct Shell {
    sections: Vec<Section>,
    cat: usize,
    row: usize,
    in_rows: bool,
    gate: PinGate,
}

fn adjustable(k: &RowKind) -> bool {
    matches!(k, RowKind::Choice { .. } | RowKind::Toggle(_) | RowKind::Slider { .. })
}

fn fx(what: &str, id: &str) -> Vec<Effect> {
    vec![Effect::Custom(format!("settings:{what}:{id}"))]
}

impl Shell {
    pub fn new(sections: Vec<Section>, gate: PinGate) -> Self {
        Shell { sections, cat: 0, row: 0, in_rows: false, gate }
    }

    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    pub fn category(&self) -> usize {
        self.cat
    }

    pub fn row_index(&self) -> usize {
        self.row
    }

    pub fn in_rows(&self) -> bool {
        self.in_rows
    }

    pub fn gate(&mut self) -> &mut PinGate {
        &mut self.gate
    }

    /// Effects to run when Settings opens: the PIN screen when a PIN is set and the gate is closed.
    pub fn on_open(&self, now_ms: u64) -> Vec<Effect> {
        if self.gate.is_unlocked(now_ms) {
            Vec::new()
        } else {
            fx("ask-pin", "enter")
        }
    }

    /// Replace the rows of a page (a Wi-Fi scan finished). Focus stays on the same row index, clamped.
    pub fn set_rows(&mut self, page: Page, rows: Vec<Row>) {
        if let Some(s) = self.sections.iter_mut().find(|s| s.page == page) {
            s.rows = rows;
        }
        self.clamp_row();
    }

    /// Put the focus on the row with this id (switching to its page and into the rows). False when there is no such row.
    pub fn focus_row(&mut self, row_id: &str) -> bool {
        for (c, sec) in self.sections.iter().enumerate() {
            if let Some(r) = sec.rows.iter().position(|r| r.id == row_id) {
                self.cat = c;
                self.row = r;
                self.in_rows = true;
                return true;
            }
        }
        false
    }

    pub fn focused_row(&self) -> Option<&Row> {
        self.sections.get(self.cat)?.rows.get(self.row)
    }

    /// The viewer typed the PIN.
    pub fn verify_pin(&mut self, attempt: &str, now_ms: u64) -> Verify {
        self.gate.verify(attempt, now_ms)
    }

    /// The keyboard finished a text row.
    pub fn set_text(&mut self, row_id: &str, value: &str) -> bool {
        self.sections.iter_mut().flat_map(|s| s.rows.iter_mut()).find(|r| r.id == row_id).is_some_and(|r| r.set_text(value))
    }

    fn clamp_row(&mut self) {
        let n = self.sections.get(self.cat).map_or(0, |s| s.rows.len());
        self.row = self.row.min(n.saturating_sub(1));
        if n == 0 {
            self.in_rows = false;
        }
    }

    fn rows_len(&self) -> usize {
        self.sections.get(self.cat).map_or(0, |s| s.rows.len())
    }

    fn enter_rows(&mut self) {
        if self.rows_len() > 0 {
            self.in_rows = true;
            self.row = 0;
        }
    }
}

impl Screen for Shell {
    fn route(&self) -> Route {
        Route::Settings
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        // Activity keeps an open gate open.
        self.gate.touch(now_ms);
        if !self.in_rows {
            match action {
                Action::Up => self.cat = self.cat.saturating_sub(1),
                Action::Down => self.cat = (self.cat + 1).min(self.sections.len().saturating_sub(1)),
                Action::Right | Action::Ok => self.enter_rows(),
                _ => {}
            }
            self.row = 0;
            return Vec::new();
        }
        match action {
            Action::Up => {
                self.row = self.row.saturating_sub(1);
                Vec::new()
            }
            Action::Down => {
                self.row = (self.row + 1).min(self.rows_len().saturating_sub(1));
                Vec::new()
            }
            Action::Back => {
                self.in_rows = false;
                Vec::new()
            }
            Action::Left | Action::Right | Action::Ok | Action::PageUp | Action::PageDown => {
                let unlocked = self.gate.is_unlocked(now_ms);
                let Some(row) = self.sections.get_mut(self.cat).and_then(|s| s.rows.get_mut(self.row)) else { return Vec::new() };
                // Left on a row that cannot be adjusted goes back to the rail.
                if action == Action::Left && !adjustable(&row.kind) {
                    self.in_rows = false;
                    return Vec::new();
                }
                let id = row.id.clone();
                match row.handle(action, unlocked) {
                    RowEvent::None => Vec::new(),
                    RowEvent::Changed => fx("changed", &id),
                    RowEvent::Activated => fx("run", &id),
                    RowEvent::EditText => fx("edit", &id),
                    RowEvent::NeedsPin => fx("ask-pin", &id),
                }
            }
            _ => Vec::new(),
        }
    }

    fn captures_back(&self) -> bool {
        self.in_rows
    }

    fn focused(&self) -> Option<u32> {
        Some(if self.in_rows { 1000 + self.row as u32 } else { self.cat as u32 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::pin::Stored;

    fn toggle(id: &str, pin: bool) -> Row {
        let r = Row::new(id, id, RowKind::Toggle(false));
        if pin { r.needs_pin() } else { r }
    }

    fn shell(gate: PinGate) -> Shell {
        Shell::new(
            vec![
                Section { page: Page::Network, rows: vec![toggle("wifi", false), Row::new("join", "Join", RowKind::Action { destructive: false })] },
                Section { page: Page::Sound, rows: vec![Row::new("cap", "Volume limit", RowKind::Slider { min: 50, max: 90, step: 10, value: 70, unit: " %" })] },
                Section { page: Page::Privacy, rows: vec![toggle("ssh", true)] },
                Section { page: Page::Storage, rows: vec![] },
            ],
            gate,
        )
    }

    fn pinned() -> PinGate {
        let mut g = PinGate::new(None);
        g.set_pin("1234", "salt");
        g
    }

    fn custom(s: &str) -> Vec<Effect> {
        vec![Effect::Custom(s.into())]
    }

    #[test]
    fn the_rail_moves_and_right_enters_the_rows() {
        let mut s = shell(PinGate::new(None));
        s.handle(Action::Down, 0);
        assert_eq!((s.category(), s.in_rows()), (1, false));
        s.handle(Action::Right, 0);
        assert!(s.in_rows());
        assert_eq!(s.focused(), Some(1000));
        s.handle(Action::Back, 0);
        assert!(!s.in_rows() && !s.captures_back());
    }

    #[test]
    fn a_page_with_no_rows_cannot_be_entered() {
        let mut s = shell(PinGate::new(None));
        for _ in 0..3 {
            s.handle(Action::Down, 0);
        }
        s.handle(Action::Right, 0);
        assert!(!s.in_rows(), "Storage is empty");
        for _ in 0..10 {
            s.handle(Action::Down, 0);
        }
        assert_eq!(s.category(), 3, "clamped to the last category");
    }

    #[test]
    fn left_adjusts_a_slider_but_returns_to_the_rail_from_an_action_row() {
        let mut s = shell(PinGate::new(None));
        s.handle(Action::Down, 0);
        s.handle(Action::Ok, 0); // Sound > Volume limit
        assert_eq!(s.handle(Action::Left, 0), custom("settings:changed:cap"));
        assert!(s.in_rows(), "a slider keeps Left for itself");
        assert_eq!(s.focused_row().map(|r| r.value_text()), Some("60 %".into()));
        s.handle(Action::Back, 0);
        s.handle(Action::Up, 0);
        s.handle(Action::Ok, 0); // Network
        s.handle(Action::Down, 0); // Join (an action)
        assert!(s.handle(Action::Left, 0).is_empty());
        assert!(!s.in_rows(), "Left on an action row goes back to the rail");
    }

    #[test]
    fn row_outcomes_become_named_effects() {
        let mut s = shell(PinGate::new(None));
        s.handle(Action::Ok, 0);
        assert_eq!(s.handle(Action::Ok, 0), custom("settings:changed:wifi"));
        s.handle(Action::Down, 0);
        assert_eq!(s.handle(Action::Ok, 0), custom("settings:run:join"));
        s.set_rows(Page::Network, vec![Row::new("name", "Name", RowKind::Text { value: "x".into(), secret: false })]);
        assert_eq!(s.row_index(), 0, "focus clamped after the rows were replaced");
        assert_eq!(s.handle(Action::Ok, 0), custom("settings:edit:name"));
        assert!(s.set_text("name", "Den") && s.focused_row().map(|r| r.value_text()) == Some("Den".into()));
        assert!(!s.set_text("nope", "x"));
    }

    #[test]
    fn a_pin_row_asks_then_works_after_the_pin() {
        let mut s = shell(pinned());
        s.handle(Action::Down, 0);
        s.handle(Action::Down, 0);
        s.handle(Action::Ok, 0); // Privacy > SSH
        assert_eq!(s.handle(Action::Ok, 1), custom("settings:ask-pin:ssh"));
        assert_eq!(s.focused_row().map(|r| r.value_text()), Some("Off".into()), "nothing changed");
        assert_eq!(s.verify_pin("0000", 2), Verify::Wrong { tries_left: 4 });
        assert_eq!(s.handle(Action::Ok, 3), custom("settings:ask-pin:ssh"), "still locked");
        assert_eq!(s.verify_pin("1234", 4), Verify::Ok);
        assert_eq!(s.handle(Action::Ok, 5), custom("settings:changed:ssh"));
        assert_eq!(s.focused_row().map(|r| r.value_text()), Some("On".into()));
    }

    #[test]
    fn opening_settings_asks_for_the_pin_only_when_one_is_set_and_the_gate_is_closed() {
        assert!(shell(PinGate::new(None)).on_open(0).is_empty());
        let mut s = shell(pinned());
        assert_eq!(s.on_open(0), custom("settings:ask-pin:enter"));
        s.verify_pin("1234", 10);
        assert!(s.on_open(11).is_empty());
    }

    #[test]
    fn back_in_the_rows_goes_to_the_rail_and_from_the_rail_it_is_left_to_the_navigator() {
        let mut s = shell(PinGate::new(None));
        s.handle(Action::Ok, 0);
        assert!(s.captures_back());
        assert!(s.handle(Action::Back, 0).is_empty() && !s.in_rows());
        assert!(!s.captures_back(), "on the rail the navigator pops Settings");
        assert_eq!(s.route(), Route::Settings);
    }

    #[test]
    fn focus_row_jumps_to_the_rows_page_and_into_the_rows_and_unknown_ids_change_nothing() {
        let mut sh = shell(PinGate::new(None));
        let (cat, row, in_rows) = (sh.category(), sh.row_index(), sh.in_rows());
        assert!(!sh.focus_row("no.such.row"));
        assert_eq!((sh.category(), sh.row_index(), sh.in_rows()), (cat, row, in_rows));
        let target = sh.sections().iter().enumerate().flat_map(|(c, s)| s.rows.iter().enumerate().map(move |(r, row)| (c, r, row.id.clone()))).last().unwrap();
        assert!(sh.focus_row(&target.2));
        assert_eq!((sh.category(), sh.row_index(), sh.in_rows()), (target.0, target.1, true));
        assert_eq!(sh.focused_row().map(|r| r.id.clone()), Some(target.2));
    }

    #[test]
    fn activity_keeps_an_open_gate_open_and_the_stored_hash_round_trips() {
        let mut g = pinned();
        g.verify("1234", 0);
        let stored: Stored = g.stored().unwrap().clone();
        let mut s = shell(g);
        for t in (60_000..=200_000).step_by(60_000) {
            s.handle(Action::Down, t);
        }
        // Verified at 0, the gate alone would close at 300 000 ms. Keys at 60/120/180 s each slid the window, the last one
        // to 180 000 + 300 000 = 480 000.
        assert!(s.gate().is_unlocked(479_999), "activity kept the gate open past the original 5 minutes");
        assert!(!s.gate().is_unlocked(480_000), "and it still closes five minutes after the last key");
        assert!(!stored.hash.is_empty());
    }
}
