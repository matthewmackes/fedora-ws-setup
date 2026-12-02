//! On-screen grid keyboard (Q30, W840): D-pad entry with suggestions, shift and symbols.
//!
//! A `Screen` like any other: it emits [`Effect::Custom`] strings the host understands:
//! `changed:<text>` after every edit and `submit:<text>` when Search/OK-on-submit is pressed.
//! Suggestions come from a caller-supplied provider (recent searches, result titles), never from
//! the network (R8).

use crate::action::Action;
use crate::focus::{Dir, FocusGraph, NodeId, Rect};
use crate::screen::{Effect, Legend, Route, Screen};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cell {
    Char(char),
    Space,
    Backspace,
    Shift,
    /// Toggle between letters and digits/symbols.
    Symbols,
    Submit,
}

impl Cell {
    pub fn label(&self, shifted: bool) -> String {
        match self {
            Cell::Char(c) => if shifted { c.to_uppercase().collect() } else { c.to_string() },
            Cell::Space => "space".into(),
            Cell::Backspace => "⌫".into(),
            Cell::Shift => "⇧".into(),
            Cell::Symbols => "123".into(),
            Cell::Submit => "Search".into(),
        }
    }
}

const LETTER_ROWS: [&str; 4] = ["abcdefg", "hijklmn", "opqrstu", "vwxyz.-"];
const SYMBOL_ROWS: [&str; 4] = ["1234567", "890@&_/", "!?:;'\"(", ")+=%#*,"];
const SUGGESTION_BASE: NodeId = 1000;
const MAX_SUGGESTIONS: usize = 4;

pub type SuggestFn = Box<dyn Fn(&str) -> Vec<String>>;

/// Where the five bottom-row keys (shift, 123, space, backspace, submit) sit in the seven-column grid: (first column, columns wide).
/// They exactly fill the row, with space the widest, and neither the picture nor the focus rectangles overlap.
pub const ACTION_SPANS: [(i32, i32); 5] = [(0, 2), (2, 1), (3, 2), (5, 1), (6, 1)];

pub struct KeyboardScreen {
    text: String,
    shifted: bool,
    symbols: bool,
    cells: Vec<Cell>,
    cols: usize,
    suggestions: Vec<String>,
    suggest: SuggestFn,
    graph: FocusGraph,
    /// What the submit key says: "Search" for a search box, "Done" when editing a setting.
    submit_label: String,
}

impl KeyboardScreen {
    pub fn new(suggest: SuggestFn) -> Self {
        let mut k = Self { text: String::new(), shifted: false, symbols: false, cells: Vec::new(), cols: 7, suggestions: Vec::new(), suggest, graph: FocusGraph::new(), submit_label: "Search".into() };
        k.rebuild(Some(0));
        k
    }

    pub fn submit_label(&self) -> &str {
        &self.submit_label
    }

    pub fn set_submit_label(&mut self, label: &str) {
        self.submit_label = label.to_string();
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn suggestions(&self) -> &[String] {
        &self.suggestions
    }

    pub fn is_shifted(&self) -> bool {
        self.shifted
    }

    pub fn is_symbols(&self) -> bool {
        self.symbols
    }

    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    pub fn columns(&self) -> usize {
        self.cols
    }

    /// Replace the text (the phone entry page, W841, sends text this way).
    pub fn set_text(&mut self, t: &str) {
        self.text = t.to_string();
        self.refresh();
    }

    fn refresh(&mut self) {
        let keep = self.graph.focused();
        self.suggestions = if self.text.is_empty() { Vec::new() } else { (self.suggest)(&self.text).into_iter().filter(|s| !s.eq_ignore_ascii_case(&self.text)).take(MAX_SUGGESTIONS).collect() };
        self.rebuild(keep);
    }

    fn rebuild(&mut self, keep: Option<NodeId>) {
        let rows = if self.symbols { SYMBOL_ROWS } else { LETTER_ROWS };
        self.cells = rows.iter().flat_map(|r| r.chars().map(Cell::Char)).collect();
        // Bottom action row: Space, Backspace, Shift, Symbols, Submit.
        self.cells.extend([Cell::Shift, Cell::Symbols, Cell::Space, Cell::Backspace, Cell::Submit]);
        let (w, h) = (100, 80);
        let mut g = FocusGraph::new();
        g.wrap_h = true;
        // Suggestions sit above the grid so one Up from the keys reaches them.
        for i in 0..self.suggestions.len() {
            g.add(SUGGESTION_BASE + i as NodeId, Rect::new(i as i32 * (w * 7 / MAX_SUGGESTIONS as i32), 0, w * 7 / MAX_SUGGESTIONS as i32, h));
        }
        for (i, _) in self.cells.iter().enumerate() {
            let (r, c) = (i / self.cols, i % self.cols);
            // The five action keys share the last row and are wider so the row spans the grid.
            if i >= self.cols * 4 {
                let (start, span) = ACTION_SPANS[(i - self.cols * 4).min(ACTION_SPANS.len() - 1)];
                g.add(i as NodeId, Rect::new(start * w, (r as i32 + 1) * h, span * w, h));
            } else {
                g.add(i as NodeId, Rect::new(c as i32 * w, (r as i32 + 1) * h, w, h));
            }
        }
        match keep {
            Some(id) if g.set_focus(id) => {}
            _ => {
                g.set_focus(0);
            }
        }
        self.graph = g;
    }

    fn type_char(&mut self, c: char) -> Vec<Effect> {
        let c = if self.shifted && c.is_alphabetic() { c.to_uppercase().next().unwrap_or(c) } else { c };
        self.text.push(c);
        // One shot shift, like a phone keyboard.
        self.shifted = false;
        self.refresh();
        vec![Effect::Custom(format!("changed:{}", self.text))]
    }

    fn backspace(&mut self) -> Vec<Effect> {
        if self.text.pop().is_some() {
            self.refresh();
            return vec![Effect::Custom(format!("changed:{}", self.text))];
        }
        vec![]
    }

    fn activate(&mut self, id: NodeId) -> Vec<Effect> {
        if id >= SUGGESTION_BASE {
            let i = (id - SUGGESTION_BASE) as usize;
            if let Some(s) = self.suggestions.get(i).cloned() {
                self.text = s;
                self.refresh();
                return vec![Effect::Custom(format!("submit:{}", self.text))];
            }
            return vec![];
        }
        match self.cells.get(id as usize).cloned() {
            Some(Cell::Char(c)) => self.type_char(c),
            Some(Cell::Space) => self.type_char(' '),
            Some(Cell::Backspace) => self.backspace(),
            Some(Cell::Shift) => {
                self.shifted = !self.shifted;
                vec![]
            }
            Some(Cell::Symbols) => {
                self.symbols = !self.symbols;
                let keep = self.graph.focused();
                self.rebuild(keep);
                vec![]
            }
            Some(Cell::Submit) => self.submit(),
            None => vec![],
        }
    }

    fn submit(&self) -> Vec<Effect> {
        if self.text.trim().is_empty() {
            return vec![];
        }
        vec![Effect::Custom(format!("submit:{}", self.text.trim()))]
    }
}

impl Screen for KeyboardScreen {
    fn route(&self) -> Route {
        Route::Keyboard
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        if let Some(d) = Dir::from_action(action) {
            // Up from the top key row always lands on the best (first) suggestion.
            let on_top_row = matches!(self.graph.focused(), Some(id) if id < self.cols as NodeId);
            if d == Dir::Up && on_top_row && !self.suggestions.is_empty() {
                self.graph.set_focus(SUGGESTION_BASE);
            } else {
                self.graph.move_focus(d);
            }
            return vec![];
        }
        match action {
            Action::Ok => self.graph.focused().map(|id| self.activate(id)).unwrap_or_default(),
            // Number keys type digits here (they select items on list screens).
            Action::Digit(n) => self.type_char((b'0' + n) as char),
            // Back removes the last character; the Navigator only pops once the text is empty.
            Action::Back => self.backspace(),
            Action::Search => self.submit(),
            Action::Red => {
                self.text.clear();
                self.refresh();
                vec![Effect::Custom("changed:".into())]
            }
            Action::Green => self.type_char(' '),
            Action::Yellow => {
                self.shifted = !self.shifted;
                vec![]
            }
            Action::Blue => {
                self.symbols = !self.symbols;
                let keep = self.graph.focused();
                self.rebuild(keep);
                vec![]
            }
            _ => vec![],
        }
    }

    fn legend(&self) -> Legend {
        Legend { red: Some("Clear".into()), green: Some("Space".into()), yellow: Some("Shift".into()), blue: Some(if self.symbols { "ABC".into() } else { "123".into() }) }
    }

    fn focused(&self) -> Option<u32> {
        self.graph.focused()
    }

    fn captures_back(&self) -> bool {
        !self.text.is_empty()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_submit_key_says_search_unless_told_otherwise() {
        let mut k = KeyboardScreen::new(Box::new(|_| Vec::new()));
        assert_eq!(k.submit_label(), "Search");
        k.set_submit_label("Done");
        assert_eq!(k.submit_label(), "Done");
    }

    #[test]
    fn the_bottom_row_keys_fill_the_seven_columns_without_overlapping() {
        let mut next = 0;
        for (start, span) in super::ACTION_SPANS {
            assert_eq!(start, next, "each key starts where the last one ended");
            assert!(span >= 1);
            next = start + span;
        }
        assert_eq!(next, 7, "the row ends at the seventh column");
    }

    use super::*;
    use crate::testkit::Harness;

    fn kb(words: &'static [&'static str]) -> Harness {
        let suggest: SuggestFn = Box::new(move |p: &str| words.iter().filter(|w| w.starts_with(p)).map(|w| w.to_string()).collect());
        Harness::new(Box::new(KeyboardScreen::new(suggest)))
    }

    fn typed(h: &Harness) -> Vec<String> {
        h.effects.iter().filter_map(|e| if let Effect::Custom(s) = e { s.strip_prefix("changed:").map(String::from) } else { None }).collect()
    }

    #[test]
    fn typing_with_the_dpad_edits_the_text_and_the_number_and_back_deletes_a_character_and_leaves_only_when_empt() {
        // Merged from `typing_with_the_dpad_edits_the_text_and_the_number_keys_type_digits` and `back_deletes_a_character_and_leaves_only_when_empty_and_shift_capitalises_one_letter`; each runs in its own closure.
        (|| {
        // Merged from `typing_with_the_dpad_edits_the_text` and `the_number_keys_type_digits`; each runs in its own closure.
        (|| {
        let mut h = kb(&[]);
        h.run("Ok Right Ok");
        assert_eq!(typed(&h), vec!["a", "ab"]);
    })();
        (|| {
        let mut h = kb(&[]);
        h.run("Digit4 Digit2");
        assert_eq!(typed(&h).last().map(String::as_str), Some("42"));
    })();
    })();
        (|| {
        // Merged from `back_deletes_a_character_and_leaves_only_when_empty` and `shift_capitalises_one_letter`; each runs in its own closure.
        (|| {
        // Back with text removes a character first.
        let mut h = kb(&[]);
        h.run("Ok Ok Back");
        assert_eq!(typed(&h), vec!["a", "aa", "a"]);
        h.run("Back");
        assert_eq!(typed(&h).last().map(String::as_str), Some(""));
        // Now empty: Back goes to the Navigator (root => leave prompt).
        h.run("Back");
        assert!(h.took(&Effect::AskLeave), "an empty keyboard lets Back through");
    })();
        (|| {
        let mut h = kb(&[]);
        h.run("Yellow Ok Ok");
        assert_eq!(typed(&h), vec!["A", "Aa"]);
    })();
    })();
    }

    #[test]
    fn symbols_swap_the_grid_and_red_clears_green_spaces_and_search_submits_the_trimmed_text_and_empty_text_doe() {
        // Merged from `symbols_swap_the_grid_and_red_clears_green_spaces` and `search_submits_the_trimmed_text_and_empty_text_doe_and_w840_accept_news_in_at_most_twelve_presses_with_su`; each runs in its own closure.
        (|| {
        // Merged from `symbols_swap_the_grid` and `red_clears_green_spaces`; each runs in its own closure.
        (|| {
        let mut h = kb(&[]);
        h.run("Blue Ok");
        assert_eq!(typed(&h), vec!["1"]);
    })();
        (|| {
        let mut h = kb(&[]);
        h.run("Ok Green Ok Red");
        assert_eq!(typed(&h), vec!["a", "a ", "a a", ""]);
    })();
    })();
        (|| {
        // Merged from `search_submits_the_trimmed_text_and_empty_text_does_not` and `w840_accept_news_in_at_most_twelve_presses_with_suggestions`; each runs in its own closure.
        (|| {
        let mut h = kb(&[]);
        h.run("Search");
        assert!(!h.effects.iter().any(|e| matches!(e, Effect::Custom(s) if s.starts_with("submit:"))));
        h.run("Ok Green Search");
        assert!(h.took(&Effect::Custom("submit:a".into())));
    })();
        (|| {
        let mut h = kb(&["news", "newsroom", "nature"]);
        // n: Down, Left (wrap to the row end) ... then the suggestion row sits above the grid.
        let presses = "Down Left Ok Up Left Left Ok Up Ok";
        h.run(presses);
        assert!(presses.split_whitespace().count() <= 12);
        assert!(h.took(&Effect::Custom("submit:news".into())), "effects: {:?}", h.effects);
    })();
    })();
    }

    #[test]
    fn every_key_is_reachable_by_dpad_alone_and_suggestions_appear_after_typing_and_are_reachable() {
        // Merged from `every_key_is_reachable_by_dpad_alone` and `suggestions_appear_after_typing_and_are_reachable`; each runs in its own closure.
        (|| {
        let k = KeyboardScreen::new(Box::new(|_| vec![]));
        let ids: Vec<u32> = (0..k.cells().len() as u32).collect();
        assert!(crate::testkit::dpad_reachability_failures(&k.graph, &ids).is_empty());
    })();
        (|| {
        let mut h = kb(&["news"]);
        h.run("Down Left Ok Up Left Left Ok");
        let k = h.nav.top();
        assert!(k.focused().is_some());
        // Up from the key row lands on the first suggestion.
        h.run("Up");
        assert_eq!(h.focused(), Some(SUGGESTION_BASE));
    })();
    }
}
